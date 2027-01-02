//! hawk-agent: makes a Linux computer a Hawk machine, with its shells, its
//! numbers, and the screen of some desktops (docs/roadmap/020). It runs as a
//! service, and what it starts for viewers is the signed-in user's.
//!
//! It speaks to the relay and the viewers as agent/windows/service does on Windows,
//! and checks the owner's signatures the same way: change them together.
//!
//! - `state`: this machine's key, and what it remembers.
//! - `account`: whose the shells, scripts and screen are.
//! - `config`: what its owner allows here.
//! - `helper`: this program as that user, for what is theirs.
//! - `desk`, `screen`: the desktop, from the agent and as its user.
//! - `transfers`, `files`: what's sent here and fetched, likewise; `unpack`:
//!   whole folders.
//! - `access`: who the owner lets in.
//! - `hub`: the viewers here now, and the encryption with each.
//! - `shells`, `pty`, `history`: the shells.
//! - `sign_in`: an account's password, for who may use any they know that of.
//! - `scripts`: what's sent to run here, and what came of it; `schedule`: when
//!   those that run by themselves are due.
//! - `waiting`: the scripts left for it while it was off.
//! - `metrics`: how busy the computer is, and has been.
//! - `alerts`: when that's worth telling somebody.
//! - `relay`: the connection.
//! - `service`: installing it.
//! - `updater`: newer versions of it.

#[cfg(target_os = "linux")]
mod access;
#[cfg(target_os = "linux")]
mod account;
#[cfg(target_os = "linux")]
mod alerts;
#[cfg(target_os = "linux")]
mod config;
#[cfg(target_os = "linux")]
mod desk;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
mod helper;
#[cfg(target_os = "linux")]
mod history;
#[cfg(target_os = "linux")]
mod hub;
#[cfg(target_os = "linux")]
mod metrics;
#[cfg(target_os = "linux")]
mod pty;
#[cfg(target_os = "linux")]
mod pictures;
#[cfg(target_os = "linux")]
mod power;
#[cfg(target_os = "linux")]
mod relay;
#[cfg(target_os = "linux")]
mod screen;
#[cfg(target_os = "linux")]
mod schedule;
#[cfg(target_os = "linux")]
mod scripts;
#[cfg(target_os = "linux")]
mod service;
#[cfg(target_os = "linux")]
mod shells;
#[cfg(target_os = "linux")]
mod sign_in;
#[cfg(target_os = "linux")]
mod state;
#[cfg(target_os = "linux")]
mod transfers;
#[cfg(target_os = "linux")]
mod unix;
#[cfg(target_os = "linux")]
mod unpack;
#[cfg(target_os = "linux")]
mod updater;
#[cfg(target_os = "linux")]
mod waiting;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    unix::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("This is the agent for Linux. On Windows, hawk-setup installs the other one.");
    std::process::exit(1);
}
