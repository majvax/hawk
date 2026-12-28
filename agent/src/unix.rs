use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use hawk_client::api::RelayAddress;
use hawk_client::crypto::fingerprint;
use hawk_client::tls::Pin;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;

use crate::metrics::Metrics;
use crate::relay::{self, Agent, features};
use crate::screen;
use crate::scripts::Scripts;
use crate::shells::{Shells, User};
use crate::state::{self, Folder};

const LOOK_FOR_SCREEN: Duration = Duration::from_secs(15);

/// Shows this computer's screen, and opens shells on it, for its owner's Hawk and for whoever they share it with.
#[derive(Parser)]
#[command(name = "hawk-agent", version)]
struct Cli {
    /// Where to keep this machine's key and config [default: ~/.local/state/hawk-agent]
    #[arg(long, global = true, value_name = "FOLDER")]
    state: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Adds this computer to your account
    Enroll(Enroll),
    /// Connects to the relay and stays connected
    Run {
        /// Never show the screen, nor take the mouse and keyboard
        #[arg(long)]
        no_screen: bool,
        #[command(flatten)]
        root: Root,
    },
    /// Shows this machine's key fingerprint, to compare with the dashboard
    Fingerprint,
    /// Prints a systemd user service that runs this program
    Unit,
}

#[derive(Args)]
struct Enroll {
    /// The relay's address, as the dashboard shows it
    #[arg(long)]
    relay: String,
    /// The relay's TLS key pin, as the dashboard shows it
    #[arg(long)]
    pin: Option<String>,
    /// The one-time code from "Add machine"
    #[arg(long)]
    code: String,
    /// Shells and scripts, for the owner and "shell only" shares. Off on a new
    /// machine; left as it is on one that was enrolled before
    #[arg(long)]
    shell: Option<Switch>,
    #[command(flatten)]
    root: Root,
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Args)]
struct Root {
    /// Run as root, which makes every shell a root shell
    #[arg(long)]
    allow_root: bool,
}

impl Root {
    fn check(&self) -> Result<(), String> {
        if rustix::process::geteuid().is_root() && !self.allow_root {
            return Err("as root, every shell would be a root shell. Run it as the user the shells should be, \
                        or add --allow-root"
                .to_owned());
        }
        Ok(())
    }
}

/// Whether there's a screen to show. The agent may start before anyone has
/// signed in to a desktop, and go on after they left it.
async fn watch_for_screen(allowed: bool) -> watch::Receiver<bool> {
    let (sender, mut there) = watch::channel(false);
    if allowed {
        there.mark_unchanged();
        std::thread::spawn(move || {
            let mut said = None;
            loop {
                let found = screen::is_there();
                let news = found.as_ref().err().cloned();
                if said.as_ref() != Some(&news) {
                    match &news {
                        None => tracing::info!("the screen can be watched"),
                        Some(why) => tracing::info!("no screen to watch: {why}"),
                    }
                    said = Some(news);
                }
                if sender.send(found.is_ok()).is_err() {
                    return;
                }
                std::thread::sleep(LOOK_FOR_SCREEN);
            }
        });
        // Trying the encoders out takes a moment.
        let _ = there.changed().await;
    }
    there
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

fn start(cli: Cli) -> Result<(), String> {
    let path = || cli.state.clone().map_or_else(state::default_path, Ok);
    let runtime =
        || tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| error.to_string());
    match cli.command {
        Command::Enroll(wanted) => {
            wanted.root.check()?;
            let relay = RelayAddress::parse(&wanted.relay).map_err(|error| error.to_string())?;
            let pin = match &wanted.pin {
                Some(pin) => Some(Pin::parse(pin).ok_or("that isn't a relay's key pin")?),
                None => None,
            };
            let folder = Folder::open(&path()?)?;
            // Before the code is used up on it.
            let file = folder.config();
            let text = file.set_up(&relay, wanted.shell.map(|shell| matches!(shell, Switch::On)))?;
            let machine =
                runtime()?.block_on(relay::enroll(&relay, pin, &wanted.code, features(screen::is_there().is_ok())))?;
            folder.enroll(&machine)?;
            file.save(&text)?;
            println!("Enrolled. This machine's key fingerprint: {}", fingerprint(machine.key.public_key()));
            let shells = if file.load().shells() { "on" } else { "off" };
            println!("Shells and scripts are {shells}. That, and the rest it allows: {}", file.0.display());
            println!("Now start it: hawk-agent run");
            Ok(())
        }
        Command::Run { no_screen, root } => {
            root.check()?;
            let folder = Folder::open(&path()?)?;
            let machine = folder.machine()?.ok_or("this computer isn't enrolled yet; see hawk-agent enroll --help")?;
            let config = folder.config().load();
            if let Some(relay) = config.relay().filter(|relay| !relay.is_encrypted()) {
                tracing::warn!("{relay} isn't encrypted: what viewers see and send still is, end to end, but who they are isn't");
            }
            let user = User::current()?;
            let shells = if config.shells() { "on" } else { "off" };
            tracing::info!("running as {}, with shells {shells}; key fingerprint {}", user.name, fingerprint(machine.key.public_key()));
            runtime()?.block_on(async {
                let on = |kind| signal(kind).map_err(|error| error.to_string());
                let (mut terminate, mut interrupt) = (on(SignalKind::terminate())?, on(SignalKind::interrupt())?);
                let there = watch_for_screen(!no_screen).await;
                let metrics = config.history_days().map(|days| Metrics::start(folder.metrics(), folder.alerts(), days));
                let scripts = if config.scripts() { Some(Scripts::new(folder.scripts()?, user.home.clone())) } else { None };
                let shells = Shells::new(user, config.shell_command(), Duration::from_secs(config.keep_minutes() * 60));
                let agent = Agent::new(folder, machine, config, shells, scripts, there, metrics)?;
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
        Command::Fingerprint => {
            // Not through Folder: that would refuse while the agent runs.
            let machine = Folder::peek(&path()?)?.ok_or("this computer isn't enrolled yet")?;
            println!("{}", fingerprint(machine.key.public_key()));
            Ok(())
        }
        Command::Unit => {
            let program = std::env::current_exe().map_err(|error| error.to_string())?;
            let program = program.to_str().filter(|path| !path.contains(['"', '\\', '%', '$', '\n']));
            let program = program.ok_or("this program's path has characters systemd would misread; move it")?;
            print!("{}", include_str!("../hawk-agent.service").replace("@PROGRAM@", program));
            Ok(())
        }
    }
}
