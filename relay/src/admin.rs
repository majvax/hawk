//! What those who run a relay can do to a relay's accounts, once: the Admin tab
//! (crate::api, crate::mfa) and the relay's own terminal (crate::terminal)
//! both come through here, so they check, end and record the same things.

use hawk_client::relay_pages::OpenInvite;

use crate::AppState;
use crate::audit::{Client, Details, Event, Kind};
use crate::auth;
use crate::db::{self, User};
use crate::error::ApiError;
use crate::mfa::notify;
use crate::relay_groups::{self, Powers};

/// Who is acting.
#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    /// Someone signed in who may (see crate::relay_groups).
    Operator { user: &'a User, client: &'a Client },
    /// Whoever runs the relay, with one of its commands.
    #[cfg_attr(not(unix), allow(dead_code))]
    Terminal,
}

impl Actor<'_> {
    pub fn event(self, kind: Kind, details: Details) -> Event {
        match self {
            Self::Operator { user, client } => Event::new(kind).by(user.id).client(client).details(details),
            Self::Terminal => Event::new(kind).details(Details { terminal: Some(true), ..details }),
        }
    }

    /// Nobody gives, or acts on, more than this.
    pub fn powers(self) -> Powers {
        match self {
            Self::Operator { user, .. } => user.powers,
            Self::Terminal => Powers::EVERYTHING,
        }
    }

    fn is(self, id: i64) -> bool {
        matches!(self, Self::Operator { user, .. } if user.id == id)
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
        Actor::Operator { user, .. } => Some(user.id),
        Actor::Terminal => None,
    };
    let id = state.db.call(move |conn| db::create_invite(conn, &hash, created_by, false, now, expires_at)).await?;
    let details = Details { expires_at: Some(expires_at), ..Details::default() };
    state.audit.record(actor.event(Kind::InviteCreated, details));
    Ok(NewInvite { id, token, expires_at })
}

/// Those nobody has used yet, but for the first account's own.
pub async fn invites(state: &AppState) -> Result<Vec<OpenInvite>, ApiError> {
    let now = auth::now();
    let invites = state.db.call(move |conn| db::list_pending_invites(conn, now)).await?;
    let open = invites.into_iter().filter(|invite| !invite.grants_admin);
    Ok(open.map(|invite| OpenInvite { id: invite.id, created_at: invite.created_at, expires_at: invite.expires_at }).collect())
}

pub async fn revoke_invite(state: &AppState, actor: Actor<'_>, id: i64) -> Result<(), ApiError> {
    if !state.db.call(move |conn| db::delete_pending_invite(conn, id)).await? {
        return Err(ApiError::NotFound);
    }
    state.audit.record(actor.event(Kind::InviteRevoked, Details::default()));
    Ok(())
}

/// Disabling ends the account's sessions and closes its dashboards. An
/// account can't disable itself, and somebody always stays who may do
/// everything: or nobody could manage the relay from the dashboard.
pub async fn set_user_disabled(
    state: &AppState,
    actor: Actor<'_>,
    user_id: i64,
    disabled: bool,
) -> Result<(), ApiError> {
    if actor.is(user_id) {
        return Err(ApiError::bad_request("you can't disable your own account"));
    }
    let powers = actor.powers();
    relay_groups::change(state, move |conn| {
        let reach = relay_groups::check_reach(conn, powers, user_id)?;
        if reach.is_ok() {
            db::set_user_disabled(conn, user_id, disabled)?;
        }
        Ok(reach)
    })
    .await?;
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
    let powers = actor.powers();
    let email = state
        .db
        .call(move |conn| {
            if let Err(refused) = relay_groups::check_reach(conn, powers, user_id)? {
                return Ok(Err(refused));
            }
            db::reset_mfa(conn, user_id)?;
            Ok(db::user_email(conn, user_id)?.ok_or(ApiError::NotFound))
        })
        .await??;
    state.registry.close_other_sessions(user_id, -1);
    state.registry.set_mfa(user_id, false);
    state.audit.record(actor.event(Kind::MfaReset, Details::default()).about(user_id));
    notify(state, &email, "Someone who runs this relay removed every second factor from your account.");
    Ok(())
}
