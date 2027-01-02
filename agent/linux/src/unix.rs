use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use clap::{Args, Parser, Subcommand, ValueEnum};
use hawk_client::api::{Api, RelayAddress};
use hawk_client::crypto::{fingerprint, to_base64};
use hawk_client::enrollment::Key;
use hawk_client::recommended::{self, PROFILES, Profile, Said};
use hawk_client::setup_file::{self, Contents};
use hawk_client::tls::Pin;
use tokio::signal::unix::{SignalKind, signal};

use crate::account::{Account, Accounts};
use crate::access::{Access, Notes, unix_seconds};
use crate::config::{Config, ConfigFile, Takes, Wanted};
use crate::desk::{self, Desk};
use crate::relay::{self, Agent, features};
use crate::service;
use crate::transfers;
use crate::state::{Folder, Machine, Paths, SERVICE_STATE};

/// Makes this computer a machine in its owner's Hawk: its screen, shells and health, for them and whoever they share it with.
#[derive(Parser)]
#[command(name = "hawk-agent", version)]
struct Cli {
    /// Where to keep this machine's key and config, rather than in /var/lib/hawk-agent and /etc/hawk-agent
    #[arg(long, global = true, value_name = "FOLDER", hide = true)]
    state: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Adds this computer to your account and has it start by itself; again, to change something or put a newer version in place
    Install(Setup),
    /// Removes the service, this machine's key and its config
    Uninstall {
        /// Keep the key and the config, to install it again
        #[arg(long)]
        keep_data: bool,
    },
    /// Has the service run this version, as it's set up already
    #[command(hide = true)]
    Place,
    /// Adds this computer to your account, without the service
    Enroll(Setup),
    /// Connects to the relay and stays connected: what the service does
    Run {
        /// Never show the screen, nor take the mouse and keyboard
        #[arg(long)]
        no_screen: bool,
        /// Even as root, start everything as the user this runs as
        #[arg(long, hide = true)]
        as_self: bool,
    },
    /// Shows what this machine allows, and what of it its fleet decides
    Status,
    /// Shows this machine's key fingerprint, to compare with the dashboard
    Fingerprint,
    /// Shows who was given access here, and what else lets people do more, that doesn't count yet
    Waiting {
        /// Accept all of it: it counts from now on
        #[arg(long)]
        accept: bool,
    },
    /// The helper that shows the signed-in user's screen
    #[command(hide = true)]
    Desktop,
    /// The helper that has the signed-in user's files
    #[command(hide = true)]
    Files,
}

#[derive(Args, Clone)]
struct Setup {
    /// The relay's address, as the dashboard shows it
    #[arg(long)]
    relay: Option<String>,
    /// The relay's TLS key pin, as the dashboard shows it
    #[arg(long, requires = "code")]
    pin: Option<String>,
    /// The one-time code from "Add machine". Not needed again
    #[arg(long, requires = "relay")]
    code: Option<String>,
    /// A setup file from the dashboard, instead of --relay, --pin and --code. One for many
    /// machines can be used on each of them, and again: what's in the fleet already stays as it is
    #[arg(long, value_name = "FILE", conflicts_with_all = ["relay", "pin", "code"])]
    setup_file: Option<PathBuf>,
    /// What this machine is for, which fills in the settings below that aren't given. As
    /// recommended on a new machine; left as it is otherwise
    #[arg(long, value_parser = profiles())]
    profile: Option<&'static Profile>,
    /// Shells and scripts, for the owner and "terminal only" shares. Off on a new
    /// machine; left as it is otherwise
    #[arg(long)]
    shell: Option<Switch>,
    /// Files into and out of one folder, for the owner and for shares that control or
    /// have a terminal. Off on a new machine; left as it is otherwise
    #[arg(long)]
    files: Option<Switch>,
    /// Shells and scripts as root too, for those who may. Off on a new machine; left as it
    /// is otherwise
    #[arg(long)]
    system: Option<Switch>,
    /// Which screens can be watched. All on a new machine, unless the relay recommends
    /// less; left as it is otherwise
    #[arg(long)]
    screens: Option<Screens>,
    /// Whether what's copied here can be read: "sync" for every copy as it's made, "pull" for
    /// when a viewer asks. "pull" on a new machine, unless the relay recommends less; left as it
    /// is otherwise
    #[arg(long)]
    clipboard: Option<Clipboard>,
    /// Whether shells, files and the rest that lets people do more can be turned on later
    /// from the dashboard and this machine's fleet too: "wait" for only by its fleet, and a
    /// day later. Off on a new machine, and once stricter only set back here; left as it is
    /// otherwise
    #[arg(long)]
    loosen_from_afar: Option<Loosen>,
    /// When people who are given access here later, or more of it, have it: at once, after a
    /// day, or once it's accepted with "hawk-agent waiting --accept". "auto" on a new machine,
    /// and once stricter only set back here; left as it is otherwise
    #[arg(long)]
    new_access: Option<NewAccess>,
    /// New versions of Hawk: installed as they come, once somebody says so, or never looked
    /// for. "notify" on a new machine; left as it is otherwise
    #[arg(long)]
    updates: Option<Updates>,
    /// The releases it gets, if not those this one is from
    #[arg(long)]
    channel: Option<Channel>,
    /// Where they're announced
    #[arg(long, hide = true)]
    feed_url: Option<String>,
    /// The key they're signed with
    #[arg(long, hide = true)]
    public_key: Option<String>,
}

/// The names a machine's `--profile` takes, each with what it is.
fn profiles() -> impl TypedValueParser<Value = &'static Profile> {
    let names = PROFILES.iter().map(|one| PossibleValue::new(one.name).help(one.about));
    PossibleValuesParser::new(names).map(|name| Profile::named(&name).expect("it's one of them"))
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

#[derive(Clone, Copy, ValueEnum)]
enum Updates {
    Auto,
    Notify,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum Channel {
    Stable,
    Beta,
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
}

impl Setup {
    /// What was said, by the config's keys.
    fn settings(&self) -> Said {
        let switch = |switch| match switch {
            Switch::On => "true",
            Switch::Off => "false",
        };
        let all = [
            ("shell.enabled", self.shell.map(switch)),
            ("shell.system", self.system.map(switch)),
            ("files.enabled", self.files.map(switch)),
            ("displays.shareable", self.screens.map(|screens| match screens {
                Screens::All => "all",
                Screens::Primary => "primary",
            })),
            ("clipboard.mode", self.clipboard.map(|clipboard| match clipboard {
                Clipboard::Sync => "sync",
                Clipboard::Pull => "pull",
                Clipboard::Off => "off",
            })),
            ("remote.loosen", self.loosen_from_afar.map(|loosen| match loosen {
                Loosen::On => "auto",
                Loosen::Wait => "wait",
                Loosen::Off => "machine",
            })),
            ("remote.access", self.new_access.map(|access| match access {
                NewAccess::Auto => "auto",
                NewAccess::Wait => "wait",
                NewAccess::Accept => "accept",
            })),
            ("update.policy", self.updates.map(|updates| match updates {
                Updates::Auto => "auto",
                Updates::Notify => "notify",
                Updates::Off => "off",
            })),
            ("update.channel", self.channel.map(|channel| match channel {
                Channel::Stable => "stable",
                Channel::Beta => "beta",
            })),
            ("update.manifest_url", self.feed_url.as_deref()),
            ("update.public_key", self.public_key.as_deref()),
        ];
        all.into_iter().filter_map(|(key, value)| Some((key.to_owned(), value?.to_owned()))).collect()
    }
}

/// What the relay recommends for the machines added to it: nothing, when it
/// doesn't say.
fn recommended_by(relay: &RelayAddress, pin: Option<Pin>) -> Said {
    #[derive(serde::Deserialize)]
    struct Answer {
        settings: Said,
    }
    let ask = async { Api::new(relay.clone(), pin, None)?.get::<Answer>("/api/recommended").await };
    let answer = runtime().ok().and_then(|runtime| runtime.block_on(ask).ok());
    answer.map(|answer| recommended::stricter(&answer.settings)).unwrap_or_default()
}

pub fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    // The journal has the time already.
    let log = tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_writer(std::io::stderr);
    if std::env::var_os("JOURNAL_STREAM").is_some() {
        log.without_time().with_ansi(false).init();
    } else {
        log.init();
    }
    match start(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hawk-agent: {error}");
            ExitCode::FAILURE
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| error.to_string())
}

/// What a setup file says, as if it had been typed.
fn with_file(setup: &Setup) -> Result<(Setup, Said), String> {
    let Some(path) = &setup.setup_file else { return Ok((setup.clone(), Said::new())) };
    let failed = |why: String| format!("{} {why}", path.display());
    let size = std::fs::metadata(path).map_err(|error| failed(format!("can't be read: {error}")))?.len();
    let text = if size > setup_file::MAX_SIZE { Ok(String::new()) } else { std::fs::read_to_string(path) };
    let Contents { relay, pin, code, settings, .. } =
        Contents::parse(&text.map_err(|error| failed(format!("can't be read: {error}")))?).map_err(failed)?;
    if let Some((key, value)) = settings.iter().find(|(key, value)| !recommended::can_be(key, value)) {
        return Err(failed(format!("says {key} is {value}, which this version of Hawk doesn't know")));
    }
    Ok((Setup { relay: Some(relay), pin, code: Some(code), ..setup.clone() }, settings))
}

/// Whether this computer is one of the fleet's already, on this relay.
fn is_in(folder: &Folder, relay: &RelayAddress, key: &Key) -> Result<bool, String> {
    let Some(machine) = folder.machine()? else { return Ok(false) };
    let same_relay = folder.config().load().relay().is_some_and(|had| had.machine_socket() == relay.machine_socket());
    if !same_relay || !folder.changes()?.first().is_some_and(|first| key.is_for(first)) {
        return Ok(false);
    }
    runtime()?.block_on(relay::is_known(relay, &machine, &features(false, false)))
}

/// Enrolls it if there's a code, and changes what was said in its config.
fn set_up(paths: &Paths, setup: &Setup) -> Result<(), String> {
    let (setup, by_file) = with_file(setup)?;
    let folder = Folder::open(paths)?;
    if setup.code.is_none() && folder.machine()?.is_none() {
        return Err("this computer isn't enrolled yet: get a code from \"Add machine\" in the dashboard, and add \
                    --relay and --code, or --setup-file"
            .to_owned());
    }
    let relay = setup.relay.as_deref().map(RelayAddress::parse).transpose().map_err(|error| error.to_string())?;
    let pin = setup.pin.as_deref().map(|pin| Pin::parse(pin).ok_or("that isn't a relay's key pin")).transpose()?;
    // Before the code is used up on it.
    let file = folder.config();
    let by_relay = relay.as_ref().map(|relay| recommended_by(relay, pin)).unwrap_or_default();
    let mut settings = if file.is_new() { recommended::recommended(&by_relay) } else { Said::new() };
    if file.is_new() {
        settings.extend(by_file);
    }
    if let Some(profile) = setup.profile {
        settings.extend(profile.settings(&by_relay));
    }
    settings.extend(setup.settings());
    let text = file.set_up(&Wanted { relay: relay.clone(), settings })?;
    if let (Some(relay), Some(code)) = (&relay, &setup.code) {
        // Whether there's a screen, it says once it runs.
        let features = features(false, false);
        let new = if !setup_file::is_key(code) {
            Some(runtime()?.block_on(relay::enroll(relay, pin, code, features))?)
        } else {
            let key = Key::parse(code).ok_or("that setup file is damaged: make a new one")?;
            if is_in(&folder, relay, &key)? {
                None
            } else {
                Some(runtime()?.block_on(relay::join(relay, pin, &key, &features))?)
            }
        };
        if let Some((machine, first)) = new {
            folder.enroll(&machine, &first)?;
            println!("Enrolled. This machine's key fingerprint: {}", fingerprint(machine.key.public_key()));
        } else {
            println!("This computer is in that fleet already.");
        }
    }
    file.save(&text)?;
    let config = file.load();
    let shells = if config.shells() { "on" } else { "off" };
    let files = if config.files() { "on" } else { "off" };
    println!("Shells and scripts are {shells}.\nFiles are {files}. That, and the rest it allows: {}", file.0.display());
    let (terms, wait) = (config.terms(), hours(config.terms().wait));
    match terms.access {
        Takes::Now => {}
        Takes::Later => println!("Whoever is given access here has it {wait} later."),
        Takes::Here => println!("Whoever is given access here has it once it's accepted with: sudo hawk-agent waiting --accept"),
    }
    let looser = recommended::looser(&config.chosen(), &by_relay);
    if !looser.is_empty() {
        println!("More than recommended:");
    }
    for one in looser {
        println!("  {}: {}. {}", one.label, one.name.to_lowercase(), one.opens);
    }
    Ok(())
}

fn hours(seconds: i64) -> String {
    match seconds / 3600 {
        1 => "an hour".to_owned(),
        24 => "a day".to_owned(),
        hours if hours % 24 == 0 => format!("{} days", hours / 24),
        hours => format!("{hours} hours"),
    }
}

/// The machine this computer is, also while the agent runs: [`Folder::open`]
/// would refuse then.
fn enrolled(paths: &Paths) -> Result<Machine, String> {
    let why = if rustix::process::geteuid().is_root() {
        "this computer isn't enrolled yet"
    } else {
        "you haven't enrolled this computer yourself; for the service's, run this with sudo"
    };
    Folder::peek(&paths.state)?.ok_or_else(|| why.to_owned())
}

/// What the machine goes by: its config, with what its fleets say.
fn effective(paths: &Paths, machine: &Machine) -> Result<Config, String> {
    let (file, changes) = (ConfigFile(paths.config.clone()).load(), Folder::peek_changes(&paths.state)?);
    let key = to_base64(machine.key.public_key());
    let access = Access::new(machine.id.clone(), key, &changes, Folder::peek_notes(&paths.state)?, file.terms())
        .map_err(|why| format!("what's kept of its fleet doesn't hold up ({why}); enroll again"))?;
    Ok(file.within(&access.above(unix_seconds())))
}

fn status(paths: &Paths) -> Result<(), String> {
    let machine = enrolled(paths)?;
    let config = effective(paths, &machine)?;
    println!("version   {}", env!("CARGO_PKG_VERSION"));
    if paths.state == Path::new(SERVICE_STATE) {
        println!("service   {}", if service::is_running() { "running" } else { "not running" });
    }
    println!("relay     {}", config.relay().map_or_else(|| "not set".to_owned(), |relay| relay.to_string()));
    let by = config.by_fleets();
    let now = config.chosen();
    for line in recommended::in_lines(&now, &by) {
        println!("{line}");
    }
    if now.keys().any(|key| by.contains_key(key)) {
        println!("What a fleet sets is changed on the dashboard's Fleets page.");
    }
    Ok(())
}

/// What doesn't count yet, and has it accepted.
fn waiting(paths: &Paths, accept: bool) -> Result<(), String> {
    let notes: Notes = Folder::peek_notes(&paths.state)?;
    let Some(last) = notes.waiting.last() else {
        println!("Nothing is waiting here.");
        return Ok(());
    };
    let terms = ConfigFile(paths.config.clone()).load().terms();
    for waiting in &notes.waiting {
        println!("From {}:", waiting.by);
        for (person, permissions) in &waiting.people {
            println!("  {person} {}", hawk_client::fleet::given(permissions));
        }
        if !waiting.settings.is_empty() {
            println!("  Turned on: {}", waiting.settings.replace(['+'], "").replace(',', ", "));
        }
        if accept {
            continue;
        }
        let left = (waiting.seen + terms.wait - unix_seconds()).max(0);
        match terms.access {
            Takes::Here if !waiting.people.is_empty() => println!("  It waits until it's accepted here."),
            _ => println!("  It counts in {} h {} min.", left / 3600, left % 3600 / 60),
        }
    }
    if accept {
        Folder::accept(&paths.state, last.number)?;
        println!("Accepted.");
    } else {
        println!("To accept all of it now: sudo hawk-agent waiting --accept\nTo stop any of it, take it back in the dashboard.");
    }
    Ok(())
}

fn start(cli: Cli) -> Result<(), String> {
    let paths = || cli.state.clone().map_or_else(Paths::usual, |state| Ok(Paths::within(state)));
    match cli.command {
        Command::Install(setup) => {
            service::check()?;
            let paths = Paths::usual()?;
            service::meanwhile(|| {
                set_up(&paths, &setup)?;
                service::place()
            })?;
            println!("It's running, and starts with this computer. Its log: journalctl -u hawk-agent");
            Ok(())
        }
        Command::Place => {
            service::check()?;
            service::place()
        }
        Command::Uninstall { keep_data } => {
            service::check()?;
            service::uninstall(&Paths::usual()?, keep_data)?;
            println!("Removed. If it's still in your dashboard, remove it there too.");
            Ok(())
        }
        Command::Enroll(setup) => {
            set_up(&paths()?, &setup)?;
            println!("Now start it: hawk-agent run");
            Ok(())
        }
        Command::Run { no_screen, as_self } => run(&paths()?, no_screen, as_self),
        Command::Fingerprint => {
            println!("{}", fingerprint(enrolled(&paths()?)?.key.public_key()));
            Ok(())
        }
        Command::Status => status(&paths()?),
        Command::Waiting { accept } => waiting(&paths()?, accept),
        Command::Desktop => runtime()?.block_on(desk::help()),
        Command::Files => runtime()?.block_on(transfers::help()),
    }
}

fn run(paths: &Paths, no_screen: bool, as_self: bool) -> Result<(), String> {
    let folder = Folder::open(paths)?;
    let machine = folder.machine()?.ok_or("this computer isn't enrolled yet; see hawk-agent install --help")?;
    let config = folder.config().load();
    if let Some(relay) = config.relay().filter(|relay| !relay.is_encrypted()) {
        tracing::warn!("{relay} isn't encrypted: what viewers see and send still is, end to end, but who they are isn't");
    }
    let accounts = if as_self || !rustix::process::geteuid().is_root() {
        Accounts::Own(Account::own()?)
    } else {
        Accounts::Service
    };
    let who = match &accounts {
        Accounts::Own(account) => format!("as {}", account.name),
        Accounts::Service => "as a service".to_owned(),
    };
    tracing::info!("running {who}; key fingerprint {}", fingerprint(machine.key.public_key()));
    runtime()?.block_on(async {
        let on = |kind| signal(kind).map_err(|error| error.to_string());
        let (mut terminate, mut interrupt) = (on(SignalKind::terminate())?, on(SignalKind::interrupt())?);
        let mut desk = Desk::start(accounts.clone(), !no_screen);
        desk.settle().await;
        Agent::new(folder, machine, config, accounts, desk)?
            .run(async {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = interrupt.recv() => {}
                }
            })
            .await;
        Ok(())
    })
}
