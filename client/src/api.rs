//! The relay's HTTP API, as far as a client needs it: signing in, second
//! factors and the session.
//!
//! No `Origin` is sent, so the relay takes this for what it is, not a web
//! page, and nothing has to be listed in `HAWK_ALLOWED_ORIGINS`. The session
//! token comes back in the cookie and is then sent as a bearer token.

use std::num::NonZeroU32;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use reqwest::header::SET_COOKIE;
pub use reqwest::Method;
use reqwest::{Response, StatusCode};
use rustls::{CertificateError, ClientConfig};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use url::Url;
use zeroize::Zeroizing;

use crate::account::{DEFAULT_ITERATIONS, Identity, MAX_ITERATIONS, MIN_ITERATIONS, Stretched, stretch};
use crate::crypto::{from_base64, to_base64};
use crate::protocol::PROTOCOL_VERSION;
use crate::tls::{self, Pin};

const TIMEOUT: Duration = Duration::from_secs(20);
/// Long enough for the requests of one sign-in to share a connection. One
/// from before the link was lost would be waited on for all of `TIMEOUT`.
const KEEP_IDLE: Duration = Duration::from_secs(5);
const SESSION_COOKIE: &str = "hawk_session=";

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("\"{0}\" isn't a relay address like relay.example.com")]
    BadAddress(String),
    #[error("can't reach the relay: {0}")]
    Network(#[source] reqwest::Error),
    #[error("the relay's key isn't the one this pin is for: check the pin, and don't go on if it's right")]
    WrongPin,
    /// Without a pin.
    #[error("the relay's certificate can't be trusted: {0}. If it's self-signed, enter the relay's pin")]
    Untrusted(&'static str),
    /// The relay said no; `step_up` when it wants a second factor proved
    /// again first ([`Api::step_up`]), `mfa_setup` when its admin requires
    /// one and this account has none.
    #[error("{message}")]
    Refused { status: u16, message: String, step_up: bool, mfa_setup: bool },
    #[error("the relay's answer doesn't make sense: {0}")]
    BadAnswer(&'static str),
    #[error("this account is from before end-to-end encryption: sign in once with the web dashboard to upgrade it")]
    LegacyAccount,
    #[error("the encryption key couldn't be opened with this password")]
    LockedKey,
    #[error("the current password is wrong")]
    WrongPassword,
    #[error("that isn't an invite link, like https://relay.example.com/invite/…")]
    NotAnInvite,
    #[error("this invite link has expired or was already used: ask whoever sent it for a new one")]
    DeadInvite,
}

impl From<reqwest::Error> for ApiError {
    fn from(error: reqwest::Error) -> Self {
        use CertificateError as Certificate;
        let Some(why) = certificate_error(&error) else { return Self::Network(error) };
        Self::Untrusted(match why {
            // Only a pin's verifier says this (crate::tls).
            Certificate::ApplicationVerificationFailure => return Self::WrongPin,
            Certificate::NotValidForName | Certificate::NotValidForNameContext { .. } => "it's for another address",
            Certificate::Expired | Certificate::ExpiredContext { .. } => "it has expired",
            Certificate::NotValidYet | Certificate::NotValidYetContext { .. } => {
                "it isn't valid yet, or this device's clock is wrong"
            }
            _ => "no public authority vouches for it",
        })
    }
}

/// What's wrong with the certificate, if that's why a request failed. It's
/// deep inside, and an `io::Error` doesn't give what it wraps as its source.
fn certificate_error<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a CertificateError> {
    if let Some(rustls::Error::InvalidCertificate(why)) = error.downcast_ref() {
        return Some(why);
    }
    match error.downcast_ref::<std::io::Error>().and_then(std::io::Error::get_ref) {
        Some(wrapped) => certificate_error(wrapped),
        None => error.source().and_then(certificate_error),
    }
}

/// Where a relay is: scheme, host and port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayAddress(Url);

impl RelayAddress {
    /// "relay.example.com:8443" and a pasted "wss://…/v1/ws" both work.
    pub fn parse(input: &str) -> Result<Self, ApiError> {
        let bad = || ApiError::BadAddress(input.trim().to_owned());
        let text = input.trim();
        let (scheme, rest) = text.split_once("://").unwrap_or(("https", text));
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "https" | "wss" => "https",
            "http" | "ws" => "http",
            _ => return Err(bad()),
        };
        let url = Url::parse(&format!("{scheme}://{rest}")).map_err(|_| bad())?;
        let origin = url.host().is_some().then(|| url.origin().ascii_serialization()).ok_or_else(bad)?;
        Url::parse(&origin).map(Self).map_err(|_| bad())
    }

    /// False for http://, where anyone on the way can take over the session
    /// (though not read a machine's screen): the app should say so.
    pub fn is_encrypted(&self) -> bool {
        self.0.scheme() == "https"
    }

    fn http(&self, path: &str) -> String {
        format!("{}{path}", self.origin())
    }

    pub(crate) fn socket(&self) -> String {
        format!("{}/v1/dashboard", self.origin().replacen("http", "ws", 1))
    }

    /// Where a phone hears about alerts.
    pub(crate) fn alerts_socket(&self) -> String {
        format!("{}/v1/alerts", self.origin().replacen("http", "ws", 1))
    }

    /// Where machines connect.
    pub fn machine_socket(&self) -> String {
        format!("{}/v1/ws", self.origin().replacen("http", "ws", 1))
    }

    fn origin(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }
}

impl std::fmt::Display for RelayAddress {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.origin())
    }
}

/// What an invite link ends with. The rest of it is the relay's address, which
/// [`RelayAddress::parse`] reads from the same link.
pub fn invite_token(link: &str) -> Result<&str, ApiError> {
    let (_, rest) = link.trim().split_once("/invite/").ok_or(ApiError::NotAnInvite)?;
    let token = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let valid = !token.is_empty() && token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    valid.then_some(token).ok_or(ApiError::NotAnInvite)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    /// It's for the account that manages the relay.
    pub grants_admin: bool,
    /// The only address it works for, if there's one.
    #[serde(default)]
    pub email: Option<String>,
}

/// Who can have an account on a relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Who {
    /// Only with an invite link.
    Invited,
    /// Anyone, once somebody who runs the relay approves.
    Approved,
    Anyone,
}

/// What a relay says to whoever has no account yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Joining {
    pub who: Who,
    pub operators: OperatorsSee,
}

/// What those who run the relay are shown of people's machines. Whoever has
/// the server could find out the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct OperatorsSee {
    /// Their names, and which are online.
    pub machines: bool,
    /// What's done on them.
    pub actions: bool,
}

/// What still has to happen before a new account can sign in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Waits {
    /// Opening the link sent to its address.
    pub confirm: bool,
    pub approval: bool,
}

pub enum SignUp {
    Done(SignedIn),
    /// No session yet. The relay says the same of an address that has an
    /// account already.
    Waits(Waits),
}

impl SignUp {
    pub fn done(self) -> Option<SignedIn> {
        match self {
            Self::Done(signed_in) => Some(signed_in),
            Self::Waits(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SignUpAnswer {
    Waits { waits: Waits },
    Done(User),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: i64,
    pub email: String,
    /// What it may do on the relay itself; `*` for everything.
    pub relay: Vec<String>,
    /// Has a second factor.
    pub mfa: bool,
    pub email_verified: bool,
    /// The admin requires a second factor and this account has none: only
    /// setting one up is allowed until it does.
    pub mfa_setup_required: bool,
}

/// The relay's protocol next to this client's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compatibility {
    Same,
    RelayTooOld,
    RelayTooNew,
}

// One is made per sign-in, so its size doesn't matter.
#[allow(clippy::large_enum_variant)]
pub enum LogIn {
    Done(SignedIn),
    /// The password was right; the account also wants a code.
    NeedsCode(Box<PendingLogIn>),
}

pub struct SignedIn {
    pub user: User,
    pub identity: Identity,
}

pub struct PendingLogIn {
    ticket: String,
    stretched: Stretched,
}

#[derive(Deserialize)]
struct LogInParams {
    kdf: String,
    iterations: u32,
}

#[derive(Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum LogInAnswer {
    // `mfa_required` is only ever sent as true.
    #[allow(dead_code)]
    NeedsCode { mfa_required: bool, ticket: String },
    Done(User),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountKey {
    public_key: String,
    wrapped_key: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Refusal {
    error: Option<String>,
    step_up: bool,
    mfa_setup: bool,
}

/// A connection to one relay, and the session on it.
pub struct Api {
    relay: RelayAddress,
    pub(crate) tls: ClientConfig,
    client: reqwest::Client,
    token: Mutex<Option<Zeroizing<String>>>,
}

impl Api {
    /// `token` is a session kept from before ([`Api::token`]).
    pub fn new(relay: RelayAddress, pin: Option<Pin>, token: Option<String>) -> Result<Self, ApiError> {
        let tls = tls::config(pin);
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls.clone())
            // Shown among the account's sessions, by the system alone.
            .user_agent(format!("Hawk/{} ({})", env!("CARGO_PKG_VERSION"), system()))
            // The relay never redirects, and what's sent isn't for anyone else.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .pool_idle_timeout(KEEP_IDLE)
            .build()?;
        Ok(Self { relay, tls, client, token: Mutex::new(token.map(Zeroizing::new)) })
    }

    pub fn relay(&self) -> &RelayAddress {
        &self.relay
    }

    /// The session, for the OS keychain. As good as being signed in.
    pub fn token(&self) -> Option<Zeroizing<String>> {
        self.token.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set_token(&self, token: Option<Zeroizing<String>>) {
        *self.token.lock().unwrap_or_else(PoisonError::into_inner) = token;
    }

    async fn send(&self, method: Method, path: &str, body: Option<&impl Serialize>) -> Result<Response, ApiError> {
        let mut request = self.client.request(method, self.relay.http(path));
        let token = self.token();
        if let Some(token) = &token {
            request = request.bearer_auth(token.as_str());
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await?;
        let issued = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|cookie| cookie.to_str().ok()?.strip_prefix(SESSION_COOKIE)?.split(';').next())
            .find(|token| !token.is_empty())
            .map(|token| Zeroizing::new(token.to_owned()));
        let status = response.status();
        if issued.is_some() {
            self.set_token(issued);
        } else if status == StatusCode::UNAUTHORIZED && token.is_some() {
            self.set_token(None);
        }
        if status.is_success() {
            return Ok(response);
        }
        let refusal: Refusal = response.json().await.unwrap_or_default();
        Err(ApiError::Refused {
            status: status.as_u16(),
            message: refusal.error.unwrap_or_else(|| format!("the relay refused ({status})")),
            step_up: refusal.step_up,
            mfa_setup: refusal.mfa_setup,
        })
    }

    /// Any of the relay's routes, for those without a method here.
    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        Ok(self.send(Method::GET, path, None::<&()>).await?.json().await?)
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, ApiError> {
        Ok(self.send(Method::POST, path, Some(body)).await?.json().await?)
    }

    /// The answer as it came, for what this library has no types for; empty
    /// where there's none.
    pub async fn text(&self, method: Method, path: &str, body: Option<&impl Serialize>) -> Result<String, ApiError> {
        Ok(self.send(method, path, body).await?.text().await?)
    }

    /// For routes that answer with nothing.
    pub async fn submit(&self, method: Method, path: &str, body: &impl Serialize) -> Result<(), ApiError> {
        self.send(method, path, Some(body)).await.map(drop)
    }

    pub async fn compatibility(&self) -> Result<Compatibility, ApiError> {
        #[derive(Deserialize)]
        struct Version {
            protocol: u32,
        }
        let protocol = match self.get::<Version>("/api/version").await {
            Ok(version) => version.protocol,
            // From before relays said.
            Err(ApiError::Refused { status: 404, .. }) => 0,
            Err(error) => return Err(error),
        };
        Ok(match protocol.cmp(&PROTOCOL_VERSION) {
            std::cmp::Ordering::Less => Compatibility::RelayTooOld,
            std::cmp::Ordering::Equal => Compatibility::Same,
            std::cmp::Ordering::Greater => Compatibility::RelayTooNew,
        })
    }

    /// Who's signed in; None when the session is over.
    pub async fn session(&self) -> Result<Option<User>, ApiError> {
        match self.get("/api/session").await {
            Ok(user) => Ok(Some(user)),
            Err(ApiError::Refused { status: 401, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Needs a Tokio runtime: the slow part runs on its blocking threads.
    pub async fn log_in(&self, email: &str, password: &str) -> Result<LogIn, ApiError> {
        let stretched = self.stretched(email, password).await?;
        let answer =
            self.post("/api/login", &json!({ "email": email, "password": stretched.auth_key.as_str() })).await?;
        match answer {
            LogInAnswer::NeedsCode { ticket, .. } => Ok(LogIn::NeedsCode(Box::new(PendingLogIn { ticket, stretched }))),
            LogInAnswer::Done(user) => self.unlock(user, &stretched).await.map(LogIn::Done),
        }
    }

    async fn iterations(&self, email: &str) -> Result<u32, ApiError> {
        let params: LogInParams = self.post("/api/login/params", &json!({ "email": email })).await?;
        // Such an account signs in with its password itself. The relay
        // could claim that of any account to get at a password, so this
        // never goes along with it.
        if params.kdf != "pbkdf2-sha256" {
            return Err(ApiError::LegacyAccount);
        }
        if !(MIN_ITERATIONS..=MAX_ITERATIONS).contains(&params.iterations) {
            return Err(ApiError::BadAnswer("it asks for the password to be stretched too little or too much"));
        }
        Ok(params.iterations)
    }

    async fn stretched(&self, email: &str, password: &str) -> Result<Stretched, ApiError> {
        stretch_apart(password, email, self.iterations(email).await?).await
    }

    /// What the relay is sent as the password, to confirm an action with it.
    pub async fn auth_key(&self, email: &str, password: &str) -> Result<Zeroizing<String>, ApiError> {
        Ok(self.stretched(email, password).await?.auth_key)
    }

    /// Encrypts the identity key again, under the new password; the key itself
    /// stays. Signs out every other session. A step-up action.
    pub async fn change_password(&self, email: &str, current: &str, next: &str) -> Result<(), ApiError> {
        let iterations = self.iterations(email).await?;
        let before = stretch_apart(current, email, iterations).await?;
        let identity = self.identity(&before).await.map_err(|error| match error {
            ApiError::LockedKey => ApiError::WrongPassword,
            error => error,
        })?;
        let after = stretch_apart(next, email, iterations).await?;
        let body = json!({
            "currentPassword": before.auth_key.as_str(),
            "newPassword": after.auth_key.as_str(),
            "wrappedKey": to_base64(&identity.wrap(&after)),
        });
        self.submit(Method::POST, "/api/account/password", &body).await
    }

    /// `code` is from an authenticator app, or a recovery code. After a
    /// wrong one, try again with the same `pending`.
    pub async fn finish_log_in(&self, pending: &PendingLogIn, code: &str) -> Result<SignedIn, ApiError> {
        let user = self.post("/api/login/mfa", &json!({ "ticket": pending.ticket, "code": code })).await?;
        self.unlock(user, &pending.stretched).await
    }

    async fn unlock(&self, user: User, stretched: &Stretched) -> Result<SignedIn, ApiError> {
        Ok(SignedIn { user, identity: self.identity(stretched).await? })
    }

    async fn identity(&self, stretched: &Stretched) -> Result<Identity, ApiError> {
        let key: AccountKey = self.get("/api/account/key").await?;
        let (Ok(wrapped), Ok(public)) = (from_base64(&key.wrapped_key), from_base64(&key.public_key)) else {
            return Err(ApiError::BadAnswer("the account's key isn't base64"));
        };
        Identity::unwrap(stretched, &wrapped, &public).map_err(|_| ApiError::LockedKey)
    }

    /// Whether an invite can still be used, before anything is typed.
    /// `invite` is the link's last part ([`invite_token`]).
    pub async fn invite(&self, invite: &str) -> Result<Invite, ApiError> {
        self.get(&format!("/api/invites/{invite}")).await.map_err(|error| match error {
            ApiError::Refused { status: 404, .. } => ApiError::DeadInvite,
            error => error,
        })
    }

    pub async fn joining(&self) -> Result<Joining, ApiError> {
        self.get("/api/joining").await
    }

    /// Creates an account: the one an invite link is for, `invite` being the
    /// link's last part ([`invite_token`]), or without one where people can
    /// join. `note` is for whoever approves it.
    pub async fn sign_up(
        &self,
        invite: Option<&str>,
        email: &str,
        password: &str,
        note: Option<&str>,
    ) -> Result<SignUp, ApiError> {
        let stretched = stretch_apart(password, email, DEFAULT_ITERATIONS).await?;
        let identity = Identity::generate();
        let body = json!({
            "token": invite,
            "note": note,
            "email": email,
            "password": stretched.auth_key.as_str(),
            "publicKey": to_base64(identity.public_key()),
            "wrappedKey": to_base64(&identity.wrap(&stretched)),
            "iterations": DEFAULT_ITERATIONS,
        });
        Ok(match self.post("/api/signup", &body).await? {
            SignUpAnswer::Done(user) => SignUp::Done(SignedIn { user, identity }),
            SignUpAnswer::Waits { waits } => SignUp::Waits(waits),
        })
    }

    /// Proves the second factor again, for what a stolen session shouldn't
    /// be enough for. Lasts a few minutes.
    pub async fn step_up(&self, code: &str) -> Result<(), ApiError> {
        self.submit(Method::POST, "/api/account/step-up", &json!({ "code": code })).await
    }

    /// Forgets the session here even if the relay can't be told.
    pub async fn log_out(&self) -> Result<(), ApiError> {
        let result = self.send(Method::POST, "/api/logout", None::<&()>).await;
        self.set_token(None);
        result.map(drop)
    }
}

/// As browsers name it.
fn system() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "android" => "Android",
        "macos" => "Macintosh",
        "ios" => "iPhone",
        "linux" => "Linux",
        other => other,
    }
}

async fn stretch_apart(password: &str, email: &str, iterations: u32) -> Result<Stretched, ApiError> {
    let iterations = NonZeroU32::new(iterations).ok_or(ApiError::BadAnswer("no iterations"))?;
    let (password, email) = (Zeroizing::new(password.to_owned()), email.to_owned());
    tokio::task::spawn_blocking(move || stretch(&password, &email, iterations))
        .await
        .map_err(|_| ApiError::BadAnswer("deriving the keys failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_addresses_as_people_type_them() {
        let parse = |text: &str| RelayAddress::parse(text).map(|relay| relay.to_string()).ok();
        assert_eq!(parse(" relay.example.com ").as_deref(), Some("https://relay.example.com"));
        assert_eq!(parse("relay.example.com:8443").as_deref(), Some("https://relay.example.com:8443"));
        assert_eq!(parse("wss://relay.example.com/v1/ws").as_deref(), Some("https://relay.example.com"));
        assert_eq!(parse("ws://[::1]:8080/x?y").as_deref(), Some("http://[::1]:8080"));
        assert_eq!(parse("https://me:secret@relay.example.com").as_deref(), Some("https://relay.example.com"));
        for bad in ["", "ftp://relay.example.com", "https://", "a b"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(RelayAddress::parse("https://a:1").unwrap().socket(), "wss://a:1/v1/dashboard");
        assert!(!RelayAddress::parse("http://a").unwrap().is_encrypted());
    }

    #[test]
    fn reads_an_invite_link() {
        let link = " https://relay.example.com:8443/invite/aB3_-x \n";
        assert_eq!(invite_token(link).unwrap(), "aB3_-x");
        assert_eq!(RelayAddress::parse(link).unwrap().to_string(), "https://relay.example.com:8443");
        assert_eq!(invite_token("relay.example.com/invite/abc/?from=mail#top").unwrap(), "abc");
        for bad in ["", "https://relay.example.com", "https://relay.example.com/invite/", "a/invite/b c", "a/invite/%2e"] {
            assert!(matches!(invite_token(bad), Err(ApiError::NotAnInvite)), "{bad}");
        }
    }
}
