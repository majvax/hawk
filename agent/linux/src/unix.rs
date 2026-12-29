use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use hawk_client::api::RelayAddress;
use hawk_client::crypto::fingerprint;
use hawk_client::tls::Pin;
use tokio::signal::unix::{SignalKind, signal};

use crate::account::{Account, Accounts};
use crate::config::Wanted;
use crate::desk::{self, Desk};
use crate::metrics::Metrics;
use crate::relay::{self, Agent, Has, features};
use crate::scripts::Scripts;
use crate::service;
use crate::transfers::{self, Files};
use crate::shells::Shells;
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
    /// Whose shells and scripts they are while nobody is signed in at the
    /// screen [default: who runs this with sudo]
    #[arg(long, value_name = "NAME")]
    user: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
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

/// Whoever ran sudo or doas, unless that was root.
fn installer() -> Option<String> {
    let name = ["SUDO_USER", "DOAS_USER"].iter().find_map(|name| std::env::var(name).ok())?;
    Account::find(&name).filter(|account| account.uid != 0).map(|account| account.name)
}

/// Enrolls it if there's a code, and changes what was said in its config.
fn set_up(paths: &Paths, setup: &Setup) -> Result<(), String> {
    let folder = Folder::open(paths)?;
    if setup.code.is_none() && folder.machine()?.is_none() {
        return Err("this computer isn't enrolled yet: get a code from \"Add machine\" in the dashboard, and add \
                    --relay and --code"
            .to_owned());
    }
    if let Some(name) = &setup.user {
        Account::find(name).ok_or_else(|| format!("there's no user {name}"))?;
    }
    let relay = setup.relay.as_deref().map(RelayAddress::parse).transpose().map_err(|error| error.to_string())?;
    let pin = setup.pin.as_deref().map(|pin| Pin::parse(pin).ok_or("that isn't a relay's key pin")).transpose()?;
    let is_on = |switch| matches!(switch, Switch::On);
    let wanted = Wanted {
        relay: relay.clone(),
        shells: setup.shell.map(is_on),
        files: setup.files.map(is_on),
        user: setup.user.clone(),
        installer: installer(),
    };
    // Before the code is used up on it.
    let file = folder.config();
    let text = file.set_up(&wanted)?;
    if let (Some(relay), Some(code)) = (&relay, &setup.code) {
        // Whether there's a screen, it says once it runs.
        let (machine, first) = runtime()?.block_on(relay::enroll(relay, pin, code, features(false)))?;
        folder.enroll(&machine, &first)?;
        println!("Enrolled. This machine's key fingerprint: {}", fingerprint(machine.key.public_key()));
    }
    file.save(&text)?;
    let config = file.load();
    let who = config.shell_user().map_or("only while someone is signed in at its screen".to_owned(), |name| {
        format!("as whoever is signed in at its screen, or else as {name}")
    });
    let shells = if config.shells() { format!("on, {who}") } else { "off".to_owned() };
    let files = if config.files() { "on" } else { "off" };
    println!("Shells and scripts are {shells}.\nFiles are {files}. That, and the rest it allows: {}", file.0.display());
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
        Accounts::Service { otherwise: config.shell_user().map(str::to_owned) }
    };
    let state = |on| if on { "on" } else { "off" };
    let (shells, files) = (state(config.shells()), state(config.files()));
    let who = match &accounts {
        Accounts::Own(account) => format!("as {}", account.name),
        Accounts::Service { .. } => "as a service".to_owned(),
    };
    tracing::info!("running {who}, with shells {shells} and files {files}; key fingerprint {}", fingerprint(machine.key.public_key()));
    runtime()?.block_on(async {
        let on = |kind| signal(kind).map_err(|error| error.to_string());
        let (mut terminate, mut interrupt) = (on(SignalKind::terminate())?, on(SignalKind::interrupt())?);
        let mut desk = Desk::start(accounts.clone(), !no_screen);
        desk.settle().await;
        let metrics = config.history_days().map(|days| Metrics::start(folder.metrics(), folder.alerts(), days));
        let scripts =
            if config.scripts() { Some(Scripts::new(folder.scripts()?, accounts.clone(), &config)) } else { None };
        let files = config.files().then(|| Files::start(accounts.clone(), &config));
        let shells = Shells::new(accounts, &config);
        let agent = Agent::new(folder, machine, config, Has { shells, scripts, files, desk, metrics })?;
        agent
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
