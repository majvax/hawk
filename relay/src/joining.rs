//! Who can have an account here: only who's invited, anyone once somebody who
//! runs the relay approves, or anyone (crate::settings).
//!
//! Until they're let in there's no session: signing in says what's missing.
//! Someone who isn't invited can't tell from the answer whether an address has
//! an account already, unless they'd be let in at once.

use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::admin::Actor;
use crate::audit::{Client, Details, Kind};
use crate::auth::{Operator, Throttle};
use crate::db::{self, AskingRow, User};
use crate::error::ApiError;
use crate::relay_groups::{self, Permission};
use crate::settings::{JOINING_CONFIRMED, JOINING_WHO, Now};
use crate::sight::Sight;

const HOUR: Duration = Duration::from_secs(60 * 60);
/// Accounts asked for from one address, in an hour.
const PER_ADDRESS: u32 = 5;
/// At once: after that, nobody can ask until some are answered.
pub const MAX_ASKING: u32 = 200;
/// What someone can say about themselves.
const MAX_NOTE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Who {
    Invited,
    Approved,
    Anyone,
}

impl Who {
    pub fn of(now: &Now) -> Self {
        match now.get(JOINING_WHO) {
            "approved" => Self::Approved,
            "anyone" => Self::Anyone,
            _ => Self::Invited,
        }
    }
}

/// What still has to happen before an account can sign in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Waits {
    /// Opening the link sent to its address.
    pub confirm: bool,
    pub approval: bool,
}

impl Waits {
    pub fn any(self) -> bool {
        self.confirm || self.approval
    }
}

/// Against too many asking, and too many emails about it.
pub struct Door {
    asked: Throttle<IpAddr>,
    /// Accounts told that somebody asked for one with their address.
    taken: Throttle<i64>,
    /// Those who approve were told that somebody waits.
    told: Throttle<()>,
}

impl Default for Door {
    fn default() -> Self {
        Self { asked: Throttle::new(PER_ADDRESS, HOUR), taken: Throttle::new(1, HOUR), told: Throttle::new(1, HOUR) }
    }
}

impl Door {
    pub fn prune(&self) {
        self.asked.prune();
        self.taken.prune();
        self.told.prune();
    }
}

/// Whoever has one IPv6 address has all those of its /64.
fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => IpAddr::V6(Ipv6Addr::from_bits(address.to_bits() & !u128::from(u64::MAX))),
        address => address,
    }
}

/// Whether an address has to be confirmed before signing in. Without a mail
/// server there's no way to.
pub fn confirms(state: &AppState) -> bool {
    state.mailer.is_some() && state.settings.now().on(JOINING_CONFIRMED)
}

/// Counts someone at `address` asking for an account without an invite, or
/// refuses them.
pub async fn knock(state: &AppState, address: IpAddr) -> Result<Who, ApiError> {
    let who = Who::of(&state.settings.now());
    if who == Who::Invited {
        return Err(ApiError::Refused("accounts on this relay are by invitation only".into()));
    }
    let address = network(address);
    if state.door.asked.is_blocked(address) {
        return Err(ApiError::TooManyRequests);
    }
    state.door.asked.record_failure(address);
    // A stranger must never be the first: the invite for whoever runs it is
    // only made while there's no account.
    if !state.db.call(relay_groups::somebody_has_everything).await? {
        return Err(ApiError::Refused("nobody runs this relay yet: its first account is made with the link in its log".into()));
    }
    Ok(who)
}

/// What someone says about themselves, on one line.
pub fn note(text: Option<&str>) -> Result<Option<String>, ApiError> {
    let text = text.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > MAX_NOTE || text.chars().any(char::is_control) {
        return Err(ApiError::bad_request(format!("say it in at most {MAX_NOTE} characters")));
    }
    Ok(Some(text).filter(|text| !text.is_empty()))
}

/// Tells the owner of an address that somebody asked for an account with it:
/// whoever asked isn't told that there is one.
pub async fn tell_taken(state: &AppState, email: String) -> Result<(), ApiError> {
    let Some(mailer) = &state.mailer else { return Ok(()) };
    let lookup = email.clone();
    let Some(found) = state.db.call(move |conn| db::find_user_by_email(conn, &lookup)).await? else { return Ok(()) };
    if !state.door.taken.is_blocked(found.user.id) {
        state.door.taken.record_failure(found.user.id);
        mailer.send_taken(&email);
    }
    Ok(())
}

/// Tells those who can approve that somebody waits, at most once an hour.
pub async fn tell_approvers(state: &AppState) -> Result<(), ApiError> {
    let Some(mailer) = &state.mailer else { return Ok(()) };
    if state.door.told.is_blocked(()) {
        return Ok(());
    }
    state.door.told.record_failure(());
    for row in state.db.call(db::list_users).await? {
        if !row.disabled && row.user.powers.may(Permission::AccountsApprove) {
            mailer.send_asked(&row.user.email);
        }
    }
    Ok(())
}

/// What `user` still waits for. Those who run the relay need no confirmed
/// address: they're the ones who can mend its mail server.
pub async fn waits(state: &AppState, user: &User) -> Result<Waits, ApiError> {
    let id = user.id;
    let (asking, verified) = state.db.call(move |conn| db::joining(conn, id)).await?;
    Ok(Waits { confirm: confirms(state) && !verified && user.powers.is_none(), approval: asking })
}

// ---- for those who approve ---------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskingView {
    pub id: i64,
    pub email: String,
    /// What they say about themselves.
    pub note: Option<String>,
    pub asked_at: i64,
    /// Their address is, or doesn't have to be.
    pub confirmed: bool,
}

/// Those who can be answered first, then the longest waiting.
pub async fn asking(state: &AppState) -> Result<Vec<AskingView>, ApiError> {
    let confirms = confirms(state);
    let rows = state.db.call(db::list_asking).await?;
    let view = |AskingRow { id, email, note, asked_at, verified }| AskingView {
        id,
        email,
        note,
        asked_at,
        confirmed: verified || !confirms,
    };
    let mut asking: Vec<_> = rows.into_iter().map(view).collect();
    asking.sort_by_key(|one| !one.confirmed);
    Ok(asking)
}

/// Lets someone in, or deletes what they asked for.
pub async fn answer(state: &AppState, actor: Actor<'_>, id: i64, approve: bool) -> Result<(), ApiError> {
    let answered = state.db.call(move |conn| db::answer_asking(conn, id, approve)).await?;
    let (email, verified) = answered.ok_or(ApiError::NotFound)?;
    if approve {
        state.audit.record(actor.event(Kind::JoinApproved, Details::default()).about(id));
    } else {
        // The account is gone, and its address with it.
        state.audit.record(actor.event(Kind::JoinRefused, Details::name(&email)));
    }
    if let Some(mailer) = state.mailer.as_ref().filter(|_| approve || verified) {
        mailer.send_answer(&email, approve);
    }
    Ok(())
}

// ---- HTTP ------------------------------------------------------------------

#[derive(Serialize)]
pub struct JoiningView {
    who: Who,
    /// A link is sent, to be opened first.
    confirm: bool,
    /// What those who run the relay are shown of people's machines: whoever
    /// joins or adds one is told.
    operators: Sight,
}

/// For the sign-in page, so it's public.
pub async fn get(State(state): State<AppState>) -> Json<JoiningView> {
    let now = state.settings.now();
    Json(JoiningView { who: Who::of(&now), confirm: confirms(&state), operators: Sight::at_most(&now) })
}

#[derive(Serialize)]
pub struct Asking {
    /// Whether people can ask now.
    open: bool,
    asking: Vec<AskingView>,
}

pub async fn list(State(state): State<AppState>, operator: Operator) -> Result<Json<Asking>, ApiError> {
    operator.may(Permission::AccountsApprove)?;
    let open = Who::of(&state.settings.now()) == Who::Approved;
    Ok(Json(Asking { open, asking: asking(&state).await? }))
}

pub async fn approve(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    answer(&state, operator.acting(Permission::AccountsApprove, &client)?, id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn refuse(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    answer(&state, operator.acting(Permission::AccountsApprove, &client)?, id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::net::SocketAddr;
    use std::sync::Arc;

    use axum::extract::ConnectInfo;
    use axum::http::HeaderMap;
    use axum_extra::extract::CookieJar;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use serde_json::{Value, json};
    use tokio::sync::mpsc;

    use super::*;
    use crate::access::Address;
    use crate::api;
    use crate::audit::Event;
    use crate::audit::tests::{current, test_state};
    use crate::mail::Mailer;
    use crate::relay_groups::Powers;
    use crate::settings::Settings;

    /// A relay with an administrator, 1, and these settings.
    async fn relay(settings: &[(&str, &str)], mail: bool) -> (AppState, mpsc::Receiver<Event>) {
        let (state, events) = test_state();
        let state = AppState {
            settings: Arc::new(Settings::of(settings)),
            mailer: mail.then(|| Arc::new(Mailer::that_keeps_them())),
            ..state
        };
        state
            .db
            .call(|conn| {
                conn.execute(
                    "INSERT INTO users (id, email, password_hash, created_at, email_verified_at)
                     VALUES (1, 'admin@example.com', 'x', 0, 0)",
                    [],
                )?;
                relay_groups::give_everything(conn, 1)
            })
            .await
            .unwrap();
        (state, events)
    }

    fn from(address: &str) -> ConnectInfo<SocketAddr> {
        ConnectInfo(SocketAddr::new(address.parse().unwrap(), 1))
    }

    /// The answer, and whether a session came with it.
    pub async fn sign_up(state: &AppState, address: &str, email: &str, more: Value) -> Result<(Value, bool), ApiError> {
        let mut point = vec![4];
        point.extend([7; 64]);
        let mut body = json!({
            "email": email, "password": "a long enough password", "publicKey": BASE64.encode(point),
            "wrappedKey": BASE64.encode([1; 60]), "iterations": 600_000,
        });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let body = Json(serde_json::from_value(body).unwrap());
        let answer = api::signup(State(state.clone()), from(address), HeaderMap::new(), CookieJar::new(), body).await?;
        let (jar, _, Json(outcome)) = answer;
        Ok((serde_json::to_value(outcome).unwrap(), jar.iter().count() > 0))
    }

    /// None once in, or why not.
    async fn log_in(state: &AppState, email: &str) -> Option<String> {
        let body = json!({ "email": email, "password": "a long enough password" });
        let body = Json(serde_json::from_value(body).unwrap());
        let address = Address(Some("203.0.113.9".parse().unwrap()));
        let (state, jar) = (State(state.clone()), CookieJar::new());
        match api::login(state, from("203.0.113.9"), address, HeaderMap::new(), jar, body).await {
            Ok(_) => None,
            Err(ApiError::Refused(why) | ApiError::BadRequest(why)) => Some(why),
            Err(error) => panic!("{error:?}"),
        }
    }

    /// Each email's subject and who got it, forgotten once read.
    fn mail(state: &AppState) -> Vec<(String, String)> {
        let sent = std::mem::take(&mut *state.mailer.as_ref().unwrap().sent.lock().unwrap());
        sent.into_iter().map(|(to, subject, _)| (to, subject)).collect()
    }

    async fn link(state: &AppState, email: &str) -> String {
        let sent = state.mailer.as_ref().unwrap().sent.lock().unwrap();
        let (_, _, body) = sent.iter().rfind(|(to, _, body)| to == email && body.contains("/verify/")).unwrap();
        body.split_once("/verify/").unwrap().1.split_whitespace().next().unwrap().to_owned()
    }

    fn may(permissions: &str) -> Operator {
        let mut current = current(1, false);
        current.user.powers = Powers::read(permissions);
        Operator(current)
    }

    const APPROVED: (&str, &str) = (JOINING_WHO, "approved");
    const ANYONE: (&str, &str) = (JOINING_WHO, "anyone");

    #[tokio::test]
    async fn only_who_is_invited_unless_the_settings_say_so() {
        let (state, _events) = relay(&[], true).await;
        let refused = sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await;
        assert!(matches!(refused, Err(ApiError::Refused(why)) if why.contains("invitation")));

        // An invite is enough, but for the address: administrators' aside.
        let hash = crate::auth::token_hash("an-invite");
        let admins = crate::auth::token_hash("admins");
        state
            .db
            .call(move |conn| {
                db::create_invite(conn, &hash, Some(1), false, 0, i64::MAX)?;
                db::create_invite(conn, &admins, Some(1), true, 0, i64::MAX)
            })
            .await
            .unwrap();
        let invited = sign_up(&state, "203.0.113.9", "kim@example.com", json!({ "token": "an-invite" })).await.unwrap();
        assert_eq!(invited, (json!({ "waits": { "confirm": true, "approval": false } }), false));
        let (admin, session) =
            sign_up(&state, "203.0.113.9", "lee@example.com", json!({ "token": "admins" })).await.unwrap();
        assert!(admin["relay"] == json!(["*"]) && session);
    }

    #[tokio::test]
    async fn says_before_joining_what_operators_are_shown() {
        for (settings, machines, actions) in [
            (&[][..], false, false),
            (&[(crate::settings::SEE_MACHINES, "on")][..], true, false),
            (&[(crate::settings::SEE_MACHINES, "on"), (crate::settings::SEE_ACTIONS, "on")][..], true, true),
        ] {
            let (state, _events) = relay(settings, true).await;
            let Json(view) = get(State(state)).await;
            let expected = json!({
                "who": "invited", "confirm": true, "operators": { "machines": machines, "actions": actions },
            });
            assert_eq!(serde_json::to_value(view).unwrap(), expected);
        }
    }

    /// A stranger can't take a relay that has no administrator yet.
    #[tokio::test]
    async fn nobody_joins_before_somebody_runs_the_relay() {
        let (state, _events) = relay(&[ANYONE], false).await;
        state.db.call(|conn| conn.execute("DELETE FROM users", [])).await.unwrap();
        let refused = sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await;
        assert!(matches!(refused, Err(ApiError::Refused(why)) if why.contains("nobody runs")));
    }

    #[tokio::test]
    async fn anyone_is_in_at_once_or_after_confirming() {
        let (state, _events) = relay(&[ANYONE], false).await;
        let (user, session) = sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await.unwrap();
        assert!(session && user["relay"] == json!([]), "{user}");

        let (state, _events) = relay(&[ANYONE], true).await;
        let (answer, session) = sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await.unwrap();
        assert_eq!((answer, session), (json!({ "waits": { "confirm": true, "approval": false } }), false));
        assert!(log_in(&state, "kim@example.com").await.unwrap().contains("confirm your email"));
        assert!(!api::confirm_email(&state, &link(&state, "kim@example.com").await).await.unwrap().approval);
        assert_eq!(log_in(&state, "kim@example.com").await, None);
    }

    #[tokio::test]
    async fn whoever_asks_waits_to_be_approved() {
        let (state, mut events) = relay(&[APPROVED], true).await;
        let note = json!({ "note": " Kim,\nfrom   work " });
        let asked = sign_up(&state, "203.0.113.9", "kim@example.com", note).await.unwrap();
        assert_eq!(asked, (json!({ "waits": { "confirm": true, "approval": true } }), false));
        assert_eq!(events.try_recv().unwrap().kind, Kind::JoinAsked);
        // Whoever approves hears of it once the address is confirmed.
        let token = link(&state, "kim@example.com").await;
        assert_eq!(mail(&state), [("kim@example.com".into(), "Confirm your email address".to_owned())]);
        let waiting = asking(&state).await.unwrap();
        assert!(!waiting[0].confirmed && waiting[0].note.as_deref() == Some("Kim, from work"));
        assert!(api::confirm_email(&state, &token).await.unwrap().approval);
        assert_eq!(mail(&state)[0].0, "admin@example.com");
        assert!(log_in(&state, "kim@example.com").await.unwrap().contains("hasn't approved"));

        // Not an account to anyone yet.
        let id = waiting[0].id;
        let (listed, found) = state
            .db
            .call(|conn| Ok((db::list_users(conn)?.len(), db::public_key_by_email(conn, "kim@example.com", false)?)))
            .await
            .unwrap();
        assert!(listed == 1 && found.is_none());
        assert!(relay_groups::set_member(&state, Actor::Terminal, 1, id, true).await.is_err());

        let by = |permissions| approve(State(state.clone()), Client::default(), may(permissions), Path(id));
        assert!(matches!(by("accounts.see,accounts.invite").await, Err(ApiError::Forbidden)));
        assert!(matches!(list(State(state.clone()), may("accounts.see")).await, Err(ApiError::Forbidden)));
        by("accounts.approve").await.unwrap();
        assert!(matches!(by("accounts.approve").await, Err(ApiError::NotFound)));
        assert_eq!(mail(&state), [("kim@example.com".into(), "Your Hawk account is ready".to_owned())]);
        assert_eq!(log_in(&state, "kim@example.com").await, None);
        assert!(asking(&state).await.unwrap().is_empty());
        // An account that's in can't be refused away.
        assert!(matches!(answer(&state, Actor::Terminal, id, false).await, Err(ApiError::NotFound)));
        assert!(matches!(answer(&state, Actor::Terminal, 1, false).await, Err(ApiError::NotFound)));
    }

    #[tokio::test]
    async fn refusing_deletes_what_was_entered() {
        let (state, mut events) = relay(&[APPROVED], false).await;
        let asked = sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await.unwrap();
        assert_eq!(asked.0, json!({ "waits": { "confirm": false, "approval": true } }));
        let id = asking(&state).await.unwrap()[0].id;
        answer(&state, Actor::Terminal, id, false).await.unwrap();
        events.try_recv().unwrap();
        let refused = events.try_recv().unwrap();
        assert_eq!((refused.kind, refused.details.name.as_deref()), (Kind::JoinRefused, Some("kim@example.com")));
        assert_eq!(log_in(&state, "kim@example.com").await.as_deref(), Some("invalid email or password"));
        sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await.unwrap();
    }

    /// Whoever isn't invited learns nothing about who has an account, and its
    /// owner is told, once.
    #[tokio::test]
    async fn an_address_that_is_taken_gets_the_same_answer() {
        for setting in [APPROVED, ANYONE] {
            let (state, _events) = relay(&[setting], true).await;
            let free = sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await.unwrap();
            mail(&state);
            for _ in 0..2 {
                let taken = sign_up(&state, "203.0.113.9", "admin@example.com", json!({})).await.unwrap();
                assert_eq!(taken, free);
            }
            let told = [("admin@example.com".to_owned(), "You already have a Hawk account".to_owned())];
            assert_eq!(mail(&state), told);
        }
        // In at once, there's no hiding it.
        let (state, _events) = relay(&[ANYONE], false).await;
        let taken = sign_up(&state, "203.0.113.9", "admin@example.com", json!({})).await;
        assert!(matches!(taken, Err(ApiError::Conflict(_))));
    }

    #[tokio::test]
    async fn too_many_are_refused() {
        let (state, _events) = relay(&[APPROVED], false).await;
        for at in 0..PER_ADDRESS {
            sign_up(&state, &format!("2001:db8::{at}"), &format!("a{at}@example.com"), json!({})).await.unwrap();
        }
        // The same /64.
        let more = sign_up(&state, "2001:db8::ff", "b@example.com", json!({})).await;
        assert!(matches!(more, Err(ApiError::TooManyRequests)));
        sign_up(&state, "2001:db8:0:1::1", "b@example.com", json!({})).await.unwrap();

        let fill = "WITH RECURSIVE n(i) AS (SELECT 100 UNION ALL SELECT i + 1 FROM n WHERE i < 400)
                    INSERT INTO users (id, email, password_hash, created_at, joining) SELECT i, i, 'x', 0, 'ask' FROM n";
        state.db.call(move |conn| conn.execute(fill, [])).await.unwrap();
        let full = sign_up(&state, "198.51.100.1", "c@example.com", json!({})).await;
        assert!(matches!(full, Err(ApiError::Refused(why)) if why.contains("too many")));
        let taken = sign_up(&state, "198.51.100.1", "admin@example.com", json!({})).await;
        assert!(matches!(taken, Err(ApiError::Refused(why)) if why.contains("too many")));
        let kept = state.db.call(|conn| db::find_user_by_email(conn, "c@example.com")).await.unwrap();
        assert!(kept.is_none());
        let long = json!({ "note": "x".repeat(MAX_NOTE + 1) });
        assert!(sign_up(&state, "198.51.100.1", "c@example.com", long).await.is_err());
    }

    /// Nobody keeps an address they can't confirm; an account that was used
    /// stays, whatever the settings say later.
    #[tokio::test]
    async fn what_nobody_confirms_goes() {
        let (state, _events) = relay(&[APPROVED], true).await;
        sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await.unwrap();
        let drop = |now: i64| state.db.call(move |conn| db::drop_unconfirmed(conn, now));
        let tomorrow = crate::auth::now() + 25 * 3600;
        assert_eq!(drop(crate::auth::now()).await.unwrap(), 0);
        assert_eq!(drop(tomorrow).await.unwrap(), 1);

        let (state, _events) = relay(&[ANYONE], true).await;
        sign_up(&state, "203.0.113.9", "kim@example.com", json!({})).await.unwrap();
        let lenient = Arc::new(Settings::of(&[ANYONE, (JOINING_CONFIRMED, "off")]));
        assert_eq!(log_in(&AppState { settings: lenient, ..state.clone() }, "kim@example.com").await, None);
        assert_eq!(state.db.call(move |conn| db::drop_unconfirmed(conn, tomorrow)).await.unwrap(), 0);
    }
}
