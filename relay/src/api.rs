//! Account endpoints: session, login/logout, invite-based signup, your own
//! password, identity key and sessions, and the admin's user and invite
//! management.
//!
//! The password never reaches the relay. The browser stretches it into an
//! auth key, which is what login, signup and password changes send as
//! "password" and what the relay hashes, and a wrapping key that encrypts the
//! account's identity key before it's stored here (see dashboard/src/security/keys.ts).
//! Accounts from before this are "legacy" until their next login, which
//! sends the password itself one last time to upgrade them.
//!
//! An account with a second factor logs in in two steps: the password earns
//! a short-lived ticket, and a code or a passkey trades it for a session (see
//! crate::mfa and crate::passkeys). A browser the account trusts skips the
//! second (see crate::trusted_devices).
//! With a mailer configured, a new account also has to confirm its email
//! address before machines can be shared with it or enrolled under it.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum_extra::extract::cookie::CookieJar;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::admin::{self, NewInvite};
use crate::access::Address;
use crate::account_networks;
use crate::audit::{Client, Details, Event, Kind};
use crate::auth::{self, CurrentUser, Operator, SessionUser, SteppedUp};
use crate::db::{self, AccountFlags, NewCredentials, SignupError, User};
use crate::e2e;
use crate::joining::{self, Waits, Who};
use crate::error::ApiError;
use crate::mail;
use crate::mfa::{self, Answer, Proof};
use crate::passkeys::Ceremony;
use crate::relay_groups::Permission;
use crate::settings::TWO_FACTOR;
use crate::sign_in_alerts::{self, News};
use crate::trusted_devices;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    id: i64,
    email: String,
    /// What it may do on the relay itself (crate::relay_groups); `*` for
    /// everything.
    relay: Vec<&'static str>,
    /// Has at least one second factor.
    mfa: bool,
    email_verified: bool,
    /// The admin requires a second factor and this account has none: the
    /// dashboard only offers setting one up.
    mfa_setup_required: bool,
    /// One of the second factors is a passkey.
    passkeys: bool,
    /// Where passkeys work (crate::passkeys): None when they're off on this
    /// relay. A dashboard on a page outside it doesn't offer them.
    passkey_rp_id: Option<String>,
}

impl UserView {
    fn new(state: &AppState, user: User, account: AccountFlags) -> Self {
        Self {
            id: user.id,
            email: user.email,
            relay: user.powers.names(),
            mfa: account.mfa,
            email_verified: email_verified(state, account),
            mfa_setup_required: state.settings.now().on(TWO_FACTOR) && !account.mfa,
            passkeys: account.passkeys,
            passkey_rp_id: state.passkeys.rp_id().map(str::to_owned),
        }
    }

    async fn load(state: &AppState, user: User) -> Result<Self, ApiError> {
        let user_id = user.id;
        let account = state.db.call(move |conn| db::account_flags(conn, user_id)).await?;
        Ok(Self::new(state, user, account))
    }
}

/// Whether the account counts as owning its address. Without a mailer
/// there's no way to check, so every address is taken as given.
pub fn email_verified(state: &AppState, account: AccountFlags) -> bool {
    account.email_verified || state.mailer.is_none()
}

pub async fn session(State(state): State<AppState>, SessionUser(current): SessionUser) -> Json<UserView> {
    Json(UserView::new(&state, current.user, current.account))
}

/// What new accounts are told to use, and what an unknown email is told,
/// so the answer doesn't reveal which accounts exist.
pub const KDF: &str = "pbkdf2-sha256";
pub const DEFAULT_ITERATIONS: i64 = 600_000;
/// Fewer than this is too weak to accept; more would take a phone minutes.
const ITERATIONS_RANGE: std::ops::RangeInclusive<i64> = 100_000..=10_000_000;
/// IV, a PKCS#8 P-256 key and the GCM tag come to well under this.
const MAX_WRAPPED_KEY_LEN: usize = 512;

#[derive(Deserialize)]
pub struct EmailRequest {
    email: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginParamsView {
    /// "pbkdf2-sha256", or "legacy" for an account that still logs in with
    /// its password itself.
    kdf: String,
    iterations: i64,
}

/// How the browser should derive this account's keys from its password.
pub async fn login_params(
    State(state): State<AppState>,
    Json(body): Json<EmailRequest>,
) -> Result<Json<LoginParamsView>, ApiError> {
    let defaults = LoginParamsView { kdf: KDF.to_owned(), iterations: DEFAULT_ITERATIONS };
    let Some(email) = auth::normalize_email(&body.email) else { return Ok(Json(defaults)) };
    let params = state.db.call(move |conn| db::login_params(conn, &email)).await?;
    Ok(Json(params.map_or(defaults, |params| LoginParamsView {
        iterations: params.iterations.unwrap_or(DEFAULT_ITERATIONS),
        kdf: params.kdf,
    })))
}

/// An identity key as the browser sends it: the public half, its private
/// half encrypted under the password, and how the password was stretched.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyUpload {
    public_key: String,
    wrapped_key: String,
    iterations: i64,
}

struct DecodedKey {
    public_key: Vec<u8>,
    wrapped_key: Vec<u8>,
    iterations: i64,
}

impl KeyUpload {
    fn decode(&self) -> Result<DecodedKey, ApiError> {
        let invalid = || ApiError::bad_request("invalid identity key");
        let public_key = BASE64.decode(&self.public_key).map_err(|_| invalid())?;
        let wrapped_key = BASE64.decode(&self.wrapped_key).map_err(|_| invalid())?;
        if !e2e::is_public_key(&public_key) || wrapped_key.is_empty() || wrapped_key.len() > MAX_WRAPPED_KEY_LEN {
            return Err(invalid());
        }
        if !ITERATIONS_RANGE.contains(&self.iterations) {
            return Err(ApiError::bad_request("unsupported key derivation"));
        }
        Ok(DecodedKey { public_key, wrapped_key, iterations: self.iterations })
    }
}

#[derive(Deserialize)]
pub struct Credentials {
    email: String,
    password: String,
}

/// What a correct password gets: a session, or for an account with a
/// second factor, a ticket to trade for one with a code.
#[derive(Serialize)]
#[serde(untagged)]
pub enum LoginOutcome {
    SignedIn(UserView),
    #[serde(rename_all = "camelCase")]
    MfaRequired {
        mfa_required: bool,
        ticket: String,
        /// The relying party ID, when the account has a passkey to answer
        /// with (and passkeys are on): the dashboard offers it first.
        passkey_rp_id: Option<String>,
        /// For how many days this browser can be trusted, to skip this step
        /// next time. None when it can't be.
        remember_days: Option<i64>,
    },
}

pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    address: Address,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<Credentials>,
) -> Result<(CookieJar, Option<SessionToken>, Json<LoginOutcome>), ApiError> {
    let ip = peer.ip();
    if state.limiter.is_blocked(ip) {
        return Err(ApiError::TooManyRequests);
    }
    // One message for every failure, so it doesn't reveal which emails exist.
    let invalid = || ApiError::bad_request("invalid email or password");
    let client = Client::from(&session_origin(peer, &headers));
    // What was typed for an unknown account isn't kept: it may well be a
    // password typed in the wrong box.
    let failed = |user_id: Option<i64>, reason: &str| {
        let event = Event::new(Kind::SignInFailed).client(&client).details(Details::reason(reason));
        state.audit.record(match user_id {
            Some(user_id) => event.by(user_id),
            None => event,
        });
    };

    let Some(email) = auth::normalize_email(&body.email) else {
        state.limiter.record_failure(ip);
        failed(None, "no such account");
        return Err(invalid());
    };
    let found = state.db.call(move |conn| db::find_user_by_email(conn, &email)).await?;
    let known = found.as_ref().map(|found| found.user.id);

    let password = body.password;
    let verified = tokio::task::spawn_blocking(move || match found {
        Some(found) if auth::verify_password(&password, &found.password_hash) => Some(found),
        Some(_) => None,
        None => {
            auth::verify_password_for_missing_user(&password);
            None
        }
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?;

    let Some(found) = verified else {
        state.limiter.record_failure(ip);
        failed(known, if known.is_some() { "wrong password" } else { "no such account" });
        return Err(invalid());
    };
    if found.disabled {
        failed(known, "account disabled");
        return Err(ApiError::Forbidden);
    }
    let user_id = found.user.id;
    let networks = state.db.call(move |conn| db::account_networks(conn, user_id)).await?;
    if networks.check(address).is_err() {
        failed(known, "address not allowed by the account");
        return Err(account_networks::refused(address));
    }
    state.limiter.record_success(ip);

    let waits = joining::waits(&state, &found.user).await?;
    if waits.confirm {
        failed(known, "email not confirmed");
        // The first may be long gone.
        if state.mailer.as_ref().is_some_and(|mailer| mailer.take_send(user_id)) {
            send_verification(&state, &found.user).await?;
        }
        return Err(ApiError::Refused("confirm your email address first, with the link we sent to it".into()));
    }
    if waits.approval {
        failed(known, "not approved yet");
        return Err(ApiError::Refused("whoever runs this relay hasn't approved your account yet".into()));
    }

    let account = state.db.call(move |conn| db::account_flags(conn, user_id)).await?;
    let origin = session_origin(peer, &headers);
    if account.mfa {
        if let Some(device) = trusted_devices::recognise(&state, user_id, &jar, &origin).await? {
            let how = SignInWith::TrustedDevice(device);
            let (jar, token, news) = start_session(&state, jar, &headers, &found.user, origin, how).await?;
            let details = news.mark(Details { trusted_device: Some(true), ..Details::default() });
            state.audit.record(Event::new(Kind::SignIn).by(user_id).client(&client).details(details));
            return Ok((jar, token, Json(LoginOutcome::SignedIn(UserView::new(&state, found.user, account)))));
        }
        let ticket = state.mfa_tickets.issue(user_id);
        let passkey_rp_id = state.passkeys.rp_id().filter(|_| account.passkeys).map(str::to_owned);
        let remember_days = trusted_devices::offered(&state, &headers).await?;
        let outcome = LoginOutcome::MfaRequired { mfa_required: true, ticket, passkey_rp_id, remember_days };
        return Ok((jar, None, Json(outcome)));
    }
    let (jar, token, news) = start_session(&state, jar, &headers, &found.user, origin, SignInWith::Password).await?;
    state.audit.record(Event::new(Kind::SignIn).by(user_id).client(&client).details(news.mark(Details::default())));
    Ok((jar, token, Json(LoginOutcome::SignedIn(UserView::new(&state, found.user, account)))))
}

#[derive(Deserialize)]
pub struct SecondStep {
    ticket: String,
    #[serde(flatten)]
    answer: Answer,
    /// Trust this browser, so signing in here skips this step for a while.
    #[serde(default)]
    remember: bool,
}

impl SecondStep {
    #[cfg(test)]
    pub fn new(ticket: String, answer: Answer) -> Self {
        Self { ticket, answer, remember: false }
    }
}

/// The second step of a login: a code from an authenticator, a recovery
/// code, or a passkey's answer (see crate::passkeys::login_start), for the
/// ticket the password earned. The new session counts as stepped up.
pub async fn login_mfa(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    address: Address,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<SecondStep>,
) -> Result<(CookieJar, Option<SessionToken>, Json<UserView>), ApiError> {
    let ip = peer.ip();
    if state.limiter.is_blocked(ip) {
        return Err(ApiError::TooManyRequests);
    }
    let expired = || ApiError::bad_request("this sign-in has expired: enter your password again");
    let user_id = state.mfa_tickets.attempt(&body.ticket).ok_or_else(expired)?;
    let client = Client::from(&session_origin(peer, &headers));
    let ceremony = Ceremony::Login(auth::token_hash(&body.ticket));
    let Some(proof) = mfa::check_answer(&state, user_id, ceremony, &body.answer).await? else {
        state.limiter.record_failure(ip);
        state.audit.record(Event::new(Kind::MfaFailed).by(user_id).client(&client).details(body.answer.details()));
        return Err(mfa::wrong_answer(&body.answer));
    };
    state.mfa_tickets.redeem(&body.ticket).ok_or_else(expired)?;

    // Disabled since the password was checked: no session.
    let (user, account, networks) = state
        .db
        .call(move |conn| {
            let Some(user) = db::active_user(conn, user_id)? else { return Ok(None) };
            Ok(Some((user, db::account_flags(conn, user_id)?, db::account_networks(conn, user_id)?)))
        })
        .await?
        .ok_or(ApiError::Forbidden)?;
    // The ticket may have been carried somewhere else.
    if networks.check(address).is_err() {
        let details = Details::reason("address not allowed by the account");
        state.audit.record(Event::new(Kind::SignInFailed).by(user.id).client(&client).details(details));
        return Err(account_networks::refused(address));
    }
    let origin = session_origin(peer, &headers);
    let how = SignInWith::SecondFactor { remember: body.remember };
    let (jar, token, news) = start_session(&state, jar, &headers, &user, origin, how).await?;
    state.audit.record(Event::new(Kind::SignIn).by(user.id).client(&client).details(news.mark(proof.details())));
    if proof == Proof::RecoveryCode {
        mfa::notify(&state, &user.email, "Someone signed in to your account with a recovery code.");
    }
    Ok((jar, token, Json(UserView::new(&state, user, account))))
}

pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
    current: Option<SessionUser>,
) -> Result<(CookieJar, StatusCode), ApiError> {
    if let Some(SessionUser(current)) = current {
        let session_id = current.session_id;
        state.db.call(move |conn| db::delete_session(conn, session_id)).await?;
        state.registry.close_session(session_id);
    }
    Ok((jar.remove(auth::removal_cookie()), StatusCode::NO_CONTENT))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteInfo {
    grants_admin: bool,
    expires_at: i64,
    /// The only address it works for, if there's one.
    email: Option<String>,
}

/// Lets the signup page tell a dead link apart from a live one before the
/// user types anything.
pub async fn invite_info(State(state): State<AppState>, Path(token): Path<String>) -> Result<Json<InviteInfo>, ApiError> {
    let hash = auth::token_hash(&token);
    let now = auth::now();
    let invite = state.db.call(move |conn| db::find_invite(conn, &hash, now)).await?.ok_or(ApiError::NotFound)?;
    Ok(Json(InviteInfo { grants_admin: invite.grants_admin, expires_at: invite.expires_at, email: invite.email }))
}

#[derive(Deserialize)]
pub struct SignupRequest {
    /// An invite's. Without one, if the relay lets people join
    /// (crate::joining).
    #[serde(default)]
    token: Option<String>,
    /// For who approves it: who they are.
    #[serde(default)]
    note: Option<String>,
    email: String,
    /// The auth key derived from the password.
    password: String,
    #[serde(flatten)]
    key: KeyUpload,
}

/// In, or what has to happen first. That's also what's said of an address
/// that has an account already.
#[derive(Serialize)]
#[serde(untagged)]
pub enum SignupOutcome {
    SignedIn(UserView),
    Waits { waits: Waits },
}

pub async fn signup(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<SignupRequest>,
) -> Result<(CookieJar, Option<SessionToken>, Json<SignupOutcome>), ApiError> {
    let email = auth::normalize_email(&body.email).ok_or_else(|| ApiError::bad_request("invalid email address"))?;
    auth::check_password_policy(&body.password)?;
    let key = body.key.decode()?;
    let note = joining::note(body.note.as_deref())?;
    let who = match body.token {
        Some(_) => Who::Anyone,
        None => joining::knock(&state, peer.ip()).await?,
    };

    let password = body.password;
    let password_hash = tokio::task::spawn_blocking(move || auth::hash_password(&password))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))??;

    let invite_hash = body.token.as_deref().map(auth::token_hash);
    let invited = invite_hash.is_some();
    let now = auth::now();
    // With no mailer there's nothing to confirm the address with.
    let verified = state.mailer.is_none();
    let mut waits = Waits { confirm: joining::confirms(&state), approval: who == Who::Approved };
    let wanted = email.clone();
    let made = state
        .db
        .call(move |conn| {
            let credentials = NewCredentials {
                password_hash: &password_hash,
                iterations: key.iterations,
                public_key: &key.public_key,
                wrapped_key: &key.wrapped_key,
            };
            Ok(match invite_hash {
                Some(hash) => db::redeem_invite(conn, &hash, &wanted, &credentials, verified, now),
                None => db::join(conn, &wanted, &credentials, verified, waits, note.as_deref(), now),
            })
        })
        .await?;
    let user = match made {
        Ok(user) => user,
        Err(SignupError::InvalidInvite) => {
            return Err(ApiError::bad_request("this invite link is invalid or has expired"));
        }
        Err(SignupError::NotTheirs) => return Err(ApiError::bad_request("this invite is for another address")),
        Err(SignupError::Full) => {
            return Err(ApiError::Refused("too many people wait for an answer already: try again later".into()));
        }
        // Only its owner is told.
        Err(SignupError::EmailTaken) if !invited && waits.any() => {
            joining::tell_taken(&state, email).await?;
            return Ok((jar, None, Json(SignupOutcome::Waits { waits })));
        }
        Err(SignupError::EmailTaken) => {
            return Err(ApiError::Conflict("an account with this email already exists".into()));
        }
        Err(SignupError::Db(error)) => return Err(error.into()),
    };
    // Those who run the relay can mend its mail server.
    waits.confirm &= user.powers.is_none();

    if !verified {
        // Counts against resending, so "send it again" can't replace the
        // link before it has had a chance to arrive.
        if let Some(mailer) = &state.mailer {
            mailer.take_send(user.id);
        }
        send_verification(&state, &user).await?;
    }
    let origin = session_origin(peer, &headers);
    let kind = if waits.approval { Kind::JoinAsked } else { Kind::SignedUp };
    state.audit.record(Event::new(kind).by(user.id).client(&Client::from(&origin)));
    if waits.any() {
        // Otherwise once the address is confirmed.
        if !waits.confirm {
            joining::tell_approvers(&state).await?;
        }
        return Ok((jar, None, Json(SignupOutcome::Waits { waits })));
    }
    let (jar, token, _) = start_session(&state, jar, &headers, &user, origin, SignInWith::Password).await?;
    Ok((jar, token, Json(SignupOutcome::SignedIn(UserView::load(&state, user).await?))))
}

/// Mails the user a fresh link to confirm their address with, replacing any
/// earlier one.
async fn send_verification(state: &AppState, user: &User) -> Result<(), ApiError> {
    let Some(mailer) = state.mailer.clone() else { return Ok(()) };
    let token = auth::random_token();
    let hash = auth::token_hash(&token);
    let now = auth::now();
    let expires_at = now + mail::VERIFICATION_TTL.whole_seconds();
    let user_id = user.id;
    state.db.call(move |conn| db::create_email_verification(conn, user_id, &hash, now, expires_at)).await?;
    mailer.send_verification(&user.email, &token);
    Ok(())
}

#[derive(Deserialize)]
pub struct VerifyEmail {
    token: String,
}

/// Opens a verification link. Needs no session: the link may well be
/// opened on another device than the one that signed up.
pub async fn verify_email(
    State(state): State<AppState>,
    Json(body): Json<VerifyEmail>,
) -> Result<Json<Confirmed>, ApiError> {
    Ok(Json(confirm_email(&state, &body.token).await?))
}

#[derive(Serialize)]
pub struct Confirmed {
    /// Somebody still has to approve the account.
    pub approval: bool,
}

pub async fn confirm_email(state: &AppState, token: &str) -> Result<Confirmed, ApiError> {
    let hash = auth::token_hash(token);
    let now = auth::now();
    let user_id = state
        .db
        .call(move |conn| db::redeem_email_verification(conn, &hash, now))
        .await?
        .ok_or_else(|| ApiError::bad_request("this link has expired or was already used"))?;
    let (approval, _) = state.db.call(move |conn| db::joining(conn, user_id)).await?;
    if approval {
        joining::tell_approvers(state).await?;
    }
    Ok(Confirmed { approval })
}

/// Sends another verification link, at most once a minute.
pub async fn resend_verification(
    State(state): State<AppState>,
    SessionUser(current): SessionUser,
) -> Result<StatusCode, ApiError> {
    let Some(mailer) = state.mailer.as_ref() else { return Err(ApiError::NotFound) };
    if current.account.email_verified {
        return Err(ApiError::Conflict("your email address is already confirmed".into()));
    }
    if !mailer.take_send(current.user.id) {
        return Err(ApiError::TooManyRequests);
    }
    send_verification(&state, &current.user).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Longer User-Agents are cut; they're only shown to tell sessions apart.
const MAX_USER_AGENT_LEN: usize = 512;

/// The browser and IP a sign-in came from. The IP is the client's, already
/// resolved from behind any trusted proxy (see crate::client_ip).
pub fn session_origin(peer: SocketAddr, headers: &HeaderMap) -> db::SessionOrigin {
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(|agent| agent.chars().take(MAX_USER_AGENT_LEN).collect::<String>())
        .filter(|agent| !agent.is_empty());
    db::SessionOrigin { user_agent, ip: peer.ip().to_canonical().to_string() }
}

/// A new session's token, sent back in a header to a dashboard on an
/// allowed origin, which keeps it and sends it as a bearer token.
pub type SessionToken = [(&'static str, String); 1];

/// What a sign-in was let through on.
#[derive(Clone, Copy)]
enum SignInWith {
    /// The password alone: the account has nothing else, or is brand new.
    Password,
    /// A second factor too, just now, so step-up actions don't ask again
    /// straight away. `remember`: trust this browser from now on.
    SecondFactor { remember: bool },
    /// The password on this trusted browser. Step-up actions still ask.
    TrustedDevice(i64),
}

/// Tells the account when it's from somewhere new, and says what was.
async fn start_session(
    state: &AppState,
    jar: CookieJar,
    headers: &HeaderMap,
    user: &User,
    origin: db::SessionOrigin,
    how: SignInWith,
) -> Result<(CookieJar, Option<SessionToken>, News), ApiError> {
    let user_id = user.id;
    let token = auth::random_token();
    let hash = auth::token_hash(&token);
    let now = auth::now();
    let expires_at = now + auth::SESSION_TTL.whole_seconds();
    let step_up_at = matches!(how, SignInWith::SecondFactor { .. }).then_some(now);
    let from = origin.clone();
    let (news, alert) = state
        .db
        .call(move |conn| db::sign_in(conn, &hash, user_id, &from, now, expires_at, step_up_at))
        .await?;
    if alert {
        mfa::notify(state, &user.email, &sign_in_alerts::describe(news, &origin));
    }
    if state.allowed_origins.of_request(headers).is_some() {
        return Ok((jar, Some([(auth::SESSION_TOKEN_HEADER, token)]), news));
    }
    let jar = match how {
        SignInWith::Password | SignInWith::SecondFactor { remember: false } => jar,
        SignInWith::SecondFactor { remember: true } => {
            trusted_devices::trust(state, user_id, auth::token_hash(&token), jar, &origin).await?
        }
        SignInWith::TrustedDevice(device) => {
            let hash = auth::token_hash(&token);
            state.db.call(move |conn| db::set_session_device(conn, &hash, device)).await?;
            jar
        }
    };
    Ok((jar.add(auth::session_cookie(token, state.secure_cookies)), None, news))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePassword {
    /// Auth keys, derived from the current and the new password.
    current_password: String,
    new_password: String,
    /// The identity key, re-encrypted under the new password.
    wrapped_key: String,
}

/// Checks `password` (the derived auth key) against the account's, for an
/// action that has to be confirmed with it. Wrong ones count as failed
/// logins, so a stolen session can't be used to guess the password.
pub async fn check_password(state: &AppState, peer: SocketAddr, user_id: i64, password: &str) -> Result<(), ApiError> {
    let ip = peer.ip();
    if state.limiter.is_blocked(ip) {
        return Err(ApiError::TooManyRequests);
    }
    let stored = state.db.call(move |conn| db::password_hash(conn, user_id)).await?;
    let password = password.to_owned();
    let matches = tokio::task::spawn_blocking(move || auth::verify_password(&password, &stored))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    if !matches {
        state.limiter.record_failure(ip);
        return Err(ApiError::bad_request("password is incorrect"));
    }
    state.limiter.record_success(ip);
    Ok(())
}

/// Checks the current password, stores the new one's hash, and ends every
/// other session the user has. The session making the change stays. A
/// step-up action.
pub async fn change_password(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    client: Client,
    SteppedUp(current): SteppedUp,
    Json(body): Json<ChangePassword>,
) -> Result<StatusCode, ApiError> {
    // Wrong current passwords count as failed logins, so a stolen session
    // can't be used to guess the password.
    let ip = peer.ip();
    if state.limiter.is_blocked(ip) {
        return Err(ApiError::TooManyRequests);
    }
    auth::check_password_policy(&body.new_password)?;
    let wrapped_key = BASE64.decode(&body.wrapped_key).map_err(|_| ApiError::bad_request("invalid identity key"))?;
    if wrapped_key.is_empty() || wrapped_key.len() > MAX_WRAPPED_KEY_LEN {
        return Err(ApiError::bad_request("invalid identity key"));
    }

    let user_id = current.user.id;
    let old_hash = state.db.call(move |conn| db::password_hash(conn, user_id)).await?;
    let (current_password, new_password) = (body.current_password, body.new_password);
    let stored = old_hash.clone();
    let new_hash = tokio::task::spawn_blocking(move || {
        if !auth::verify_password(&current_password, &stored) {
            return Ok(None);
        }
        auth::hash_password(&new_password).map(Some)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))??;
    let Some(new_hash) = new_hash else {
        state.limiter.record_failure(ip);
        return Err(ApiError::bad_request("current password is incorrect"));
    };
    state.limiter.record_success(ip);

    let keep = current.session_id;
    let changed = state
        .db
        .call(move |conn| db::change_password(conn, user_id, &old_hash, &new_hash, &wrapped_key, keep))
        .await?;
    if !changed {
        return Err(ApiError::Conflict("your password was changed elsewhere; reload and try again".into()));
    }
    state.registry.close_other_sessions(user_id, keep);
    state.audit.record(Event::new(Kind::PasswordChanged).by(user_id).client(&client));
    mfa::notify(&state, &current.user.email, "The password of your account was changed.");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountKeyView {
    public_key: String,
    wrapped_key: String,
}

/// The account's identity key, still encrypted under the password: the
/// browser unlocks it with the password on login. 404 for an account that
/// hasn't been upgraded yet.
/// Open to a session the MFA policy confines too: the browser needs the key
/// to finish signing in before it can set a factor up.
pub async fn account_key(
    State(state): State<AppState>,
    SessionUser(current): SessionUser,
) -> Result<Json<AccountKeyView>, ApiError> {
    let user_id = current.user.id;
    let key = state.db.call(move |conn| db::user_key(conn, user_id)).await?.ok_or(ApiError::NotFound)?;
    Ok(Json(AccountKeyView { public_key: BASE64.encode(key.public_key), wrapped_key: BASE64.encode(key.wrapped_key) }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpgradeRequest {
    /// The password itself, one last time, to prove it's the account holder.
    current_password: String,
    /// The auth key derived from it, which replaces it from now on.
    password: String,
    #[serde(flatten)]
    key: KeyUpload,
}

/// Moves a legacy account to a derived auth key and gives it an identity
/// key. The browser does this right after a legacy login.
pub async fn upgrade_account(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    SessionUser(current): SessionUser,
    Json(body): Json<UpgradeRequest>,
) -> Result<StatusCode, ApiError> {
    let ip = peer.ip();
    if state.limiter.is_blocked(ip) {
        return Err(ApiError::TooManyRequests);
    }
    auth::check_password_policy(&body.password)?;
    let key = body.key.decode()?;

    let user_id = current.user.id;
    let old_hash = state.db.call(move |conn| db::password_hash(conn, user_id)).await?;
    let stored = old_hash.clone();
    let (current_password, auth_key) = (body.current_password, body.password);
    let new_hash = tokio::task::spawn_blocking(move || {
        if !auth::verify_password(&current_password, &stored) {
            return Ok(None);
        }
        auth::hash_password(&auth_key).map(Some)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))??;
    let Some(new_hash) = new_hash else {
        state.limiter.record_failure(ip);
        return Err(ApiError::bad_request("current password is incorrect"));
    };

    let upgraded = state
        .db
        .call(move |conn| {
            let credentials = NewCredentials {
                password_hash: &new_hash,
                iterations: key.iterations,
                public_key: &key.public_key,
                wrapped_key: &key.wrapped_key,
            };
            db::upgrade_account(conn, user_id, &old_hash, &credentials)
        })
        .await?;
    if !upgraded {
        return Err(ApiError::Conflict("this account was already upgraded; log in again".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserKeyView {
    user_id: i64,
    email: String,
    /// None until that account has logged in since keys were introduced.
    public_key: Option<String>,
}

/// Another account's identity key, to share a machine with them. The owner's
/// browser pins it the first time and shows its fingerprint to compare.
pub async fn lookup_user_key(
    State(state): State<AppState>,
    _current: CurrentUser,
    Json(body): Json<EmailRequest>,
) -> Result<Json<UserKeyView>, ApiError> {
    let email = auth::normalize_email(&body.email).ok_or_else(|| ApiError::bad_request("invalid email address"))?;
    let lookup = email.clone();
    let require_verified = state.mailer.is_some();
    let (user_id, public_key) = state
        .db
        .call(move |conn| db::public_key_by_email(conn, &lookup, require_verified))
        .await?
        .ok_or_else(|| {
            ApiError::bad_request(
                "no account with a confirmed email at that address; ask the admin to invite them first",
            )
        })?;
    Ok(Json(UserKeyView { user_id, email, public_key: public_key.map(|key| BASE64.encode(key)) }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    id: i64,
    user_agent: Option<String>,
    ip: Option<String>,
    created_at: i64,
    expires_at: i64,
    /// The session this request was made with.
    current: bool,
}

pub async fn list_sessions(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<SessionView>>, ApiError> {
    let user_id = current.user.id;
    let now = auth::now();
    let sessions = state.db.call(move |conn| db::list_sessions(conn, user_id, now)).await?;
    Ok(Json(
        sessions
            .into_iter()
            .map(|row| SessionView {
                id: row.id,
                user_agent: row.user_agent,
                ip: row.ip,
                created_at: row.created_at,
                expires_at: row.expires_at,
                current: row.id == current.session_id,
            })
            .collect(),
    ))
}

/// Ends one of the user's other sessions, and stops trusting its browser. The current one ends with logout.
pub async fn revoke_session(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(session_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if session_id == current.session_id {
        return Err(ApiError::bad_request("use log out to end the current session"));
    }
    let user_id = current.user.id;
    let deleted = state.db.call(move |conn| db::delete_user_session(conn, user_id, session_id)).await?;
    if !deleted {
        return Err(ApiError::NotFound);
    }
    state.registry.close_session(session_id);
    Ok(StatusCode::NO_CONTENT)
}

/// Signs out everywhere else: ends every session but the current one, and
/// trusts no other browser.
pub async fn revoke_other_sessions(State(state): State<AppState>, current: CurrentUser) -> Result<StatusCode, ApiError> {
    let (user_id, keep) = (current.user.id, current.session_id);
    state.db.call(move |conn| db::sign_out_elsewhere(conn, user_id, keep)).await?;
    state.registry.close_other_sessions(user_id, keep);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserView {
    id: i64,
    email: String,
    /// It has some say on the relay itself.
    operator: bool,
    /// More than whoever asks: only they can do something to it.
    above: bool,
    disabled: bool,
    created_at: i64,
    mfa: bool,
    email_verified: bool,
    /// The account limits where it can be used from.
    networks: bool,
    /// It may take up something else than everyone (crate::limits).
    limits: bool,
}

pub async fn list_users(State(state): State<AppState>, operator: Operator) -> Result<Json<Vec<AdminUserView>>, ApiError> {
    operator.may(Permission::AccountsSee)?;
    let powers = operator.0.user.powers;
    let users = state.db.call(db::list_users).await?;
    Ok(Json(
        users
            .into_iter()
            .map(|row| AdminUserView {
                id: row.user.id,
                email: row.user.email,
                operator: !row.user.powers.is_none(),
                above: !powers.covers(row.user.powers),
                disabled: row.disabled,
                created_at: row.created_at,
                mfa: row.mfa,
                networks: row.networks,
                limits: !state.limits.own(row.user.id).is_empty(),
                email_verified: row.email_verified || state.mailer.is_none(),
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub struct SetDisabled {
    disabled: bool,
}

pub async fn set_user_disabled(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(user_id): Path<i64>,
    Json(body): Json<SetDisabled>,
) -> Result<StatusCode, ApiError> {
    let actor = operator.acting(Permission::AccountsDisable, &client)?;
    admin::set_user_disabled(&state, actor, user_id, body.disabled).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteView {
    id: i64,
    created_at: i64,
    expires_at: i64,
}

pub async fn list_invites(State(state): State<AppState>, operator: Operator) -> Result<Json<Vec<InviteView>>, ApiError> {
    operator.may(Permission::AccountsInvite)?;
    let now = auth::now();
    let invites = state.db.call(move |conn| db::list_pending_invites(conn, now)).await?;
    Ok(Json(
        invites
            .into_iter()
            .filter(|invite| !invite.grants_admin)
            .map(|invite| InviteView { id: invite.id, created_at: invite.created_at, expires_at: invite.expires_at })
            .collect(),
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedInvite {
    id: i64,
    /// Shown once; only its hash is stored.
    token: String,
    expires_at: i64,
}

pub async fn create_invite(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
) -> Result<Json<CreatedInvite>, ApiError> {
    let actor = operator.acting(Permission::AccountsInvite, &client)?;
    let NewInvite { id, token, expires_at } = admin::create_invite(&state, actor).await?;
    Ok(Json(CreatedInvite { id, token, expires_at }))
}

pub async fn delete_invite(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(invite_id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let actor = operator.acting(Permission::AccountsInvite, &client)?;
    let deleted = state.db.call(move |conn| db::delete_pending_invite(conn, invite_id)).await?;
    if !deleted {
        return Err(ApiError::NotFound);
    }
    state.audit.record(actor.event(Kind::InviteRevoked, Details::default()));
    Ok(StatusCode::NO_CONTENT)
}
