use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use hawk_client::api::{Api, RelayAddress};
use hawk_client::crypto::fingerprint;
use hawk_client::recommended::{self, Said};
use hawk_client::tls::Pin;
use tokio::signal::unix::{SignalKind, signal};

use crate::account::{Account, Accounts};
use crate::access::{Notes, unix_seconds};
use crate::config::{ConfigFile, Takes, Wanted};
use crate::desk::{self, Desk};
use crate::relay::{self, Agent, features};
use crate::service;
use crate::transfers;
use crate::state::{Folder, Paths};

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

#[derive(Args)]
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
}

#[derive(Clone, Copy, ValueEnum)]
enum Screens {
    All,
    Primary,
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

/// Enrolls it if there's a code, and changes what was said in its config.
fn set_up(paths: &Paths, setup: &Setup) -> Result<(), String> {
    let folder = Folder::open(paths)?;
    if setup.code.is_none() && folder.machine()?.is_none() {
        return Err("this computer isn't enrolled yet: get a code from \"Add machine\" in the dashboard, and add \
                    --relay and --code"
            .to_owned());
    }
    let relay = setup.relay.as_deref().map(RelayAddress::parse).transpose().map_err(|error| error.to_string())?;
    let pin = setup.pin.as_deref().map(|pin| Pin::parse(pin).ok_or("that isn't a relay's key pin")).transpose()?;
    // Before the code is used up on it.
    let file = folder.config();
    let by_relay = relay.as_ref().map(|relay| recommended_by(relay, pin)).unwrap_or_default();
    let mut settings = if file.is_new() { recommended::recommended(&by_relay) } else { Said::new() };
    settings.extend(setup.settings());
    let text = file.set_up(&Wanted { relay: relay.clone(), settings })?;
    if let (Some(relay), Some(code)) = (&relay, &setup.code) {
        // Whether there's a screen, it says once it runs.
        let (machine, first) = runtime()?.block_on(relay::enroll(relay, pin, code, features(false)))?;
        folder.enroll(&machine, &first)?;
        println!("Enrolled. This machine's key fingerprint: {}", fingerprint(machine.key.public_key()));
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
                service::install()
            })?;
            println!("It's running, and starts with this computer. Its log: journalctl -u hawk-agent");
            Ok(())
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
            // Not through Folder: that would refuse while the agent runs.
            let machine = Folder::peek(&paths()?.state)?.ok_or(if rustix::process::geteuid().is_root() {
                "this computer isn't enrolled yet"
            } else {
                "you haven't enrolled this computer yourself; for the service's, run this with sudo"
            })?;
            println!("{}", fingerprint(machine.key.public_key()));
            Ok(())
        }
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
