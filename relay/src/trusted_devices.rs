//! Browsers that skip the second factor when signing in, because one was
//! proved there before.
//!
//! Being asked for a code every single time is what makes people choose the
//! weakest factor they can, or none. So after proving one, a browser can be
//! trusted: it's given a token in a cookie of its own, of which only the
//! hash is kept here. The token stands in for the second factor and nothing
//! else: the password is still asked for, and so is a fresh factor for
//! step-up actions, which such a sign-in doesn't count as.
//!
//! The browser is its token. The address and browser are kept for the
//! account holder to look at, never checked: a phone changes both daily,
//! and whoever could steal the cookie can copy the other two.
//!
//! The time is counted from when the browser was trusted, not from its last
//! use, so a second factor is still proved now and then. The admin sets how
//! long, or turns it off. Changing the password or the second factors, and
//! disabling the account, forgets every browser; ending a session forgets
//! the one it was on.
//!
//! Only for dashboards on the relay's own origin. One served elsewhere, and
//! Hawk's app, gets no cookies from the relay, and would have to keep the
//! token where any script on its page can read it.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum_extra::extract::cookie::CookieJar;
use serde::Serialize;

use crate::AppState;
use crate::audit::{Client, Details, Event, Kind};
use crate::auth::{self, CurrentUser};
use crate::db::{self, SessionOrigin};
use crate::error::ApiError;
use crate::settings::TRUSTED_BROWSERS;
use crate::sign_in_alerts::Place;

/// The longest a browser can be trusted, and how long it is unless the
/// admin shortens it.
pub const MAX_DAYS: i64 = 30;
/// How many an account can have.
pub const MAX_DEVICES: i64 = 10;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: i64,
    /// Where it was last used from.
    pub user_agent: Option<String>,
    pub ip: String,
    pub created_at: i64,
    pub last_used_at: i64,
    pub expires_at: i64,
    /// The browser this request came from.
    pub current: bool,
}

/// How long a browser stays trusted; 0 when that's off.
fn days(state: &AppState) -> i64 {
    i64::from(state.settings.now().number(TRUSTED_BROWSERS)).min(MAX_DAYS)
}

/// For how many days the browser signing in can be trusted, if at all.
pub async fn offered(state: &AppState, headers: &HeaderMap) -> Result<Option<i64>, ApiError> {
    if state.allowed_origins.of_request(headers).is_some() {
        return Ok(None);
    }
    let days = days(state);
    Ok((days > 0).then_some(days))
}

/// The trusted browser a sign-in to this account comes from, if it is one.
pub async fn recognise(
    state: &AppState,
    user_id: i64,
    jar: &CookieJar,
    origin: &SessionOrigin,
) -> Result<Option<i64>, ApiError> {
    let Some(cookie) = jar.get(auth::DEVICE_COOKIE) else { return Ok(None) };
    let (hash, origin, now) = (auth::token_hash(cookie.value()), origin.clone(), auth::now());
    Ok(state.db.call(move |conn| db::use_trusted_device(conn, user_id, &hash, &origin, now)).await?)
}

/// Trusts the browser that just proved a second factor and started this
/// session. Does nothing when the admin turned that off.
pub async fn trust(
    state: &AppState,
    user_id: i64,
    session_hash: Vec<u8>,
    jar: CookieJar,
    origin: &SessionOrigin,
) -> Result<CookieJar, ApiError> {
    let token = auth::random_token();
    let hash = auth::token_hash(&token);
    // A browser holds one token, so the one before is of no more use.
    let replaces = jar.get(auth::DEVICE_COOKIE).map(|cookie| auth::token_hash(cookie.value()));
    let (from, days, now) = (origin.clone(), days(state), auth::now());
    let expires_at = state
        .db
        .call(move |conn| {
            let Some((id, expires_at)) = db::trust_device(conn, user_id, &hash, replaces.as_deref(), &from, days, now)? else {
                return Ok(None);
            };
            db::set_session_device(conn, &session_hash, id)?;
            Ok(Some(expires_at))
        })
        .await?;
    let Some(expires_at) = expires_at else { return Ok(jar) };
    let details = Details { expires_at: Some(expires_at), ..Details::default() };
    state.audit.record(Event::new(Kind::DeviceTrusted).by(user_id).client(&Client::from(origin)).details(details));
    let lasts = time::Duration::seconds(expires_at - now);
    Ok(jar.add(auth::device_cookie(token, lasts, state.secure_cookies)))
}

pub async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<DeviceView>>, ApiError> {
    let (user_id, session_id, now) = (current.user.id, current.session_id, auth::now());
    Ok(Json(state.db.call(move |conn| db::list_trusted_devices(conn, user_id, session_id, now)).await?))
}

/// Stops trusting a browser. Its session, if it has one, goes on.
pub async fn forget(
    State(state): State<AppState>,
    client: Client,
    current: CurrentUser,
    Path(device_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    let device =
        state.db.call(move |conn| db::forget_device(conn, user_id, device_id)).await?.ok_or(ApiError::NotFound)?;
    let details = Details::name(Place::from(&device).browser);
    state.audit.record(Event::new(Kind::DeviceForgotten).by(user_id).client(&client).details(details));
    Ok(StatusCode::NO_CONTENT)
}

pub async fn forget_all(
    State(state): State<AppState>,
    client: Client,
    current: CurrentUser,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    if state.db.call(move |conn| db::forget_devices(conn, user_id)).await? > 0 {
        let details = Details::reason("all of them");
        state.audit.record(Event::new(Kind::DeviceForgotten).by(user_id).client(&client).details(details));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, SocketAddr};

    use axum::extract::{ConnectInfo, FromRequestParts};
    use axum::http::{Request, header};
    use axum_extra::extract::cookie::Cookie;
    use serde_json::{Value, json};
    use tokio::sync::mpsc::Receiver;

    use super::*;
    use crate::access::Address;
    use crate::api;
    use crate::audit::tests::test_state;
    use crate::admin::Actor;
    use crate::auth::AllowedOrigins;
    use crate::relay_groups;
    use crate::db::NewTotp;
    use crate::settings;
    use crate::totp;

    const PEER: &str = "203.0.113.9";

    /// Accounts 1 (the admin) and 2, each with a second factor. Recovery
    /// codes "code-0" and up stand in for it.
    async fn state() -> (AppState, Receiver<Event>) {
        let (state, events) = test_state();
        let hash = tokio::task::spawn_blocking(|| auth::hash_password("auth-key").unwrap()).await.unwrap();
        state
            .db
            .call(move |conn| {
                for id in [1, 2] {
                    conn.execute(
                        "INSERT INTO users (id, email, password_hash, created_at) VALUES (?1, ?2, ?3, 0)",
                        rusqlite::params![id, format!("user{id}@example.com"), hash],
                    )?;
                    let codes: Vec<_> = (0..20)
                        .map(|n| auth::token_hash(&totp::normalize_recovery_code(&format!("code-{n}"))))
                        .collect();
                    db::add_totp_factor(conn, id, &NewTotp { label: "phone", secret: b"x", counter: 0 }, &codes, 0, 0)?;
                }
                relay_groups::give_everything(conn, 1)
            })
            .await
            .unwrap();
        (state, events)
    }

    fn peer() -> ConnectInfo<SocketAddr> {
        ConnectInfo(SocketAddr::new(PEER.parse().unwrap(), 0))
    }

    fn address() -> Address {
        Address(Some(PEER.parse::<IpAddr>().unwrap()))
    }

    /// A browser, and what it holds.
    struct Browser {
        user: i64,
        device: Option<String>,
        session: String,
        headers: HeaderMap,
    }

    impl Browser {
        fn new(user: i64) -> Self {
            Self { user, device: None, session: String::new(), headers: HeaderMap::new() }
        }

        fn jar(&self) -> CookieJar {
            let device = self.device.clone().map(|token| Cookie::new(auth::DEVICE_COOKIE, token));
            device.into_iter().fold(CookieJar::new(), CookieJar::add)
        }

        fn keep(&mut self, jar: &CookieJar) {
            let value = |name: &str| jar.get(name).map(|cookie| cookie.value().to_owned());
            self.device = value(auth::DEVICE_COOKIE);
            self.session = value(auth::SESSION_COOKIE).unwrap_or_default();
        }

        /// Enters the password: what the relay answers.
        async fn password(&mut self, state: &AppState) -> Value {
            let email = format!("user{}@example.com", self.user);
            let body = serde_json::from_value(json!({ "email": email, "password": "auth-key" })).unwrap();
            let (jar, _, Json(outcome)) =
                api::login(State(state.clone()), peer(), address(), self.headers.clone(), self.jar(), Json(body))
                    .await
                    .unwrap();
            self.keep(&jar);
            serde_json::to_value(outcome).unwrap()
        }

        /// Signs in with the password and a code; the cookie it was handed
        /// when it asked to be trusted.
        async fn sign_in(&mut self, state: &AppState, code: usize, remember: bool) -> Option<Cookie<'static>> {
            let asked = self.password(state).await;
            assert_eq!(asked["mfaRequired"], true, "asked for the second factor");
            let step = json!({ "ticket": asked["ticket"], "code": format!("code-{code}"), "remember": remember });
            let body = Json(serde_json::from_value(step).unwrap());
            let (jar, _, _) =
                api::login_mfa(State(state.clone()), peer(), address(), self.headers.clone(), self.jar(), body)
                    .await
                    .unwrap();
            let before = self.device.clone();
            self.keep(&jar);
            jar.get(auth::DEVICE_COOKIE).filter(|cookie| Some(cookie.value()) != before.as_deref()).cloned()
        }

        /// Whether the password alone signs it in.
        async fn trusted(&mut self, state: &AppState) -> bool {
            self.password(state).await.get("mfaRequired").is_none()
        }

        async fn current(&self, state: &AppState) -> CurrentUser {
            let cookie = format!("{}={}", auth::SESSION_COOKIE, self.session);
            let mut parts = Request::builder().header("cookie", cookie).body(()).unwrap().into_parts().0;
            <CurrentUser as FromRequestParts<AppState>>::from_request_parts(&mut parts, state).await.unwrap()
        }

        async fn devices(&self, state: &AppState) -> Vec<DeviceView> {
            list(State(state.clone()), self.current(state).await).await.unwrap().0
        }
    }

    async fn set_days(state: &AppState, days: i64) -> Result<(), ApiError> {
        let change = [(settings::TRUSTED_BROWSERS.to_owned(), Some(days.to_string()))];
        settings::change(state, Actor::Terminal, None, change.into()).await
    }

    #[tokio::test]
    async fn a_trusted_browser_skips_the_code_and_nothing_else() {
        let (state, mut events) = state().await;
        let mut browser = Browser::new(1);
        assert!(browser.sign_in(&state, 0, false).await.is_none(), "only when asked to");
        assert!(!browser.trusted(&state).await);

        let cookie = browser.sign_in(&state, 1, true).await.unwrap();
        assert_eq!((cookie.http_only(), cookie.path()), (Some(true), Some("/api/login")));
        assert_eq!(cookie.max_age(), Some(time::Duration::days(MAX_DAYS)));
        assert!(browser.trusted(&state).await);

        // Confirming an action still takes a second factor.
        assert!(browser.current(&state).await.needs_step_up(auth::now()));
        // The password is still what signs in.
        let wrong = json!({ "email": "user1@example.com", "password": "a guess" });
        let wrong = Json(serde_json::from_value(wrong).unwrap());
        assert!(
            api::login(State(state.clone()), peer(), address(), HeaderMap::new(), browser.jar(), wrong).await.is_err()
        );
        // And it's no session.
        let as_session = Browser { session: browser.device.clone().unwrap(), ..Browser::new(1) };
        let cookie = format!("{}={}", auth::SESSION_COOKIE, as_session.session);
        let mut parts = Request::builder().header("cookie", cookie).body(()).unwrap().into_parts().0;
        assert!(<CurrentUser as FromRequestParts<AppState>>::from_request_parts(&mut parts, &state).await.is_err());

        let mut logged = Vec::new();
        while let Ok(event) = events.try_recv() {
            logged.push((event.kind, event.details));
        }
        assert_eq!(logged.iter().filter(|(kind, _)| *kind == Kind::DeviceTrusted).count(), 1);
        let trusted: Vec<_> = logged.iter().filter(|(_, details)| details.trusted_device == Some(true)).collect();
        assert!(trusted.len() == 1 && trusted[0].0 == Kind::SignIn);
    }

    #[tokio::test]
    async fn it_is_for_one_account_and_one_browser() {
        let (state, _events) = state().await;
        let mut mine = Browser::new(1);
        mine.sign_in(&state, 0, true).await.unwrap();
        // The same browser, someone else's account.
        let mut theirs = Browser { device: mine.device.clone(), ..Browser::new(2) };
        assert!(!theirs.trusted(&state).await);
        assert!(!Browser::new(1).trusted(&state).await);
        assert!(!Browser { device: Some("a guess".into()), ..Browser::new(1) }.trusted(&state).await);
        // Nor can they see or forget mine.
        theirs.sign_in(&state, 0, false).await;
        assert!(theirs.devices(&state).await.is_empty());
        let id = mine.devices(&state).await[0].id;
        let current = theirs.current(&state).await;
        assert!(forget(State(state.clone()), Client::default(), current, Path(id)).await.is_err());
        assert!(mine.trusted(&state).await);
    }

    #[tokio::test]
    async fn trust_ends_a_fixed_time_after_it_was_given() {
        let (state, _events) = state().await;
        let mut browser = Browser::new(1);
        browser.sign_in(&state, 0, true).await.unwrap();
        let ends = browser.devices(&state).await[0].expires_at;
        assert!(browser.trusted(&state).await);
        assert_eq!(browser.devices(&state).await[0].expires_at, ends, "using it doesn't extend it");
        state.db.call(|conn| conn.execute("UPDATE trusted_devices SET expires_at = ?1", [auth::now()])).await.unwrap();
        assert!(!browser.trusted(&state).await);
        state.db.call(|conn| db::purge_expired(conn, auth::now())).await.unwrap();
        let left: i64 = state
            .db
            .call(|conn| conn.query_row("SELECT COUNT(*) FROM trusted_devices", [], |row| row.get(0)))
            .await
            .unwrap();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn the_admin_shortens_it_or_turns_it_off() {
        let (state, _events) = state().await;
        let mut browser = Browser::new(1);
        browser.sign_in(&state, 0, true).await.unwrap();
        let since = browser.devices(&state).await[0].created_at;

        for wrong in [-1, MAX_DAYS + 1] {
            assert!(set_days(&state, wrong).await.is_err());
        }
        set_days(&state, 7).await.unwrap();
        assert_eq!(browser.devices(&state).await[0].expires_at, since + 7 * 24 * 3600);
        // Longer again is for the browsers trusted from then on.
        set_days(&state, 30).await.unwrap();
        assert_eq!(browser.devices(&state).await[0].expires_at, since + 7 * 24 * 3600);

        set_days(&state, 0).await.unwrap();
        let asked = browser.password(&state).await;
        assert_eq!((&asked["mfaRequired"], &asked["rememberDays"]), (&json!(true), &Value::Null));
        browser.device = None;
        assert!(browser.sign_in(&state, 1, true).await.is_none(), "not even when asked to");
        set_days(&state, 1).await.unwrap();
        assert_eq!(Browser::new(1).password(&state).await["rememberDays"], 1);
    }

    #[tokio::test]
    async fn changes_to_the_account_forget_every_browser() {
        type Change = fn(&rusqlite::Connection) -> rusqlite::Result<()>;
        let changes: [(&str, Change); 5] = [
            ("password", |conn| {
                conn.execute("UPDATE users SET kdf = 'pbkdf2-sha256', public_key = x'01' WHERE id = 1", [])?;
                let old = db::password_hash(conn, 1)?;
                assert!(db::change_password(conn, 1, &old, &old, b"key", 0)?);
                Ok(())
            }),
            ("factor added", |conn| {
                db::add_totp_factor(conn, 1, &NewTotp { label: "new", secret: b"x", counter: 0 }, &[], 0, 0)
            }),
            ("factor removed", |conn| {
                let id = db::list_factors(conn, 1)?[0].id;
                assert!(db::delete_factor(conn, 1, id, 0)?);
                Ok(())
            }),
            ("factors reset", |conn| db::reset_mfa(conn, 1)),
            ("account disabled", |conn| db::set_user_disabled(conn, 1, true)),
        ];
        for (what, change) in changes {
            let (state, _events) = state().await;
            let mut other = Browser::new(2);
            other.sign_in(&state, 0, true).await.unwrap();
            Browser::new(1).sign_in(&state, 0, true).await.unwrap();
            state.db.call(change).await.unwrap();
            let left = state.db.call(|conn| db::list_trusted_devices(conn, 1, 0, 0)).await.unwrap();
            assert!(left.is_empty(), "{what}");
            assert!(other.trusted(&state).await, "{what}: only that account's");
        }
    }

    #[tokio::test]
    async fn ending_a_session_forgets_its_browser() {
        let (state, _events) = state().await;
        let (mut here, mut laptop, mut phone) = (Browser::new(1), Browser::new(1), Browser::new(1));
        here.sign_in(&state, 0, true).await.unwrap();
        laptop.sign_in(&state, 1, true).await.unwrap();
        phone.sign_in(&state, 2, true).await.unwrap();
        // Also a later session than the one it was trusted in.
        assert!(laptop.trusted(&state).await);
        let session = laptop.current(&state).await.session_id;
        api::revoke_session(State(state.clone()), here.current(&state).await, Path(session)).await.unwrap();
        assert!(!laptop.trusted(&state).await);
        assert!(phone.trusted(&state).await && here.trusted(&state).await);

        api::revoke_other_sessions(State(state.clone()), here.current(&state).await).await.unwrap();
        assert!(!phone.trusted(&state).await);
        let left = here.devices(&state).await;
        assert!(left.len() == 1 && left[0].current, "this browser stays");

        // Signing out is what it's for.
        let current = Some(auth::SessionUser(here.current(&state).await));
        let _ = api::logout(State(state.clone()), here.jar(), current).await.unwrap();
        assert!(here.trusted(&state).await);

        forget_all(State(state.clone()), Client::default(), here.current(&state).await).await.unwrap();
        assert!(!here.trusted(&state).await);
    }

    #[tokio::test]
    async fn an_account_has_only_so_many() {
        let (state, _events) = state().await;
        let mut browsers = Vec::new();
        for n in 0..=usize::try_from(MAX_DEVICES).unwrap() {
            let mut browser = Browser::new(1);
            browser.sign_in(&state, n, true).await.unwrap();
            browsers.push(browser);
        }
        assert!(!browsers[0].trusted(&state).await, "the oldest made room");
        assert!(browsers[1].trusted(&state).await);
        // Trusted again, a browser takes its own place.
        let old = browsers[1].device.clone();
        state.mfa_limiter.record_success(1);
        let ticket = state.mfa_tickets.issue(1);
        let step = json!({ "ticket": ticket, "code": "code-15", "remember": true });
        let body = Json(serde_json::from_value(step).unwrap());
        let jar = browsers[1].jar();
        let (jar, _, _) =
            api::login_mfa(State(state.clone()), peer(), address(), HeaderMap::new(), jar, body).await.unwrap();
        browsers[1].keep(&jar);
        assert_ne!(browsers[1].device, old);
        assert_eq!(browsers[1].devices(&state).await.len(), usize::try_from(MAX_DEVICES).unwrap());
        assert!(!Browser { device: old, ..Browser::new(1) }.trusted(&state).await);
        assert!(browsers[2].trusted(&state).await);
    }

    /// What was said at the install counts, as long as nobody changed it.
    #[tokio::test]
    async fn how_long_goes_by_what_setup_was_told() {
        for (said, offered) in [("7", json!(7)), ("0", Value::Null)] {
            let (state, _events) = state().await;
            let env = |name: &str| (name == "HAWK_SETTINGS").then(|| format!("{TRUSTED_BROWSERS}={said}"));
            let settings = crate::settings::Settings::load(&state.db, env).await.unwrap();
            let state = AppState { settings: std::sync::Arc::new(settings), ..state };
            let mut browser = Browser::new(1);
            assert_eq!(browser.password(&state).await["rememberDays"], offered);
            browser.sign_in(&state, 0, true).await;
            let left = state.db.call(|conn| db::list_trusted_devices(conn, 1, 0, 0)).await.unwrap();
            let days: Vec<_> = left.iter().map(|one| (one.expires_at - one.created_at) / (24 * 3600)).collect();
            assert_eq!(days, if said == "0" { vec![] } else { vec![7] });
        }
    }

    #[tokio::test]
    async fn a_dashboard_served_elsewhere_is_not_trusted() {
        let (mut state, _events) = state().await;
        state.allowed_origins = std::sync::Arc::new(AllowedOrigins::parse("https://dash.example.com").unwrap());
        let mut app = Browser::new(1);
        app.headers.insert(header::ORIGIN, "https://dash.example.com".parse().unwrap());
        assert_eq!(app.password(&state).await["rememberDays"], Value::Null);
        assert!(app.sign_in(&state, 0, true).await.is_none());
        let left = state.db.call(|conn| db::list_trusted_devices(conn, 1, 0, 0)).await.unwrap();
        assert!(left.is_empty());
        assert_eq!(Browser::new(1).password(&state).await["rememberDays"], MAX_DAYS);
    }
}
