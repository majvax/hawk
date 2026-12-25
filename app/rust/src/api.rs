//! The functions and types Dart sees (flutter_rust_bridge reads this file).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Result, anyhow};
use flutter_rust_bridge::frb;
use hawk_client::account::Identity;
use hawk_client::api::{Api, LogIn, PendingLogIn, RelayAddress};
use hawk_client::client::{Client as Connection, Settings};
use hawk_client::protocol::{self, Command, InputEvent};
use hawk_client::session::Request;
use hawk_client::tls::Pin;

use crate::frb_generated::StreamSink;
use crate::view::{self, Screen};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub hostname: String,
    pub owner: String,
    pub role: String,
    pub online: bool,
    /// On its way back from a restart it announced.
    pub restarting: bool,
    /// Whether there's a screen, and this account's role watches it (dev
    /// doesn't).
    pub can_view: bool,
    pub has_screen: bool,
    /// Whether it can have shells, and this account's role opens them.
    pub can_shell: bool,
    pub version: Option<String>,
    /// Unix seconds.
    pub last_seen: Option<i64>,
    /// Unix seconds, when a temporary share ends.
    pub access_ends: Option<i64>,
    /// The share is used up by one viewing.
    pub single_view: bool,
    /// Who is watching; only the owner is told.
    pub watching: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    Machines { machines: Vec<Machine> },
    /// The machine let us in. `can_shell` is off too if its config says so.
    Watching { can_control: bool, can_shell: bool },
    /// Whether input gets through; if not, ask for a code and step up.
    Elevated { elevated: bool },
    /// The picture's size, once it's known or when it changes.
    VideoSize { width: u32, height: u32 },
    Stats { stats: Stats },
    /// From the machine's shells: an op, a JSON header and bytes, as in
    /// machine/service/shell.hpp.
    Shell { op: u8, header: String, data: Vec<u8> },
    /// This device can't show the video, and why.
    VideoFailed { reason: String },
    /// The PC being viewed went offline. Its view starts again by itself.
    Offline,
    /// The view was turned down, and why.
    Refused { reason: String },
    /// The machines follow, and the open view comes back.
    Connected,
    /// The link to the relay dropped; it's being made again.
    Reconnecting { reason: String },
    /// Sign in again, and why. Nothing follows.
    SignedOut { reason: String },
}

/// The last second of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub received: u32,
    pub shown: u32,
    pub kbps: u32,
    /// From a frame being decrypted to its picture being handed to the screen,
    /// on average.
    pub decode_ms: f64,
    /// To the machine and back, through the relay.
    pub round_trip_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// One relay, and the account signed in to it.
#[frb(opaque)]
pub struct Client {
    api: Arc<Api>,
    pending: tokio::sync::Mutex<Option<Box<PendingLogIn>>>,
    identity: Mutex<Option<Identity>>,
    connection: Mutex<Option<Connection>>,
    screen: Mutex<Screen>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Client {
    /// `pin` is the relay's key, for one with a self-signed certificate.
    #[frb(sync)]
    pub fn create(relay: String, pin: Option<String>) -> Result<Client> {
        let pin = pin.map(|pin| Pin::parse(&pin).ok_or_else(|| anyhow!("that pin isn't valid"))).transpose()?;
        Ok(Self {
            api: Arc::new(Api::new(RelayAddress::parse(&relay)?, pin, None)?),
            pending: tokio::sync::Mutex::new(None),
            identity: Mutex::new(None),
            connection: Mutex::new(None),
            screen: Mutex::new(Screen::default()),
        })
    }

    /// False for http://, which the app should warn about.
    #[frb(sync)]
    pub fn is_encrypted(&self) -> bool {
        self.api.relay().is_encrypted()
    }

    /// True when a code is needed next ([`Client::enter_code`]).
    pub async fn log_in(&self, email: String, password: String) -> Result<bool> {
        if let Some(reason) = view::incompatible(self.api.compatibility().await?) {
            return Err(anyhow!(reason));
        }
        match self.api.log_in(&email, &password).await? {
            LogIn::Done(signed_in) => {
                *lock(&self.identity) = Some(signed_in.identity);
                Ok(false)
            }
            LogIn::NeedsCode(pending) => {
                *self.pending.lock().await = Some(pending);
                Ok(true)
            }
        }
    }

    pub async fn enter_code(&self, code: String) -> Result<()> {
        let mut pending = self.pending.lock().await;
        let waiting = pending.as_ref().ok_or_else(|| anyhow!("sign in first"))?;
        let signed_in = self.api.finish_log_in(waiting, &code).await?;
        *lock(&self.identity) = Some(signed_in.identity);
        *pending = None;
        Ok(())
    }

    /// Connects, once after signing in, and stays connected. Reports through
    /// `events` until [`AppEvent::SignedOut`] or [`Client::log_out`].
    pub async fn run(&self, events: StreamSink<AppEvent>) {
        let Some(identity) = lock(&self.identity).take() else {
            let _ = events.add(AppEvent::SignedOut { reason: "sign in first".into() });
            return;
        };
        let (connection, news) = Connection::start(self.api.clone(), identity, Settings::default());
        *lock(&self.connection) = Some(connection);
        view::run(news, &self.connection, &self.screen, |event| events.add(event).is_ok()).await;
        *lock(&self.connection) = None;
    }

    /// Skips the wait before reconnecting, say because the app is back on
    /// the screen.
    #[frb(sync)]
    pub fn retry_now(&self) {
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.retry_now();
        }
    }

    /// Without `screen`, only for the shells: its pictures aren't decoded.
    #[frb(sync)]
    pub fn watch(&self, machine: String, screen: bool) {
        *lock(&self.screen) = Screen { wanted: screen, video: None };
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.watch(&machine);
        }
    }

    #[frb(sync)]
    pub fn stop(&self) {
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.stop();
        }
        // The decoder's thread ends with it.
        *lock(&self.screen) = Screen::default();
    }

    fn input(&self, event: InputEvent) {
        view::act(&self.connection, move |view| view.input(&event));
    }

    /// A fraction of the screen, from its top left.
    #[frb(sync)]
    pub fn move_mouse(&self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.input(InputEvent::MouseMove { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0) });
        }
    }

    #[frb(sync)]
    pub fn press_button(&self, button: MouseButton, down: bool) {
        let button = match button {
            MouseButton::Left => protocol::MouseButton::Left,
            MouseButton::Right => protocol::MouseButton::Right,
            MouseButton::Middle => protocol::MouseButton::Middle,
        };
        self.input(InputEvent::MouseButton { button, down });
    }

    /// In notches; positive is up and right.
    #[frb(sync)]
    pub fn turn_wheel(&self, x: f64, y: f64) {
        #[allow(clippy::cast_possible_truncation)]
        let units = |notches: f64| (notches * f64::from(protocol::WHEEL_DELTA)).round() as i32;
        self.input(InputEvent::Wheel { dx: units(x), dy: units(y) });
    }

    /// `code` names the physical key, as `KeyboardEvent.code` does.
    #[frb(sync)]
    pub fn press_key(&self, code: String, down: bool) {
        self.input(InputEvent::Key { code, down });
    }

    #[frb(sync)]
    pub fn type_text(&self, text: String) {
        for event in InputEvent::text(&text) {
            self.input(event);
        }
    }

    /// To the machine's shells, as [`AppEvent::Shell`] is from them.
    #[frb(sync)]
    pub fn send_shell(&self, op: u8, header: String, data: Vec<u8>) -> Result<()> {
        let header: serde_json::Value = serde_json::from_str(&header)?;
        view::act(&self.connection, move |view| view.message(Request::Shell, op, &header, &data));
        Ok(())
    }

    /// Proves the second factor again, then asks for input to get through.
    pub async fn step_up(&self, code: String) -> Result<()> {
        self.api.step_up(&code).await?;
        view::act(&self.connection, |view| Ok(Command::elevate(view.machine_id())));
        Ok(())
    }

    pub async fn log_out(&self) -> Result<()> {
        self.stop();
        // Letting go of it closes the connection, which ends run().
        *lock(&self.connection) = None;
        *lock(&self.identity) = None;
        Ok(self.api.log_out().await?)
    }
}

#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
    // Which lets everything through: the WebSocket library alone would write
    // each message to the system's log.
    log::set_max_level(log::LevelFilter::Info);
}
