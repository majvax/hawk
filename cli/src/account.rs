//! Signing in and out.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;

use hawk_client::account::Identity;
use hawk_client::api::{Api, Compatibility, LogIn, RelayAddress};
use hawk_client::crypto::{from_base64, to_base64};
use hawk_client::tls::Pin;

use crate::kept::{FILE, Kept, Session, Store};

pub struct Account {
    pub api: Arc<Api>,
    pub identity: Identity,
    pub email: String,
    pub kept: Kept,
    pub store: Store,
}

pub fn ask(question: &str) -> Result<String, String> {
    eprint!("{question}: ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line).map_err(|error| error.to_string())?;
    if read == 0 { Err("nothing was entered".into()) } else { Ok(line.trim().to_owned()) }
}

/// Unseen at a terminal. Otherwise the next line, for a password manager.
fn ask_password() -> Result<String, String> {
    if std::io::stdin().is_terminal() {
        return rpassword::prompt_password("Password: ").map_err(|error| error.to_string());
    }
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|error| error.to_string())?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

pub fn incompatible(how: Compatibility) -> Option<&'static str> {
    match how {
        Compatibility::Same => None,
        Compatibility::RelayTooOld => Some("the relay is older than this hawk: it has to be updated first"),
        Compatibility::RelayTooNew => Some("the relay is newer than this hawk: run `hawk update`"),
    }
}

/// Signed in as the last time, if that isn't over.
pub async fn resume(mut store: Store) -> Result<Result<Account, Store>, String> {
    let kept = store.load().await?;
    let Some(session) = &kept.session else { return Ok(Err(store)) };
    let broken = |_| "what was kept of the session is broken: sign in again with `hawk login`".to_owned();
    let key = |text: &str| from_base64(text).map_err(|_| broken(()));
    let identity = Identity::from_pkcs8(&key(&session.private_key)?, &key(&session.public_key)?).map_err(|_| broken(()))?;
    let pin = kept.pin.as_deref().and_then(Pin::parse);
    if pin.is_none() && kept.pin.is_some() {
        return Err(broken(()));
    }
    let relay = RelayAddress::parse(&kept.relay).map_err(|error| error.to_string())?;
    let api = Api::new(relay, pin, Some(session.token.clone())).map_err(|error| error.to_string())?;
    Ok(Ok(Account { api: Arc::new(api), identity, email: kept.email.clone(), kept, store }))
}

/// The one kept, or else signs in, if there's somebody to ask.
pub async fn current() -> Result<Account, String> {
    match resume(Store::new()).await? {
        Ok(account) => Ok(account),
        Err(store) if std::io::stdin().is_terminal() => log_in(store, None, None, None).await,
        Err(_) => Err("sign in first, with `hawk login`".into()),
    }
}

pub async fn log_in(
    mut store: Store,
    relay: Option<String>,
    pin: Option<String>,
    email: Option<String>,
) -> Result<Account, String> {
    if Path::new("/etc/systemd/system/hawk-relay.service").exists() {
        eprintln!(
            "A relay is installed on this computer. Signing in here puts your key beside it, and whoever \
             breaks into the relay could then open your machines. Use hawk on your own computer instead."
        );
    }
    let before = store.load().await?;
    let same = |relay: &str| RelayAddress::parse(relay).is_ok_and(|relay| relay.to_string() == before.relay);
    let relay = match relay {
        Some(relay) => relay,
        None if before.relay.is_empty() => ask("Relay")?,
        None => Some(ask(&format!("Relay [{}]", before.relay))?).filter(|typed| !typed.is_empty()).unwrap_or_else(|| before.relay.clone()),
    };
    let pin = pin.or_else(|| before.pin.clone().filter(|_| same(&relay)));
    let address = RelayAddress::parse(&relay).map_err(|error| error.to_string())?;
    if !address.is_encrypted() {
        eprintln!("This relay is used without TLS: whoever is on the network in between can take over your session.");
    }
    let parsed = pin.as_deref().map(|pin| Pin::parse(pin).ok_or("that isn't a pin: it's 44 characters ending in \"=\""));
    let api = Api::new(address, parsed.transpose()?, None).map_err(|error| error.to_string())?;
    if let Some(reason) = incompatible(api.compatibility().await.map_err(|error| error.to_string())?) {
        return Err(reason.into());
    }
    let email = match email {
        Some(email) => email,
        None if before.email.is_empty() => ask("Email")?,
        None => Some(ask(&format!("Email [{}]", before.email))?).filter(|typed| !typed.is_empty()).unwrap_or_else(|| before.email.clone()),
    };
    let password = ask_password()?;
    let signed_in = match api.log_in(&email, &password).await.map_err(|error| error.to_string())? {
        LogIn::Done(signed_in) => signed_in,
        LogIn::NeedsCode(pending) => loop {
            match api.finish_log_in(&pending, &ask("Code from your authenticator app, or a recovery code")?).await {
                Ok(signed_in) => break signed_in,
                Err(error) if std::io::stdin().is_terminal() => eprintln!("{error}"),
                Err(error) => return Err(error.to_string()),
            }
        },
    };
    let token = api.token().ok_or("the relay gave no session")?;
    let (relay, email) = (api.relay().to_string(), signed_in.user.email);
    let session = Session {
        token: token.to_string(),
        private_key: to_base64(signed_in.identity.to_pkcs8()),
        public_key: to_base64(signed_in.identity.public_key()),
    };
    store
        .change(|kept| {
            (kept.relay, kept.pin, kept.email, kept.session) = (relay, pin, email.clone(), Some(session));
        })
        .await?;
    if !store.lasts() {
        eprintln!(
            "This computer has no keyring to keep the session in, so it ends with this run. To keep it in a file \
             only you can read, set {FILE} to its path."
        );
    }
    let kept = store.load().await?;
    Ok(Account { api: Arc::new(api), identity: signed_in.identity, email, kept, store })
}

/// Forgotten here even if the relay can't be told.
pub async fn log_out() -> Result<(), String> {
    let (told, mut store) = match resume(Store::new()).await {
        Ok(Ok(account)) => (account.api.log_out().await.map_err(|error| error.to_string()), account.store),
        Ok(Err(store)) => (Ok(()), store),
        Err(_) => (Ok(()), Store::new()),
    };
    store.change(|kept| kept.session = None).await?;
    told.map_err(|error| format!("signed out here, but the relay wasn't told: {error}"))
}
