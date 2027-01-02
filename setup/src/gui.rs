//! The installer's window: the same steps as the command line, for someone
//! who double-clicked hawk-setup.exe. The page (ui/) uses the dashboard's
//! look; everything it does goes through the commands below, which call the
//! same code the command line does and stream its progress lines to it.

use std::process::ExitCode;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::agent;
use crate::recommended::Said;
use crate::release::Overrides;
use crate::report::{Kind, Report, Sink};
use crate::setup_file;
use crate::waiting::Waiting;
use crate::windows;

struct Events(AppHandle);

#[derive(Clone, Serialize)]
struct Line {
    kind: Kind,
    text: String,
}

impl Sink for Events {
    fn line(&self, kind: Kind, text: &str) {
        let _ = self.0.emit("progress", Line { kind, text: text.to_owned() });
    }
}

#[derive(Serialize)]
struct Status {
    setup_version: &'static str,
    agent: agent::Summary,
    status_text: Option<String>,
    app: Option<String>,
    feed_configured: bool,
    /// What's new here and doesn't count yet.
    waiting: Vec<Waiting>,
    /// Files from the dashboard, in the folder this was started from.
    setup_files: setup_file::Found,
}

#[tauri::command]
fn status() -> Status {
    let agent = agent::summary();
    let status_text = agent.status.as_ref().map(crate::agent_status::describe);
    Status {
        setup_version: env!("CARGO_PKG_VERSION"),
        agent,
        status_text,
        app: crate::app::installed_version(),
        feed_configured: hawk_update::DEFAULT_FEED_URL.is_some() && hawk_update::DEFAULT_PUBLIC_KEY.is_some(),
        waiting: agent::waiting().unwrap_or_default(),
        setup_files: std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|folder| setup_file::find(folder, setup_file::now())))
            .unwrap_or_default(),
    }
}

#[tauri::command(async)]
fn preflight(relay: String, pins: Vec<String>) -> Result<Vec<agent::Check>, String> {
    let address = crate::probe::RelayAddress::parse(&relay)?;
    let pins: Vec<String> = pins.into_iter().map(|pin| pin.trim().to_owned()).filter(|pin| !pin.is_empty()).collect();
    let pins = if pins.is_empty() { agent::existing_pins() } else { pins };
    Ok(agent::preflight(Some(&address), &pins))
}

/// What the relay recommends on top of Hawk.
#[tauri::command(async)]
fn recommended(relay: String) -> Result<Said, String> {
    Ok(crate::probe::recommended(&crate::probe::RelayAddress::parse(&relay)?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentForm {
    relay: String,
    pin: String,
    code: String,
    settings: Said,
}

#[tauri::command(async)]
fn install_agent(app: AppHandle, form: AgentForm) -> Result<(), String> {
    let report = Report::new(Events(app));
    let pins = form.pin.split([',', ' ', '\n']).map(str::trim).filter(|pin| !pin.is_empty()).map(str::to_owned).collect();
    agent::install(
        agent::InstallOptions {
            relay: Some(form.relay),
            pins,
            code: Some(form.code).filter(|code| !code.trim().is_empty()),
            // The window shows what it fills in, and has it in those.
            profile: None,
            settings: form.settings,
            // The window shows what the setup file says, and has it in those.
            at_first: Said::new(),
            overrides: Overrides::default(),
            unsigned_from: None,
            wait: std::time::Duration::from_secs(90),
        },
        &report,
    )
}

#[tauri::command(async)]
fn accept(number: u64) -> Result<(), String> {
    agent::accept(number)
}

#[tauri::command(async)]
fn install_app(app: AppHandle) -> Result<(), String> {
    crate::app::install(&Overrides::default(), &Report::new(Events(app)))
}

/// The newer version available, or None when up to date.
#[tauri::command(async)]
fn check_update(app: AppHandle) -> Result<Option<String>, String> {
    match agent::update(true, &Overrides::default(), &Report::new(Events(app)))? {
        agent::UpdateOutcome::Available(version) => Ok(Some(version)),
        _ => Ok(None),
    }
}

#[tauri::command(async)]
fn update_agent(app: AppHandle) -> Result<(), String> {
    agent::update(false, &Overrides::default(), &Report::new(Events(app))).map(|_| ())
}

#[tauri::command(async)]
fn uninstall_agent(app: AppHandle, keep_data: bool) -> Result<(), String> {
    agent::uninstall(keep_data, &Report::new(Events(app)))
}

/// Closes the console Windows opened for a double-click; a console the
/// person started this from stays theirs.
fn release_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut processes = [0u32; 2];
    // SAFETY: the buffer is valid for the length passed.
    let attached = unsafe { GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32) };
    if attached == 1 {
        // SAFETY: no arguments; detaching from our own console.
        unsafe { FreeConsole() };
    }
}

/// WebView2 runs as whoever is signed in at the desktop, also when another
/// account's password started this: it couldn't open its files in that
/// administrator's folder, and the window stayed empty.
fn open_window(app: &tauri::App) -> tauri::Result<()> {
    let config = app.config();
    let mut window = tauri::WebviewWindowBuilder::from_config(app, &config.app.windows[0])?;
    if let Some(theirs) = windows::DesktopUser::find().and_then(|user| user.local_data()) {
        window = window.data_directory(theirs.join(&config.identifier));
    }
    window.build().map(|_| ())
}

pub fn run() -> ExitCode {
    // Installing a service takes an administrator; ask once, up front.
    // Development builds can skip that to look at the window.
    let skip = cfg!(debug_assertions) && std::env::var_os("HAWK_SETUP_NO_ELEVATE").is_some();
    if !windows::is_admin() && !skip {
        return if windows::relaunch_elevated() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    release_console();
    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            status,
            preflight,
            recommended,
            install_agent,
            accept,
            install_app,
            check_update,
            update_agent,
            uninstall_agent
        ])
        .setup(|app| Ok(open_window(app)?))
        .run(tauri::generate_context!());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
