use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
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
    /// Where to keep this machine's key [default: ~/.local/state/hawk-agent]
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
        /// How long a shell goes on once nobody has it open; 0 ends it with its view
        #[arg(long, value_name = "MINUTES", default_value_t = 480, value_parser = clap::value_parser!(u64).range(..=10080))]
        keep: u64,
        /// Never show the screen, nor take the mouse and keyboard: shells only
        #[arg(long)]
        no_screen: bool,
        /// How long to remember how busy the computer was; 0 never measures it
        #[arg(long, value_name = "DAYS", default_value_t = 30, value_parser = clap::value_parser!(u32).range(..=90))]
        history_days: u32,
        /// Never run scripts sent to this machine
        #[arg(long)]
        no_scripts: bool,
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
    #[command(flatten)]
    root: Root,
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
            let machine = runtime()?.block_on(relay::enroll(relay, pin, &wanted.code, features(screen::is_there().is_ok(), true)))?;
            folder.enroll(&machine)?;
            println!("Enrolled. This machine's key fingerprint: {}", fingerprint(machine.key.public_key()));
            println!("Now start it: hawk-agent run");
            Ok(())
        }
        Command::Run { keep, no_screen, history_days, no_scripts, root } => {
            root.check()?;
            let folder = Folder::open(&path()?)?;
            let machine = folder.machine()?.ok_or("this computer isn't enrolled yet; see hawk-agent enroll --help")?;
            if !machine.relay.is_encrypted() {
                tracing::warn!("{} isn't encrypted: shells still are, end to end, but who opens one isn't", machine.relay);
            }
            let user = User::current()?;
            tracing::info!("shells open as {}; key fingerprint {}", user.name, fingerprint(machine.key.public_key()));
            runtime()?.block_on(async {
                let on = |kind| signal(kind).map_err(|error| error.to_string());
                let (mut terminate, mut interrupt) = (on(SignalKind::terminate())?, on(SignalKind::interrupt())?);
                let there = watch_for_screen(!no_screen).await;
                let metrics = (history_days > 0).then(|| Metrics::start(folder.metrics(), folder.alerts(), history_days));
                let scripts = if no_scripts { None } else { Some(Scripts::new(folder.scripts()?, user.home.clone())) };
                let shells = Shells::new(user, Duration::from_secs(keep * 60));
                let agent = Agent::new(folder, machine, shells, scripts, there, metrics)?;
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
