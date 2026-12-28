//! hawk-agent: makes a Linux computer a Hawk machine, with its shells, its
//! numbers, and the screen of some desktops (docs/roadmap/020). It runs as an
//! ordinary user, and every shell is that user's.
//!
//! It speaks to the relay and the viewers as machine/service does on Windows,
//! and checks the owner's signatures the same way: change them together.
//!
//! - `state`: this machine's key, and what it remembers.
//! - `config`: what its owner allows here.
//! - `access`: who the owner lets in.
//! - `hub`: the viewers here now, and the encryption with each.
//! - `shells`, `pty`, `history`: the shells.
//! - `scripts`: what's sent to run here, and what came of it; `schedule`: when
//!   those that run by themselves are due.
//! - `waiting`: the scripts left for it while it was off.
//! - `metrics`: how busy the computer is, and has been.
//! - `alerts`: when that's worth telling somebody.
//! - `relay`: the connection.

#[cfg(target_os = "linux")]
mod access;
#[cfg(target_os = "linux")]
mod alerts;
#[cfg(target_os = "linux")]
mod config;
#[cfg(target_os = "linux")]
mod history;
#[cfg(target_os = "linux")]
mod hub;
#[cfg(target_os = "linux")]
mod metrics;
#[cfg(target_os = "linux")]
mod pty;
#[cfg(target_os = "linux")]
mod relay;
#[cfg(target_os = "linux")]
mod screen;
#[cfg(target_os = "linux")]
mod schedule;
#[cfg(target_os = "linux")]
mod scripts;
#[cfg(target_os = "linux")]
mod shells;
#[cfg(target_os = "linux")]
mod state;
#[cfg(target_os = "linux")]
mod unix;
#[cfg(target_os = "linux")]
mod waiting;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    unix::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("On Windows, hawk-setup installs the machine service instead.");
    std::process::exit(1);
}
