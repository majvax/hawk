//! hawk-agent: makes a Linux computer a Hawk machine that has shells, and
//! nothing else yet: no screen, input or files (docs/roadmap/020). It runs as
//! an ordinary user, and every shell is that user's.
//!
//! It speaks to the relay and the viewers as machine/service does on Windows,
//! and checks the owner's signatures the same way: change them together.
//!
//! - `state`: this machine's key, and what it remembers.
//! - `access`: who the owner lets in.
//! - `hub`: the viewers here now, and the encryption with each.
//! - `shells`, `pty`, `history`: the shells.
//! - `relay`: the connection.

#[cfg(unix)]
mod access;
#[cfg(unix)]
mod history;
#[cfg(unix)]
mod hub;
#[cfg(unix)]
mod pty;
#[cfg(unix)]
mod relay;
#[cfg(unix)]
mod shells;
#[cfg(unix)]
mod state;
#[cfg(unix)]
mod unix;

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    unix::main()
}

#[cfg(not(unix))]
fn main() {
    eprintln!("On Windows, hawk-setup installs the machine service instead.");
    std::process::exit(1);
}
