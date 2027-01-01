//! Where an account may be used from: its own allow and deny lists, set in
//! Settings, on top of the relay's (see crate::access). Deny wins, and a
//! non-empty allow list keeps out everywhere else.
//!
//! They're checked on every request, not only at sign-in: a session, stolen
//! or not, is no session from an address the account doesn't allow. It isn't
//! ended, so it works again once back. Signing in from there says why it
//! can't, but only to someone with the right password.
//!
//! They don't apply to the account's machines, which prove who they are with
//! a key. Nobody can save a list that shuts out where they are, and when an
//! address changes under someone, the admin can clear theirs; the admin's
//! own are cleared with `hawk-relay clear-networks <email>`.

use std::path::Path as FilePath;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::admin::Actor;
use crate::access::{Address, Refusal, judge};
use crate::audit::{Client, Details, Event, Kind};
use crate::auth::{self, CurrentUser, Operator, SteppedUp};
use crate::client_ip::Network;
use crate::db::{self, Db};
use crate::error::ApiError;
use crate::mfa::notify;
use crate::relay_groups::{self, Permission};

/// Entries in one list: plenty for a person, and checked on every request.
const MAX_ENTRIES: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountNetworks {
    pub allow: Vec<Network>,
    pub deny: Vec<Network>,
}

impl AccountNetworks {
    pub fn is_empty(&self) -> bool {
        self.allow.is_empty() && self.deny.is_empty()
    }

    pub fn check(&self, address: Address) -> Result<(), Refusal> {
        if self.is_empty() { Ok(()) } else { judge(&self.deny, &self.allow, address.0) }
    }
}

/// What a sign-in with the right password is told from the wrong place.
pub fn refused(address: Address) -> ApiError {
    ApiError::AddressRefused(match address.0 {
        Some(address) => format!("this account can't be used from your address, {address}"),
        None => "this account is limited to certain addresses, and this relay couldn't tell yours".to_owned(),
    })
}

/// Notes a session used from where its account doesn't allow: to the user
/// and the admin, once an hour per address.
pub fn record_refusal(state: &AppState, user_id: i64, address: Address, client: &Client, refusal: Refusal) {
    if state.account_refusals.first((user_id, address.0)) {
        let details = Details::reason(format!("{} of the account", refusal.reason()));
        state.audit.record(Event::new(Kind::AddressRefused).by(user_id).client(client).details(details));
    }
}

#[derive(Debug, Deserialize)]
pub struct SetNetworks {
    allow: Vec<String>,
    deny: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct NetworksView {
    allow: Vec<String>,
    deny: Vec<String>,
    /// Where this request came from, to put on the list.
    address: Option<String>,
}

impl NetworksView {
    fn new(networks: &AccountNetworks, address: Address) -> Self {
        let text = |networks: &[Network]| networks.iter().map(Network::to_string).collect();
        Self {
            allow: text(&networks.allow),
            deny: text(&networks.deny),
            address: address.0.map(|address| address.to_string()),
        }
    }
}

pub async fn get(
    State(state): State<AppState>,
    address: Address,
    current: CurrentUser,
) -> Result<Json<NetworksView>, ApiError> {
    let user_id = current.user.id;
    let networks = state.db.call(move |conn| db::account_networks(conn, user_id)).await?;
    Ok(Json(NetworksView::new(&networks, address)))
}

fn parse(entries: &[String]) -> Result<Vec<Network>, ApiError> {
    if entries.len() > MAX_ENTRIES {
        return Err(ApiError::bad_request(format!("at most {MAX_ENTRIES} networks in a list")));
    }
    let mut networks = Vec::with_capacity(entries.len());
    for entry in entries {
        let network = Network::parse(entry.trim()).map_err(ApiError::BadRequest)?;
        if !networks.contains(&network) {
            networks.push(network);
        }
    }
    Ok(networks)
}

/// Replaces both lists. Dashboards already open from somewhere the new ones
/// don't allow are closed.
pub async fn set(
    State(state): State<AppState>,
    address: Address,
    client: Client,
    SteppedUp(current): SteppedUp,
    Json(body): Json<SetNetworks>,
) -> Result<Json<NetworksView>, ApiError> {
    let networks = AccountNetworks { allow: parse(&body.allow)?, deny: parse(&body.deny)? };
    if networks.check(address).is_err() {
        return Err(ApiError::bad_request(match address.0 {
            Some(address) => format!("that would lock you out: it doesn't allow your own address, {address}"),
            None => "that would lock you out: this relay can't tell your address".to_owned(),
        }));
    }
    let user_id = current.user.id;
    let saved = networks.clone();
    state.db.call(move |conn| db::set_account_networks(conn, user_id, &saved)).await?;
    state.registry.close_dashboards_from(user_id, |client| {
        let address = client.ip.as_deref().and_then(|ip| ip.parse().ok());
        networks.check(Address(address)).is_err()
    });
    state.audit.record(Event::new(Kind::NetworksChanged).by(user_id).client(&client));
    notify(&state, &current.user.email, "The networks your account can be used from were changed.");
    Ok(Json(NetworksView::new(&networks, address)))
}

/// For a user whose address changed and who can't get in to say so.
pub async fn admin_clear(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(user_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    lift(&state, operator.acting(Permission::AccountsNetworks, &client)?, user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn lift(state: &AppState, actor: Actor<'_>, user_id: i64) -> Result<(), ApiError> {
    let powers = actor.powers();
    let email = state
        .db
        .call(move |conn| {
            if let Err(refused) = relay_groups::check_reach(conn, powers, user_id)? {
                return Ok(Err(refused));
            }
            db::set_account_networks(conn, user_id, &AccountNetworks::default())?;
            Ok(db::user_email(conn, user_id)?.ok_or(ApiError::NotFound))
        })
        .await??;
    state.audit.record(actor.event(Kind::NetworksChanged, Details::default()).about(user_id));
    notify(state, &email, "Someone who runs this relay removed the limits on which networks your account can be used from.");
    Ok(())
}

/// `hawk-relay clear-networks <email>`: for whoever runs the relay, locked
/// out of their own account. Works while the relay runs.
pub async fn clear_from_terminal(db_path: &FilePath, email: Option<&str>) -> Result<String, String> {
    let email = email.ok_or("usage: hawk-relay clear-networks <email>")?;
    let email = auth::normalize_email(email).ok_or_else(|| format!("{email:?} isn't an email address"))?;
    // Opening it would create an empty one.
    if !db_path.exists() {
        return Err(format!("no database at {}: set HAWK_DB_PATH as the relay has it", db_path.display()));
    }
    let db = Db::open(db_path)?;
    let lookup = email.clone();
    let found = db
        .call(move |conn| {
            let Some(found) = db::find_user_by_email(conn, &lookup)? else { return Ok(false) };
            db::set_account_networks(conn, found.user.id, &AccountNetworks::default())?;
            db::insert_audit_events(conn, &[Actor::Terminal.event(Kind::NetworksChanged, Details::default()).about(found.user.id)])?;
            Ok(true)
        })
        .await
        .map_err(|error| error.to_string())?;
    if found { Ok(format!("{email} can be used from any network again")) } else { Err(format!("no account {email}")) }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::extract::{ConnectInfo, FromRequestParts};
    use axum::http::{HeaderMap, Request};
    use axum_extra::extract::cookie::CookieJar;
    use serde_json::json;

    use super::*;
    use crate::api;
    use crate::audit::tests::test_state;
    use crate::client_ip::Unresolved;

    const HOME: &str = "203.0.113.9";
    const AWAY: &str = "198.51.100.1";

    fn address(ip: &str) -> Address {
        Address(Some(ip.parse().unwrap()))
    }

    /// User 1, password "auth-key", signed in with "token".
    async fn user(state: &AppState) {
        let hash = tokio::task::spawn_blocking(|| auth::hash_password("auth-key").unwrap()).await.unwrap();
        state
            .db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO users (id, email, password_hash, created_at) VALUES (1, 'a@example.com', ?1, 0)",
                    [hash],
                )?;
                let origin = db::SessionOrigin { user_agent: None, ip: HOME.into() };
                db::create_session(conn, &auth::token_hash("token"), 1, &origin, 0, i64::MAX, None)
            })
            .await
            .unwrap();
    }

    /// The session as the extractor sees it from an address; None for a
    /// request the proxy didn't name the client of.
    async fn session(state: &AppState, ip: Option<&str>) -> Result<SteppedUp, ApiError> {
        let mut parts = Request::builder().header("cookie", "hawk_session=token").body(()).unwrap().into_parts().0;
        parts.extensions.insert(ConnectInfo(SocketAddr::new(ip.unwrap_or("127.0.0.1").parse().unwrap(), 0)));
        if ip.is_none() {
            parts.extensions.insert(Unresolved);
        }
        SteppedUp::from_request_parts(&mut parts, state).await
    }

    async fn save(state: &AppState, from: &str, allow: &[&str], deny: &[&str]) -> Result<NetworksView, ApiError> {
        let text = |entries: &[&str]| entries.iter().map(|entry| (*entry).to_owned()).collect();
        let current = session(state, Some(from)).await?;
        let body = SetNetworks { allow: text(allow), deny: text(deny) };
        set(State(state.clone()), address(from), Client::default(), current, Json(body)).await.map(|Json(view)| view)
    }

    async fn login(state: &AppState, from: &str, password: &str) -> Result<(), ApiError> {
        let body = serde_json::from_value(json!({ "email": "a@example.com", "password": password })).unwrap();
        let peer = ConnectInfo(SocketAddr::new(from.parse().unwrap(), 0));
        api::login(State(state.clone()), peer, address(from), HeaderMap::new(), CookieJar::new(), Json(body))
            .await
            .map(|_| ())
    }

    #[tokio::test]
    async fn a_session_only_works_from_allowed_addresses() {
        let (state, mut events) = test_state();
        user(&state).await;
        assert!(session(&state, Some(AWAY)).await.is_ok());
        assert!(session(&state, None).await.is_ok());

        let view = save(&state, HOME, &["203.0.113.0/24", " 203.0.113.0/24"], &["203.0.113.66"]).await.unwrap();
        assert_eq!((view.allow, view.deny), (vec!["203.0.113.0/24".to_owned()], vec!["203.0.113.66".to_owned()]));
        assert_eq!(view.address.as_deref(), Some(HOME));
        assert_eq!(events.try_recv().unwrap().kind, Kind::NetworksChanged);

        for from in [Some(AWAY), Some(AWAY), Some("203.0.113.66"), None] {
            assert!(matches!(session(&state, from).await, Err(ApiError::Unauthorized)), "{from:?}");
        }
        // The session itself is still there.
        assert!(session(&state, Some(HOME)).await.is_ok());
        // Each address written down once, under the account.
        let refused: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert_eq!(refused.len(), 3);
        assert!(refused.iter().all(|event| event.kind == Kind::AddressRefused && event.user_id == Some(1)));
        assert_eq!(refused[0].client.ip.as_deref(), Some(AWAY));
        assert_eq!(refused[0].details.reason.as_deref(), Some("not on the allow list of the account"));

        save(&state, HOME, &[], &[]).await.unwrap();
        assert!(session(&state, Some(AWAY)).await.is_ok());
    }

    #[tokio::test]
    async fn nobody_locks_themselves_out() {
        let (state, _events) = test_state();
        user(&state).await;
        for (allow, deny) in [(&[AWAY][..], &[][..]), (&[], &[HOME]), (&[HOME], &["203.0.113.0/24"])] {
            let refused = save(&state, HOME, allow, deny).await.unwrap_err();
            assert!(matches!(&refused, ApiError::BadRequest(why) if why.contains(HOME)), "{refused:?}");
        }
        for bad in ["home", "10.0.0.1/8", "", "10.0.0.1,10.0.0.2"] {
            assert!(matches!(save(&state, HOME, &[HOME, bad], &[]).await, Err(ApiError::BadRequest(_))), "{bad:?}");
        }
        let many = vec![HOME; MAX_ENTRIES + 1];
        assert!(matches!(save(&state, HOME, &many, &[]).await, Err(ApiError::BadRequest(_))));
        assert!(session(&state, Some(AWAY)).await.is_ok(), "nothing was saved");
    }

    #[tokio::test]
    async fn signing_in_from_elsewhere_says_why_only_with_the_password() {
        let (state, _events) = test_state();
        user(&state).await;
        save(&state, HOME, &[HOME], &[]).await.unwrap();
        assert!(matches!(login(&state, AWAY, "wrong").await, Err(ApiError::BadRequest(_))));
        let refused = login(&state, AWAY, "auth-key").await.unwrap_err();
        assert!(matches!(&refused, ApiError::AddressRefused(why) if why.contains(AWAY)), "{refused:?}");
        assert!(login(&state, HOME, "auth-key").await.is_ok());
    }

    #[tokio::test]
    async fn lists_that_dont_parse_let_nobody_in() {
        let (state, _events) = test_state();
        user(&state).await;
        state.db.call(|conn| conn.execute("UPDATE users SET allowed_networks = 'home'", [])).await.unwrap();
        assert!(matches!(session(&state, Some(HOME)).await, Err(ApiError::Internal(_))));
    }
}
