//! What an admin can do to a relay's accounts, once: the Admin tab
//! (crate::api, crate::mfa) and the relay's own terminal (crate::terminal)
//! both come through here, so they check, end and record the same things.

use crate::AppState;
use crate::audit::{Client, Details, Event, Kind};
use crate::auth;
use crate::db;
use crate::error::ApiError;
use crate::mfa::notify;

/// Who is acting.
#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    /// An admin signed in to the dashboard.
    Admin { user_id: i64, client: &'a Client },
    /// Whoever runs the relay, with one of its commands.
    #[cfg_attr(not(unix), allow(dead_code))]
    Terminal,
}

impl Actor<'_> {
    pub fn event(self, kind: Kind, details: Details) -> Event {
        match self {
            Self::Admin { user_id, client } => Event::new(kind).by(user_id).client(client).details(details),
            Self::Terminal => Event::new(kind).details(Details { terminal: Some(true), ..details }),
        }
    }

    fn is(self, user: i64) -> bool {
        matches!(self, Self::Admin { user_id, .. } if user_id == user)
    }
}

/// An invite just made. The token is in no other place: only its hash is
/// stored.
pub struct NewInvite {
    pub id: i64,
    pub token: String,
    pub expires_at: i64,
}

pub async fn create_invite(state: &AppState, actor: Actor<'_>) -> Result<NewInvite, ApiError> {
    let token = auth::random_token();
    let hash = auth::token_hash(&token);
    let now = auth::now();
    let expires_at = now + auth::INVITE_TTL.whole_seconds();
    let created_by = match actor {
        Actor::Admin { user_id, .. } => Some(user_id),
        Actor::Terminal => None,
    };
    let id = state.db.call(move |conn| db::create_invite(conn, &hash, created_by, false, now, expires_at)).await?;
    let details = Details { expires_at: Some(expires_at), ..Details::default() };
    state.audit.record(actor.event(Kind::InviteCreated, details));
    Ok(NewInvite { id, token, expires_at })
}

/// Disabling ends the account's sessions and closes its dashboards. An
/// admin can't disable themself, and nobody can disable the last admin:
/// that would leave a relay nobody can manage from the dashboard.
pub async fn set_user_disabled(
    state: &AppState,
    actor: Actor<'_>,
    user_id: i64,
    disabled: bool,
) -> Result<(), ApiError> {
    if actor.is(user_id) {
        return Err(ApiError::bad_request("you can't disable your own account"));
    }
    let outcome = state
        .db
        .call(move |conn| {
            if disabled && db::is_last_admin(conn, user_id)? {
                return Ok(None);
            }
            db::set_user_disabled(conn, user_id, disabled).map(Some)
        })
        .await?;
    match outcome {
        None => return Err(ApiError::bad_request("that's the relay's only admin")),
        Some(false) => return Err(ApiError::NotFound),
        Some(true) => {}
    }
    if disabled {
        state.registry.close_user(user_id);
    }
    let kind = if disabled { Kind::UserDisabled } else { Kind::UserEnabled };
    state.audit.record(actor.event(kind, Details::default()).about(user_id));
    Ok(())
}

/// For a user who has lost every factor and every recovery code: removes
/// them all and ends the user's sessions, so they sign in with the password
/// alone and set up again.
pub async fn reset_mfa(state: &AppState, actor: Actor<'_>, user_id: i64) -> Result<(), ApiError> {
    if actor.is(user_id) {
        return Err(ApiError::bad_request("manage your own second factors in Settings"));
    }
    let email = state
        .db
        .call(move |conn| {
            let email = db::user_email(conn, user_id)?;
            if email.is_some() {
                db::reset_mfa(conn, user_id)?;
            }
            Ok(email)
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    state.registry.close_other_sessions(user_id, -1);
    state.registry.set_mfa(user_id, false);
    state.audit.record(actor.event(Kind::MfaReset, Details::default()).about(user_id));
    notify(state, &email, "The server's admin removed every second factor from your account.");
    Ok(())
}
