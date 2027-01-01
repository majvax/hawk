//! The client side of Hawk, for the native apps: signing in, the connection
//! to the relay, and the end-to-end encryption between this device and a
//! machine. No UI, and no video decoding: it hands over access units.
//!
//! It speaks the same formats as the web dashboard (e2e.ts and keys.ts in
//! dashboard/src/security), the relay (relay/src/e2e.rs) and the machine
//! (agent/windows/service/e2e.cpp). `tests/vectors.json` is made by the dashboard's
//! code and checked by both.
//!
//! - [`api`]: the relay's HTTP API, and signing in ([`api::Api::log_in`]).
//! - [`account`]: what a password turns into, and the identity key.
//! - [`trust`]: whether a machine's key is the one its fleet vouches for.
//! - [`fleet`]: who may do what, from the list of changes they signed.
//! - [`fleets`]: those lists, from the relay and back.
//! - [`may`]: the permissions there are.
//! - [`recommended`]: what a machine should allow until somebody wants more.
//! - [`relay_settings`]: what a relay can be set to, and [`network`] its addresses.
//! - `relay_pages`: running a relay from a terminal, with the feature of that name.
//! - [`company`]: what a new relay is told of the company it's for.
//! - [`session`]: one encrypted view of a machine.
//! - [`socket`]: the live connection, and [`view`] what to do with it.
//! - [`saved`]: scripts the relay keeps for the account, sealed.
//! - [`results`]: how scripts went, as machines leave it there.
//! - [`waiting`]: scripts left there for machines that are off.
//! - [`alerts`]: what a phone hears with the app closed.
//! - `files`: sending and fetching them, with the feature of that name.
//! - `vault`: the system's store for secrets, with the feature of that name.
//! - [`client`]: both of those kept up across dropped links. Apps start here.

pub mod account;
pub mod alerts;
pub mod api;
pub mod client;
pub mod company;
pub mod crypto;
pub mod enrollment;
#[cfg(feature = "files")]
pub mod files;
pub mod fleet;
pub mod fleets;
pub mod may;
pub mod network;
pub mod protocol;
pub mod recommended;
#[cfg(feature = "relay-pages")]
pub mod relay_pages;
pub mod relay_settings;
pub mod results;
pub mod saved;
pub mod session;
pub mod setup_file;
pub mod socket;
pub mod statement;
pub mod tls;
pub mod trust;
#[cfg(feature = "vault")]
pub mod vault;
pub mod view;
pub mod waiting;
