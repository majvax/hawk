//! hawk-setup: installs, updates and removes Hawk.
//!
//! One program for every part: the agent, the app on Windows and the relay on
//! Linux. Without arguments on Windows it opens a
//! window that walks through the same steps; with a command it's a plain
//! command-line tool that never opens a window, for scripts and servers.
//!
//! It's also the updater: the agent and the relay's timer run
//! `hawk-setup update`, so an update is checked and applied the same way an
//! install is.

mod archive;
#[cfg_attr(not(windows), allow(dead_code))]
mod agent_config;
mod agent_status;
mod probe;
/// Hawk's own recommendations, as every part of it has them.
#[cfg_attr(not(windows), allow(dead_code))]
#[path = "../../client/src/recommended.rs"]
mod recommended;
/// What's in the dashboard's setup file.
#[allow(dead_code)]
#[path = "../../client/src/setup_file.rs"]
mod setup_contents;
#[cfg(unix)]
#[path = "../../client/src/company.rs"]
mod company;
#[cfg(unix)]
#[allow(dead_code)]
#[path = "../../client/src/network.rs"]
mod network;
#[cfg(unix)]
#[allow(dead_code)]
#[path = "../../client/src/relay_settings.rs"]
mod relay_settings;
mod release;
mod report;
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
mod setup_file;
#[cfg_attr(not(windows), allow(dead_code))]
mod waiting;

#[cfg(windows)]
mod app;
#[cfg(all(windows, feature = "gui"))]
mod gui;
#[cfg(windows)]
mod agent;
#[cfg(unix)]
#[path = "agent_linux.rs"]
mod agent;
#[cfg(unix)]
mod proxy;
#[cfg(unix)]
mod relay;
#[cfg(unix)]
mod wizard;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::release::Overrides;
use crate::report::Report;

/// What `update --check` exits with when a newer release is out (the
/// agent reads it).
const EXIT_UPDATE_AVAILABLE: u8 = 10;

#[derive(Parser)]
#[command(name = "hawk-setup", version, about = "Install, update and remove Hawk", long_about = None)]
struct Cli {
    /// Print only warnings and errors.
    #[arg(long, short, global = true)]
    quiet: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Install (or repair) a part of Hawk on this computer.
    Install {
        #[command(subcommand)]
        part: InstallPart,
    },
    /// Install a newer release, or with --check, only look for one.
    Update {
        part: Part,
        /// Look, don't install. Exits with 10 when one is available.
        #[arg(long)]
        check: bool,
        /// Run by the relay's timer: follow the policy in /etc/hawk/update.toml.
        #[arg(long, hide = true)]
        scheduled: bool,
        #[command(flatten)]
        source: SourceArgs,
    },
    /// Remove a part of Hawk from this computer.
    Uninstall {
        part: Part,
        /// Agent: keep the settings and the machine key, for a reinstall.
        #[arg(long)]
        keep_data: bool,
        /// Relay: also delete the database, settings and TLS key.
        #[arg(long)]
        delete_data: bool,
    },
    /// Show what's installed and how it's doing.
    Status {
        /// As JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show who was given access to this PC, and what else lets people do more,
    /// that doesn't count yet.
    Waiting {
        /// Accept all of it: it counts from now on.
        #[arg(long)]
        accept: bool,
    },
    /// certbot's deploy hook for a relay's certificate.
    #[command(hide = true)]
    RelayCertDeploy,
}

#[derive(Subcommand)]
enum InstallPart {
    /// The agent: makes this computer reachable from your relay.
    Agent {
        /// The relay's address, as the dashboard shows it with the code.
        #[arg(long)]
        relay: Option<String>,
        /// The relay's TLS key pin, shown with the code. Repeat for a backup key.
        #[arg(long = "pin")]
        pins: Vec<String>,
        /// One-time enrollment code from the dashboard (Machines > Add machine).
        #[arg(long)]
        code: Option<String>,
        /// The file the dashboard saves, instead of --relay, --pin and --code. One for
        /// many machines can be used on each of them, and again: a PC that's in the
        /// fleet already stays in it.
        #[arg(long, value_name = "FILE", conflicts_with_all = ["relay", "pins", "code"])]
        setup_file: Option<PathBuf>,
        /// What this PC is for, which fills in the settings below that aren't given. As
        /// recommended on a new machine; a repair keeps what's set.
        #[arg(long, value_parser = profiles())]
        profile: Option<&'static recommended::Profile>,
        /// What the machine may do about updates on its own.
        #[arg(long, value_enum)]
        updates: Option<Policy>,
        /// Sending files to and from one folder. Off on a new machine; a
        /// repair keeps what's set.
        #[arg(long, value_enum)]
        files: Option<Switch>,
        /// Terminals and scripts, for those who may have them. Off on a new machine; a
        /// repair keeps what's set.
        #[arg(long, value_enum)]
        shell: Option<Switch>,
        /// Those as System too, for those who may: with full control of this PC. Off on a
        /// new machine; a repair keeps what's set.
        #[arg(long, value_enum)]
        system: Option<Switch>,
        /// Which screens can be watched. All on a new machine, unless the relay
        /// recommends less; a repair keeps what's set.
        #[arg(long, value_enum)]
        screens: Option<Screens>,
        /// Whether what's copied here can be read: every copy is sent, read when asked, or
        /// off. "pull" on a new machine, unless the relay recommends less; a repair keeps
        /// what's set.
        #[arg(long, value_enum)]
        clipboard: Option<Clipboard>,
        /// Whether shells, files and the rest that lets people do more can be turned on
        /// later from the dashboard and this PC's fleet too: "wait" for only by its
        /// fleet, and a day later. Off on a new machine, and once stricter only set back
        /// here; left as it is otherwise
        #[arg(long, value_enum)]
        loosen_from_afar: Option<Loosen>,
        /// When people who are given access here later, or more of it, have it: at once,
        /// after a day, or once it's accepted with "hawk-setup waiting --accept". "auto"
        /// on a new machine, and once stricter only set back here; left as it is otherwise
        #[arg(long, value_enum)]
        new_access: Option<NewAccess>,
        /// Seconds to watch the service connect and enroll.
        #[arg(long, default_value_t = 60)]
        wait: u64,
        /// Development builds only: install these binaries without a release.
        #[arg(long, hide = true)]
        unsigned_from: Option<PathBuf>,
        #[command(flatten)]
        source: SourceArgs,
    },
    /// The relay and dashboard, as a systemd service (Linux). Without
    /// --public-url it asks for what it needs.
    Relay {
        /// Where people and machines reach it, e.g. https://relay.example.com.
        #[arg(long)]
        public_url: Option<String>,
        /// The port to listen on, when it isn't the public URL's (behind a
        /// port forward). With --tls proxy, 8080 unless told.
        #[arg(long)]
        port: Option<u16>,
        /// Unless told, the certificate that's there if it's for this
        /// address, or else a self-signed one.
        #[arg(long, value_enum)]
        tls: Option<TlsChoice>,
        /// Let's Encrypt's contact address. Only --tls certbot needs one.
        #[arg(long)]
        email: Option<String>,
        /// With --tls letsencrypt, for a relay the internet can't reach: a
        /// file with the keys to the domain's DNS, where the name is then
        /// checked. `off` goes back to checking on port 443.
        #[arg(long, value_name = "FILE")]
        dns: Option<PathBuf>,
        /// For --tls existing.
        #[arg(long)]
        cert: Option<PathBuf>,
        /// For --tls existing.
        #[arg(long)]
        key: Option<PathBuf>,
        /// Other origins allowed to use the relay (a separately hosted
        /// dashboard).
        #[arg(long = "origin")]
        origins: Vec<String>,
        /// Mail server, to verify addresses and send security notices.
        #[arg(long, requires = "mail_from")]
        smtp_url: Option<String>,
        #[arg(long, requires = "smtp_url")]
        mail_from: Option<String>,
        #[arg(long, value_enum)]
        updates: Option<Policy>,
        /// The web pages to install: `dashboard`, `website` (what Hawk is, and
        /// its docs), `dashboard,website`, or `none` for the apps only. Unless
        /// told, what's there now, or the dashboard.
        #[arg(long, value_name = "PAGES")]
        frontend: Option<String>,
        /// What a new relay is for, which fills in its settings: `private` for you
        /// and people you invite, `public` for anyone who asks, `managed` for a
        /// company's machines, or `custom`, where each has to be given with --set.
        /// Private unless told.
        #[arg(long, value_enum)]
        start: Option<StartChoice>,
        /// One of a new relay's settings, such as `limits.machines=25`. Repeat for
        /// more. `--start custom` lists them all.
        #[arg(long = "set", value_name = "SETTING=VALUE")]
        settings: Vec<String>,
        /// The company a new relay is for. Whoever makes the first account then
        /// makes its fleet, on their device.
        #[arg(long, value_name = "NAME")]
        company: Option<String>,
        /// Its sites, each a fleet inside the company's: "Paris, Lyon".
        #[arg(long, value_name = "NAMES")]
        sites: Option<String>,
        /// Whom the first account is for, by email. Only that address can have
        /// it, and with a mail server they get the invite by email.
        #[arg(long, value_name = "EMAIL")]
        first_admin: Option<String>,
        #[command(flatten)]
        source: SourceArgs,
    },
    /// Hawk's app, to view and control machines from this PC (Windows).
    App {
        #[command(flatten)]
        source: SourceArgs,
    },
}

/// The names a PC's `--profile` takes, each with what it is.
fn profiles() -> impl TypedValueParser<Value = &'static recommended::Profile> {
    let names = recommended::PROFILES.iter().map(|one| PossibleValue::new(one.name).help(one.about));
    PossibleValuesParser::new(names).map(|name| recommended::Profile::named(&name).expect("it's one of them"))
}

#[derive(Clone, Copy, ValueEnum)]
enum Part {
    Agent,
    Relay,
    App,
}

#[derive(Clone, Copy, ValueEnum)]
enum StartChoice {
    Private,
    Public,
    Managed,
    Custom,
}

#[cfg(unix)]
impl StartChoice {
    fn start(self) -> relay_settings::Start {
        match self {
            Self::Private => relay_settings::Start::Private,
            Self::Public => relay_settings::Start::Public,
            Self::Managed => relay_settings::Start::Managed,
            Self::Custom => relay_settings::Start::Custom,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Policy {
    /// Never look.
    Off,
    /// Look, and tell the owner; install when they say.
    Notify,
    /// Look, and install.
    Auto,
}

impl Policy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Notify => "notify",
            Self::Auto => "auto",
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum Screens {
    All,
    Primary,
}

#[derive(Clone, Copy, ValueEnum)]
enum Clipboard {
    Sync,
    Pull,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum Loosen {
    On,
    Wait,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum NewAccess {
    Auto,
    Wait,
    Accept,
}

/// As the config has it.
#[cfg(windows)]
trait InConfig {
    fn in_config(self) -> &'static str;
}

#[cfg(windows)]
impl InConfig for Switch {
    fn in_config(self) -> &'static str {
        match self {
            Self::On => "true",
            Self::Off => "false",
        }
    }
}

#[cfg(windows)]
impl InConfig for Screens {
    fn in_config(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Primary => "primary",
        }
    }
}

#[cfg(windows)]
impl InConfig for Clipboard {
    fn in_config(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Pull => "pull",
            Self::Off => "off",
        }
    }
}

#[cfg(windows)]
impl InConfig for Loosen {
    fn in_config(self) -> &'static str {
        match self {
            Self::On => "auto",
            Self::Wait => "wait",
            Self::Off => "machine",
        }
    }
}

#[cfg(windows)]
impl InConfig for NewAccess {
    fn in_config(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Wait => "wait",
            Self::Accept => "accept",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum TlsChoice {
    SelfSigned,
    /// The relay gets it from Let's Encrypt and renews it, over port 443.
    Letsencrypt,
    /// The same through certbot, over port 80.
    Certbot,
    Existing,
    /// The one an earlier install left.
    Keep,
    /// None: nginx, Caddy or another proxy on this server has it.
    Proxy,
}

#[derive(Args, Clone, Default)]
struct SourceArgs {
    /// Install from a downloaded release in this folder instead of the feed.
    #[arg(long)]
    from: Option<PathBuf>,
    /// The release feed, with {channel} for the channel's name. Defaults to
    /// the feed this build came from.
    #[arg(long)]
    feed_url: Option<String>,
    /// The minisign public key releases are signed with. Defaults to the one
    /// this build trusts.
    #[arg(long)]
    public_key: Option<String>,
    #[arg(long, value_enum)]
    channel: Option<ChannelChoice>,
}

#[derive(Clone, Copy, ValueEnum)]
enum ChannelChoice {
    Stable,
    Beta,
}

impl SourceArgs {
    fn overrides(&self) -> Overrides {
        Overrides {
            from: self.from.clone(),
            feed_url: self.feed_url.clone().unwrap_or_default(),
            public_key: self.public_key.clone().unwrap_or_default(),
            channel: self.channel.map(|channel| match channel {
                ChannelChoice::Stable => hawk_update::Channel::Stable,
                ChannelChoice::Beta => hawk_update::Channel::Beta,
            }),
        }
    }
}

fn main() -> ExitCode {
    let _ = rustls::crypto::ring::default_provider().install_default();

    #[cfg(all(windows, feature = "gui"))]
    if std::env::args_os().len() == 1 {
        return gui::run();
    }

    let cli = Cli::parse();
    let report = Report::terminal(cli.quiet);
    let Some(command) = cli.command else {
        use clap::CommandFactory;
        let _ = Cli::command().print_help();
        return ExitCode::from(2);
    };
    match run(command, &report) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command, report: &Report) -> Result<u8, String> {
    match command {
        Command::Install { part } => install(part, report).map(|()| 0),
        Command::Update { part, check, scheduled, source } => update(part, check, scheduled, &source.overrides(), report),
        Command::Uninstall { part, keep_data, delete_data } => uninstall(part, keep_data, delete_data, report).map(|()| 0),
        Command::Status { json } => status(json).map(|()| 0),
        Command::Waiting { accept } => waiting(accept).map(|()| 0),
        Command::RelayCertDeploy => relay_cert_deploy().map(|()| 0),
    }
}

fn unsupported(what: &str) -> String {
    let os = if cfg!(windows) { "Windows" } else { "this system" };
    format!("the {what} isn't installed on {os} by this build of hawk-setup")
}

#[allow(unused_variables)]
fn install(part: InstallPart, report: &Report) -> Result<(), String> {
    match part {
        #[cfg(windows)]
        InstallPart::Agent { relay, pins, code, setup_file, profile, updates, files, shell, system, screens, clipboard, loosen_from_afar, new_access, wait, unsigned_from, source } => {
            let (relay, pins, code, at_first) = match setup_file {
                None => (relay, pins, code, recommended::Said::new()),
                Some(path) => {
                    let file = setup_file::SetupFile::read(&path)?;
                    if file.expired(setup_file::now()) {
                        return Err(format!(
                            "{} has expired: make a new one in the dashboard (Machines > Add machine)",
                            path.display()
                        ));
                    }
                    (Some(file.relay), file.pin.into_iter().collect(), Some(file.code), file.settings)
                }
            };
            let chosen = [
                ("update.policy", updates.map(Policy::as_str)),
                ("files.enabled", files.map(InConfig::in_config)),
                ("shell.enabled", shell.map(InConfig::in_config)),
                ("shell.system", system.map(InConfig::in_config)),
                ("displays.shareable", screens.map(InConfig::in_config)),
                ("clipboard.mode", clipboard.map(InConfig::in_config)),
                ("remote.loosen", loosen_from_afar.map(InConfig::in_config)),
                ("remote.access", new_access.map(InConfig::in_config)),
            ];
            agent::install(
                agent::InstallOptions {
                    relay,
                    pins,
                    code,
                    profile,
                    settings: chosen.into_iter().filter_map(|(key, value)| Some((key.to_owned(), value?.to_owned()))).collect(),
                    at_first,
                    overrides: source.overrides(),
                    unsigned_from,
                    wait: std::time::Duration::from_secs(wait),
                },
                report,
            )
        }
        #[cfg(unix)]
        InstallPart::Agent { relay, pins, code, setup_file, profile, updates, files, shell, system, screens, clipboard, loosen_from_afar, new_access, wait, unsigned_from, source } => {
            if pins.len() > 1 {
                return Err("on Linux a machine takes one --pin".into());
            }
            // The names are the agent's own.
            fn name(value: impl ValueEnum) -> Option<OsString> {
                value.to_possible_value().map(|value| value.get_name().into())
            }
            let told = [
                ("--relay", relay.map(Into::into)),
                ("--pin", pins.into_iter().next().map(Into::into)),
                ("--code", code.map(Into::into)),
                ("--setup-file", setup_file.map(Into::into)),
                ("--profile", profile.map(|profile| profile.name.into())),
                ("--updates", updates.and_then(name)),
                ("--files", files.and_then(name)),
                ("--shell", shell.and_then(name)),
                ("--system", system.and_then(name)),
                ("--screens", screens.and_then(name)),
                ("--clipboard", clipboard.and_then(name)),
                ("--loosen-from-afar", loosen_from_afar.and_then(name)),
                ("--new-access", new_access.and_then(name)),
                ("--channel", source.channel.and_then(name)),
                ("--feed-url", source.feed_url.clone().map(Into::into)),
                ("--public-key", source.public_key.clone().map(Into::into)),
            ];
            let arguments = told.into_iter().filter_map(|(option, value): (_, Option<OsString>)| Some([option.into(), value?]));
            agent::install(
                agent::InstallOptions {
                    arguments: arguments.flatten().collect(),
                    overrides: source.overrides(),
                    unsigned_from,
                    wait: std::time::Duration::from_secs(wait),
                },
                report,
            )
        }
        #[cfg(windows)]
        InstallPart::App { source } => app::install(&source.overrides(), report),
        #[cfg(unix)]
        InstallPart::Relay {
            public_url,
            port,
            tls,
            email,
            dns,
            cert,
            key,
            origins,
            smtp_url,
            mail_from,
            updates,
            frontend,
            start,
            settings,
            company,
            sites,
            first_admin,
            source,
        } => {
            let is_told = company.is_some() || sites.is_some() || first_admin.is_some();
            let first = is_told.then(|| relay::Current::read().first(company, sites, first_admin)).transpose()?;
            let given = relay_settings::read_list(&settings.join("\n")).map_err(|error| format!("--set: {error}"))?;
            let mail = smtp_url.zip(mail_from).map(|(url, from)| relay::Mail::Server { url, from });
            let policy = updates.map(|policy| policy.as_str().to_owned());
            let frontend = frontend.map(|pages| relay::Frontend::parse(&pages).map_err(|error| format!("--frontend: {error}")));
            let frontend = frontend.transpose()?;
            if dns.is_some() && !matches!(tls, None | Some(TlsChoice::Letsencrypt)) {
                return Err("--dns goes with --tls letsencrypt".into());
            }
            let tls = tls.or(dns.is_some().then_some(TlsChoice::Letsencrypt));
            let check = relay::NameCheck::from_option(dns, &relay::Current::read());
            let Some(public_url) = public_url else {
                let given = wizard::Given {
                    port,
                    tls: tls.map(|tls| match tls {
                        TlsChoice::SelfSigned => wizard::Certificate::SelfSigned,
                        TlsChoice::Letsencrypt if check != relay::NameCheck::Port443 => wizard::Certificate::Dns,
                        TlsChoice::Letsencrypt | TlsChoice::Certbot => wizard::Certificate::LetsEncrypt,
                        TlsChoice::Existing => wizard::Certificate::Own,
                        TlsChoice::Keep => wizard::Certificate::Keep,
                        TlsChoice::Proxy => wizard::Certificate::Proxy,
                    }),
                    email,
                    dns: match check {
                        relay::NameCheck::Dns(relay::DnsFile::From(path)) => Some(path),
                        _ => None,
                    },
                    cert,
                    key,
                    pages: frontend,
                    mail,
                    policy,
                    start: start.map(StartChoice::start),
                    settings: given,
                    first,
                };
                return wizard::run(given, origins, source.overrides(), report);
            };
            let tls = match tls {
                None => relay::default_tls(&public_url),
                Some(TlsChoice::SelfSigned) => relay::Tls::SelfSigned,
                Some(TlsChoice::Letsencrypt) => relay::Tls::Automatic { email, check },
                Some(TlsChoice::Certbot) => relay::Tls::Certbot {
                    email: email.ok_or("--tls certbot needs --email for Let's Encrypt")?,
                },
                Some(TlsChoice::Existing) => relay::Tls::Existing {
                    cert: cert.ok_or("--tls existing needs --cert")?,
                    key: key.ok_or("--tls existing needs --key")?,
                },
                Some(TlsChoice::Keep) => relay::Tls::Keep,
                Some(TlsChoice::Proxy) => relay::Tls::Proxy,
            };
            let current = relay::Current::read();
            // One that's there keeps its own, unless told.
            let is_told = start.is_some() || !given.is_empty();
            let settings = (is_told || !current.has_data).then(|| current.fill(start.map(StartChoice::start), &given));
            let settings = settings.transpose()?;
            relay::install(
                relay::InstallOptions {
                    public_url,
                    listen_port: port,
                    tls,
                    origins,
                    mail: mail.unwrap_or(relay::Mail::Keep),
                    policy,
                    settings,
                    first,
                    frontend,
                    overrides: source.overrides(),
                },
                report,
            )
        }
        #[allow(unreachable_patterns)]
        InstallPart::Relay { .. } => Err(unsupported("relay (it runs on Linux)")),
        #[allow(unreachable_patterns)]
        InstallPart::App { .. } => Err(unsupported("app this way (on Linux, download it from the release)")),
    }
}

#[allow(unused_variables)]
fn update(part: Part, check: bool, scheduled: bool, overrides: &Overrides, report: &Report) -> Result<u8, String> {
    // The service reads the first line of a check: the version, or nothing.
    let available = |version: &str| {
        println!("{version}");
        EXIT_UPDATE_AVAILABLE
    };
    match part {
        Part::Agent => match agent::update(check, overrides, report)? {
            agent::UpdateOutcome::Available(version) => Ok(available(&version)),
            agent::UpdateOutcome::UpToDate | agent::UpdateOutcome::Updated => Ok(0),
        },
        #[cfg(unix)]
        Part::Relay => match relay::update(check, scheduled, overrides, report)? {
            relay::UpdateOutcome::Available(version) if check => Ok(available(&version)),
            _ => Ok(0),
        },
        #[cfg(windows)]
        Part::App => app::install(overrides, report).map(|()| 0),
        #[allow(unreachable_patterns)]
        _ => Err(unsupported("part")),
    }
}

#[allow(unused_variables)]
fn uninstall(part: Part, keep_data: bool, delete_data: bool, report: &Report) -> Result<(), String> {
    match part {
        Part::Agent => agent::uninstall(keep_data, report),
        #[cfg(windows)]
        Part::App => app::uninstall(report),
        #[cfg(unix)]
        Part::Relay => relay::uninstall(delete_data, report),
        #[allow(unreachable_patterns)]
        _ => Err(unsupported("part")),
    }
}

fn status(json: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let agent = agent::summary();
        let app = app::installed_version();
        if json {
            let value = serde_json::json!({ "agent": agent, "app": app });
            println!("{}", serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?);
            return Ok(());
        }
        println!("Agent");
        if agent.installed {
            println!("  version   {}", agent.version.as_deref().unwrap_or("unknown"));
            println!("  service   {}", agent.service.as_deref().unwrap_or("missing"));
            if let Some(status) = &agent.status {
                println!("  status    {}", agent_status::describe(status));
            }
            if agent.settings_read || windows::is_admin() {
                println!("  relay     {}", agent.relay.as_deref().unwrap_or("not set"));
                for line in agent.allows() {
                    println!("  {line}");
                }
                if agent.by_fleet.keys().any(|key| agent.settings.contains_key(key)) {
                    println!("  What a fleet sets is changed on the dashboard's Fleets page.");
                }
            } else {
                println!("  settings  run this as an administrator to see them");
            }
        } else if let Some(service) = &agent.service {
            println!("  service   {service}, registered by an earlier install (install-agent.ps1)");
            println!("            run hawk-setup install agent --relay <address> to take it over");
        } else {
            println!("  not installed");
        }
        println!("App");
        println!("  {}", app.map_or_else(|| "not installed".to_owned(), |version| format!("version   {version}")));
    }
    #[cfg(unix)]
    {
        let (agent, relay) = (agent::summary(), relay::summary());
        if json {
            let value = serde_json::json!({ "agent": agent, "relay": relay });
            println!("{}", serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?);
            return Ok(());
        }
        println!("Agent");
        agent.print();
        println!("Relay");
        if relay.installed {
            println!("  version   {}", relay.version.as_deref().unwrap_or("unknown"));
            println!("  running   {}", if relay.active { "yes" } else { "no" });
            match relay.behind_proxy {
                true => match &relay.pin {
                    Some(pin) => println!("  proxy     passes requests on\n  pin       {pin} (the proxy's)"),
                    None => println!("  proxy     doesn't pass requests on to the relay yet"),
                },
                false => println!("  pin       {}", relay.pin.as_deref().unwrap_or("no certificate")),
            }
            println!("  pages     {}", relay.frontend);
            println!("  updates   {}", relay.update_policy);
        } else {
            println!("  not installed");
        }
    }
    Ok(())
}

#[allow(unused_variables)]
fn waiting(accept: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        if !windows::is_admin() {
            return Err("run hawk-setup as an administrator".into());
        }
        let all = agent::waiting()?;
        let Some(last) = all.last() else {
            println!("Nothing is waiting here.");
            return Ok(());
        };
        for waiting in &all {
            println!("From {}:", waiting.by);
            waiting.lines.iter().for_each(|line| println!("  {line}"));
            if !accept {
                println!("  {}", waiting.when());
            }
        }
        if accept {
            agent::accept(last.number)?;
            println!("Accepted.");
        } else {
            println!("To accept all of it now: hawk-setup waiting --accept\nTo stop any of it, take it back in the dashboard.");
        }
        Ok(())
    }
    #[cfg(unix)]
    agent::waiting(accept)
}

fn relay_cert_deploy() -> Result<(), String> {
    #[cfg(unix)]
    return relay::deploy_hook();
    #[cfg(not(unix))]
    Err(unsupported("relay"))
}
