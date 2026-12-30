//! Hawk relay: devices (hawk-agent) and dashboards connect here, and the
//! relay routes capture commands down and video frames back up.

mod access;
mod account_networks;
mod acme;
mod admin;
mod api;
mod audit;
mod auth;
mod backup;
mod client_ip;
mod db;
mod dns;
mod error;
mod fleet_notices;
mod fleets;
mod frontend;
mod healthcheck;
mod joining;
mod limits;
mod logs;
mod machine_alerts;
mod machines;
mod mail;
mod metrics;
mod mfa;
mod passkeys;
mod phone_alerts;
mod protocol;
mod quality;
mod registry;
mod relay_groups;
mod e2e;
mod routes;
mod saved_scripts;
mod script_results;
mod settings;
mod sight;
mod sign_in_alerts;
mod sms;
#[cfg(unix)]
mod terminal;
mod totp;
mod trusted_devices;
mod waiting_scripts;

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Serialize;
use tower_http::cors::{AllowOrigin, CorsLayer};
use base64::Engine;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, mpsc, watch};
use tracing::{error, info, warn};

use crate::access::Refused;
use crate::acme::AcmeConfig;
use crate::audit::AuditLog;
use crate::auth::{AccountLimiter, AllowedOrigins, LoginLimiter};
use crate::client_ip::TrustedProxies;
use crate::db::Db;
use crate::mail::Mailer;
use crate::metrics::MetricsConfig;
use crate::mfa::LoginTickets;
use crate::passkeys::{PasskeyConfig, Passkeys};
use crate::registry::Registry;
use crate::settings::Settings;
use crate::totp::SecretKey;

/// Shared by every handler.
#[derive(Clone)]
pub struct AppState {
    pub registry: Arc<Registry>,
    pub db: Db,
    pub fleets: fleets::Fleets,
    pub limiter: Arc<LoginLimiter>,
    /// Session cookies get the Secure flag whenever we serve TLS.
    pub secure_cookies: bool,
    /// SHA-256 of the TLS certificate's public key (SPKI), base64: what
    /// machines pin. None when serving without TLS.
    pub relay_pin: Option<String>,
    /// Wakes the share clock when a share's start or expiry changes.
    pub shares_changed: Arc<Notify>,
    /// Throttles wrong second-factor codes per account.
    pub mfa_limiter: Arc<AccountLimiter>,
    /// Logins waiting for their second factor.
    pub mfa_tickets: Arc<LoginTickets>,
    /// Seals TOTP seeds at rest.
    pub secret_key: Arc<SecretKey>,
    /// What authenticator apps list this relay's codes under.
    pub totp_issuer: Arc<str>,
    /// None when no SMTP server is configured: then nothing is mailed and
    /// email addresses are taken as given.
    pub mailer: Option<Arc<Mailer>>,
    /// Other origins that may use this relay with bearer tokens.
    pub allowed_origins: Arc<AllowedOrigins>,
    /// Where security-relevant events are recorded (see crate::audit).
    pub audit: Arc<AuditLog>,
    /// WebAuthn, when it's on, and the ceremonies waiting for an answer.
    pub passkeys: Arc<Passkeys>,
    /// Sessions used from where their account doesn't allow, by account and
    /// address: which have been written down lately.
    pub account_refusals: Arc<Refused<(i64, Option<IpAddr>)>>,
    /// Tells owners that something is up with their machines.
    pub alerts: Arc<machine_alerts::Teller>,
    /// Against too many asking for accounts.
    pub door: Arc<joining::Door>,
    /// What an account may take up, where it isn't what everyone may.
    pub limits: Arc<limits::Limits>,
    /// What those who run it can change while it runs.
    pub settings: Arc<Settings>,
}

struct Config {
    addr: SocketAddr,
    /// `HAWK_FRONTEND`: which pages are served, and where they are.
    frontend: frontend::Choice,
    frontend_dist: PathBuf,
    website_dist: PathBuf,
    tls_cert: PathBuf,
    tls_key: PathBuf,
    /// `HAWK_ACME` and the rest; None when the certificate comes from files.
    acme: Option<AcmeConfig>,
    db_path: PathBuf,
    /// The relay's own secret (seals TOTP seeds). Back it up with the
    /// database: without it, every authenticator has to be set up again.
    secret_key_path: PathBuf,
    /// The URL people reach the dashboard at, for links printed to the log
    /// and sent in emails.
    public_url: Option<String>,
    allowed_origins: AllowedOrigins,
    /// `HAWK_TRUSTED_PROXIES` and `HAWK_PROXY_HOPS`: whose word is taken for
    /// where a request came from.
    trusted_proxies: TrustedProxies,
    /// `HAWK_WEBAUTHN_RP_ID` and `HAWK_WEBAUTHN_ORIGINS`, read once the
    /// relay's own address is known (see crate::passkeys::PasskeyConfig).
    webauthn_rp_id: Option<String>,
    webauthn_origins: Option<String>,
    /// `HAWK_METRICS_TOKEN` and `HAWK_METRICS_ADDR`; off when neither is set.
    metrics: MetricsConfig,
    /// `HAWK_BACKUP_DIR`; None when backups are off.
    backup_dir: Option<PathBuf>,
}

/// What the default paths are relative to: `HAWK_SERVER_ROOT`, or this
/// crate's folder.
fn server_root() -> PathBuf {
    std::env::var_os("HAWK_SERVER_ROOT").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from)
}

fn db_path_from_env() -> PathBuf {
    std::env::var_os("HAWK_DB_PATH").map_or_else(|| server_root().join("data/hawk.db"), PathBuf::from)
}

/// The same for a command typed without the relay's settings: an installed
/// relay's database, when there is one.
fn db_path_for_commands() -> PathBuf {
    #[cfg(unix)]
    if std::env::var_os("HAWK_DB_PATH").is_none() {
        let installed = PathBuf::from(terminal::INSTALLED_DATA_DIR).join("hawk.db");
        if installed.exists() {
            return installed;
        }
    }
    db_path_from_env()
}

impl Config {
    /// Everything can be overridden from the environment. Paths default to
    /// this crate's folder (`data/`, `certs/`) and the dashboard's build beside
    /// it, so `cargo run` works from a checkout.
    fn from_env() -> Result<Self, String> {
        let root = server_root();
        let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
        let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
        let addr = format!("{host}:{port}").parse().map_err(|error| format!("invalid HOST/PORT: {error}"))?;
        let path_or = |var: &str, default: PathBuf| std::env::var_os(var).map(PathBuf::from).unwrap_or(default);
        let db_path = db_path_from_env();
        let beside_db = |name: &str| db_path.parent().map_or_else(|| PathBuf::from(name), |dir| dir.join(name));
        let public_url = std::env::var("PUBLIC_URL").ok().map(|url| url.trim_end_matches('/').to_owned());
        let acme = AcmeConfig::parse(
            std::env::var("HAWK_ACME").ok().as_deref(),
            std::env::var("HAWK_ACME_EMAIL").ok().as_deref(),
            std::env::var("HAWK_ACME_DIRECTORY").ok().as_deref(),
            std::env::var_os("HAWK_ACME_CA_FILE").map(PathBuf::from),
            std::env::var_os("HAWK_ACME_DNS").map(PathBuf::from).as_deref(),
            public_url.as_deref(),
            beside_db("acme"),
        )?;
        Ok(Self {
            acme,
            addr,
            frontend: frontend::Choice::parse(std::env::var("HAWK_FRONTEND").ok().as_deref())?,
            frontend_dist: path_or("FRONTEND_DIST", root.join("../dashboard/dist")),
            website_dist: path_or("WEBSITE_DIST", root.join("../dashboard/dist-website")),
            tls_cert: path_or("TLS_CERT_PATH", root.join("certs/dev-cert.pem")),
            tls_key: path_or("TLS_KEY_PATH", root.join("certs/dev-key.pem")),
            secret_key_path: path_or("HAWK_SECRET_KEY_PATH", beside_db("secret.key")),
            db_path,
            public_url,
            allowed_origins: AllowedOrigins::parse(&std::env::var("HAWK_ALLOWED_ORIGINS").unwrap_or_default())?,
            trusted_proxies: TrustedProxies::parse(
                std::env::var("HAWK_TRUSTED_PROXIES").ok().as_deref(),
                std::env::var("HAWK_PROXY_HOPS").ok().as_deref(),
            )?,
            webauthn_rp_id: std::env::var("HAWK_WEBAUTHN_RP_ID").ok(),
            webauthn_origins: std::env::var("HAWK_WEBAUTHN_ORIGINS").ok(),
            metrics: MetricsConfig::parse(
                std::env::var("HAWK_METRICS_TOKEN").ok().as_deref(),
                std::env::var("HAWK_METRICS_ADDR").ok().as_deref(),
            )?,
            backup_dir: backup::folder(std::env::var("HAWK_BACKUP_DIR").ok().as_deref()),
        })
    }
}

/// With no accounts yet, prints a one-time admin invite to the log. Only
/// someone who can read the server's output can claim the instance, so
/// there's no window where a stranger could register first.
async fn bootstrap_admin(db: &Db, base_url: &str) -> Result<(), String> {
    let token = auth::random_token();
    let hash = auth::token_hash(&token);
    let now = auth::now();
    let expires_at = now + auth::INVITE_TTL.whole_seconds();
    let created = db
        .call(move |conn| {
            if db::user_count(conn)? > 0 {
                return Ok(false);
            }
            db::delete_pending_admin_invites(conn)?;
            db::create_invite(conn, &hash, None, true, now, expires_at)?;
            Ok(true)
        })
        .await
        .map_err(|error| error.to_string())?;
    if created {
        warn!("no accounts yet. Create the admin account at: {base_url}/invite/{token}");
    }
    Ok(())
}

/// Hourly: drop expired sessions and invites, audit events past their
/// retention, and stale login throttles.
fn spawn_cleanup(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
        loop {
            interval.tick().await;
            let now = auth::now();
            if let Err(error) = state.db.call(move |conn| db::purge_expired(conn, now)).await {
                error!(%error, "purging expired sessions failed");
            }
            if let Err(error) = audit::prune(&state.db, state.settings.now().number(settings::ACTIVITY), now).await {
                error!(%error, "pruning the audit log failed");
            }
            if joining::confirms(&state) {
                match state.db.call(move |conn| db::drop_unconfirmed(conn, now)).await {
                    Ok(0) => {}
                    // Theirs mustn't be the next account's.
                    Ok(_) => {
                        if let Err(error) = state.limits.load(&state.db).await {
                            error!(%error, "reading the accounts' limits failed");
                        }
                    }
                    Err(error) => error!(%error, "dropping accounts nobody confirmed failed"),
                }
            }
            state.limiter.prune();
            state.door.prune();
            state.mfa_limiter.prune();
            state.mfa_tickets.prune();
            state.passkeys.prune();
        }
    });
}

/// The pin machines check the relay against: base64 SHA-256 of the leaf
/// certificate's SubjectPublicKeyInfo. Pinning the key rather than the whole
/// certificate survives renewals that keep the key.
fn spki_pin(cert: &CertificateDer<'_>) -> Result<String, String> {
    let parsed = webpki::EndEntityCert::try_from(cert).map_err(|error| format!("parsing TLS certificate: {error}"))?;
    let digest = Sha256::digest(parsed.subject_public_key_info().as_ref());
    Ok(base64::engine::general_purpose::STANDARD.encode(digest))
}

/// When the certificate stops being valid, for `hawk-relay status`.
#[cfg(unix)]
fn cert_expires_at(path: &std::path::Path) -> Option<i64> {
    let cert = CertificateDer::pem_file_iter(path).ok()?.next()?.ok()?;
    let (_, parsed) = x509_parser::parse_x509_certificate(&cert).ok()?;
    Some(parsed.validity().not_after.timestamp())
}

/// Loads the cert/key into a rustls config (and the cert's pin), or None
/// when either file is missing (plain http/ws for localhost-only development).
fn load_tls(config: &Config) -> Result<Option<(rustls::ServerConfig, String)>, String> {
    if !config.tls_cert.exists() || !config.tls_key.exists() {
        return Ok(None);
    }
    let certs = CertificateDer::pem_file_iter(&config.tls_cert)
        .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
        .map_err(|error| format!("reading {}: {error}", config.tls_cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(&config.tls_key)
        .map_err(|error| format!("reading {}: {error}", config.tls_key.display()))?;
    let pin = spki_pin(certs.first().ok_or_else(|| format!("no certificate in {}", config.tls_cert.display()))?)?;
    let mut server = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|error| format!("invalid TLS cert/key: {error}"))?;
    // HTTP/1.1 only: WebSocket upgrades ride on it, and the server isn't
    // built with HTTP/2 support.
    server.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Some((server, pin)))
}

/// Liveness for the updater and load balancers: the relay answers and its
/// database opens. Says nothing else.
async fn healthz(State(state): State<AppState>) -> StatusCode {
    match state.db.call(|conn| conn.query_row("SELECT 1", [], |_| Ok(()))).await {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

/// Set once the relay has been told to stop: it's draining, and a load
/// balancer should send new clients elsewhere.
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

#[derive(Serialize)]
struct Readiness {
    status: &'static str,
}

/// Readiness: what /healthz checks, and that the relay isn't stopping. A
/// body a person can read, and still nothing about its users, machines or
/// release.
async fn readyz(State(state): State<AppState>) -> (StatusCode, Json<Readiness>) {
    if SHUTTING_DOWN.load(Ordering::Relaxed) {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(Readiness { status: "stopping" }));
    }
    match state.db.call(|conn| conn.query_row("SELECT 1", [], |_| Ok(()))).await {
        Ok(()) => (StatusCode::OK, Json(Readiness { status: "ok" })),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, Json(Readiness { status: "unavailable" })),
    }
}

#[derive(Serialize)]
struct VersionInfo {
    /// What dashboards and machines speak. A dashboard compares it with its
    /// own and says plainly which side needs updating.
    protocol: u32,
    /// It serves the dashboard: the website then has a link to it.
    dashboard: bool,
}

/// Public, so a dashboard can check it before anyone signs in. The release
/// itself isn't given out: an exact version on a public page helps nobody
/// but someone looking for a known bug.
async fn version(dashboard: bool) -> Json<VersionInfo> {
    Json(VersionInfo { protocol: protocol::PROTOCOL_VERSION, dashboard })
}

/// CORS for the allowed origins: bearer tokens only, never cookies, so
/// credentials stay off.
fn cors_layer(origins: &AllowedOrigins) -> CorsLayer {
    let origins: Vec<HeaderValue> = origins.list().iter().filter_map(|origin| origin.parse().ok()).collect();
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
        .expose_headers([HeaderName::from_static(auth::SESSION_TOKEN_HEADER)])
        .max_age(Duration::from_secs(60 * 60))
}

/// The commands there are without the Unix socket (crate::terminal).
#[cfg(not(unix))]
const USAGE: &str = "\
hawk-relay                      run the relay

  clear-networks <email>        lift an account's limits on where it can be used from
  --version                     the version
  healthcheck                   exit 0 if the relay answers, 1 if not

Managing a running relay from its terminal (status, users, invite and the rest) isn't
available on this system: use the dashboard's Admin tab.";

#[tokio::main]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        // As it reads: some have several lines.
        Err(error) => {
            eprintln!("Error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    // The commands first: what they print is for whoever asked, without
    // the relay's log around it.
    #[cfg(unix)]
    {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        if matches!(arguments.first().map(String::as_str), Some("help" | "--help" | "-h")) {
            println!("{}", terminal::USAGE);
            return Ok(());
        }
        if let Some(code) = terminal::run(&arguments, &db_path_from_env()) {
            std::process::exit(code);
        }
    }
    logs::init(logs::Format::parse(std::env::var("HAWK_LOG_FORMAT").ok().as_deref())?);
    let _ = rustls::crypto::ring::default_provider().install_default();

    match std::env::args().nth(1).as_deref() {
        #[cfg(not(unix))]
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            return Ok(());
        }
        Some("--version") => {
            println!("hawk-relay {} (protocol {})", env!("CARGO_PKG_VERSION"), protocol::PROTOCOL_VERSION);
            return Ok(());
        }
        Some("healthcheck") => {
            let config = Config::from_env()?;
            let pin = match &config.acme {
                Some(acme) => acme.pin().map(Some),
                None => load_tls(&config).map(|tls| tls.map(|(_, pin)| pin)),
            };
            if let Err(error) = pin.and_then(|pin| healthcheck::check(config.addr, pin)) {
                eprintln!("unhealthy: {error}");
                std::process::exit(1);
            }
            return Ok(());
        }
        // For hawk-setup, before it stops the relay that's running.
        Some("check-dns-file") => {
            let file = std::env::args_os().nth(2).ok_or("which file?")?;
            println!("{}", dns::Settings::read(std::path::Path::new(&file))?.name());
            return Ok(());
        }
        Some("clear-networks") => {
            let email = std::env::args().nth(2);
            println!("{}", account_networks::clear_from_terminal(&db_path_for_commands(), email.as_deref()).await?);
            return Ok(());
        }
        // Not a relay started by a typo.
        Some(other) => {
            eprintln!("unknown command {other:?}: see hawk-relay --help");
            std::process::exit(2);
        }
        None => {}
    }
    info!(version = env!("CARGO_PKG_VERSION"), protocol = protocol::PROTOCOL_VERSION, "hawk relay starting");

    let config = Config::from_env()?;
    if !config.allowed_origins.is_empty() {
        info!(origins = ?config.allowed_origins.list(), "dashboards on these origins may sign in with bearer tokens");
    }
    if !config.trusted_proxies.is_empty() {
        info!(
            networks = config.trusted_proxies.len(),
            hops = config.trusted_proxies.hops(),
            "client addresses come from X-Forwarded-For when a trusted proxy sends it"
        );
    }
    let certificates = match &config.acme {
        Some(acme) => Some(Arc::new(acme::Certificates::open(acme.clone(), Some(&config.tls_key))?)),
        None => None,
    };
    let served = match &certificates {
        Some(certificates) => Some((certificates.server_config(), certificates.pin().to_owned())),
        None => load_tls(&config)?,
    };
    let (tls, relay_pin) = match served {
        Some((tls, pin)) => {
            info!(pin = %pin, "relay certificate pin (machines check this; see install-agent.ps1 -RelayPin)");
            (Some(tls), Some(pin))
        }
        None => (None, None),
    };
    let db = Db::open(&config.db_path)?;
    info!("database at {}", config.db_path.display());

    let settings = Settings::load(&db, |name| std::env::var(name).ok()).await?;
    let limits = limits::Limits::default();
    limits.load(&db).await.map_err(|error| error.to_string())?;
    let access = &settings.now().access;
    if !access.is_empty() {
        info!(
            denied = access.denied(),
            dashboard_allowed = access.allowed(),
            "address lists are on (networks in each; 0 allowed means anyone not denied)"
        );
    }
    let secret_key = SecretKey::load_or_create(&config.secret_key_path)?;

    let scheme = if tls.is_some() { "https" } else { "http" };
    let base_url = config.public_url.clone().unwrap_or_else(|| format!("{scheme}://{}", config.addr));
    bootstrap_admin(&db, &base_url).await?;
    let mailer = Mailer::from_env(&base_url)?;
    if mailer.is_some() && config.public_url.is_none() {
        warn!("PUBLIC_URL is not set: links in emails point at {base_url}");
    }
    let host = base_url.split_once("://").map_or(base_url.as_str(), |(_, host)| host);
    let passkey_config = PasskeyConfig::parse(
        &base_url,
        &config.allowed_origins,
        config.webauthn_rp_id.as_deref(),
        config.webauthn_origins.as_deref(),
    )?;
    match &passkey_config {
        Some(passkeys) => {
            let origins: Vec<&str> = passkeys.origins.iter().map(|origin| origin.as_str()).collect();
            info!(rp_id = %passkeys.rp_id, ?origins, "passkeys are on");
        }
        None => {
            info!(
                "passkeys are off: the relay's address has no domain name (set PUBLIC_URL), or HAWK_WEBAUTHN_RP_ID=off"
            );
            let registered = db.call(db::count_passkeys).await.map_err(|error| error.to_string())?;
            if registered > 0 {
                warn!(
                    registered,
                    "passkeys are off, but accounts have passkeys registered: those can't be used until they're \
                     back on under the same RP ID, and an account whose only factors are passkeys has to sign in \
                     with a recovery code (or have its second factor reset by an admin)"
                );
            }
        }
    }
    let passkeys = Passkeys::new(passkey_config.as_ref());

    let (view_ended, view_ended_rx) = mpsc::unbounded_channel();
    let (audit, audit_rx) = AuditLog::new(audit::QUEUE_LEN);
    let audit = Arc::new(audit);
    let audit_writer = audit::spawn_writer(&audit, db.clone(), audit_rx);
    let state = AppState {
        registry: Arc::new(Registry::new(view_ended, audit.clone())),
        db,
        limiter: Arc::new(LoginLimiter::default()),
        // The TLS may be a proxy's.
        secure_cookies: tls.is_some() || base_url.starts_with("https://"),
        relay_pin,
        shares_changed: Arc::new(Notify::new()),
        mfa_limiter: Arc::new(AccountLimiter::default()),
        mfa_tickets: Arc::new(LoginTickets::default()),
        secret_key: Arc::new(secret_key),
        totp_issuer: format!("Hawk ({host})").into(),
        mailer: mailer.map(Arc::new),
        allowed_origins: Arc::new(config.allowed_origins.clone()),
        audit,
        passkeys: Arc::new(passkeys),
        account_refusals: Arc::default(),
        alerts: Arc::new(machine_alerts::Teller::from_env()?),
        fleets: fleets::Fleets::default(),
        door: Arc::default(),
        limits: Arc::new(limits),
        settings: Arc::new(settings),
    };
    spawn_cleanup(state.clone());
    machines::spawn_share_clock(state.clone());
    machine_alerts::spawn_offline_watch(state.clone());
    machines::spawn_single_view_watch(state.clone(), view_ended_rx);
    match &config.backup_dir {
        Some(dir) => {
            info!(dir = %dir.display(), "scheduled backups are on");
            backup::spawn(dir.clone(), config.db_path.clone(), state.settings.watch());
        }
        None => info!("scheduled backups are off (set HAWK_BACKUP_DIR)"),
    }

    #[cfg(unix)]
    if let Some(path) = terminal::socket_path(std::env::var("HAWK_ADMIN_SOCKET").ok().as_deref(), &config.db_path) {
        let relay = terminal::Relay {
            state: state.clone(),
            base_url: base_url.clone(),
            started_at: auth::now(),
            certificate: match &certificates {
                Some(certificates) => terminal::Certificate::Automatic(Arc::clone(certificates)),
                None => terminal::Certificate::File(cert_expires_at(&config.tls_cert)),
            },
            db_path: config.db_path.clone(),
            backup_dir: config.backup_dir.clone(),
        };
        terminal::spawn(relay, &path);
    }

    // Told to stop, every listener stops taking connections and drains.
    let (stop, stopping) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = stop.send(true);
    });
    let metrics_config = Arc::new(config.metrics.clone());
    if let Some(addr) = metrics_config.addr {
        if !addr.ip().is_loopback() && !metrics_config.has_token() {
            warn!(%addr, "metrics are served beyond this host without HAWK_METRICS_TOKEN");
        }
        let listener =
            tokio::net::TcpListener::bind(addr).await.map_err(|error| format!("HAWK_METRICS_ADDR {addr}: {error}"))?;
        info!("metrics at http://{addr}/metrics");
        let metrics_app = Router::new().route("/metrics", metrics_route(&metrics_config)).with_state(state.clone());
        let stop = stopped(stopping.clone());
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, metrics_app).with_graceful_shutdown(stop).await {
                error!(%error, "the metrics listener failed");
            }
        });
    } else if metrics_config.enabled() {
        info!("metrics at /metrics, for requests with HAWK_METRICS_TOKEN as a bearer token");
    }

    let frontend = frontend::Frontend::new(config.frontend, &config.frontend_dist, &config.website_dist);
    let has_dashboard = frontend.has_dashboard();
    let cors = cors_layer(&config.allowed_origins);
    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/api/version", get(move || version(has_dashboard)))
        .route("/api/recommended", get(settings::recommended))
        .route("/api/session", get(api::session))
        .route("/api/login", post(api::login))
        .route("/api/login/params", post(api::login_params))
        .route("/api/login/mfa", post(api::login_mfa))
        .route("/api/login/mfa/passkey", post(passkeys::login_start))
        .route("/api/logout", post(api::logout))
        .route("/api/joining", get(joining::get))
        .route("/api/signup", post(api::signup))
        .route("/api/invites/{token}", get(api::invite_info))
        .route("/api/account/password", post(api::change_password))
        .route("/api/account/key", get(api::account_key))
        .route("/api/account/upgrade", post(api::upgrade_account))
        .route("/api/account/verify-email", post(api::verify_email))
        .route("/api/account/verify-email/resend", post(api::resend_verification))
        .route("/api/account/step-up", post(mfa::step_up))
        .route("/api/account/step-up/passkey", post(passkeys::step_up_start))
        .route("/api/account/networks", get(account_networks::get).put(account_networks::set))
        .route("/api/account/sign-in-alerts", get(sign_in_alerts::list).put(sign_in_alerts::set))
        .route("/api/account/sign-in-alerts/{id}", post(sign_in_alerts::answer))
        .route("/api/account/devices", get(trusted_devices::list).delete(trusted_devices::forget_all))
        .route("/api/account/devices/{id}", delete(trusted_devices::forget))
        .route("/api/account/mfa", get(mfa::list_factors))
        .route("/api/account/mfa/totp/setup", post(mfa::totp_setup))
        .route("/api/account/mfa/totp", post(mfa::add_totp))
        .route("/api/account/mfa/passkey/setup", post(passkeys::register_start))
        .route("/api/account/mfa/passkey", post(passkeys::register_finish))
        .route("/api/account/mfa/recovery-codes", post(mfa::regenerate_recovery_codes))
        .route("/api/account/mfa/{id}", delete(mfa::remove_factor))
        .route("/api/account/scripts", get(saved_scripts::list))
        .route("/api/account/scripts/{id}", put(saved_scripts::save).delete(saved_scripts::remove))
        .route("/api/account/results", get(script_results::list))
        .route("/api/account/results/{run}", delete(script_results::remove))
        .route("/api/account/results/{machine}/{run}", get(script_results::output))
        .route("/api/account/waiting", get(waiting_scripts::list))
        .route("/api/machines/{id}/waiting/{run}", put(waiting_scripts::leave).delete(waiting_scripts::remove))
        .route("/api/users/lookup", post(api::lookup_user_key))
        .route("/api/sessions", get(api::list_sessions))
        .route("/api/sessions/revoke-others", post(api::revoke_other_sessions))
        .route("/api/sessions/{id}", delete(api::revoke_session))
        .route("/api/audit", get(audit::list))
        .route("/api/admin/audit", get(audit::admin_list))
        .route("/api/admin/machines", get(sight::list_machines))
        .route("/api/admin/users", get(api::list_users))
        .route("/api/admin/users/{id}/disabled", post(api::set_user_disabled))
        .route("/api/admin/users/{id}/reset-mfa", post(mfa::admin_reset))
        .route("/api/admin/users/{id}/networks", delete(account_networks::admin_clear))
        .route("/api/admin/groups", get(relay_groups::list).post(relay_groups::create))
        .route("/api/admin/groups/{id}", put(relay_groups::update).delete(relay_groups::delete))
        .route("/api/admin/groups/{id}/people", post(relay_groups::add_person))
        .route("/api/admin/groups/{id}/people/{user}", delete(relay_groups::remove_person))
        .route("/api/admin/settings", get(settings::get).put(settings::set))
        .route("/api/admin/users/{id}/limits", get(limits::get).put(limits::set))
        .route("/api/admin/asking", get(joining::list))
        .route("/api/admin/asking/{id}", post(joining::approve).delete(joining::refuse))
        .route("/api/admin/invites", get(api::list_invites).post(api::create_invite))
        .route("/api/admin/invites/{id}", delete(api::delete_invite))
        .route("/api/fleets", get(fleets::list).post(fleets::create))
        .route("/api/fleets/{id}/changes", get(fleets::read).post(fleets::change))
        .route("/api/machines/enroll", post(machines::create_enrollment_code))
        .route("/api/machines/{id}", delete(machines::remove).patch(machines::rename))
        .route("/api/machines/{id}/tags", put(machines::tag))
        .route(
            "/api/machines/{id}/offline-alert",
            get(machine_alerts::offline_rule).put(machine_alerts::set_offline_rule),
        )
        .route("/api/alert-ways", get(machine_alerts::list).post(machine_alerts::add))
        .route("/api/alert-ways/{id}", delete(machine_alerts::remove))
        .route("/api/alert-ways/{id}/confirm", post(machine_alerts::confirm))
        .route("/api/alert-ways/{id}/test", post(machine_alerts::test))
        .route("/v1/ws", get(routes::device_socket))
        .route("/v1/alerts", get(phone_alerts::socket))
        .route("/v1/dashboard", get(routes::dashboard_socket));
    // On the relay's own port only when it has no listener of its own.
    if metrics_config.enabled() && metrics_config.addr.is_none() {
        router = router.route("/metrics", metrics_route(&metrics_config));
    }
    let app = frontend
        .serve(router)
        // Inside the metrics and CORS, so refusals are counted and a
        // dashboard on another origin can read why.
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(access::Gate::new(Arc::clone(&state.settings), Arc::clone(&state.audit))),
            access::enforce,
        ))
        .layer(axum::middleware::from_fn(metrics::track))
        .layer(cors)
        .layer(axum::middleware::from_fn(logs::track))
        // Outermost, so everything inside sees the client's address.
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(config.trusted_proxies.clone()),
            client_ip::resolve,
        ))
        .with_state(state.clone())
        .into_make_service_with_connect_info::<SocketAddr>();

    // Alongside the drain: once a request has become a WebSocket, the
    // server no longer waits for it, so the sockets are closed apart.
    let sockets = tokio::spawn(close_sockets(state.clone(), stopped(stopping.clone())));
    let served = match tls {
        Some(tls) => {
            info!("relay listening at https://{}", config.addr);
            if let Some(certificates) = certificates {
                certificates.spawn();
            }
            let tls = axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(tls));
            let handle = axum_server::Handle::new();
            let draining = handle.clone();
            let stop = stopped(stopping.clone());
            tokio::spawn(async move {
                stop.await;
                draining.graceful_shutdown(Some(DRAIN_GRACE));
            });
            axum_server::bind_rustls(config.addr, tls).handle(handle).serve(app).await.map_err(|error| error.to_string())
        }
        None => {
            warn!(
                "no TLS cert/key found: serving plain http/ws. Run relay/scripts/generate-dev-cert.sh for a local \
                 dev cert, or set HAWK_ACME=on or TLS_CERT_PATH/TLS_KEY_PATH. Never expose this beyond localhost without TLS."
            );
            info!("relay listening at http://{}", config.addr);
            let listener = tokio::net::TcpListener::bind(config.addr).await.map_err(|error| error.to_string())?;
            let serve = axum::serve(listener, app).with_graceful_shutdown(stopped(stopping.clone())).into_future();
            let stop = stopped(stopping.clone());
            tokio::select! {
                served = serve => served.map_err(|error| error.to_string()),
                () = async { stop.await; tokio::time::sleep(DRAIN_GRACE).await } => {
                    warn!("requests still running after {}s, closing them", DRAIN_GRACE.as_secs());
                    Ok(())
                }
            }
        }
    };
    served?;

    // Nothing new comes in now; what happened last goes in the log.
    let _ = sockets.await;
    if audit_writer.flush(AUDIT_FLUSH_GRACE).await {
        info!("relay stopped");
    } else {
        warn!(queued = state.audit.queued(), "relay stopped before the audit log was written out");
    }
    // Exits here rather than returning: dropping the runtime would wait,
    // without limit, for whatever still runs on the blocking pool (a
    // database call the flush gave up on, a backup's VACUUM INTO), and run
    // past the time the drain and flush are bounded to. A backup cut short
    // leaves only its temporary file, which the next one deletes.
    std::process::exit(0)
}

/// How long requests in flight get to finish once the relay is told to stop.
const DRAIN_GRACE: Duration = Duration::from_secs(5);
/// How long open sockets get to close after they're asked to (alongside
/// the drain).
const SOCKET_GRACE: Duration = Duration::from_secs(2);
/// How long the audit writer gets to write what's queued. With the drain,
/// within the 10 seconds Docker gives before it kills a container.
const AUDIT_FLUSH_GRACE: Duration = Duration::from_secs(3);

/// SIGTERM or SIGINT on Unix; Ctrl+C on Windows.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(terminate) => terminate,
            Err(error) => {
                error!(%error, "can't listen for SIGTERM, only SIGINT");
                let _ = tokio::signal::ctrl_c().await;
                info!("SIGINT: stopping");
                return;
            }
        };
        tokio::select! {
            _ = terminate.recv() => info!("SIGTERM: stopping"),
            _ = tokio::signal::ctrl_c() => info!("SIGINT: stopping"),
        }
    }
    #[cfg(not(unix))]
    {
        if let Err(error) = tokio::signal::ctrl_c().await {
            error!(%error, "can't listen for Ctrl+C");
            std::future::pending::<()>().await;
        }
        info!("Ctrl+C: stopping");
    }
}

/// Resolves once the relay is told to stop.
async fn stopped(mut stopping: watch::Receiver<bool>) {
    let _ = stopping.wait_for(|stop| *stop).await;
}

/// Once told to stop: says so on /readyz, asks every machine and dashboard
/// socket to close as going away, and gives them a moment to. Those that
/// don't are forgotten, which ends their views in the audit log.
async fn close_sockets(state: AppState, stop: impl Future<Output = ()>) {
    stop.await;
    SHUTTING_DOWN.store(true, Ordering::Relaxed);
    state.registry.close_all();
    let deadline = tokio::time::Instant::now() + SOCKET_GRACE;
    while !state.registry.is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    state.registry.drop_all();
}

/// `GET /metrics`, behind the token if there is one.
fn metrics_route(config: &Arc<MetricsConfig>) -> axum::routing::MethodRouter<AppState> {
    let config = Arc::clone(config);
    get(move |state: State<AppState>, headers: HeaderMap| metrics::serve(state, Arc::clone(&config), headers))
}
