//! `hawk`: machines from a terminal, signed in to a relay as the dashboard
//! and the app are. On its own it's all on one screen; its commands do one
//! thing each. It's for one's own computer, where this account's key may be.

#[cfg(target_os = "linux")]
mod access;
#[cfg(target_os = "linux")]
mod account;
#[cfg(target_os = "linux")]
mod activity;
#[cfg(target_os = "linux")]
mod add;
#[cfg(target_os = "linux")]
mod alerts;
#[cfg(target_os = "linux")]
mod change;
#[cfg(target_os = "linux")]
mod config;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
mod fleet;
#[cfg(target_os = "linux")]
mod fleet_forms;
#[cfg(target_os = "linux")]
mod fleets;
#[cfg(target_os = "linux")]
mod form;
#[cfg(target_os = "linux")]
mod groups;
#[cfg(target_os = "linux")]
mod hand_over;
#[cfg(target_os = "linux")]
mod health;
#[cfg(target_os = "linux")]
mod history;
#[cfg(target_os = "linux")]
mod kept;
#[cfg(target_os = "linux")]
mod link;
#[cfg(target_os = "linux")]
mod machine;
#[cfg(target_os = "linux")]
mod machines;
#[cfg(target_os = "linux")]
mod own;
#[cfg(target_os = "linux")]
mod page;
#[cfg(target_os = "linux")]
mod permissions;
#[cfg(target_os = "linux")]
mod pick;
#[cfg(target_os = "linux")]
mod progress;
#[cfg(target_os = "linux")]
mod results;
#[cfg(target_os = "linux")]
mod relay;
#[cfg(target_os = "linux")]
mod run;
#[cfg(target_os = "linux")]
mod runner;
#[cfg(target_os = "linux")]
mod runs;
#[cfg(target_os = "linux")]
mod schedule_form;
#[cfg(target_os = "linux")]
mod schedule_page;
#[cfg(target_os = "linux")]
mod schedules;
#[cfg(target_os = "linux")]
mod screen;
#[cfg(target_os = "linux")]
mod settings;
#[cfg(target_os = "linux")]
mod setup_files;
#[cfg(target_os = "linux")]
mod sharing;
#[cfg(target_os = "linux")]
mod shell;
#[cfg(target_os = "linux")]
mod times;
#[cfg(target_os = "linux")]
mod tty;
#[cfg(target_os = "linux")]
mod ui;
#[cfg(target_os = "linux")]
mod update;

#[cfg(target_os = "linux")]
mod command {
    use std::io::IsTerminal;
    use std::process::ExitCode;

    use clap::{Parser, Subcommand};

    use crate::link::Link;
    use crate::machines::{clean, find, no_terminal, table, to_json};
    use crate::shell::{self, Ended, Wanted};
    use crate::{account, add, files, fleet, groups, history, kept, machine, now, relay, run, schedules, screen, setup_files, sharing, update};

    #[derive(Parser)]
    #[command(name = "hawk", version, about = "Your machines, from a terminal", long_about = None)]
    struct Arguments {
        #[command(subcommand)]
        command: Option<Task>,
    }

    #[derive(Subcommand)]
    enum Task {
        /// Sign in to a relay
        Login {
            /// Its address, like relay.example.com
            relay: Option<String>,
            /// The relay's pin, if its certificate is its own
            #[arg(long)]
            pin: Option<String>,
            /// The password is asked for, or read from stdin
            #[arg(long)]
            email: Option<String>,
        },
        /// Sign out, and forget this account's key here
        Logout,
        /// List the machines
        Machines {
            /// For programs to read
            #[arg(long)]
            json: bool,
        },
        /// Show how a machine is doing, and what it's made of
        Show(machine::Look),
        /// List what runs on a machine
        Processes(machine::Processes),
        /// End a process on a machine
        End(machine::End),
        /// List the programs installed on a machine
        Programs(machine::Look),
        /// List what happened on a machine lately, the newest first
        Activity(machine::Happened),
        /// List a machine's settings
        Settings(machine::Look),
        /// Change a machine's settings: `hawk set web files.enabled=off`
        Set(machine::Set),
        /// Lock, restart or shut down a machine, or have it sleep
        Power(machine::Power),
        /// Update hawk itself, or with a name, the Hawk of a machine
        ///
        /// A machine is waited for until it's back with the new version.
        Update(update::Wanted),
        /// Add a machine: makes the code to install it with, and waits for it
        ///
        /// The machine's key is checked against the code before it goes in the fleet.
        Add(add::Wanted),
        /// Open a terminal on a machine, or go back to the one left there
        Shell {
            /// Its name, or the start of it
            machine: String,
            /// As whom: user (whoever is signed in there), system, or an account's name
            #[arg(long = "as", value_name = "ACCOUNT")]
            account: Option<String>,
            /// Which shell, such as bash or PowerShell
            #[arg(long)]
            shell: Option<String>,
            /// A new one, even if one was left there
            #[arg(long)]
            new: bool,
        },
        /// Run a script on one machine, or many
        ///
        /// On one, its output comes as it's printed, and hawk ends with its exit code. On several,
        /// it's shown once they're done: what failed first, and those that said the same together.
        Run(run::Wanted),
        /// List the scripts that were sent before, and those that wait for a machine that's off
        Runs(history::Runs),
        /// List the scripts that run by themselves
        Schedules {
            /// For programs to read
            #[arg(long)]
            json: bool,
        },
        /// Have a script run by itself: every night, on Mondays, every few hours
        #[command(subcommand)]
        Schedule(schedules::Task),
        /// List who has a machine, and what they may do there
        Access(sharing::Look),
        /// Share a machine with someone, or change what they have of it
        ///
        /// It takes the place of what was shared with them there before.
        Share(sharing::Give),
        /// Take back what was shared with someone
        Unshare(sharing::Take),
        /// List the fleets
        Fleets {
            /// For programs to read
            #[arg(long)]
            json: bool,
        },
        /// Make a fleet, rename it, and set something for all its machines
        #[command(subcommand)]
        Fleet(fleet::Task),
        /// List the setup files that add many machines
        SetupFiles {
            /// For programs to read
            #[arg(long)]
            json: bool,
        },
        /// Make a setup file for many machines, or stop one
        #[command(subcommand)]
        SetupFile(setup_files::Task),
        /// Run the relay itself, for an account that may: on its own, all of it on one screen
        Relay {
            #[command(subcommand)]
            task: Option<relay::Task>,
        },
        /// Move a machine to another fleet
        Move(fleet::Move),
        /// Rename a machine
        Rename(fleet::Rename),
        /// Remove a machine, and with it everyone's access to it
        Remove(fleet::Remove),
        /// List the groups: who may do the same, and where
        Groups {
            /// For programs to read
            #[arg(long)]
            json: bool,
        },
        /// Make a group, change it, and put people in it
        #[command(subcommand)]
        Group(groups::Task),
        /// List the large changes that wait for a second person
        Proposals {
            /// For programs to read
            #[arg(long)]
            json: bool,
        },
        /// Agree to one of them, as the second person
        Agree(groups::Settle),
        /// Turn one of them down, or take your own back
        Refuse(groups::Settle),
        /// List the files in a machine's drop folder
        Files(files::List),
        /// Send files and folders to a machine's drop folder
        ///
        /// One that was interrupted goes on where it stopped, if you send it again.
        Send(files::Send),
        /// Get files from a machine's drop folder
        Get(files::Get),
        /// List the scripts you saved, for `hawk run --saved`
        Scripts {
            /// For programs to read, with the scripts themselves
            #[arg(long)]
            json: bool,
        },
    }

    pub fn main() -> ExitCode {
        let arguments = Arguments::parse();
        let runtime = tokio::runtime::Runtime::new().expect("it starts threads");
        let done = match arguments.command {
            None => everything(&runtime),
            Some(Task::Update(wanted)) if wanted.machine.is_none() => update::itself(&wanted),
            Some(Task::Relay { task: None }) => the_relay(&runtime),
            Some(task) => runtime.block_on(one(task)),
        };
        // Not waiting for what's still reading the terminal.
        runtime.shutdown_background();
        done.unwrap_or_else(|error| {
            // Some of it may be the relay's words, which don't get to move the cursor.
            let lines: Vec<String> = error.lines().map(clean).collect();
            eprintln!("hawk: {}", lines.join("\n"));
            ExitCode::FAILURE
        })
    }

    fn needs_a_terminal(help: &str) -> Result<(), String> {
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            return Ok(());
        }
        Err(format!("this needs a terminal to run in. `{help} --help` lists the commands"))
    }

    fn the_relay(runtime: &tokio::runtime::Runtime) -> Result<ExitCode, String> {
        needs_a_terminal("hawk relay")?;
        let account = runtime.block_on(account::current())?;
        relay::open(runtime.handle(), &account.api)
    }

    fn everything(runtime: &tokio::runtime::Runtime) -> Result<ExitCode, String> {
        needs_a_terminal("hawk")?;
        let mut link = runtime.block_on(async { account::current().await.map(Link::start) })?;
        let ended = screen::run(runtime, &mut link);
        runtime.block_on(link.close());
        ended.map(|()| ExitCode::SUCCESS)
    }

    async fn with_link(work: impl AsyncFnOnce(&mut Link) -> Result<ExitCode, String>) -> Result<ExitCode, String> {
        let mut link = Link::start(account::current().await?);
        let ended = work(&mut link).await;
        link.close().await;
        ended
    }

    async fn one(task: Task) -> Result<ExitCode, String> {
        match task {
            Task::Login { relay, pin, email } => {
                let account = account::log_in(kept::Store::new(), relay, pin, email).await?;
                eprintln!("Signed in to {} as {}.", account.api.relay(), clean(&account.email));
            }
            Task::Logout => {
                account::log_out().await?;
                eprintln!("Signed out.");
            }
            Task::Machines { json } => {
                let mut link = Link::start(account::current().await?);
                let ready = link.ready().await;
                let machines = std::mem::take(&mut link.machines);
                link.close().await;
                ready?;
                if json {
                    crate::print(&format!("{:#}\n", to_json(&machines)));
                } else if machines.is_empty() {
                    eprintln!("No machines yet: `hawk add` adds one.");
                } else {
                    crate::print(&table(&machines, now()));
                }
            }
            Task::Shell { machine, account, shell, new } => {
                let mut link = Link::start(account::current().await?);
                let wanted = Wanted { account: account.as_deref().map(shell::account), shell, new };
                let ended = open(&mut link, &machine, &wanted).await;
                link.close().await;
                return ended;
            }
            Task::Show(wanted) => return with_link(async |link| machine::show(link, wanted).await).await,
            Task::Processes(wanted) => return with_link(async |link| machine::processes(link, wanted).await).await,
            Task::End(wanted) => return with_link(async |link| machine::end(link, wanted).await).await,
            Task::Programs(wanted) => return with_link(async |link| machine::programs(link, wanted).await).await,
            Task::Activity(wanted) => return with_link(async |link| machine::activity(link, wanted).await).await,
            Task::Settings(wanted) => return with_link(async |link| machine::settings(link, wanted).await).await,
            Task::Set(wanted) => return with_link(async |link| machine::set(link, wanted).await).await,
            Task::Power(wanted) => return with_link(async |link| machine::power(link, wanted).await).await,
            Task::Update(update::Wanted { machine: Some(name), yes, .. }) => {
                return with_link(async |link| machine::update(link, &name, yes).await).await;
            }
            // By `main`, as it waits for no one else.
            Task::Update(_) => {}
            Task::Add(wanted) => return with_link(async |link| add::run(link, wanted).await).await,
            Task::Access(wanted) => return with_link(async |link| sharing::look(link, wanted).await).await,
            Task::Share(wanted) => return with_link(async |link| sharing::give(link, wanted).await).await,
            Task::Unshare(wanted) => return with_link(async |link| sharing::take(link, wanted).await).await,
            Task::Fleets { json } => return with_link(async |link| fleet::list(link, json).await).await,
            Task::Fleet(task) => return with_link(async |link| fleet::one(link, task).await).await,
            Task::Relay { task: Some(task) } => return relay::one(account::current().await?.api, task).await,
            // By `main`, outside of this.
            Task::Relay { task: None } => {}
            Task::SetupFiles { json } => return with_link(async |link| setup_files::list(link, json).await).await,
            Task::SetupFile(task) => return with_link(async |link| setup_files::one_of(link, task).await).await,
            Task::Move(wanted) => return with_link(async |link| fleet::goes(link, wanted).await).await,
            Task::Rename(wanted) => return with_link(async |link| fleet::renames(link, wanted).await).await,
            Task::Remove(wanted) => return with_link(async |link| fleet::removes(link, wanted).await).await,
            Task::Groups { json } => return with_link(async |link| groups::list(link, json).await).await,
            Task::Group(task) => return with_link(async |link| groups::one(link, task).await).await,
            Task::Proposals { json } => return with_link(async |link| groups::proposed(link, json).await).await,
            Task::Agree(wanted) => return with_link(async |link| groups::answer(link, wanted, true).await).await,
            Task::Refuse(wanted) => return with_link(async |link| groups::answer(link, wanted, false).await).await,
            Task::Run(wanted) => return with_link(async |link| run::run(link, wanted).await).await,
            Task::Runs(wanted) => return with_link(async |link| history::runs(link, wanted).await).await,
            Task::Schedules { json } => return with_link(async |link| schedules::list(link, json).await).await,
            Task::Schedule(task) => return with_link(async |link| schedules::one(link, task).await).await,
            Task::Files(wanted) => return with_link(async |link| files::list(link, wanted).await).await,
            Task::Send(wanted) => return with_link(async |link| files::send(link, wanted).await).await,
            Task::Get(wanted) => return with_link(async |link| files::get(link, wanted).await).await,
            Task::Scripts { json } => run::list(json).await?,
        }
        Ok(ExitCode::SUCCESS)
    }

    async fn open(link: &mut Link, machine: &str, wanted: &Wanted) -> Result<ExitCode, String> {
        link.ready().await?;
        let machine = find(&link.machines, machine)?;
        if let Some(why) = no_terminal(machine) {
            return Err(why);
        }
        let (id, name) = (machine.id.clone(), clean(&machine.name));
        match shell::run(link, &id, wanted).await {
            Ended::Cancelled => Ok(ExitCode::FAILURE),
            Ended::Running(minutes) => {
                eprintln!("\n{}", screen::left_running(&name, minutes));
                Ok(ExitCode::SUCCESS)
            }
            // As with ssh, its own.
            Ended::Exited(code) => Ok(u8::try_from(code).map_or(ExitCode::FAILURE, ExitCode::from)),
            Ended::Failed(why) => Err(why),
        }
    }
}

/// Whoever reads it may have had enough, as with `| head`.
#[cfg(target_os = "linux")]
fn print(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// For programs to read, and that's all of it.
#[cfg(target_os = "linux")]
fn printed(value: &serde_json::Value) -> Result<std::process::ExitCode, String> {
    print(&format!("{value:#}\n"));
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(target_os = "linux")]
fn now() -> i64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |elapsed| elapsed.as_secs().cast_signed())
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    command::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("hawk runs on Linux only, for now.");
    std::process::exit(1);
}
