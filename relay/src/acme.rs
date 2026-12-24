//! The relay's own certificate from Let's Encrypt (`HAWK_ACME=on`), or from
//! another authority that speaks ACME (RFC 8555).
//!
//! The authority checks the name over the port the relay already serves
//! (TLS-ALPN-01, RFC 8737): it connects to port 443 asking for the protocol
//! `acme-tls/1`, and is shown a certificate only this relay could have made.
//! No port 80, and no other program. Or, for a relay it can't reach, through
//! a record in the domain's DNS ([`crate::dns`], `HAWK_ACME_DNS`).
//!
//! Machines pin the key, so there's one, made once (or taken over from the
//! certificate files used before) and kept through every renewal. Until the
//! first certificate comes, the relay serves a self-signed one with that same
//! key: pinned machines can connect at once.
//!
//! `acme/` beside the database holds the key, the certificate and the
//! account.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt, NewAccount, NewOrder,
    OrderStatus, RetryPolicy,
};
use rcgen::{CertificateParams, CustomExtension, DnType, KeyPair, PublicKeyData};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tracing::{error, info, warn};

use crate::{auth, dns};

/// What a validating authority asks for instead of HTTP.
const ACME_PROTOCOL: &[u8] = b"acme-tls/1";
/// One attempt, from the account to the certificate.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// With a DNS record, there's also the wait until it's published.
const DNS_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(10 * 60 + dns::lookup::PATIENCE.as_secs());
/// After each failure in a row. Let's Encrypt allows five failed checks of a
/// name an hour; the first hour has four.
const RETRY_AFTER: [Duration; 6] = [
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(40 * 60),
    Duration::from_secs(2 * 3600),
    Duration::from_secs(6 * 3600),
    Duration::from_secs(12 * 3600),
];
/// How long to sleep at most: the clock may be set, or the server suspended.
const LOOK_AGAIN: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcmeConfig {
    pub domain: String,
    pub email: Option<String>,
    /// The authority's directory URL.
    pub directory: String,
    /// What to trust for the authority's own certificate, instead of the
    /// system's: for one inside a company.
    pub ca_file: Option<PathBuf>,
    /// To prove the name is ours in its DNS rather than on port 443.
    pub dns: Option<dns::Settings>,
    pub folder: PathBuf,
}

impl AcmeConfig {
    /// From `HAWK_ACME` and the rest. None when it's off.
    pub fn parse(
        on: Option<&str>,
        email: Option<&str>,
        directory: Option<&str>,
        ca_file: Option<PathBuf>,
        dns: Option<&Path>,
        public_url: Option<&str>,
        folder: PathBuf,
    ) -> Result<Option<Self>, String> {
        match on.map(str::trim) {
            None | Some("" | "off") => return Ok(None),
            Some("on") => {}
            Some(other) => return Err(format!("HAWK_ACME is on or off, not {other:?}")),
        }
        let url = public_url.ok_or("HAWK_ACME needs PUBLIC_URL: the certificate is for the name in it")?;
        let url = url::Url::parse(url).map_err(|error| format!("PUBLIC_URL {url:?}: {error}"))?;
        let domain = match url.host() {
            Some(url::Host::Domain(domain)) if domain.contains('.') => domain.trim_end_matches('.').to_owned(),
            _ => return Err("HAWK_ACME needs a public name in PUBLIC_URL, like https://relay.example.com".into()),
        };
        let dns = dns.filter(|path| !path.as_os_str().is_empty()).map(dns::Settings::read).transpose()?;
        if url.scheme() != "https" {
            return Err("HAWK_ACME needs an https PUBLIC_URL".into());
        }
        if dns.is_none() && url.port_or_known_default() != Some(443) {
            return Err("HAWK_ACME needs a PUBLIC_URL without a port: the name is checked on port 443. With \
                        HAWK_ACME_DNS it's checked through its DNS instead"
                .into());
        }
        let email = email.map(str::trim).filter(|email| !email.is_empty());
        if email.is_some_and(|email| !email.contains('@') || email.contains(char::is_whitespace)) {
            return Err("HAWK_ACME_EMAIL isn't an email address".into());
        }
        let directory = match directory.map(str::trim) {
            None | Some("") => LetsEncrypt::Production.url().to_owned(),
            Some("staging") => LetsEncrypt::Staging.url().to_owned(),
            Some(url) if url.starts_with("https://") => url.to_owned(),
            Some(_) => return Err("HAWK_ACME_DIRECTORY is an https address, or staging".into()),
        };
        Ok(Some(Self { domain, email: email.map(str::to_owned), directory, ca_file, dns, folder }))
    }

    fn key_path(&self) -> PathBuf {
        self.folder.join("key.pem")
    }
    fn cert_path(&self) -> PathBuf {
        self.folder.join("cert.pem")
    }
    fn account_path(&self) -> PathBuf {
        self.folder.join("account.json")
    }
    /// For the scripts of a DNS provider, while they're needed.
    fn scratch_path(&self) -> PathBuf {
        self.folder.join("scratch")
    }

    fn how(&self) -> &'static str {
        if self.dns.is_some() { "through its DNS" } else { "over port 443" }
    }

    /// The pin of the key this relay serves with, for the health check, a
    /// process of its own.
    pub fn pin(&self) -> Result<String, String> {
        Ok(pin_of(&read_key(&self.key_path())?))
    }
}

/// How it's going, for `hawk-relay status`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// None while there's only the self-signed one.
    pub expires_at: Option<i64>,
    pub error: Option<String>,
    pub next_try: Option<i64>,
}

/// The certificate being served, replaced while the relay runs.
pub struct Certificates {
    config: AcmeConfig,
    key: KeyPair,
    pin: String,
    serving: RwLock<Arc<CertifiedKey>>,
    /// Shown to the authority, while it's checking.
    challenge: RwLock<Option<Arc<CertifiedKey>>>,
    /// In the domain's DNS, while it's checking.
    record: Mutex<Option<dns::Record>>,
    progress: Mutex<Progress>,
    /// When to renew, unix time. None: now.
    renew_at: Mutex<Option<i64>>,
}

impl std::fmt::Debug for Certificates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Certificates").field("domain", &self.config.domain).finish_non_exhaustive()
    }
}

impl ResolvesServerCert for Certificates {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let checking = hello.alpn().is_some_and(|mut protocols| protocols.any(|protocol| protocol == ACME_PROTOCOL));
        self.pick(checking)
    }
}

/// A lock whose holder panicked still has a whole value in it.
macro_rules! locked {
    ($lock:expr) => {
        $lock.unwrap_or_else(PoisonError::into_inner)
    };
}

impl Certificates {
    /// Opens the folder, making the key if there's none. `before` is the key
    /// file the relay used until now, whose pin machines may have.
    pub fn open(config: AcmeConfig, before: Option<&Path>) -> Result<Self, String> {
        make_folder(&config.folder)?;
        // From an attempt that was cut short: scripts note keys there.
        let _ = std::fs::remove_dir_all(config.scratch_path());
        let key_path = config.key_path();
        let key = if key_path.exists() {
            read_key(&key_path)?
        } else {
            let key = match before.filter(|path| path.exists()) {
                Some(path) => {
                    info!(from = %path.display(), "keeping the TLS key used until now, which machines may have pinned");
                    read_key(path)?
                }
                None => KeyPair::generate().map_err(|error| format!("making a TLS key: {error}"))?,
            };
            write_private(&key_path, key.serialize_pem().as_bytes())?;
            key
        };
        let stored = std::fs::read(config.cert_path())
            .ok()
            // One from another authority, such as staging, isn't what's wanted.
            .filter(|_| read_account(&config).is_some())
            .and_then(|pem| match Issued::read(&pem, &key, &config.domain) {
                Ok(issued) => Some(issued),
                Err(error) => {
                    info!(%error, "the stored certificate can't be used, getting another");
                    None
                }
            });
        let (serving, expires_at, renew_at) = match stored {
            Some(issued) => (issued.certified, Some(issued.expires_at), Some(issued.renew_at)),
            None => (self_signed(&key, &config.domain)?, None, None),
        };
        Ok(Self {
            pin: pin_of(&key),
            config,
            key,
            serving: RwLock::new(serving),
            challenge: RwLock::new(None),
            record: Mutex::new(None),
            progress: Mutex::new(Progress { expires_at, ..Progress::default() }),
            renew_at: Mutex::new(renew_at),
        })
    }

    pub fn pin(&self) -> &str {
        &self.pin
    }

    pub fn progress(&self) -> Progress {
        locked!(self.progress.lock()).clone()
    }

    pub fn server_config(self: &Arc<Self>) -> rustls::ServerConfig {
        let mut server = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_cert_resolver(Arc::clone(self) as Arc<dyn ResolvesServerCert>);
        server.alpn_protocols = vec![b"http/1.1".to_vec(), ACME_PROTOCOL.to_vec()];
        server
    }

    fn pick(&self, checking: bool) -> Option<Arc<CertifiedKey>> {
        if checking { locked!(self.challenge.read()).clone() } else { Some(locked!(self.serving.read()).clone()) }
    }

    /// Gets the first certificate and every next one, for as long as the
    /// relay runs.
    pub fn spawn(self: Arc<Self>) {
        tokio::spawn(async move {
            let mut failures = 0;
            loop {
                let renew_at = *locked!(self.renew_at.lock());
                if let Some(wait) = until(renew_at, auth::now()) {
                    tokio::time::sleep(wait.min(LOOK_AGAIN)).await;
                    continue;
                }
                info!(domain = %self.config.domain, authority = %self.config.directory, "asking for a certificate");
                let timeout = if self.config.dns.is_some() { DNS_ATTEMPT_TIMEOUT } else { ATTEMPT_TIMEOUT };
                let attempt = tokio::time::timeout(timeout, self.obtain()).await;
                *locked!(self.challenge.write()) = None;
                self.remove_record().await;
                let result = attempt.unwrap_or_else(|_| Err("the authority took too long".into()));
                let Err(error) = result else {
                    failures = 0;
                    continue;
                };
                let wait = RETRY_AFTER[failures.min(RETRY_AFTER.len() - 1)];
                failures += 1;
                let mut progress = locked!(self.progress.lock()).clone();
                error!(%error, retry_minutes = wait.as_secs() / 60, "no certificate");
                if progress.expires_at.is_none() {
                    warn!("serving a self-signed certificate until there's one");
                }
                progress.error = Some(error);
                progress.next_try = Some(auth::now() + wait.as_secs() as i64);
                *locked!(self.progress.lock()) = progress;
                tokio::time::sleep(wait).await;
            }
        });
    }

    async fn obtain(&self) -> Result<(), String> {
        let names = [Identifier::Dns(self.config.domain.clone())];
        let wanted = NewOrder::new(&names);
        let mut order = match self.account().await?.new_order(&wanted).await {
            Err(instant_acme::Error::Api(problem))
                if problem.r#type.as_deref().is_some_and(|kind| kind.ends_with(":accountDoesNotExist")) =>
            {
                warn!("the authority no longer knows this relay's account, making another");
                let _ = std::fs::remove_file(self.config.account_path());
                self.account().await?.new_order(&wanted).await
            }
            order => order,
        }
        .map_err(|error| format!("the authority refused the order: {error}"))?;

        let mut authorizations = order.authorizations();
        while let Some(authorization) = authorizations.next().await {
            let mut authorization = authorization.map_err(|error| error.to_string())?;
            if authorization.status == AuthorizationStatus::Valid {
                continue;
            }
            let kind = if self.config.dns.is_some() { ChallengeType::Dns01 } else { ChallengeType::TlsAlpn01 };
            let mut challenge = authorization
                .challenge(kind)
                .ok_or_else(|| format!("the authority doesn't check names {}", self.config.how()))?;
            let proof = challenge.key_authorization();
            match &self.config.dns {
                Some(dns) => self.publish(dns, &proof.dns_value()).await?,
                None => {
                    let certificate = challenge_certificate(&self.config.domain, proof.digest().as_ref())?;
                    *locked!(self.challenge.write()) = Some(certificate);
                }
            }
            challenge.set_ready().await.map_err(|error| error.to_string())?;
        }

        let patience = RetryPolicy::new().timeout(Duration::from_secs(90));
        match order.poll_ready(&patience).await {
            Ok(OrderStatus::Ready | OrderStatus::Valid) => {}
            Ok(_) | Err(instant_acme::Error::Api(_)) => return Err(why_refused(&mut order, &self.config).await),
            Err(error) => return Err(error.to_string()),
        }

        let mut params =
            CertificateParams::new(vec![self.config.domain.clone()]).map_err(|error| error.to_string())?;
        params.distinguished_name = rcgen::DistinguishedName::new();
        let request = params.serialize_request(&self.key).map_err(|error| error.to_string())?;
        order.finalize_csr(request.der()).await.map_err(|error| format!("the authority refused: {error}"))?;
        let pem = order.poll_certificate(&patience).await.map_err(|error| error.to_string())?;

        let issued = Issued::read(pem.as_bytes(), &self.key, &self.config.domain)?;
        write_private(&self.config.cert_path(), pem.as_bytes())?;
        *locked!(self.serving.write()) = issued.certified;
        *locked!(self.renew_at.lock()) = Some(issued.renew_at);
        *locked!(self.progress.lock()) =
            Progress { expires_at: Some(issued.expires_at), error: None, next_try: None };
        let days = (issued.expires_at - auth::now()) / (24 * 3600);
        info!(domain = %self.config.domain, days, "there's a new certificate, with the same key");
        Ok(())
    }

    /// Puts the proof in the domain's DNS, and waits until it's there for
    /// everyone.
    async fn publish(&self, dns: &dns::Settings, proof: &str) -> Result<(), String> {
        let name = format!("_acme-challenge.{}", self.config.domain);
        let scratch = self.config.scratch_path();
        make_folder(&scratch)?;
        info!(name, provider = dns.name(), "adding a DNS record");
        let record = dns.add(&name, proof, &scratch).await?;
        *locked!(self.record.lock()) = Some(record);
        dns::lookup::wait_until_seen(&name, proof).await;
        Ok(())
    }

    /// However the attempt ended. One left behind does no harm.
    async fn remove_record(&self) {
        let Some(dns) = &self.config.dns else { return };
        let record = locked!(self.record.lock()).take();
        if let Some(record) = record
            && let Err(error) = dns.remove(&record, &self.config.scratch_path()).await
        {
            warn!(name = record.name, %error, "the DNS record couldn't be removed, it can be deleted by hand");
        }
        let _ = std::fs::remove_dir_all(self.config.scratch_path());
    }

    async fn account(&self) -> Result<Account, String> {
        let builder = || match &self.config.ca_file {
            Some(path) => {
                Account::builder_with_root(path).map_err(|error| format!("HAWK_ACME_CA_FILE {}: {error}", path.display()))
            }
            None => Account::builder().map_err(|error| error.to_string()),
        };
        let unreachable = |error| format!("{}: {}", self.config.directory, with_causes(&error));
        if let Some(credentials) = read_account(&self.config) {
            return builder()?.from_credentials(credentials).await.map_err(unreachable);
        }
        let contact = self.config.email.as_ref().map(|email| format!("mailto:{email}"));
        let contact: Vec<&str> = contact.iter().map(String::as_str).collect();
        let new = NewAccount { contact: &contact, terms_of_service_agreed: true, only_return_existing: false };
        let (account, credentials) =
            builder()?.create(&new, self.config.directory.clone(), None).await.map_err(unreachable)?;
        let json = serde_json::to_vec_pretty(&credentials).map_err(|error| error.to_string())?;
        write_private(&self.config.account_path(), &json)?;
        Ok(account)
    }
}

/// "HTTP request failure" says little; what's under it says "connection
/// refused".
pub fn with_causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        let next_text = next.to_string();
        if !text.contains(&next_text) {
            text += &format!(": {next_text}");
        }
        cause = next.source();
    }
    text
}

/// What the authority found when it checked the name.
async fn why_refused(order: &mut instant_acme::Order, config: &AcmeConfig) -> String {
    let (domain, how) = (&config.domain, config.how());
    let mut authorizations = order.authorizations();
    while let Some(authorization) = authorizations.next().await {
        let Ok(mut authorization) = authorization else { continue };
        let Ok(state) = authorization.refresh().await else { continue };
        if let Some(problem) = state.challenges.iter().find_map(|challenge| challenge.error.as_ref()) {
            let detail = problem.detail.as_deref().unwrap_or("no reason given");
            return format!("{domain} couldn't be checked {how}: {detail}");
        }
    }
    format!("{domain} couldn't be checked {how}")
}

/// How long until `at`; None when it's past or unset.
fn until(at: Option<i64>, now: i64) -> Option<Duration> {
    at.and_then(|at| u64::try_from(at - now).ok()).filter(|left| *left > 0).map(Duration::from_secs)
}

/// A certificate, checked to be one this relay can serve.
struct Issued {
    certified: Arc<CertifiedKey>,
    expires_at: i64,
    /// With a third of its time left, as Let's Encrypt advises.
    renew_at: i64,
}

impl Issued {
    fn read(pem: &[u8], key: &KeyPair, domain: &str) -> Result<Self, String> {
        let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(pem)
            .collect::<Result<_, _>>()
            .map_err(|error| format!("the certificate can't be read: {error}"))?;
        let first = chain.first().ok_or("there's no certificate in it")?;
        let (_, parsed) =
            x509_parser::parse_x509_certificate(first).map_err(|error| format!("the certificate can't be read: {error}"))?;
        let (from, to) = (parsed.validity().not_before.timestamp(), parsed.validity().not_after.timestamp());
        let name = ServerName::try_from(domain).map_err(|error| error.to_string())?;
        webpki::EndEntityCert::try_from(first)
            .and_then(|cert| cert.verify_is_valid_for_subject_name(&name))
            .map_err(|_| format!("the certificate isn't for {domain}"))?;
        // Refuses a certificate for another key.
        Ok(Self { certified: certified(chain, key)?, expires_at: to, renew_at: from + (to - from) / 3 * 2 })
    }
}

fn certified(chain: Vec<CertificateDer<'static>>, key: &KeyPair) -> Result<Arc<CertifiedKey>, String> {
    let key = PrivateKeyDer::try_from(key.serialize_der()).map_err(str::to_owned)?;
    let provider = rustls::crypto::ring::default_provider();
    CertifiedKey::from_der(chain, key, &provider).map(Arc::new).map_err(|error| format!("TLS certificate: {error}"))
}

fn self_signed(key: &KeyPair, domain: &str) -> Result<Arc<CertifiedKey>, String> {
    let mut params = CertificateParams::new(vec![domain.to_owned()]).map_err(|error| error.to_string())?;
    params.distinguished_name.push(DnType::CommonName, domain);
    let cert = params.self_signed(key).map_err(|error| error.to_string())?;
    certified(vec![cert.der().clone()], key)
}

/// What proves to the authority that this server is the name's: RFC 8737,
/// with a key of its own.
fn challenge_certificate(domain: &str, digest: &[u8]) -> Result<Arc<CertifiedKey>, String> {
    let key = KeyPair::generate().map_err(|error| error.to_string())?;
    let mut params = CertificateParams::new(vec![domain.to_owned()]).map_err(|error| error.to_string())?;
    params.custom_extensions = vec![CustomExtension::new_acme_identifier(digest)];
    let cert = params.self_signed(&key).map_err(|error| error.to_string())?;
    // Not `certified`: its check of the key refuses a certificate with a
    // critical extension it doesn't know, which is what makes this one.
    let key = PrivateKeyDer::try_from(key.serialize_der()).map_err(str::to_owned)?;
    let key = rustls::crypto::ring::sign::any_supported_type(&key).map_err(|error| error.to_string())?;
    Ok(Arc::new(CertifiedKey::new(vec![cert.der().clone()], key)))
}

fn pin_of(key: &KeyPair) -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(key.subject_public_key_info()))
}

fn read_key(path: &Path) -> Result<KeyPair, String> {
    let der = PrivateKeyDer::from_pem_file(path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    key_pair(&der).ok_or_else(|| format!("{}: a certificate can't be asked for with this kind of key", path.display()))
}

/// The key, from any of the ways a file may hold it. The older two, for RSA
/// and elliptic curves, go in the newer one's envelope: rcgen reads no other.
fn key_pair(der: &PrivateKeyDer<'_>) -> Option<KeyPair> {
    const RSA: &[u8] = &[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00];
    const P256: &[u8] =
        &[0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
    const P384: &[u8] =
        &[0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22];
    let read = |pkcs8: Vec<u8>| KeyPair::try_from(pkcs8).ok();
    match der {
        PrivateKeyDer::Pkcs8(key) => read(key.secret_pkcs8_der().to_vec()),
        PrivateKeyDer::Pkcs1(key) => read(pkcs8(RSA, key.secret_pkcs1_der())),
        PrivateKeyDer::Sec1(key) => {
            [P256, P384].into_iter().find_map(|curve| read(pkcs8(curve, key.secret_sec1_der())))
        }
        _ => None,
    }
}

/// RFC 5208: version 0, the algorithm, the key.
fn pkcs8(algorithm: &[u8], key: &[u8]) -> Vec<u8> {
    let item = |tag: u8, contents: &[u8]| {
        let length = contents.len().to_be_bytes();
        let length = &length[length.iter().take_while(|byte| **byte == 0).count()..];
        let mut out = vec![tag];
        if contents.len() >= 0x80 {
            out.push(0x80 | length.len() as u8);
        }
        out.extend(length);
        out.extend(contents);
        out
    };
    item(0x30, &[&[2, 1, 0][..], &item(0x30, algorithm), &item(0x04, key)].concat())
}

/// The account, if it's with the authority that's configured.
fn read_account(config: &AcmeConfig) -> Option<AccountCredentials> {
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(config.account_path()).ok()?).ok()?;
    if json.get("directory")?.as_str()? != config.directory {
        return None;
    }
    serde_json::from_value(json).ok()
}

fn make_folder(folder: &Path) -> Result<(), String> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder).map_err(|error| format!("{}: {error}", folder.display()))
}

/// Whole or not at all, and only for the relay's own user.
fn write_private(path: &Path, contents: &[u8]) -> Result<(), String> {
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let write = || {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&new)?;
        file.write_all(contents)?;
        file.sync_all()?;
        std::fs::rename(&new, path)
    };
    write().map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 3600;

    fn parse(on: &str, url: Option<&str>) -> Result<Option<AcmeConfig>, String> {
        AcmeConfig::parse(Some(on), None, None, None, None, url, "/nowhere".into())
    }

    /// A folder of its own, gone when dropped.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hawk-acme-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn config(&self) -> AcmeConfig {
            AcmeConfig { folder: self.0.join("acme"), ..parse("on", Some("https://relay.example.com")).unwrap().unwrap() }
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A certificate as an authority would give, valid from `from` to `to`
    /// days from now.
    fn issue(key: &KeyPair, name: &str, from: i64, to: i64) -> String {
        let mut params = CertificateParams::new(vec![name.to_owned()]).unwrap();
        let at = |days: i64| time::OffsetDateTime::from_unix_timestamp(auth::now() + days * DAY).unwrap();
        (params.not_before, params.not_after) = (at(from), at(to));
        params.self_signed(key).unwrap().pem()
    }

    fn write_account(config: &AcmeConfig, directory: &str) {
        let key = KeyPair::generate().unwrap();
        use base64::Engine;
        let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.serialize_der());
        let json = serde_json::json!({ "id": "https://ca/acct/1", "key_pkcs8": key, "directory": directory });
        write_private(&config.account_path(), json.to_string().as_bytes()).unwrap();
    }

    #[test]
    fn reads_the_settings() {
        let config = parse("on", Some("https://Relay.Example.com")).unwrap().unwrap();
        assert_eq!(config.domain, "relay.example.com");
        assert_eq!(config.directory, "https://acme-v02.api.letsencrypt.org/directory");
        assert_eq!(parse("off", None), Ok(None));
        assert_eq!(parse("", None), Ok(None));
        for (on, url) in [
            ("yes", Some("https://relay.example.com")),
            ("on", None),
            ("on", Some("http://relay.example.com")),
            ("on", Some("https://relay.example.com:8443")),
            ("on", Some("https://192.0.2.1")),
            ("on", Some("https://localhost")),
        ] {
            assert!(parse(on, url).is_err(), "{on} {url:?}");
        }
        let with = |email, directory| {
            AcmeConfig::parse(Some("on"), email, directory, None, None, Some("https://relay.example.com"), "/n".into())
        };
        assert!(with(Some("you"), None).is_err());
        assert!(with(None, Some("http://ca")).is_err());
        assert!(with(None, Some("staging")).unwrap().unwrap().directory.contains("staging"));
    }

    /// Through DNS, nobody has to reach the relay: any port will do.
    #[test]
    fn dns_needs_no_port_443() {
        let folder = Folder::new("dns");
        let file = folder.0.join("dns.toml");
        std::fs::write(&file, "provider = \"cloudflare\"\napi_token = \"t\"").unwrap();
        let parse = |url: &str| AcmeConfig::parse(Some("on"), None, None, None, Some(&file), Some(url), "/n".into());
        assert_eq!(parse("https://relay.example.com:8443").unwrap().unwrap().how(), "through its DNS");
        assert!(parse("https://192.0.2.1").is_err());
        std::fs::remove_file(&file).unwrap();
        assert!(parse("https://relay.example.com").unwrap_err().contains("dns.toml"));
        // Off, it isn't even read.
        let off = AcmeConfig::parse(None, None, None, None, Some(&file), None, "/n".into());
        assert_eq!(off, Ok(None));
    }

    #[test]
    fn the_key_outlives_everything() {
        let folder = Folder::new("key");
        let before = folder.0.join("before.pem");
        let old = KeyPair::generate().unwrap();
        std::fs::write(&before, old.serialize_pem()).unwrap();

        let first = Certificates::open(folder.config(), Some(&before)).unwrap();
        assert_eq!(first.pin(), pin_of(&old));
        // Served at once, self-signed, with that key.
        assert_eq!(first.progress(), Progress::default());
        assert_eq!(crate::spki_pin(&first.pick(false).unwrap().cert[0]).unwrap(), first.pin());

        std::fs::remove_file(&before).unwrap();
        let again = Certificates::open(folder.config(), Some(&before)).unwrap();
        assert_eq!(again.pin(), first.pin());
        assert_eq!(folder.config().pin().unwrap(), first.pin());
        // Broken is an error, never a new key: that would lock machines out.
        std::fs::write(folder.config().key_path(), "nonsense").unwrap();
        assert!(Certificates::open(folder.config(), None).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&folder.config().folder), 0o700);
            write_private(&folder.config().key_path(), b"x").unwrap();
            assert_eq!(mode(&folder.config().key_path()), 0o600);
        }
    }

    /// What's in the envelope is the same key, whichever curve.
    #[test]
    fn older_key_files_are_read_too() {
        for algorithm in [&rcgen::PKCS_ECDSA_P256_SHA256, &rcgen::PKCS_ECDSA_P384_SHA384] {
            let key = KeyPair::generate_for(algorithm).unwrap();
            let whole = key.serialize_der();
            // The SEC 1 key is all of what's in the envelope's last item.
            let start = whole.windows(5).position(|bytes| bytes[0] == 0x30 && bytes[2..] == [2, 1, 1]);
            let start = start.or_else(|| whole.windows(6).position(|it| it[..2] == [0x30, 0x81] && it[3..] == [2, 1, 1]));
            let sec1 = rustls_pki_types::PrivateSec1KeyDer::from(whole[start.unwrap()..].to_vec());
            assert_eq!(pin_of(&key_pair(&sec1.into()).unwrap()), pin_of(&key));
        }
        let nonsense = rustls_pki_types::PrivatePkcs1KeyDer::from(vec![1, 2, 3]);
        assert!(key_pair(&nonsense.into()).is_none());
    }

    #[test]
    fn a_stored_certificate_is_used_only_if_it_fits() {
        let folder = Folder::new("stored");
        let config = folder.config();
        let key = KeyPair::generate().unwrap();
        make_folder(&config.folder).unwrap();
        write_private(&config.key_path(), key.serialize_pem().as_bytes()).unwrap();
        write_account(&config, &config.directory);
        let expiry = |pem: String| {
            write_private(&config.cert_path(), pem.as_bytes()).unwrap();
            let certificates = Certificates::open(config.clone(), None).unwrap();
            let renew = *certificates.renew_at.lock().unwrap();
            (certificates.progress().expires_at.is_some(), until(renew, auth::now()))
        };
        // 90 days, 10 of them gone: renewed at 60.
        let (used, renew) = expiry(issue(&key, "relay.example.com", -10, 80));
        assert!(used);
        assert!((renew.unwrap().as_secs() as i64 - 50 * DAY).abs() < 60, "{renew:?}");
        // In its last third, or expired: still served, and renewed now.
        assert_eq!(expiry(issue(&key, "relay.example.com", -70, 20)), (true, None));
        assert_eq!(expiry(issue(&key, "relay.example.com", -90, -1)), (true, None));
        // Another name, another key, or not a certificate.
        assert_eq!(expiry(issue(&key, "other.example.com", -10, 80)), (false, None));
        assert_eq!(expiry(issue(&KeyPair::generate().unwrap(), "relay.example.com", -10, 80)), (false, None));
        assert_eq!(expiry("nonsense".into()), (false, None));
        // From staging, now that it's for real.
        write_account(&config, "https://staging");
        assert_eq!(expiry(issue(&key, "relay.example.com", -10, 80)), (false, None));
    }

    #[test]
    fn only_the_authority_sees_the_challenge() {
        let folder = Folder::new("challenge");
        let certificates = Certificates::open(folder.config(), None).unwrap();
        // Nothing is being checked: whoever asks gets no certificate.
        assert!(certificates.pick(true).is_none());
        let proof = challenge_certificate("relay.example.com", &[7; 32]).unwrap();
        *certificates.challenge.write().unwrap() = Some(proof);
        let shown = certificates.pick(true).unwrap();
        let (_, parsed) = x509_parser::parse_x509_certificate(&shown.cert[0]).unwrap();
        let extension = parsed.extensions().iter().find(|it| it.oid.to_id_string() == "1.3.6.1.5.5.7.1.31").unwrap();
        assert!(extension.critical);
        assert_eq!(extension.value, [&[4, 32][..], &[7; 32]].concat());
        // With a key of its own: not the one machines pin.
        let served = certificates.pick(false).unwrap();
        let (_, served) = x509_parser::parse_x509_certificate(&served.cert[0]).unwrap();
        assert_ne!(parsed.public_key().raw, served.public_key().raw);
    }

    #[test]
    fn retries_stay_under_the_authoritys_limit() {
        let mut at = Duration::ZERO;
        let in_first_hour = RETRY_AFTER.iter().filter(|wait| {
            at += **wait;
            at < Duration::from_secs(3600)
        });
        assert!(1 + in_first_hour.count() < 5);
    }
}
