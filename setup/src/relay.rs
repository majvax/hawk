//! The relay on Linux: `hawk-relay` and the dashboard under /opt/hawk,
//! running as its own `hawk` user under systemd, with its database in
//! /var/lib/hawk and its settings and TLS key in /etc/hawk.
//!
//! The TLS key is what every enrolled machine pins, so it's kept across
//! everything this does: renewals reuse it, updates never touch it, and a
//! reinstall finds and keeps it.

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::{PermissionsExt, chown};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::company::{self, First};
use crate::probe::{self, RelayAddress};
use crate::proxy;
use crate::release::{Overrides, Staging};
use crate::relay_settings::{ALL, Start, Values, fill, read_list, write_list};
use crate::report::Report;

const INSTALL_DIR: &str = "/opt/hawk";
const DATA_DIR: &str = "/var/lib/hawk";
const CONFIG_DIR: &str = "/etc/hawk";
const BACKUPS_DIR: &str = "/var/lib/hawk/scheduled-backups";
const USER: &str = "hawk";
const UNIT: &str = "hawk-relay.service";
const UPDATE_UNIT: &str = "hawk-update.service";
const UPDATE_TIMER: &str = "hawk-update.timer";

fn install_dir() -> PathBuf {
    PathBuf::from(INSTALL_DIR)
}
fn tls_dir() -> PathBuf {
    Path::new(CONFIG_DIR).join("tls")
}
fn env_path() -> PathBuf {
    Path::new(CONFIG_DIR).join("relay.env")
}
/// Who hosts the domain's DNS, and the keys to it.
fn dns_path() -> PathBuf {
    Path::new(CONFIG_DIR).join("dns.toml")
}
fn update_path() -> PathBuf {
    Path::new(CONFIG_DIR).join("update.toml")
}

fn artifact() -> String {
    hawk_update::artifact_name("relay")
}

pub fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and can't fail.
    unsafe { libc::geteuid() == 0 }
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program).args(args).output().map_err(|error| format!("running {program}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{program} {} failed: {}", args.join(" "), stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn systemctl(args: &[&str]) -> Result<String, String> {
    run("systemctl", args)
}

fn write_file(path: &Path, contents: &str, mode: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let partial = path.with_extension("partial");
    fs::write(&partial, contents).map_err(|error| format!("{}: {error}", partial.display()))?;
    fs::set_permissions(&partial, fs::Permissions::from_mode(mode)).map_err(|error| error.to_string())?;
    fs::rename(&partial, path).map_err(|error| format!("{}: {error}", path.display()))
}

/// The hawk user's uid and gid.
fn hawk_ids() -> Result<(u32, u32), String> {
    let uid = run("id", &["-u", USER])?.trim().parse().map_err(|_| "unreadable uid".to_owned())?;
    let gid = run("id", &["-g", USER])?.trim().parse().map_err(|_| "unreadable gid".to_owned())?;
    Ok((uid, gid))
}

/// The key a relay that gets its own certificate serves with.
fn automatic_key_path() -> PathBuf {
    Path::new(DATA_DIR).join("acme/key.pem")
}

/// Readable by root and the hawk group only.
fn give_to_hawk_group(path: &Path, mode: u32) -> Result<(), String> {
    let (_, gid) = hawk_ids()?;
    chown(path, Some(0), Some(gid)).map_err(|error| format!("{}: {error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|error| error.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Installed {
    version: String,
}

pub fn installed_version() -> Option<String> {
    let text = fs::read_to_string(install_dir().join("install.json")).ok()?;
    serde_json::from_str::<Installed>(&text).ok().map(|installed| installed.version)
}

fn save_installed(version: &str) -> Result<(), String> {
    let json = serde_json::to_string_pretty(&Installed { version: version.to_owned() }).map_err(|e| e.to_string())?;
    write_file(&install_dir().join("install.json"), &json, 0o644)
}

// ---- settings -------------------------------------------------------------------

/// /etc/hawk/update.toml.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateFile {
    #[serde(default)]
    pub update: UpdateSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSettings {
    /// off, notify (log that one is out) or auto (install it).
    #[serde(default = "default_policy")]
    pub policy: String,
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub manifest_url: String,
    #[serde(default)]
    pub public_key: String,
}

fn default_policy() -> String {
    "notify".into()
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { policy: default_policy(), channel: String::new(), manifest_url: String::new(), public_key: String::new() }
    }
}

fn read_update_settings() -> UpdateSettings {
    fs::read_to_string(update_path())
        .ok()
        .and_then(|text| toml::from_str::<UpdateFile>(&text).ok())
        .map(|file| file.update)
        .unwrap_or_default()
}

fn source(overrides: &Overrides, settings: &UpdateSettings) -> Result<crate::release::Source, String> {
    let channel = hawk_update::Channel::parse(&settings.channel)
        .ok_or_else(|| format!("{}: channel \"{}\" isn't stable or beta", update_path().display(), settings.channel))?;
    Ok(overrides.over(&settings.manifest_url, &settings.public_key, channel))
}

// ---- TLS ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tls {
    /// Made here; machines pin it, browsers warn until it's accepted.
    SelfSigned,
    /// The relay gets and renews one itself, from Let's Encrypt.
    Automatic { email: Option<String>, check: NameCheck },
    /// Let's Encrypt through certbot, renewing with the same key.
    Certbot { email: String },
    /// Files the person already has.
    Existing { cert: PathBuf, key: PathBuf },
    /// What an earlier install put there.
    Keep,
    /// None of its own: a proxy on this server has the certificate and
    /// passes requests on.
    Proxy,
}

/// How Let's Encrypt is shown that the name is the relay's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameCheck {
    /// It connects to the relay.
    Port443,
    /// The relay puts a record in the domain's DNS, with this settings file.
    Dns(DnsFile),
}

#[derive(Clone, PartialEq, Eq)]
pub enum DnsFile {
    /// The one the relay has now.
    Keep,
    From(PathBuf),
    Text(String),
}

/// Never the keys in it.
impl std::fmt::Debug for DnsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Keep => f.write_str("Keep"),
            Self::From(path) => write!(f, "From({})", path.display()),
            Self::Text(_) => f.write_str("Text(…)"),
        }
    }
}

impl NameCheck {
    /// From `--dns`, a file or `off`. When it isn't there: as it is now.
    pub fn from_option(dns: Option<PathBuf>, current: &Current) -> Self {
        match dns {
            Some(off) if off.as_os_str() == "off" => Self::Port443,
            Some(path) => Self::Dns(DnsFile::From(path)),
            None if current.uses_dns() => Self::Dns(DnsFile::Keep),
            None => Self::Port443,
        }
    }
}

/// Where the relay listens for a proxy, unless told.
pub const PROXIED_PORT: u16 = 8080;
/// Where a proxy on this server connects from.
const LOCAL_PROXY: &str = "127.0.0.1";

/// How the relay sends mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mail {
    /// As an earlier install has it; not at all on a new one.
    Keep,
    Off,
    Server { url: String, from: String },
}

pub fn cert_path() -> PathBuf {
    tls_dir().join("cert.pem")
}
pub fn key_path() -> PathBuf {
    tls_dir().join("key.pem")
}

/// Whether browsers would take `cert` for `host`'s, whoever signed it.
pub fn covers(cert: &rustls::pki_types::CertificateDer, host: &str) -> bool {
    webpki::EndEntityCert::try_from(cert).is_ok_and(|parsed| {
        rustls::pki_types::ServerName::try_from(host)
            .is_ok_and(|name| parsed.verify_is_valid_for_subject_name(&name).is_ok())
    })
}

/// Whether Let's Encrypt can give `address` a certificate: it's a public
/// name, reached on port 443 if that's where it's checked.
pub fn check_automatic(address: &RelayAddress, check: &NameCheck) -> Result<(), String> {
    let RelayAddress { host, port } = address;
    if host.parse::<IpAddr>().is_ok() || !host.contains('.') {
        return Err(format!("Let's Encrypt needs a public name, and {host} isn't one"));
    }
    if *port != 443 && *check == NameCheck::Port443 {
        return Err(format!(
            "Let's Encrypt checks the name on port 443, and the address has {port}. Through the domain's DNS (--dns), \
             any port will do"
        ));
    }
    Ok(())
}

/// When nobody said: as it is now. A proxy stays in front, and a
/// certificate that fits the address stays, so that a reinstall never
/// trades a trusted one for a self-signed one.
pub fn default_tls(public_url: &str) -> Tls {
    let current = Current::read();
    if current.is_proxied() {
        return Tls::Proxy;
    }
    if current.is_automatic() {
        return Tls::Automatic { email: None, check: NameCheck::from_option(None, &current) };
    }
    let fits = RelayAddress::parse(public_url)
        .is_ok_and(|address| check_certificate(&cert_path(), &key_path()).is_ok_and(|cert| covers(&cert, &address.host)));
    if fits { Tls::Keep } else { Tls::SelfSigned }
}

/// Whether the relay could serve with these: they can be read, and the key
/// is the certificate's. Returns the certificate.
pub fn check_certificate(cert: &Path, key: &Path) -> Result<rustls::pki_types::CertificateDer<'static>, String> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs = CertificateDer::pem_file_iter(cert)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|error| format!("{}: {error}", cert.display()))?;
    let first = certs.first().cloned().ok_or_else(|| format!("{}: there's no certificate in it", cert.display()))?;
    let key_der = PrivateKeyDer::from_pem_file(key).map_err(|error| match error {
        rustls::pki_types::pem::Error::NoItemsFound => format!("{}: there's no private key in it", key.display()),
        error => format!("{}: {error}", key.display()),
    })?;
    rustls::ServerConfig::builder().with_no_client_auth().with_single_cert(certs, key_der).map_err(
        |error| match error {
            rustls::Error::InconsistentKeys(_) => {
                format!("{} isn't the key of the certificate in {}", key.display(), cert.display())
            }
            error => format!("the relay can't use this certificate and key: {error}"),
        },
    )?;
    Ok(first)
}

fn set_up_tls(tls: &Tls, host: &str, before: &Current, report: &Report) -> Result<(), String> {
    fs::create_dir_all(tls_dir()).map_err(|error| error.to_string())?;
    give_to_hawk_group(&tls_dir(), 0o750)?;
    // The key machines may have pinned goes along, from the relay's own
    // folder to the files and back.
    let automatic_key = automatic_key_path();
    match tls {
        Tls::Automatic { .. } if !before.is_automatic() && !before.is_proxied() && key_path().exists() => {
            // The relay takes it over from there when it has none.
            let _ = fs::remove_file(automatic_key.with_file_name("cert.pem"));
            let _ = fs::remove_file(&automatic_key);
        }
        Tls::SelfSigned | Tls::Certbot { .. } if before.is_automatic() && automatic_key.exists() => {
            let key = fs::read_to_string(&automatic_key).map_err(|error| error.to_string())?;
            write_file(&key_path(), &key, 0o640)?;
        }
        _ => {}
    }
    match tls {
        Tls::Automatic { .. } => return Ok(()),
        Tls::SelfSigned => {
            // An existing key is kept, so machines that pinned it still connect.
            let key = match fs::read_to_string(key_path()) {
                Ok(pem) => {
                    report.detail("Keeping the existing TLS key (enrolled machines pin it)");
                    rcgen::KeyPair::from_pem(&pem).map_err(|error| format!("{}: {error}", key_path().display()))?
                }
                Err(_) => rcgen::KeyPair::generate().map_err(|error| error.to_string())?,
            };
            let mut params =
                rcgen::CertificateParams::new(vec![host.to_owned()]).map_err(|error| error.to_string())?;
            params.not_before = rcgen::date_time_ymd(2024, 1, 1);
            params.not_after = rcgen::date_time_ymd(2099, 12, 31);
            params.distinguished_name.push(rcgen::DnType::CommonName, host);
            let cert = params.self_signed(&key).map_err(|error| error.to_string())?;
            write_file(&cert_path(), &cert.pem(), 0o640)?;
            write_file(&key_path(), &key.serialize_pem(), 0o640)?;
            report.detail(format!("Self-signed certificate for {host}"));
        }
        Tls::Existing { cert, key } => {
            let cert_pem = fs::read_to_string(cert).map_err(|error| format!("{}: {error}", cert.display()))?;
            let key_pem = fs::read_to_string(key).map_err(|error| format!("{}: {error}", key.display()))?;
            write_file(&cert_path(), &cert_pem, 0o640)?;
            write_file(&key_path(), &key_pem, 0o640)?;
            report.detail(format!("Using the certificate from {}", cert.display()));
        }
        Tls::Keep => report.detail("Keeping the certificate that's there"),
        // One that's there stays, with the key machines may pin.
        Tls::Proxy => return Ok(()),
        Tls::Certbot { email } => {
            if !has_certbot() {
                return Err(NO_CERTBOT.into());
            }
            // Let's Encrypt checks over port 80, now and at every renewal.
            open_firewall(80, report);
            report.detail(format!("Asking Let's Encrypt for a certificate for {host} (port 80 must be reachable)"));
            let hook = format!("{INSTALL_DIR}/hawk-setup relay-cert-deploy");
            run(
                "certbot",
                &[
                    "certonly", "--standalone", "--non-interactive", "--agree-tos", "--email", email.as_str(), "-d",
                    host,
                    // Machines pin the key, not the certificate: renewals keep it.
                    "--reuse-key", "--deploy-hook", hook.as_str(),
                ],
            )?;
            deploy_certbot(&Path::new("/etc/letsencrypt/live").join(host))?;
        }
    }
    give_to_hawk_group(&cert_path(), 0o640)?;
    give_to_hawk_group(&key_path(), 0o640)?;
    Ok(())
}

pub const NO_CERTBOT: &str = "certbot isn't installed (apt install certbot, or dnf install certbot)";

pub fn has_certbot() -> bool {
    Command::new("certbot").arg("--version").output().is_ok()
}

/// certbot's deploy hook: copies a renewed certificate where the relay
/// (which can't read /etc/letsencrypt) finds it, and restarts it.
pub fn deploy_certbot(lineage: &Path) -> Result<(), String> {
    let read = |name: &str| fs::read_to_string(lineage.join(name)).map_err(|error| format!("{name}: {error}"));
    write_file(&cert_path(), &read("fullchain.pem")?, 0o640)?;
    write_file(&key_path(), &read("privkey.pem")?, 0o640)?;
    give_to_hawk_group(&cert_path(), 0o640)?;
    give_to_hawk_group(&key_path(), 0o640)?;
    if systemctl(&["is-active", "--quiet", UNIT]).is_ok() {
        systemctl(&["restart", UNIT])?;
    }
    Ok(())
}

pub fn deploy_hook() -> Result<(), String> {
    let current = Current::read();
    if current.is_automatic() || current.is_proxied() {
        // certbot still renews one from before, that nothing uses.
        return Ok(());
    }
    let lineage = std::env::var_os("RENEWED_LINEAGE").ok_or("RENEWED_LINEAGE isn't set: certbot runs this")?;
    deploy_certbot(Path::new(&lineage))
}

fn current_pin() -> Result<String, String> {
    if Current::read().is_automatic() {
        return automatic_pin();
    }
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    let cert = CertificateDer::pem_file_iter(cert_path())
        .map_err(|error| error.to_string())?
        .next()
        .ok_or("no certificate")?
        .map_err(|error| error.to_string())?;
    probe::spki_pin(&cert)
}

/// The pin of a relay that gets its own certificate: its key's, whatever
/// certificate it has now.
fn automatic_pin() -> Result<String, String> {
    use base64::Engine;
    use rcgen::PublicKeyData;
    use sha2::Digest;
    let path = automatic_key_path();
    let pem = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let key = rcgen::KeyPair::from_pem(&pem).map_err(|error| format!("{}: {error}", path.display()))?;
    let digest = sha2::Sha256::digest(key.subject_public_key_info());
    Ok(base64::engine::general_purpose::STANDARD.encode(digest))
}

// ---- units -------------------------------------------------------------------------------

fn relay_unit() -> String {
    format!(
        r"[Unit]
Description=Hawk relay
Documentation=https://github.com/
After=network-online.target
Wants=network-online.target

[Service]
User={USER}
Group={USER}
EnvironmentFile={env}
ExecStart={INSTALL_DIR}/hawk-relay
Restart=on-failure
RestartSec=5
# Lets it listen on 443 without being root.
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=true
UMask=0077
ProtectSystem=strict
ReadWritePaths={DATA_DIR}
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
ProtectControlGroups=true
ProtectClock=true
ProtectHostname=true
RestrictNamespaces=true
RestrictRealtime=true
RestrictSUIDSGID=true
LockPersonality=true
MemoryDenyWriteExecute=true
SystemCallArchitectures=native
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX

[Install]
WantedBy=multi-user.target
",
        env = env_path().display()
    )
}

fn update_units() -> (String, String) {
    let service = format!(
        r"[Unit]
Description=Hawk relay update
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart={INSTALL_DIR}/hawk-setup update relay --scheduled
# Its scratch folder away from the /tmp every user of the server shares.
PrivateTmp=true
"
    );
    let timer = r"[Unit]
Description=Look for Hawk relay updates daily

[Timer]
OnBootSec=15min
OnCalendar=daily
RandomizedDelaySec=1h
Persistent=true

[Install]
WantedBy=timers.target
"
    .to_owned();
    (service, timer)
}

fn unit_path(name: &str) -> PathBuf {
    Path::new("/etc/systemd/system").join(name)
}

// ---- its pages --------------------------------------------------------------------------

/// The pages installed with the relay, which it serves: `HAWK_FRONTEND`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frontend {
    pub dashboard: bool,
    pub website: bool,
}

impl Frontend {
    pub const DASHBOARD: Self = Self { dashboard: true, website: false };
    pub const WEBSITE: Self = Self { dashboard: false, website: true };
    pub const BOTH: Self = Self { dashboard: true, website: true };
    pub const NONE: Self = Self { dashboard: false, website: false };

    /// As the relay reads it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let mut pages = Self::NONE;
        if text == "none" {
            return Ok(pages);
        }
        for part in text.split(',').map(str::trim) {
            match part {
                "dashboard" => pages.dashboard = true,
                "website" => pages.website = true,
                _ => return Err(format!("\"{part}\" isn't dashboard, website or none")),
            }
        }
        Ok(pages)
    }

    /// What a relay with these settings has. One from before there was a
    /// choice has the dashboard.
    pub fn of(current: &Current) -> Self {
        current.setting("HAWK_FRONTEND").and_then(|text| Self::parse(text).ok()).unwrap_or(Self::DASHBOARD)
    }

    pub fn as_str(self) -> &'static str {
        match (self.dashboard, self.website) {
            (true, true) => "dashboard,website",
            (true, false) => "dashboard",
            (false, true) => "website",
            (false, false) => "none",
        }
    }

    /// Their folders, in a release and in /opt/hawk.
    fn folders(self) -> impl Iterator<Item = &'static str> {
        [("dashboard", self.dashboard), ("website", self.website)].into_iter().filter(|(_, has)| *has).map(|(name, _)| name)
    }

    /// That an unpacked release has them all.
    fn check(self, unpacked: &Path) -> Result<(), String> {
        let pages = self.folders().map(|folder| format!("{folder}/index.html"));
        let missing = PROGRAMS.map(str::to_owned).into_iter().chain(pages).find(|needed| !unpacked.join(needed).exists());
        missing.map_or(Ok(()), |missing| Err(format!("the release is missing {missing}")))
    }
}

const PROGRAMS: [&str; 2] = ["hawk-relay", "hawk-setup"];
/// Everything of a release that can be in /opt/hawk.
const PARTS: [&str; 4] = ["hawk-relay", "hawk-setup", "dashboard", "website"];

// ---- install --------------------------------------------------------------------------

pub struct InstallOptions {
    /// The address people and machines reach the relay at.
    pub public_url: String,
    /// What it listens on, when that isn't the public URL's port (behind a
    /// proxy or a port forward).
    pub listen_port: Option<u16>,
    pub tls: Tls,
    /// Other origins allowed to use the relay (the desktop app, a hosted
    /// dashboard).
    pub origins: Vec<String>,
    pub mail: Mail,
    pub policy: Option<String>,
    /// What a new relay's settings start as, all of them.
    pub settings: Option<Values>,
    /// Whom a new relay's first account is for, and the company. None leaves
    /// what an earlier install said.
    pub first: Option<First>,
    /// None leaves it as it is, or the dashboard on a new relay.
    pub frontend: Option<Frontend>,
    pub overrides: Overrides,
}

// ---- /etc/hawk/relay.env --------------------------------------------------------------

/// The settings in an environment file, as systemd reads them: comments
/// skipped, quotes and backslashes undone.
fn parse_env(text: &str) -> Vec<(String, String)> {
    let assignments = text.lines().map(str::trim).filter(|line| !line.starts_with(['#', ';']));
    assignments
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.trim().to_owned(), unquote(value.trim())))
        .collect()
}

fn unquote(value: &str) -> String {
    let (mut out, mut quote) = (String::new(), None);
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        match (character, quote) {
            ('\\', None) => out.extend(characters.next()),
            // Within quotes, only what needs it is escaped.
            ('\\', Some('"')) => out.push(characters.next_if(|next| "\"\\$`".contains(*next)).unwrap_or('\\')),
            ('"' | '\'', None) => quote = Some(character),
            (_, Some(open)) if character == open => quote = None,
            _ => out.push(character),
        }
    }
    out
}

/// `value` so that systemd reads it back the same. Plain where it can be:
/// people edit this file.
fn quoted(value: &str) -> String {
    if !value.contains(['"', '\'', '\\', '#', ';', '$', '`']) && value.trim() == value {
        return value.to_owned();
    }
    let mut out = String::from("\"");
    for character in value.chars() {
        if matches!(character, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(character);
    }
    out + "\""
}

/// The file with `ours` set, `dropped` gone, and every other setting of
/// `before` as it was: someone put those there by hand.
fn merged_env(ours: &[(&str, String)], dropped: &[&str], before: &[(String, String)]) -> Result<String, String> {
    let mut env = String::from(
        "# Hawk relay settings (see the relay docs). Restart after a change:\n\
         #   systemctl restart hawk-relay\n\
         # HOST [::] is IPv6 and IPv4 both (a name with an AAAA record needs both).\n\
         # HAWK_ALLOWED_ORIGINS: the desktop app, and any separately hosted dashboard.\n",
    );
    let kept: Vec<&(String, String)> = before
        .iter()
        .filter(|(name, _)| !dropped.contains(&name.as_str()) && !ours.iter().any(|(our, _)| our == name))
        .collect();
    let mut add = |name: &str, value: &str| {
        if value.contains(['\n', '\r', '\0']) {
            return Err(format!("{name} can't have a line break in it"));
        }
        env.push_str(&format!("{name}={}\n", quoted(value)));
        Ok(())
    };
    for (name, value) in ours {
        add(name, value)?;
    }
    for (name, value) in kept {
        add(name, value)?;
    }
    Ok(env)
}

/// What an earlier install has, to start from in a new one.
#[derive(Debug, Default)]
pub struct Current {
    pub version: Option<String>,
    /// There's a database: its settings are in it, and stay.
    pub has_data: bool,
    settings: Vec<(String, String)>,
    pub policy: Option<String>,
}

impl Current {
    pub fn read() -> Self {
        Self {
            version: installed_version(),
            has_data: Path::new(DATA_DIR).join("hawk.db").exists(),
            settings: parse_env(&fs::read_to_string(env_path()).unwrap_or_default()),
            policy: update_path().exists().then(|| read_update_settings().policy),
        }
    }

    #[cfg(test)]
    pub fn from_settings(version: &str, env: &str, policy: &str) -> Self {
        Self { version: Some(version.into()), has_data: true, settings: parse_env(env), policy: Some(policy.into()) }
    }

    /// Installed to leave TLS to a proxy.
    pub fn is_proxied(&self) -> bool {
        self.setting("PUBLIC_URL").is_some() && self.setting("TLS_CERT_PATH").is_none()
    }

    /// Installed to get its own certificate.
    pub fn is_automatic(&self) -> bool {
        self.setting("HAWK_ACME") == Some("on")
    }

    /// And to prove the name is its own through the domain's DNS.
    pub fn uses_dns(&self) -> bool {
        self.is_automatic() && self.setting("HAWK_ACME_DNS").is_some()
    }

    /// What an earlier install chose for the relay's settings.
    pub fn chosen(&self) -> Values {
        self.setting("HAWK_SETTINGS").and_then(|list| read_list(list).ok()).unwrap_or_default()
    }

    /// Every setting: as a relay for `start` has them, or when nobody said
    /// what it's for, as they were chosen before. `given` counts over both.
    pub fn fill(&self, start: Option<Start>, given: &Values) -> Result<Values, String> {
        let mut base = if start.is_none() { self.chosen() } else { Values::new() };
        base.extend(given.clone());
        fill(start.unwrap_or(Start::Private), &base)
    }

    /// Whom and what it's for: as told, and the rest as an earlier install was.
    pub fn first(&self, company: Option<String>, sites: Option<String>, admin: Option<String>) -> Result<First, String> {
        let or_before = |told: Option<String>, name| told.unwrap_or_else(|| self.setting(name).unwrap_or_default().to_owned());
        First::read(
            &or_before(company, company::NAME),
            &or_before(sites, company::SITES),
            &or_before(admin, company::FIRST_ADMIN),
        )
    }

    pub fn port(&self) -> Option<u16> {
        self.setting("PORT")?.parse().ok()
    }

    pub fn setting(&self, name: &str) -> Option<&str> {
        let found = self.settings.iter().rev().find(|(known, _)| known == name)?;
        Some(found.1.as_str()).filter(|value| !value.is_empty())
    }
}

/// What `HAWK_SETTINGS` says: those that aren't Hawk's own anyway, so the file
/// says what's special about this relay.
fn settings_line(settings: &Values) -> String {
    let differs = |(id, value): &(&String, &String)| ALL.iter().any(|setting| setting.id == **id && setting.hawk != **value);
    write_list(&settings.iter().filter(differs).map(|(id, value)| (id.clone(), value.clone())).collect())
}

/// The desktop app's origins: on Windows, then macOS and Linux.
pub const APP_ORIGINS: [&str; 2] = ["http://tauri.localhost", "tauri://localhost"];

pub fn install(options: InstallOptions, report: &Report) -> Result<(), String> {
    report.step("Checking this server");
    if !is_root() {
        return Err("run hawk-setup as root (sudo)".into());
    }
    if systemctl(&["--version"]).is_err() {
        return Err("this server doesn't use systemd, which hawk-setup needs".into());
    }
    let address = RelayAddress::parse(&options.public_url)?;
    let behind_proxy = options.tls == Tls::Proxy;
    let listen_port = options.listen_port.unwrap_or_else(|| {
        let current = Current::read();
        match behind_proxy {
            true => current.port().filter(|_| current.is_proxied()).unwrap_or(PROXIED_PORT),
            false => address.port,
        }
    });
    if behind_proxy && listen_port == address.port {
        return Err(format!("the proxy has port {listen_port}: give the relay another one"));
    }
    let public_url = format!("https://{}", address.display());
    if let Some(policy) = &options.policy
        && !matches!(policy.as_str(), "off" | "notify" | "auto")
    {
        return Err(format!("update policy \"{policy}\" isn't off, notify or auto"));
    }
    // While what's there still runs.
    match &options.tls {
        Tls::Existing { cert, key } => drop(check_certificate(cert, key)?),
        Tls::Keep if Current::read().is_automatic() => {
            return Err("the relay gets its own certificate: --tls letsencrypt keeps it that way".into());
        }
        Tls::Keep => drop(check_certificate(&cert_path(), &key_path())?),
        Tls::Automatic { check, .. } => check_automatic(&address, check)?,
        Tls::Certbot { .. } if !has_certbot() => return Err(NO_CERTBOT.into()),
        Tls::Certbot { .. } | Tls::SelfSigned | Tls::Proxy => {}
    }
    if options.settings.is_some() && Current::read().has_data {
        report.detail("Settings somebody changed on this relay since stay as they are");
    }
    if options.first.is_some() && Current::read().has_data {
        report.detail("The company and whom the first account is for only count while the relay has no account");
    }
    report.ok(format!("Relay at {public_url}, listening on port {listen_port}"));

    report.step("Getting the release");
    let mut settings = read_update_settings();
    if let Some(policy) = &options.policy {
        settings.policy.clone_from(policy);
    }
    let release = source(&options.overrides, &settings)?.resolve(report)?;
    let staging = Staging::new()?;
    let archive = release.fetch(&artifact(), &staging.0, report)?;
    let unpacked = staging.0.join("relay");
    crate::archive::extract(&archive, &unpacked)?;
    let frontend = options.frontend.unwrap_or_else(|| Frontend::of(&Current::read()));
    frontend.check(&unpacked)?;

    // A mistake in it would stop the new relay from starting.
    let dns = match &options.tls {
        Tls::Automatic { check: NameCheck::Dns(file), .. } => check_dns_file(file, &unpacked, report)?,
        _ => None,
    };

    report.step(format!("Installing Hawk relay {}", release.manifest.version));
    if run("id", &["-u", USER]).is_err() {
        report.detail(format!("Creating the {USER} system user"));
        run("useradd", &["--system", "--user-group", "--home-dir", DATA_DIR, "--shell", "/usr/sbin/nologin", USER])?;
    }
    fs::create_dir_all(DATA_DIR).map_err(|error| error.to_string())?;
    let (uid, gid) = hawk_ids()?;
    chown(DATA_DIR, Some(uid), Some(gid)).map_err(|error| error.to_string())?;
    fs::set_permissions(DATA_DIR, fs::Permissions::from_mode(0o700)).map_err(|error| error.to_string())?;
    fs::create_dir_all(CONFIG_DIR).map_err(|error| error.to_string())?;

    let was_running = is_running();
    if was_running {
        systemctl(&["stop", UNIT])?;
    }
    let installed = put_in_place(&options, &address, &public_url, listen_port, settings, dns.as_deref(), frontend, &unpacked, report)
        .and_then(|()| save_installed(&release.manifest.version));
    if let Err(error) = installed {
        // Better the relay as it was than none at all. It never ran in
        // between, so its database is as it was too.
        if was_running && roll_back().is_ok() && systemctl(&["start", UNIT]).is_ok() {
            report.warn("That didn't work. The relay that was here is running again");
        }
        return Err(error);
    }
    if !behind_proxy {
        open_firewall(listen_port, report);
    }

    report.step("Starting");
    wait_healthy()?;
    report.ok("The relay is up");
    if !behind_proxy {
        let pin = current_pin()?;
        report.ok(format!("TLS key pin (machines check this): {pin}"));
    }
    if let Tls::Automatic { check, .. } = &options.tls {
        wait_for_certificate(&address, check, report);
    }
    match admin_invite() {
        Some(link) => {
            report.ok(format!("Create the admin account (link works once, for 7 days): {link}"));
            let current = Current::read();
            if let Some(admin) = current.setting(company::FIRST_ADMIN) {
                let sent = if current.setting("HAWK_SMTP_URL").is_some() { ", who's sent it by email too" } else { "" };
                report.detail(format!("It only works for {admin}{sent}"));
            }
            if !frontend.dashboard {
                report.detail("There's no dashboard on this relay: paste that link in the Hawk app");
            }
        }
        None if was_running => report.detail("Existing accounts were kept"),
        None => report.warn("No admin invite in the log yet: see journalctl -u hawk-relay"),
    }
    if options.tls == Tls::SelfSigned {
        report.warn(
            "The certificate is self-signed: browsers warn until it's accepted, and the desktop app can't connect \
             to it. Use --tls letsencrypt with a domain for both.",
        );
    }
    report.detail(format!("Manage it with: sudo {INSTALL_DIR}/hawk-relay manage"));
    if behind_proxy {
        explain_proxy(&address, listen_port, report);
    }
    Ok(())
}

/// The relay asks for its first certificate as it starts. Without one it
/// runs all the same and keeps trying, so this only says how it went.
fn wait_for_certificate(address: &RelayAddress, check: &NameCheck, report: &Report) {
    #[derive(Deserialize)]
    struct Status {
        tls: Option<Served>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Served {
        expires_at: Option<i64>,
        error: Option<String>,
    }
    let (how, patience) = match check {
        NameCheck::Port443 => ("over port 443", 120),
        // A provider takes its time to publish a record.
        NameCheck::Dns(_) => ("through its DNS, which can take a few minutes", 5 * 60),
    };
    report.detail(format!("Waiting for Let's Encrypt to check {} {how}", address.host));
    let relay = install_dir().join("hawk-relay").display().to_string();
    let deadline = Instant::now() + Duration::from_secs(patience);
    let mut why = "it's taking long".to_owned();
    while Instant::now() < deadline {
        let status = run(&relay, &["status", "--json"]).ok();
        let served = status.and_then(|json| serde_json::from_str::<Status>(&json).ok()).and_then(|status| status.tls);
        match served {
            Some(Served { error: Some(error), .. }) => {
                why = error;
                break;
            }
            Some(Served { expires_at: Some(_), .. }) => {
                report.ok("The certificate is there. The relay renews it by itself, with the same key");
                let old = Path::new("/etc/letsencrypt/renewal").join(format!("{}.conf", address.host));
                if old.exists() {
                    report.detail(format!("certbot's isn't used any more: certbot delete --cert-name {}", address.host));
                }
                return;
            }
            _ => std::thread::sleep(Duration::from_millis(500)),
        }
    }
    report.warn(format!("No certificate yet: {why}"));
    report.warn(format!(
        "Until there's one, the relay uses a self-signed one, which browsers warn about. It keeps trying by itself: \
         sudo {INSTALL_DIR}/hawk-relay status says how it goes"
    ));
}

/// Whether the proxy already does its part, or else what to tell it.
fn explain_proxy(address: &RelayAddress, port: u16, report: &Report) {
    if let Ok(pin) = probe::proxied_pin(address) {
        report.ok(format!("The proxy passes requests on. Its key pin, if machines should check one: {pin}"));
        return;
    }
    let there = proxy::listener(address.port).unwrap_or_default();
    let mut configs = vec![("nginx", proxy::nginx(address, port)), ("Caddy", proxy::caddy(address, port))];
    if let Some(known) = configs.iter().position(|(name, _)| there.eq_ignore_ascii_case(name)) {
        configs.swap(0, known);
        configs.truncate(1);
    }
    for (name, config) in configs {
        report.step(format!("Now tell the proxy. For {name}, add this and reload it"));
        for line in config.lines() {
            report.detail(line);
        }
        if name == "nginx" {
            report.warn("nginx needs a certificate: put its files where the example has Let's Encrypt's");
        }
    }
    report.step(format!("Then sudo {INSTALL_DIR}/hawk-setup status says if it works, and the proxy's key pin"));
}

pub fn is_running() -> bool {
    systemctl(&["is-active", "--quiet", UNIT]).is_ok()
}

/// Has the new relay read the DNS settings, while the old one still runs.
/// Returns what to write, unless they stay as they are.
fn check_dns_file(file: &DnsFile, unpacked: &Path, report: &Report) -> Result<Option<String>, String> {
    let (text, name) = match file {
        DnsFile::Keep => return Ok(None),
        DnsFile::From(path) => {
            let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
            (text, path.display().to_string())
        }
        DnsFile::Text(text) => (text.clone(), "the DNS settings".to_owned()),
    };
    // Beside the release, where only root can look.
    let copy = unpacked.join("dns.toml");
    write_file(&copy, &text, 0o600)?;
    let relay = unpacked.join("hawk-relay");
    fs::set_permissions(&relay, fs::Permissions::from_mode(0o755)).map_err(|error| error.to_string())?;
    // Where programs can't run from the temporary folder, the relay's own
    // log has to say it.
    let Ok(checked) = Command::new(&relay).arg("check-dns-file").arg(&copy).output() else { return Ok(Some(text)) };
    if !checked.status.success() {
        let said = String::from_utf8_lossy(&checked.stderr);
        let said = said.trim().trim_start_matches("Error: ");
        return Err(said.replace(&copy.display().to_string(), &name));
    }
    report.ok(format!("DNS records through {}", String::from_utf8_lossy(&checked.stdout).trim()));
    Ok(Some(text))
}

/// The part of an install that's done with the relay stopped: its files,
/// certificate, settings and units.
#[allow(clippy::too_many_arguments)]
fn put_in_place(
    options: &InstallOptions,
    address: &RelayAddress,
    public_url: &str,
    listen_port: u16,
    settings: UpdateSettings,
    dns: Option<&str>,
    frontend: Frontend,
    unpacked: &Path,
    report: &Report,
) -> Result<(), String> {
    swap_in(unpacked, frontend)?;

    let before = Current::read();
    set_up_tls(&options.tls, &address.host, &before, report)?;
    let mut origins: Vec<String> = options.origins.clone();
    if origins.is_empty() {
        let kept = before.setting("HAWK_ALLOWED_ORIGINS").unwrap_or_default();
        origins.extend(kept.split(',').map(|origin| origin.trim().to_owned()).filter(|origin| !origin.is_empty()));
    }
    for origin in APP_ORIGINS {
        if !origins.iter().any(|known| known == origin) {
            origins.push(origin.to_owned());
        }
    }
    let behind_proxy = options.tls == Tls::Proxy;
    // Changed by hand, it stays so, but not from behind a proxy to in front
    // or back: one listens to this server only, the other to everyone.
    let host = before.setting("HOST").filter(|_| before.is_proxied() == behind_proxy);
    let mut ours = vec![
        ("HOST", host.unwrap_or(if behind_proxy { "127.0.0.1" } else { "[::]" }).to_owned()),
        ("PORT", listen_port.to_string()),
        ("PUBLIC_URL", public_url.to_owned()),
        ("HAWK_FRONTEND", frontend.as_str().to_owned()),
        ("FRONTEND_DIST", format!("{INSTALL_DIR}/dashboard")),
        ("WEBSITE_DIST", format!("{INSTALL_DIR}/website")),
        ("HAWK_DB_PATH", format!("{DATA_DIR}/hawk.db")),
        ("HAWK_SECRET_KEY_PATH", format!("{DATA_DIR}/secret.key")),
        ("HAWK_ALLOWED_ORIGINS", origins.join(",")),
    ];
    let mut dropped = Vec::new();
    if let Some(first) = &options.first {
        for (name, value) in first.variables() {
            if value.is_empty() { dropped.push(name) } else { ours.push((name, value)) }
        }
    }
    if let Some(settings) = &options.settings {
        ours.push(("HAWK_SETTINGS", settings_line(settings)));
        // Beside the copies updates make, which are fewer.
        let backups = before.setting("HAWK_BACKUP_DIR").unwrap_or(BACKUPS_DIR);
        ours.push(("HAWK_BACKUP_DIR", backups.to_owned()));
    }
    if behind_proxy {
        dropped.extend(["TLS_CERT_PATH", "TLS_KEY_PATH"]);
        let trusted = before.setting("HAWK_TRUSTED_PROXIES").unwrap_or(LOCAL_PROXY);
        ours.push(("HAWK_TRUSTED_PROXIES", trusted.to_owned()));
    } else {
        ours.extend([
            ("TLS_CERT_PATH", cert_path().display().to_string()),
            ("TLS_KEY_PATH", key_path().display().to_string()),
        ]);
        if before.is_proxied() && before.setting("HAWK_TRUSTED_PROXIES") == Some(LOCAL_PROXY) {
            dropped.push("HAWK_TRUSTED_PROXIES");
        }
    }
    if let Some(dns) = dns {
        write_file(&dns_path(), dns, 0o600)?;
        give_to_hawk_group(&dns_path(), 0o640)?;
        ours.push(("HAWK_ACME_DNS", dns_path().display().to_string()));
    } else if !matches!(options.tls, Tls::Automatic { check: NameCheck::Dns(_), .. }) {
        dropped.push("HAWK_ACME_DNS");
        if before.uses_dns() && dns_path().exists() {
            report.detail(format!("{} isn't used any more: delete it, there are keys in it", dns_path().display()));
        }
    }
    if let Tls::Automatic { email, .. } = &options.tls {
        ours.push(("HAWK_ACME", "on".to_owned()));
        if let Some(email) = email {
            ours.push(("HAWK_ACME_EMAIL", email.clone()));
        }
    } else {
        dropped.extend(["HAWK_ACME", "HAWK_ACME_EMAIL"]);
    }
    match &options.mail {
        Mail::Keep => {}
        Mail::Off => dropped.extend(["HAWK_SMTP_URL", "HAWK_MAIL_FROM"]),
        Mail::Server { url, from } => {
            ours.extend([("HAWK_SMTP_URL", url.clone()), ("HAWK_MAIL_FROM", from.clone())]);
        }
    }
    let env = merged_env(&ours, &dropped, &before.settings)?;
    write_file(&env_path(), &env, 0o640)?;
    give_to_hawk_group(&env_path(), 0o640)?;

    let update_file = UpdateFile { update: settings };
    write_file(&update_path(), &toml::to_string(&update_file).map_err(|error| error.to_string())?, 0o644)?;

    write_file(&unit_path(UNIT), &relay_unit(), 0o644)?;
    let (update_service, update_timer) = update_units();
    write_file(&unit_path(UPDATE_UNIT), &update_service, 0o644)?;
    write_file(&unit_path(UPDATE_TIMER), &update_timer, 0o644)?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", UNIT])?;
    systemctl(&["enable", "--now", UPDATE_TIMER])?;
    Ok(())
}

/// Puts the release's files in /opt/hawk, keeping the previous ones as
/// `.old` for a rollback. Pages that weren't asked for go.
fn swap_in(unpacked: &Path, frontend: Frontend) -> Result<(), String> {
    swap(unpacked, &install_dir(), frontend)
}

fn swap(unpacked: &Path, target: &Path, frontend: Frontend) -> Result<(), String> {
    fs::create_dir_all(target).map_err(|error| error.to_string())?;
    // All of them first: a rollback mustn't find one from the time before.
    for name in PARTS {
        let old = target.join(format!("{name}.old"));
        let _ = fs::remove_dir_all(&old);
        let _ = fs::remove_file(&old);
    }
    for name in PARTS {
        let destination = target.join(name);
        let old = target.join(format!("{name}.old"));
        if destination.exists() {
            fs::rename(&destination, &old).map_err(|error| format!("setting aside {name}: {error}"))?;
        }
        if PROGRAMS.contains(&name) || frontend.folders().any(|folder| folder == name) {
            copy_tree(&unpacked.join(name), &destination)?;
        }
    }
    for binary in PROGRAMS {
        fs::set_permissions(target.join(binary), fs::Permissions::from_mode(0o755)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn roll_back() -> Result<(), String> {
    let target = install_dir();
    for name in PARTS {
        let old = target.join(format!("{name}.old"));
        if old.exists() {
            let destination = target.join(name);
            let _ = fs::remove_dir_all(&destination);
            let _ = fs::remove_file(&destination);
            fs::rename(&old, &destination).map_err(|error| format!("restoring {name}: {error}"))?;
        }
    }
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    if source.is_dir() {
        fs::create_dir_all(destination).map_err(|error| error.to_string())?;
        for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            copy_tree(&entry.path(), &destination.join(entry.file_name()))?;
        }
        fs::set_permissions(destination, fs::Permissions::from_mode(0o755)).map_err(|error| error.to_string())
    } else {
        fs::copy(source, destination).map_err(|error| format!("{}: {error}", source.display()))?;
        fs::set_permissions(destination, fs::Permissions::from_mode(0o644)).map_err(|error| error.to_string())
    }
}

/// The firewall that's running here, of those this can open a port in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firewall {
    Ufw,
    Firewalld,
}

impl Firewall {
    pub fn running() -> Option<Self> {
        if run("ufw", &["status"]).is_ok_and(|status| status.contains("Status: active")) {
            Some(Self::Ufw)
        } else if run("firewall-cmd", &["--state"]).is_ok() {
            Some(Self::Firewalld)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ufw => "ufw",
            Self::Firewalld => "firewalld",
        }
    }

    fn open(self, rule: &str) -> Result<String, String> {
        match self {
            Self::Ufw => run("ufw", &["allow", rule]),
            Self::Firewalld => run("firewall-cmd", &["--permanent", &format!("--add-port={rule}")])
                .and_then(|_| run("firewall-cmd", &["--reload"])),
        }
    }
}

fn open_firewall(port: u16, report: &Report) {
    let rule = format!("{port}/tcp");
    let Some(firewall) = Firewall::running() else { return };
    match firewall.open(&rule) {
        Ok(_) => report.detail(format!("Opened {rule} in {}", firewall.name())),
        Err(error) => report.warn(error),
    }
}

/// Where to reach the relay from this server: it may listen on one address
/// only.
fn local(current: &Current) -> RelayAddress {
    let host = current.setting("HOST").unwrap_or_default().trim_matches(['[', ']']);
    let ip = host.parse::<IpAddr>().ok().filter(|ip| !ip.is_unspecified());
    RelayAddress { host: ip.unwrap_or(Ipv4Addr::LOCALHOST.into()).to_string(), port: current.port().unwrap_or(443) }
}

pub fn listen_port() -> u16 {
    Current::read().port().unwrap_or(443)
}

fn wait_healthy() -> Result<(), String> {
    let current = Current::read();
    let address = local(&current);
    let ask = if current.is_proxied() { probe::plain_http_status } else { probe::http_status };
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut last = String::from("no answer");
    while Instant::now() < deadline {
        match ask(&address, "/healthz") {
            Ok(204) => return Ok(()),
            Ok(status) => last = format!("/healthz answered {status}"),
            Err(error) => last = error,
        }
        if systemctl(&["is-failed", "--quiet", UNIT]).is_ok() {
            return Err(format!("the relay exited; see journalctl -u {UNIT}"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(format!("the relay didn't come up within a minute ({last})"))
}

/// The one-time admin invite the relay logs on its first start.
fn admin_invite() -> Option<String> {
    let log = run("journalctl", &["-u", UNIT, "--no-pager", "-o", "cat", "-n", "200"]).ok()?;
    invite_in(&log)
}

/// The newest invite link in the relay's log, text or JSON.
fn invite_in(log: &str) -> Option<String> {
    let line = log.lines().rev().find(|line| line.contains("/invite/"))?;
    let start = line.find("https://").or_else(|| line.find("http://"))?;
    Some(line[start..].split(|c: char| c.is_whitespace() || c == '"').next()?.to_owned())
}

// ---- update ------------------------------------------------------------------------------

pub enum UpdateOutcome {
    UpToDate,
    Available(String),
    Updated,
    Skipped,
}

/// `scheduled`: run by the timer, which follows the policy in update.toml.
pub fn update(check_only: bool, scheduled: bool, overrides: &Overrides, report: &Report) -> Result<UpdateOutcome, String> {
    if !is_root() {
        return Err("run hawk-setup as root (sudo)".into());
    }
    let current = installed_version().ok_or("the relay isn't installed")?;
    let settings = read_update_settings();
    if scheduled && settings.policy == "off" {
        return Ok(UpdateOutcome::Skipped);
    }
    report.step("Looking for an update");
    let release = source(overrides, &settings)?.resolve(report)?;
    let available = release.manifest.version.clone();
    if !release.manifest.is_newer_than(&current).map_err(|error| error.to_string())? {
        report.ok(format!("Up to date ({current})"));
        return Ok(UpdateOutcome::UpToDate);
    }
    if check_only || (scheduled && settings.policy != "auto") {
        report.ok(format!("{available} is available (installed: {current}). Install it with: hawk-setup update relay"));
        return Ok(UpdateOutcome::Available(available));
    }

    let staging = Staging::new()?;
    let archive = release.fetch(&artifact(), &staging.0, report)?;
    let unpacked = staging.0.join("relay");
    crate::archive::extract(&archive, &unpacked)?;
    let frontend = Frontend::of(&Current::read());
    frontend.check(&unpacked)?;

    report.step(format!("Updating {current} to {available}"));
    systemctl(&["stop", UNIT])?;
    let backup = back_up_database(&current, report)?;
    swap_in(&unpacked, frontend)?;
    systemctl(&["start", UNIT])?;
    if let Err(error) = wait_healthy() {
        report.warn(format!("The new version didn't come up: {error}"));
        let _ = systemctl(&["stop", UNIT]);
        roll_back()?;
        if let Some(backup) = &backup {
            restore_database(backup)?;
        }
        systemctl(&["start", UNIT])?;
        report.warn("Rolled back to the previous version and database");
        return Err(format!("update to {available} failed and was rolled back"));
    }
    save_installed(&available)?;
    report.ok(format!("Updated to {available}"));
    Ok(UpdateOutcome::Updated)
}

const DATABASE_FILES: [&str; 3] = ["hawk.db", "hawk.db-wal", "hawk.db-shm"];

/// Copies the database (stopped, so the copy is consistent) aside before an
/// update: a newer relay migrates it, and an older one refuses a migrated
/// database. Keeps the last three.
fn back_up_database(version: &str, report: &Report) -> Result<Option<PathBuf>, String> {
    let data = Path::new(DATA_DIR);
    if !data.join("hawk.db").exists() {
        return Ok(None);
    }
    let stamp = time_stamp();
    let backup = data.join("backups").join(format!("{stamp}-{version}"));
    fs::create_dir_all(&backup).map_err(|error| error.to_string())?;
    for name in DATABASE_FILES {
        let source = data.join(name);
        if source.exists() {
            fs::copy(&source, backup.join(name)).map_err(|error| format!("backing up {name}: {error}"))?;
        }
    }
    let (uid, gid) = hawk_ids()?;
    chown(data.join("backups"), Some(uid), Some(gid)).map_err(|error| error.to_string())?;
    report.detail(format!("Database backed up to {}", backup.display()));

    let mut backups: Vec<PathBuf> = fs::read_dir(data.join("backups"))
        .map_err(|error| error.to_string())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    backups.sort();
    while backups.len() > 3 {
        let _ = fs::remove_dir_all(backups.remove(0));
    }
    Ok(Some(backup))
}

fn restore_database(backup: &Path) -> Result<(), String> {
    let data = Path::new(DATA_DIR);
    let (uid, gid) = hawk_ids()?;
    for name in DATABASE_FILES {
        let target = data.join(name);
        let _ = fs::remove_file(&target);
        if backup.join(name).exists() {
            fs::copy(backup.join(name), &target).map_err(|error| format!("restoring {name}: {error}"))?;
            chown(&target, Some(uid), Some(gid)).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn time_stamp() -> String {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("{seconds}")
}

// ---- uninstall ---------------------------------------------------------------------------------

pub fn uninstall(delete_data: bool, report: &Report) -> Result<(), String> {
    if !is_root() {
        return Err("run hawk-setup as root (sudo)".into());
    }
    report.step("Removing the relay");
    for unit in [UPDATE_TIMER, UNIT] {
        let _ = systemctl(&["disable", "--now", unit]);
    }
    for unit in [UNIT, UPDATE_UNIT, UPDATE_TIMER] {
        let _ = fs::remove_file(unit_path(unit));
    }
    let _ = systemctl(&["daemon-reload"]);
    let _ = fs::remove_dir_all(INSTALL_DIR);
    if delete_data {
        let _ = fs::remove_dir_all(DATA_DIR);
        let _ = fs::remove_dir_all(CONFIG_DIR);
        let _ = run("userdel", &[USER]);
        report.ok("Removed, with its database, settings and TLS key");
    } else {
        report.ok(format!(
            "Removed. The database ({DATA_DIR}) and settings and TLS key ({CONFIG_DIR}) were kept: a reinstall picks \
             them up. --delete-data removes them too."
        ));
    }
    Ok(())
}

// ---- status ---------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct Summary {
    pub installed: bool,
    pub version: Option<String>,
    pub active: bool,
    pub behind_proxy: bool,
    /// The key machines see: the proxy's when there's one.
    pub pin: Option<String>,
    pub update_policy: String,
    /// The pages it serves, as in `HAWK_FRONTEND`.
    pub frontend: &'static str,
}

pub fn summary() -> Summary {
    let current = Current::read();
    let address = current.setting("PUBLIC_URL").and_then(|url| RelayAddress::parse(url).ok());
    Summary {
        installed: install_dir().join("hawk-relay").exists(),
        version: installed_version(),
        active: systemctl(&["is-active", "--quiet", UNIT]).is_ok(),
        behind_proxy: current.is_proxied(),
        pin: match address {
            Some(address) if current.is_proxied() => probe::proxied_pin(&address).ok(),
            _ => current_pin().ok(),
        },
        update_policy: read_update_settings().policy,
        frontend: Frontend::of(&current).as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_isnt_said_of_the_company_stays() {
        let before = Current::from_settings("1.0.0", "HAWK_COMPANY=Example\nHAWK_SITES=Paris, Lyon\nHAWK_FIRST_ADMIN=kim@example.com", "off");
        let first = before.first(Some("Example Ltd".into()), None, Some(String::new())).unwrap();
        assert_eq!(first, First::read("Example Ltd", "Paris, Lyon", "").unwrap());
        assert!(Current::default().first(None, Some("Paris".into()), None).unwrap_err().contains("needs a name"));
    }

    #[test]
    fn the_settings_line_says_what_is_special_and_is_read_back() {
        let private = fill(Start::Private, &Values::new()).unwrap();
        assert_eq!(settings_line(&private), "");
        let given = Values::from([("security.denied-networks".to_owned(), "192.0.2.0/24, 10.0.0.1".to_owned())]);
        let chosen = fill(Start::Public, &given).unwrap();
        let line = settings_line(&chosen);
        assert!(line.contains("limits.machines=10; ") && !line.contains("keeping.activity"), "{line}");
        let env = merged_env(&[("HAWK_SETTINGS", line)], &[], &[]).unwrap();
        let read = parse_env(&env).pop().unwrap().1;
        assert_eq!(fill(Start::Private, &read_list(&read).unwrap()).as_ref(), Ok(&chosen));

        // Installing again keeps what was chosen, but for what's said now.
        let current = Current::from_settings("1.0.0", &env, "notify");
        assert_eq!(current.fill(None, &Values::new()).as_ref(), Ok(&chosen));
        let more = current.fill(None, &read_list("limits.views=9").unwrap()).unwrap();
        assert_eq!((&*more["limits.views"], &*more["joining.who"]), ("9", "approved"));
        assert_eq!(current.fill(Some(Start::Private), &Values::new()), Ok(private));
    }

    #[test]
    fn settings_come_back_as_they_went() {
        for value in ["plain", "Hawk <hawk@example.com>", "smtp://u:p\"a's$s\\w#;`@host", " spaced ", ""] {
            let line = format!("NAME={}", quoted(value));
            assert_eq!(parse_env(&line), [("NAME".to_owned(), value.to_owned())], "{line}");
        }
        assert_eq!(quoted("Hawk <hawk@example.com>"), "Hawk <hawk@example.com>");
        let text = "# PORT=1\n; x=y\n\n PORT = 8443 \nA='b c'\nnonsense\n";
        assert_eq!(parse_env(text), [("PORT".into(), "8443".into()), ("A".into(), "b c".into())]);
    }

    #[test]
    fn a_reinstall_keeps_what_was_added_by_hand() {
        let before = parse_env("PORT=443\nHAWK_BACKUP_DIR=/srv/b\nHAWK_SMTP_URL=smtp://old\nHAWK_MAIL_FROM=a@b.c\n");
        let ours = [("PORT", "8443".to_owned())];
        let env = merged_env(&ours, &["HAWK_SMTP_URL", "HAWK_MAIL_FROM"], &before).unwrap();
        let after = parse_env(&env);
        assert_eq!(after, [("PORT".into(), "8443".into()), ("HAWK_BACKUP_DIR".into(), "/srv/b".into())]);
        // And doing it again changes nothing.
        assert_eq!(merged_env(&ours, &[], &after).unwrap(), env);
        // No setting can smuggle in another.
        assert!(merged_env(&[("PUBLIC_URL", "x\nHOST=y".into())], &[], &[]).is_err());
    }

    #[test]
    fn the_pages_stay_as_chosen() {
        for pages in [Frontend::DASHBOARD, Frontend::WEBSITE, Frontend::BOTH, Frontend::NONE] {
            assert_eq!(Frontend::parse(pages.as_str()), Ok(pages));
            let current = Current::from_settings("1.0.0", &format!("HAWK_FRONTEND={}\n", pages.as_str()), "notify");
            assert_eq!(Frontend::of(&current), pages);
        }
        assert_eq!(Frontend::parse("website, dashboard"), Ok(Frontend::BOTH));
        assert!(Frontend::parse("both").is_err() && Frontend::parse("").is_err());
        // A relay from before there was a choice.
        assert_eq!(Frontend::of(&Current::from_settings("1.0.0", "PORT=443\n", "notify")), Frontend::DASHBOARD);
    }

    #[test]
    fn only_the_chosen_pages_are_installed() {
        let folder = std::env::temp_dir().join(format!("hawk-setup-pages-test-{}", std::process::id()));
        let (unpacked, target) = (folder.join("release"), folder.join("opt"));
        for name in ["dashboard", "website"] {
            fs::create_dir_all(unpacked.join(name).join("assets")).unwrap();
            fs::write(unpacked.join(name).join("index.html"), name).unwrap();
        }
        for name in PROGRAMS {
            fs::write(unpacked.join(name), name).unwrap();
        }
        let has = |name: &str| target.join(name).exists();
        for pages in [Frontend::BOTH, Frontend::WEBSITE, Frontend::NONE, Frontend::DASHBOARD] {
            pages.check(&unpacked).unwrap();
            swap(&unpacked, &target, pages).unwrap();
            assert_eq!((has("dashboard/index.html"), has("website/index.html")), (pages.dashboard, pages.website));
            assert!(has("hawk-relay") && has("hawk-setup"));
        }
        // What was there before is kept for a rollback.
        swap(&unpacked, &target, Frontend::NONE).unwrap();
        assert!(!has("dashboard") && has("dashboard.old/index.html") && !has("website.old"));
        fs::remove_dir_all(unpacked.join("website")).unwrap();
        assert!(Frontend::DASHBOARD.check(&unpacked).is_ok());
        assert!(Frontend::BOTH.check(&unpacked).unwrap_err().contains("website/index.html"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_name_is_checked_as_before_unless_told() {
        let at = |env: &str| Current::from_settings("1.0.0", env, "notify");
        let with_dns = at("HAWK_ACME=on\nHAWK_ACME_DNS=/etc/hawk/dns.toml\n");
        assert_eq!(NameCheck::from_option(None, &with_dns), NameCheck::Dns(DnsFile::Keep));
        assert_eq!(NameCheck::from_option(Some("off".into()), &with_dns), NameCheck::Port443);
        assert_eq!(NameCheck::from_option(None, &at("HAWK_ACME=on\n")), NameCheck::Port443);
        assert!(!at("HAWK_ACME_DNS=/etc/hawk/dns.toml\n").uses_dns());
        let from = NameCheck::from_option(Some("/root/dns.toml".into()), &at(""));
        assert_eq!(from, NameCheck::Dns(DnsFile::From("/root/dns.toml".into())));
        let address = |text: &str| RelayAddress::parse(text).unwrap();
        assert!(check_automatic(&address("relay.example.com:8443"), &from).is_ok());
        assert!(check_automatic(&address("relay.example.com:8443"), &NameCheck::Port443).is_err());
        assert!(check_automatic(&address("192.0.2.1"), &from).is_err());
        assert!(!format!("{:?}", DnsFile::Text("api_token = \"hunter2\"".into())).contains("hunter2"));
    }

    #[test]
    fn the_health_check_follows_the_settings() {
        let at = |env: &str| {
            let current = Current::from_settings("1.0.0", env, "notify");
            (local(&current).display(), current.is_proxied())
        };
        let tls = "PUBLIC_URL=https://r.example.com\nTLS_CERT_PATH=/c\n";
        assert_eq!(at(&format!("HOST=[::]\nPORT=8443\n{tls}")), ("127.0.0.1:8443".into(), false));
        assert_eq!(at(&format!("HOST=192.0.2.4\n{tls}")), ("192.0.2.4".into(), false));
        let proxied = "HOST=127.0.0.1\nPORT=8080\nPUBLIC_URL=https://r.example.com\n";
        assert_eq!(at(proxied), ("127.0.0.1:8080".into(), true));
        // Nothing installed isn't a relay behind a proxy.
        assert!(!at("").1);
    }

    #[test]
    fn a_certificate_needs_its_own_key() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let folder = std::env::temp_dir().join(format!("hawk-setup-cert-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let write = |name: &str| {
            let key = rcgen::KeyPair::generate().unwrap();
            let cert = rcgen::CertificateParams::new(vec!["relay.example.com".into()]).unwrap().self_signed(&key).unwrap();
            fs::write(folder.join(format!("{name}.crt")), cert.pem()).unwrap();
            fs::write(folder.join(format!("{name}.key")), key.serialize_pem()).unwrap();
        };
        write("one");
        write("two");
        let check = |cert: &str, key: &str| check_certificate(&folder.join(cert), &folder.join(key));
        assert!(check("one.crt", "one.key").is_ok());
        let cert = check("one.crt", "one.key").unwrap();
        assert!(covers(&cert, "relay.example.com"));
        assert!(!covers(&cert, "example.com") && !covers(&cert, "192.0.2.1"));
        assert!(check("one.crt", "two.key").unwrap_err().contains("isn't the key"));
        assert!(check("one.key", "one.key").unwrap_err().contains("no certificate"));
        assert!(check("one.crt", "one.crt").unwrap_err().contains("no private key"));
        assert!(check("none.crt", "one.key").unwrap_err().contains("none.crt"));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_invite_is_found_in_either_log_format() {
        let link = "https://relay.example.com/invite/abc-_9";
        let text = format!("WARN hawk_relay: Create the admin account at: {link}\nINFO hawk_relay: listening\n");
        let json = format!("{{\"message\":\"Create the admin account at: {link}\",\"target\":\"hawk_relay\"}}\n");
        assert_eq!(invite_in(&text).as_deref(), Some(link));
        assert_eq!(invite_in(&json).as_deref(), Some(link));
        assert_eq!(invite_in("nothing here"), None);
    }
}
