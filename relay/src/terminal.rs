//! Managing the relay from its own computer: `hawk-relay status`, `users`,
//! `invite` and the rest (see [`USAGE`]).
//!
//! The commands ask the running relay over a Unix socket beside the
//! database (`HAWK_ADMIN_SOCKET`), so what they do is what the Admin tab
//! does: dashboards close at once, and it's in the activity log. There's no
//! password: the socket answers root and the relay's own user, who can read
//! the database and its key anyway. That's checked twice, by the file's
//! mode (0600) and by asking the kernel who connected.
//!
//! They show every machine's name and whether it's online, like the admin's
//! activity log. Once a relay has a mode (issue #27), a private one won't.
//!
//! One line of JSON each way per connection, between two copies of the same
//! binary; the format isn't an interface. `--json` is.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tracing::{info, warn};

use crate::acme::{Certificates, Progress};
use crate::admin::{self, Actor};
use crate::audit::{Details, Kind};
use crate::backup;
use crate::error::ApiError;
use crate::joining::{self, AskingView};
use crate::limits;
use crate::relay_groups::Powers;
use crate::settings::{self, SettingView};
use crate::sight::{self, MachineLine, Sight};
use crate::{AppState, auth, db, protocol, relay_groups};

mod screen;

pub const USAGE: &str = "\
hawk-relay                      run the relay

Manage the relay running on this computer, as root or as its own user:
  manage                        all of this on one screen, kept up to date
  status                        version, address, certificate, connections, backups
  users                         the accounts
  machines                      the machines, whose they are, and which are online
  activity                      what happened lately: sign-ins, views, changes
  invite                        make an invite link, for one new account
  asking                        those who asked for an account and wait for an answer
  approve <email>               let one of them in
  refuse <email>                or not, which deletes what they entered
  disable <email>               sign someone out and keep them out
  enable <email>                let them back in
  groups                        who may run the relay, and which part of it
  add-to-group <email> <group>  put someone in one of them
  take-out <email> <group>      and take them out
  settings                      what this relay is set to
  set <setting> <value>         change one: set keeping.activity 365
  unset <setting>               back to what it was before anybody changed it
  limits <email>                what an account can take up
  limit <email> <limit> <value> give it its own: limit kim@example.com limits.views 5,
                                or `relay` for the same as everyone
  reset-two-factor <email>      for someone who lost their second factor and recovery codes
  clear-networks <email>        lift an account's limits on where it can be used from
  backup                        back up the database now
  update [--check]              install the newest release (or only look for one)

  --json                        status, users, limits, asking, groups, settings, machines, activity, invite, backup: for
                                scripts
  --socket <path>               the relay's admin socket, when it isn't found by itself

  --version                     the version
  healthcheck                   exit 0 if the relay answers, 1 if not";

/// Where hawk-setup and the Docker image keep the relay's data. Looked in
/// when the environment doesn't say, as in a plain `sudo hawk-relay users`.
pub const INSTALLED_DATA_DIR: &str = "/var/lib/hawk";
const SOCKET_NAME: &str = "admin.sock";
/// A request is one line, at most a full list of networks; an answer lists
/// every account.
const MAX_REQUEST: u64 = 32 * 1024;
const MAX_ANSWER: u64 = 64 * 1024 * 1024;
/// Less than this left and the screen shows the certificate as a problem:
/// certbot renews at 30 days.
const CERTIFICATE_SOON: i64 = 14 * 86400;
/// How far back `activity` goes. The dashboard has the rest, with filters.
const ACTIVITY_LINES: i64 = 100;
/// For the request to come, and the answer to be read.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// A backup of a large database takes a while.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
enum Request {
    Status,
    Users,
    Machines,
    Activity,
    Invite,
    /// Those who wait to be approved (crate::joining).
    Asking,
    Answer { email: String, approve: bool },
    SetDisabled { email: String, disabled: bool },
    ResetTwoFactor { email: String },
    /// What an account can take up (crate::limits).
    Limits { email: String },
    /// None for what everyone may.
    Limit { email: String, limit: String, value: Option<String> },
    Groups,
    SetMember { email: String, group: String, member: bool },
    Settings,
    /// None for what it is until somebody changes it.
    Set { setting: String, value: Option<String> },
    Backup,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Ok(serde_json::Value),
    Error(String),
}

// ---- what `--json` prints ------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    version: String,
    protocol: u32,
    started_at: i64,
    address: String,
    /// None when the relay serves plain HTTP, for a proxy in front.
    tls: Option<Tls>,
    users: usize,
    disabled_users: usize,
    pending_invites: usize,
    asking: usize,
    machines: usize,
    machines_online: usize,
    dashboards: usize,
    views: usize,
    database_bytes: i64,
    /// None when they're off.
    backups: Option<Backups>,
    mail: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tls {
    pin: String,
    /// None when the certificate's dates can't be read, or it's the
    /// self-signed one of a relay still waiting for its first.
    expires_at: Option<i64>,
    /// The relay gets its certificate itself.
    #[serde(default)]
    automatic: bool,
    /// Why there's no (new) certificate, and when it's tried again.
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    next_try: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Backups {
    dir: String,
    every_hours: u64,
    keep: usize,
    last_at: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserLine {
    email: String,
    /// Of those who run the relay.
    groups: Vec<String>,
    disabled: bool,
    two_factor: bool,
    limited_networks: bool,
    /// Limits of its own on what it can take up.
    own_limits: bool,
    created_at: i64,
    machines: usize,
    /// None when the settings don't show which are online.
    machines_online: Option<usize>,
}

/// Of those who run the relay (see [`crate::relay_groups`]).
#[derive(Debug, Serialize, Deserialize)]
struct GroupLine {
    name: String,
    /// `*` for everything.
    permissions: Vec<String>,
    people: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivityLine {
    at: i64,
    kind: String,
    /// The account that did it. None for an unknown one, or the terminal.
    who: Option<String>,
    from_terminal: bool,
    /// The account it was done to, when that's another.
    about: Option<String>,
    machine: Option<String>,
    ip: Option<String>,
    reason: Option<String>,
    /// What it's called: the setting, the group, the machine's new name.
    name: Option<String>,
    /// What that setting is now.
    value: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Activity {
    /// Newest first.
    events: Vec<ActivityLine>,
    /// Whether what's done on machines is in there.
    machines: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Invite {
    url: String,
    expires_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Written {
    path: String,
}

// ---- the relay's side ----------------------------------------------------

/// Where the relay's certificate comes from.
pub enum Certificate {
    /// Files, read at startup: when it expires.
    File(Option<i64>),
    Automatic(Arc<Certificates>),
}

impl Certificate {
    fn status(&self, pin: String) -> Tls {
        match self {
            Self::File(expires_at) => {
                Tls { pin, expires_at: *expires_at, automatic: false, error: None, next_try: None }
            }
            Self::Automatic(certificates) => {
                let Progress { expires_at, error, next_try } = certificates.progress();
                Tls { pin, expires_at, automatic: true, error, next_try }
            }
        }
    }
}

/// What the answers need beyond the state every handler shares.
pub struct Relay {
    pub state: AppState,
    pub base_url: String,
    pub started_at: i64,
    pub certificate: Certificate,
    pub db_path: PathBuf,
    pub backup_dir: Option<PathBuf>,
}

/// `HAWK_ADMIN_SOCKET`: a path, or `off`. Beside the database by default,
/// the one place the relay can always write.
pub fn socket_path(setting: Option<&str>, db_path: &Path) -> Option<PathBuf> {
    match setting.map(str::trim).filter(|setting| !setting.is_empty()) {
        Some("off") => None,
        Some(path) => Some(PathBuf::from(path)),
        None => Some(db_path.with_file_name(SOCKET_NAME)),
    }
}

/// The socket, readable by the relay's own user only. One left by a relay
/// that's gone is replaced; one that still answers isn't.
fn bind(path: &Path) -> Result<UnixListener, String> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if !found.file_type().is_socket() => return Err("something else has that name".into()),
        Ok(_) if UnixStream::connect(path).is_ok() => return Err("another relay is using it".into()),
        Ok(_) => std::fs::remove_file(path).map_err(|error| error.to_string())?,
        Err(_) => {}
    }
    let listener = UnixListener::bind(path).map_err(|error| error.to_string())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|error| error.to_string())?;
    listener.set_nonblocking(true).map_err(|error| error.to_string())?;
    Ok(listener)
}

/// The user this process runs as, as the kernel tells it to a peer.
fn own_uid() -> std::io::Result<u32> {
    let (one, _other) = tokio::net::UnixStream::pair()?;
    Ok(one.peer_cred()?.uid())
}

/// Listens for the commands. Without a socket the relay still runs: some
/// folders (a volume shared from Windows or macOS) can't hold one.
pub fn spawn(relay: Relay, path: &Path) {
    let listening = bind(path).and_then(|listener| {
        let listener = tokio::net::UnixListener::from_std(listener).map_err(|error| error.to_string())?;
        Ok((listener, own_uid().map_err(|error| error.to_string())?))
    });
    let (listener, own_uid) = match listening {
        Ok(listening) => listening,
        Err(error) => {
            warn!(socket = %path.display(), %error, "no admin socket: hawk-relay's commands can't reach this relay");
            return;
        }
    };
    info!(socket = %path.display(), "hawk-relay's commands are answered (try `hawk-relay status`)");
    let relay = Arc::new(relay);
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let relay = Arc::clone(&relay);
                    tokio::spawn(async move {
                        // Whoever asked is gone: nobody to tell.
                        let _ = serve(&relay, stream, own_uid).await;
                    });
                }
                // Out of file descriptors, say: don't spin.
                Err(error) => {
                    warn!(%error, "admin socket: accepting failed");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    });
}

fn allowed(uid: u32, own_uid: u32) -> bool {
    uid == 0 || uid == own_uid
}

async fn serve(relay: &Relay, mut stream: tokio::net::UnixStream, own_uid: u32) -> std::io::Result<()> {
    let peer = stream.peer_cred()?;
    // Read whoever it's from: closing on what they sent could lose them the
    // answer.
    let mut line = String::new();
    {
        let (reading, _) = stream.split();
        let mut reading = tokio::io::BufReader::new(reading.take(MAX_REQUEST));
        tokio::time::timeout(IO_TIMEOUT, reading.read_line(&mut line)).await??;
    }
    let answer = if allowed(peer.uid(), own_uid) {
        match serde_json::from_str::<Request>(&line) {
            Ok(request) => answer(relay, request).await,
            // The binary was replaced, and this relay is still the old one.
            Err(_) => Answer::Error(format!(
                "the relay that's running ({}) doesn't know that command: restart it if you just updated it",
                env!("CARGO_PKG_VERSION")
            )),
        }
    } else {
        warn!(uid = peer.uid(), "admin socket: refused another user");
        Answer::Error("only root and the relay's own user can manage it".into())
    };
    let mut line = serde_json::to_vec(&answer)?;
    line.push(b'\n');
    tokio::time::timeout(IO_TIMEOUT, stream.write_all(&line)).await??;
    stream.shutdown().await
}

async fn answer(relay: &Relay, request: Request) -> Answer {
    let done = async {
        match request {
            Request::Status => to_value(status(relay).await?),
            Request::Users => to_value(users(&relay.state).await?),
            Request::Machines => to_value(sight::machines(&relay.state, seen(&relay.state)).await?),
            Request::Activity => to_value(activity(&relay.state).await?),
            Request::Invite => {
                let invite = admin::create_invite(&relay.state, Actor::Terminal).await?;
                info!("invite created from the terminal");
                let url = format!("{}/invite/{}", relay.base_url, invite.token);
                to_value(Invite { url, expires_at: invite.expires_at })
            }
            Request::Asking => to_value(joining::asking(&relay.state).await?),
            Request::Answer { email, approve } => {
                let user = account(&relay.state, &email).await?;
                joining::answer(&relay.state, Actor::Terminal, user, approve).await.map_err(|error| match error {
                    ApiError::NotFound => ApiError::bad_request(format!("{email} isn't waiting for an answer")),
                    error => error,
                })?;
                info!(user_id = user, approve, "someone who asked to join was answered from the terminal");
                to_value(())
            }
            Request::SetDisabled { email, disabled } => {
                let user = account(&relay.state, &email).await?;
                admin::set_user_disabled(&relay.state, Actor::Terminal, user, disabled).await?;
                info!(user_id = user, disabled, "account changed from the terminal");
                to_value(())
            }
            Request::Limits { email } => {
                let user = account(&relay.state, &email).await?;
                to_value(limits::view(&relay.state, user).await?)
            }
            Request::Limit { email, limit, value } => {
                let user = account(&relay.state, &email).await?;
                limits::change(&relay.state, Actor::Terminal, user, [(limit.clone(), value)].into()).await?;
                info!(user_id = user, limit, "an account's limit changed from the terminal");
                to_value(limits::view(&relay.state, user).await?.into_iter().find(|one| one.id == limit))
            }
            Request::ResetTwoFactor { email } => {
                let user = account(&relay.state, &email).await?;
                admin::reset_mfa(&relay.state, Actor::Terminal, user).await?;
                info!(user_id = user, "second factors reset from the terminal");
                to_value(())
            }
            Request::Groups => to_value(groups(&relay.state).await?),
            Request::SetMember { email, group, member } => {
                let user = account(&relay.state, &email).await?;
                let lookup = group.clone();
                let found = relay.state.db.call(move |conn| relay_groups::find_by_name(conn, &lookup)).await?;
                let id = found.ok_or_else(|| ApiError::bad_request(format!("no group {group:?}: see hawk-relay groups")))?;
                relay_groups::set_member(&relay.state, Actor::Terminal, id, user, member).await?;
                info!(user_id = user, group_id = id, member, "group changed from the terminal");
                to_value(())
            }
            Request::Settings => to_value(settings::all(&relay.state.settings, |_| true)),
            Request::Set { setting, value } => {
                let id = setting.clone();
                settings::change(&relay.state, Actor::Terminal, None, [(setting, value)].into()).await?;
                info!(setting = id, "a setting changed from the terminal");
                to_value(settings::all(&relay.state.settings, |_| true).into_iter().find(|one| one.id == id))
            }
            Request::Backup => {
                let Some(dir) = &relay.backup_dir else {
                    return Err(ApiError::bad_request("backups are off: set HAWK_BACKUP_DIR and restart the relay"));
                };
                let path = backup::take(dir, backup::kept(&relay.state.settings.now()), &relay.db_path).await.map_err(ApiError::bad_request)?;
                relay.state.audit.record(Actor::Terminal.event(Kind::BackupTaken, Details::default()));
                to_value(Written { path: path.display().to_string() })
            }
        }
    };
    match done.await {
        Ok(value) => Answer::Ok(value),
        // Said in full, unlike over HTTP: this is whoever runs the relay.
        Err(ApiError::BadRequest(error) | ApiError::Internal(error)) => Answer::Error(error),
        Err(ApiError::NotFound) => Answer::Error("no such account".into()),
        Err(error) => Answer::Error(format!("{error:?}")),
    }
}

fn to_value(answer: impl Serialize) -> Result<serde_json::Value, ApiError> {
    serde_json::to_value(answer).map_err(|error| ApiError::internal(error.to_string()))
}

async fn account(state: &AppState, email: &str) -> Result<i64, ApiError> {
    let email =
        auth::normalize_email(email).ok_or_else(|| ApiError::bad_request(format!("{email:?} isn't an email address")))?;
    let lookup = email.clone();
    let found = state.db.call(move |conn| db::find_user_by_email(conn, &lookup)).await?;
    found.map(|found| found.user.id).ok_or_else(|| ApiError::bad_request(format!("no account {email}")))
}

async fn status(relay: &Relay) -> Result<Status, ApiError> {
    let now = auth::now();
    let (users, invites, asking, machines, database_bytes) = relay
        .state
        .db
        .call(move |conn| {
            let machines: usize = db::machine_counts(conn)?.iter().map(|(_, count)| count).sum();
            Ok((db::list_users(conn)?, db::list_pending_invites(conn, now)?.len(), db::list_asking(conn)?.len(), machines, db::size(conn)?))
        })
        .await?;
    let backups = match relay.backup_dir.clone() {
        None => None,
        Some(dir) => {
            let settings = relay.state.settings.now();
            let folder = dir.clone();
            let last = tokio::task::spawn_blocking(move || backup::newest(&folder)).await.ok().flatten();
            Some(Backups {
                dir: dir.display().to_string(),
                every_hours: backup::interval(&settings).as_secs() / 3600,
                keep: backup::kept(&settings),
                last_at: last.map(OffsetDateTime::unix_timestamp),
            })
        }
    };
    let live = relay.state.registry.counts();
    Ok(Status {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        protocol: protocol::PROTOCOL_VERSION,
        started_at: relay.started_at,
        address: relay.base_url.clone(),
        tls: relay.state.relay_pin.clone().map(|pin| relay.certificate.status(pin)),
        disabled_users: users.iter().filter(|user| user.disabled).count(),
        users: users.len(),
        pending_invites: invites,
        asking,
        machines,
        machines_online: live.machines,
        dashboards: live.dashboards,
        views: live.views_by_owner + live.views_by_others,
        database_bytes,
        backups,
        mail: relay.state.mailer.is_some(),
    })
}

async fn groups(state: &AppState) -> Result<Vec<GroupLine>, ApiError> {
    let groups = state.db.call(|conn| relay_groups::all(conn)).await?;
    let line = |group: relay_groups::GroupView| GroupLine {
        people: group.emails(),
        permissions: group.permissions.iter().map(|&id| id.to_owned()).collect(),
        name: group.name,
    };
    Ok(groups.into_iter().map(line).collect())
}

async fn users(state: &AppState) -> Result<Vec<UserLine>, ApiError> {
    let (users, machines) = state.db.call(|conn| Ok((db::list_users(conn)?, db::machine_counts(conn)?))).await?;
    let groups = groups(state).await?;
    let online = seen(state).machines.then(|| state.registry.online());
    Ok(users
        .into_iter()
        .map(|row| UserLine {
            machines: machines.iter().find(|(owner, _)| *owner == row.user.id).map_or(0, |(_, count)| *count),
            machines_online: online
                .as_ref()
                .map(|online| online.values().filter(|machine| machine.owner_id == row.user.id).count()),
            groups: groups.iter().filter(|one| one.people.contains(&row.user.email)).map(|one| one.name.clone()).collect(),
            email: row.user.email,
            disabled: row.disabled,
            two_factor: row.mfa,
            limited_networks: row.networks,
            own_limits: !state.limits.own(row.user.id).is_empty(),
            created_at: row.created_at,
        })
        .collect())
}

/// What the settings show: here nobody lacks a permission.
fn seen(state: &AppState) -> Sight {
    Sight::of(Powers::EVERYTHING, &state.settings.now())
}

async fn activity(state: &AppState) -> Result<Activity, ApiError> {
    let sight = seen(state);
    let only = (!sight.actions).then(Kind::of_the_relay);
    let filter = db::AuditFilter { only, limit: ACTIVITY_LINES, ..db::AuditFilter::default() };
    let events = state.db.call(move |conn| db::audit_events(conn, &filter)).await?;
    let events = events
        .into_iter()
        .map(|mut event| {
            sight.blank(&mut event);
            let details: Details =
                event.details.and_then(|details| serde_json::from_str(&details).ok()).unwrap_or_default();
            ActivityLine {
                at: event.at,
                kind: event.kind,
                who: event.user_email,
                from_terminal: details.terminal == Some(true),
                about: event.subject_email.filter(|_| event.subject_id != event.user_id),
                machine: event.machine_name,
                ip: event.ip,
                reason: details.reason,
                name: details.name,
                value: details.value,
            }
        })
        .collect();
    Ok(Activity { events, machines: sight.actions })
}

// ---- the command's side --------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
struct Invocation {
    task: Task,
    json: bool,
    socket: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
enum Task {
    Ask(Request),
    /// The screen (see [`screen`]).
    Manage,
    /// hawk-setup's job; only looks when told to `--check`.
    Update { check: bool },
}

/// None when the first argument isn't one of these commands.
fn parse(args: &[String]) -> Option<Result<Invocation, String>> {
    let (command, rest) = args.split_first()?;
    // What has to come with it.
    let names: &[&str] = match command.as_str() {
        "limits" => &["email"],
        "limit" => &["email", "limit", "value"],
        "add-to-group" | "take-out" => &["email", "group"],
        "approve" | "refuse" | "disable" | "enable" | "reset-two-factor" => &["email"],
        "set" => &["setting", "value"],
        "unset" => &["setting"],
        "manage" | "status" | "users" | "groups" | "settings" | "machines" | "activity" | "invite" | "asking"
        | "backup" | "update" => &[],
        _ => return None,
    };
    Some((|| {
        let (mut json, mut check, mut socket, mut given) = (false, false, None, Vec::new());
        let mut rest = rest.iter();
        while let Some(argument) = rest.next() {
            match argument.as_str() {
                "--json" if names.is_empty() && !matches!(command.as_str(), "update" | "manage") => json = true,
                "--check" if command == "update" => check = true,
                "--socket" if command != "update" => {
                    socket = Some(PathBuf::from(rest.next().ok_or("--socket needs a path")?));
                }
                other if given.len() < names.len() && !other.starts_with('-') => given.push(other.to_owned()),
                other => return Err(format!("`{command}` doesn't take {other:?}")),
            }
        }
        if given.len() < names.len() {
            let names: Vec<_> = names.iter().map(|name| format!("<{name}>")).collect();
            return Err(format!("usage: hawk-relay {command} {}", names.join(" ")));
        }
        let mut given = given.into_iter();
        let mut next = || given.next().unwrap_or_default();
        let task = Task::Ask(match command.as_str() {
            "groups" => Request::Groups,
            "add-to-group" => Request::SetMember { email: next(), group: next(), member: true },
            "take-out" => Request::SetMember { email: next(), group: next(), member: false },
            "settings" => Request::Settings,
            "set" => Request::Set { setting: next(), value: Some(next()) },
            "unset" => Request::Set { setting: next(), value: None },
            "status" => Request::Status,
            "users" => Request::Users,
            "machines" => Request::Machines,
            "activity" => Request::Activity,
            "invite" => Request::Invite,
            "asking" => Request::Asking,
            "approve" => Request::Answer { email: next(), approve: true },
            "refuse" => Request::Answer { email: next(), approve: false },
            "backup" => Request::Backup,
            "disable" => Request::SetDisabled { email: next(), disabled: true },
            "enable" => Request::SetDisabled { email: next(), disabled: false },
            "limits" => Request::Limits { email: next() },
            "limit" => {
                Request::Limit { email: next(), limit: next(), value: Some(next()).filter(|value| value != "relay") }
            }
            "reset-two-factor" => Request::ResetTwoFactor { email: next() },
            "manage" => return Ok(Invocation { task: Task::Manage, json, socket }),
            _ => return Ok(Invocation { task: Task::Update { check }, json, socket }),
        });
        Ok(Invocation { task, json, socket })
    })())
}

/// Runs one of the commands, and returns the code to exit with. None when
/// the arguments aren't one of them.
/// `default_db` is where a relay in this environment has its database.
pub fn run(args: &[String], default_db: &Path) -> Option<i32> {
    let done = parse(args)?.and_then(|invocation| match &invocation.task {
        Task::Update { check } => update(*check),
        Task::Manage => screen::run(sockets(invocation.socket.clone(), default_db)).map(|()| 0),
        Task::Ask(request) => {
            let value = ask(&sockets(invocation.socket.clone(), default_db), request)?;
            let value = if invocation.json { value } else { clean(value) };
            let text = if invocation.json {
                serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?
            } else {
                describe(request, value, auth::now()).map_err(|error| format!("the relay's answer: {error}"))?
            };
            // A closed pipe (`| head`) is no reason to panic.
            let _ = writeln!(std::io::stdout(), "{text}");
            Ok(0)
        }
    });
    Some(done.unwrap_or_else(|error| {
        eprintln!("{}", printable(&error));
        1
    }))
}

/// Where the relay's socket may be: what's asked for, or else what the
/// environment says, or else where relays are installed.
fn sockets(asked: Option<PathBuf>, default_db: &Path) -> Vec<PathBuf> {
    let setting = std::env::var("HAWK_ADMIN_SOCKET").ok();
    if let Some(path) = asked.or_else(|| setting.and_then(|setting| socket_path(Some(&setting), default_db))) {
        return vec![path];
    }
    let beside = default_db.with_file_name(SOCKET_NAME);
    if std::env::var_os("HAWK_DB_PATH").is_some() {
        return vec![beside];
    }
    vec![Path::new(INSTALLED_DATA_DIR).join(SOCKET_NAME), beside]
}

fn connect(sockets: &[PathBuf]) -> Result<UnixStream, String> {
    use std::io::ErrorKind;
    for path in sockets {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                return Err("not allowed: run it as root (with sudo), or as the relay's own user".into());
            }
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                return Err(format!("the relay isn't running (nothing answers on {})", path.display()));
            }
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    let tried: Vec<String> = sockets.iter().map(|path| path.display().to_string()).collect();
    Err(format!(
        "no relay found on this computer (looked for {}). Is it running? If its data is elsewhere, say where with \
         --socket or HAWK_DB_PATH",
        tried.join(" and ")
    ))
}

fn ask(sockets: &[PathBuf], request: &Request) -> Result<serde_json::Value, String> {
    let mut stream = connect(sockets)?;
    let lost = |error: std::io::Error| format!("the relay didn't answer: {error}");
    stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(lost)?;
    stream.set_read_timeout(Some(ANSWER_TIMEOUT)).map_err(lost)?;
    let mut line = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    line.push(b'\n');
    // Refused, it may answer without reading: what it says is worth more
    // than the broken pipe.
    let sent = stream.write_all(&line);
    let mut answer = String::new();
    BufReader::new(stream.take(MAX_ANSWER)).read_line(&mut answer).map_err(lost)?;
    if answer.is_empty() {
        sent.map_err(lost)?;
        return Err("the relay closed the connection without answering: see its log".into());
    }
    match serde_json::from_str(&answer).map_err(|error| format!("the relay's answer: {error}"))? {
        Answer::Ok(value) => Ok(value),
        Answer::Error(error) => Err(error),
    }
}

/// hawk-setup's update (and its exit code: 10 when `--check` finds one), which checks the release's signature, keeps the old
/// one and goes back to it if the new one doesn't start.
fn update(check: bool) -> Result<i32, String> {
    let setup = std::env::current_exe().map_err(|error| error.to_string())?.with_file_name("hawk-setup");
    if !setup.exists() {
        return Err("this relay wasn't installed by hawk-setup, which does the updates. In Docker, build or pull \
                    the new image and start the container again"
            .into());
    }
    let mut command = std::process::Command::new(&setup);
    command.args(["update", "relay"]);
    if check {
        command.arg("--check");
    }
    let status = command.status().map_err(|error| format!("{}: {error}", setup.display()))?;
    Ok(status.code().unwrap_or(1))
}

// ---- for people ----------------------------------------------------------

/// Without control characters, or those that turn text around: root's
/// terminal shouldn't act on what someone called their machine, nor show it as
/// something else.
fn printable(text: &str) -> String {
    let turns = |character| matches!(character, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.chars().filter(|character| !character.is_control() && !turns(*character)).collect()
}

/// An answer with every text in it printable, on one line each.
fn clean(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::String(text) => Value::String(printable(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(clean).collect()),
        Value::Object(fields) => fields.into_iter().map(|(name, field)| (name, clean(field))).collect(),
        other => other,
    }
}

fn describe(request: &Request, value: serde_json::Value, now: i64) -> serde_json::Result<String> {
    use serde_json::from_value;
    Ok(match request {
        Request::Status => describe_status(&from_value(value)?, now),
        Request::Users => describe_users(&from_value::<Vec<UserLine>>(value)?),
        Request::Machines => describe_machines(from_value::<Option<Vec<MachineLine>>>(value)?.as_deref(), now),
        Request::Activity => describe_activity(&from_value(value)?),
        Request::Invite => {
            let invite: Invite = from_value(value)?;
            format!("{}\nFor one new account, until {}.", invite.url, day(invite.expires_at))
        }
        Request::Asking => describe_asking(&from_value::<Vec<AskingView>>(value)?, now),
        Request::Answer { email, approve: true } => format!("{email} can sign in now"),
        Request::Answer { email, approve: false } => format!("{email} was refused, and what they entered is deleted"),
        Request::SetDisabled { email, disabled: true } => format!("{email} is signed out and can't sign in"),
        Request::SetDisabled { email, disabled: false } => format!("{email} can sign in again"),
        Request::Limits { .. } => describe_limits(&from_value::<Vec<SettingView>>(value)?),
        Request::Limit { email, .. } => {
            let now: SettingView = from_value(value)?;
            format!("{} for {email}: {}{}", now.label, now.shown, if now.changed { "" } else { ", as everyone's" })
        }
        Request::ResetTwoFactor { email } => {
            format!("{email} has no second factor any more, and is signed out: their password is enough to sign in")
        }
        Request::Groups => describe_groups(&from_value::<Vec<GroupLine>>(value)?),
        Request::SetMember { email, group, member: true } => format!("{email} is in {group}"),
        Request::SetMember { email, group, member: false } => format!("{email} is no longer in {group}"),
        Request::Settings => describe_settings(&from_value::<Vec<SettingView>>(value)?),
        Request::Set { .. } => {
            let now: SettingView = from_value(value)?;
            format!("{}: {}", now.label, now.shown)
        }
        Request::Backup => from_value::<Written>(value)?.path,
    })
}

/// `2026-12-23`, in UTC.
fn day(at: i64) -> String {
    OffsetDateTime::from_unix_timestamp(at).map_or_else(|_| "?".to_owned(), |at| at.date().to_string())
}

/// `2026-12-23 14:05`, in UTC.
fn minute(at: i64) -> String {
    let clock = OffsetDateTime::from_unix_timestamp(at).map_or((0, 0), |at| (at.hour(), at.minute()));
    format!("{} {:02}:{:02}", day(at), clock.0, clock.1)
}

/// `3 days`, `1 hour`, `5 minutes`.
fn span(seconds: i64) -> String {
    if seconds < 60 {
        return "under a minute".to_owned();
    }
    let (count, unit) = match seconds {
        seconds if seconds >= 2 * 86400 => (seconds / 86400, "day"),
        seconds if seconds >= 3600 => (seconds / 3600, "hour"),
        seconds => (seconds / 60, "minute"),
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

fn size(bytes: i64) -> String {
    let mut whole = bytes.max(0);
    let mut units = ["B", "KB", "MB", "GB", "TB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    while whole >= 1024 {
        let Some(next) = units.next() else { break };
        whole /= 1024;
        unit = next;
    }
    format!("{whole} {unit}")
}

/// The status as named lines, for the command and for the screen.
fn status_lines(status: &Status, now: i64) -> Vec<(&'static str, String)> {
    let mut certificate = match &status.tls {
        None => "none: plain HTTP, for a proxy in front".to_owned(),
        Some(Tls { expires_at: None, automatic: true, .. }) => "self-signed, until there's one".to_owned(),
        Some(Tls { expires_at: None, .. }) => "in use".to_owned(),
        Some(Tls { expires_at: Some(at), .. }) if *at <= now => format!("EXPIRED on {}", day(*at)),
        Some(Tls { expires_at: Some(at), .. }) => format!("until {} ({} left)", day(*at), span(at - now)),
    };
    if let Some(Tls { error: Some(error), next_try, .. }) = &status.tls {
        certificate += &format!(". {}", printable(error));
        if let Some(at) = next_try {
            certificate += &format!(". Trying again in {}", span((at - now).max(0)));
        }
    }
    let backups = match &status.backups {
        None => "off (set HAWK_BACKUP_DIR)".to_owned(),
        Some(backups) => {
            let last = match backups.last_at {
                Some(at) => format!("last {} ago", span(now - at)),
                None => "none yet".to_owned(),
            };
            format!("{last}, every {} h, {} kept in {}", backups.every_hours, backups.keep, backups.dir)
        }
    };
    let mut users = status.users.to_string();
    if status.disabled_users > 0 {
        let _ = write!(users, ", {} disabled", status.disabled_users);
    }
    if status.pending_invites > 0 {
        let _ = write!(users, ", {} open invite{}", status.pending_invites, if status.pending_invites == 1 { "" } else { "s" });
    }
    if status.asking > 0 {
        let _ = write!(users, ", {} asking to join", status.asking);
    }
    let mut lines = vec![
        ("Relay", format!("{} (protocol {}), up {}", status.version, status.protocol, span(now - status.started_at))),
        ("Address", status.address.clone()),
        ("Certificate", certificate),
    ];
    if let Some(tls) = &status.tls {
        lines.push(("Pin", tls.pin.clone()));
    }
    lines.extend([
        ("Users", users),
        ("Machines", format!("{} online of {}", status.machines_online, status.machines)),
        ("Dashboards", format!("{} open, {} watching a machine", status.dashboards, status.views)),
        ("Database", size(status.database_bytes)),
        ("Backups", backups),
        ("Mail", if status.mail { "on" } else { "off" }.to_owned()),
    ]);
    lines
}

fn describe_status(status: &Status, now: i64) -> String {
    let lines = status_lines(status, now).into_iter().map(|(name, value)| format!("{name:<12} {value}"));
    lines.collect::<Vec<_>>().join("\n")
}

/// Why something isn't there, and what shows it.
const MACHINES_HIDDEN: &str = "The settings don't show machines to those who run this relay. To see them:
hawk-relay set operators.machines on";
const ACTIONS_HIDDEN: &str = "Without what's done on machines: the settings don't show it. To see it:
hawk-relay set operators.actions on";

impl UserLine {
    /// `1 of 3`, online; only how many when that isn't shown.
    fn machines(&self) -> String {
        match self.machines_online {
            Some(online) => format!("{online} of {}", self.machines),
            None => self.machines.to_string(),
        }
    }

    fn notes(&self) -> String {
        let notes = [
            (self.disabled, "disabled"),
            (!self.two_factor, "no two-factor"),
            (self.limited_networks, "limited networks"),
            (self.own_limits, "own limits"),
        ];
        let notes = notes.iter().filter(|(is, _)| *is).map(|(_, note)| *note);
        self.groups.iter().map(String::as_str).chain(notes).collect::<Vec<_>>().join(", ")
    }
}

impl GroupLine {
    fn cells(&self) -> [String; 3] {
        let may = if self.permissions == ["*"] { "everything".to_owned() } else { self.permissions.join(", ") };
        let people = if self.people.is_empty() { "nobody".to_owned() } else { self.people.join(", ") };
        [self.name.clone(), people, may]
    }
}

fn describe_groups(groups: &[GroupLine]) -> String {
    table(["GROUP", "PEOPLE", "MAY DO"], groups.iter().map(GroupLine::cells))
}

fn describe_settings(settings: &[SettingView]) -> String {
    let row = |setting: &SettingView| {
        let start = if setting.changed { format!("was {}", setting.start) } else { String::new() };
        [setting.id.clone(), format!("{}: {}", setting.part, setting.label), setting.shown.clone(), start]
    };
    table(["SETTING", "WHAT IT IS", "NOW", ""], settings.iter().map(row))
}

fn describe_limits(limits: &[SettingView]) -> String {
    let row = |limit: &SettingView| {
        let everyones = if limit.changed { format!("everyone's is {}", limit.start) } else { String::new() };
        [limit.id.clone(), limit.label.clone(), limit.shown.clone(), everyones]
    };
    table(["LIMIT", "WHAT IT IS", "NOW", ""], limits.iter().map(row))
}

impl AskingView {
    fn cells(&self, now: i64) -> [String; 4] {
        let confirmed = if self.confirmed { "" } else { "email not confirmed" };
        [
            self.email.clone(),
            format!("{} ago", span(now - self.asked_at)),
            self.note.clone().unwrap_or_default(),
            confirmed.to_owned(),
        ]
    }
}

fn describe_asking(asking: &[AskingView], now: i64) -> String {
    if asking.is_empty() {
        return "Nobody waits for an answer.".to_owned();
    }
    table(["EMAIL", "ASKED", "WHO THEY SAY THEY ARE", ""], asking.iter().map(|one| one.cells(now)))
}

fn describe_users(users: &[UserLine]) -> String {
    let rows = users.iter().map(|user| {
        [
            user.email.clone(),
            user.machines(),
            day(user.created_at),
            user.notes(),
        ]
    });
    table(["EMAIL", "MACHINES", "SINCE", ""], rows)
}

impl MachineLine {
    fn watching(&self) -> String {
        self.viewers.filter(|viewers| *viewers > 0).map_or_else(String::new, |viewers| format!("{viewers} watching"))
    }

    /// `online`, `3 days ago`, `never connected`.
    fn seen(&self, now: i64) -> String {
        match self.last_seen_at {
            _ if self.online => "online".to_owned(),
            Some(at) => format!("{} ago", span(now - at)),
            None => "never connected".to_owned(),
        }
    }
}

fn describe_machines(machines: Option<&[MachineLine]>, now: i64) -> String {
    let Some(machines) = machines else { return MACHINES_HIDDEN.to_owned() };
    if machines.is_empty() {
        return "No machines yet.".to_owned();
    }
    let rows = machines.iter().map(|machine| {
        [
            machine.name.clone(),
            machine.owner.clone(),
            machine.seen(now),
            machine.version.clone().unwrap_or_default(),
            machine.watching(),
        ]
    });
    table(["MACHINE", "OWNER", "SEEN", "RELEASE", ""], rows)
}

impl ActivityLine {
    fn who(&self) -> &str {
        match &self.who {
            Some(email) => email,
            None if self.from_terminal => "the relay's terminal",
            None => "unknown account",
        }
    }

    fn what(&self) -> String {
        self.kind.replace('_', " ")
    }

    /// Whom or what it was about, and why.
    fn about(&self) -> String {
        [&self.about, &self.machine, &self.name, &self.value, &self.reason].into_iter().flatten().cloned().collect::<Vec<_>>().join(", ")
    }
}

/// Oldest first, as a log reads.
fn describe_activity(activity: &Activity) -> String {
    let hidden = if activity.machines { String::new() } else { format!("\n\n{ACTIONS_HIDDEN}") };
    if activity.events.is_empty() {
        return format!("Nothing recorded.{hidden}");
    }
    let rows = activity.events.iter().rev().map(|line| {
        [minute(line.at), line.who().to_owned(), line.what(), line.about(), line.ip.clone().unwrap_or_default()]
    });
    table(["WHEN (UTC)", "WHO", "WHAT", "ABOUT", "FROM"], rows) + &hidden
}

fn table<const COLUMNS: usize>(header: [&str; COLUMNS], rows: impl Iterator<Item = [String; COLUMNS]>) -> String {
    let mut lines = vec![header.map(str::to_owned)];
    lines.extend(rows);
    let widths: [usize; COLUMNS] =
        std::array::from_fn(|column| lines.iter().map(|line| line[column].chars().count()).max().unwrap_or(0));
    let line = |cells: &[String; COLUMNS]| {
        let padded: Vec<String> = cells.iter().zip(widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        padded.join("  ").trim_end().to_owned()
    };
    lines.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;
    use crate::audit::Event;
    use crate::audit::tests::test_state;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    /// A folder of its own, gone afterwards.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("hawk-admin-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An admin (1) with two machines, and a user (2).
    async fn relay() -> (Relay, mpsc::Receiver<Event>) {
        let (state, events) = test_state();
        state
            .db
            .call(|conn| {
                conn.execute_batch(
                    "INSERT INTO users (id, email, password_hash, created_at)
                         VALUES (1, 'admin@example.com', 'x', 0), (2, 'bob@example.com', 'x', 86400);
                     INSERT INTO relay_group_members (group_id, user_id) VALUES (1, 1);
                     INSERT INTO machines (public_id, owner_id, name, hostname, key_fingerprint, created_at)
                         VALUES ('m1', 1, 'secret-name', 'secret-host', x'01', 0), ('m2', 1, 'b', 'b', x'02', 0);",
                )
            })
            .await
            .unwrap();
        let relay = Relay {
            state,
            base_url: "https://relay.example.com".into(),
            started_at: 0,
            certificate: Certificate::File(None),
            db_path: PathBuf::new(),
            backup_dir: None,
        };
        (relay, events)
    }

    fn ok(answer: Answer) -> serde_json::Value {
        match answer {
            Answer::Ok(value) => value,
            Answer::Error(error) => panic!("{error}"),
        }
    }

    fn error(answer: Answer) -> String {
        match answer {
            Answer::Ok(value) => panic!("{value}"),
            Answer::Error(error) => error,
        }
    }

    #[test]
    fn reads_the_commands() {
        let task = |line: &str| parse(&args(line)).unwrap().map(|invocation| invocation.task);
        assert_eq!(task("status"), Ok(Task::Ask(Request::Status)));
        assert_eq!(task("update --check"), Ok(Task::Update { check: true }));
        let disable = Request::SetDisabled { email: "a@b.c".into(), disabled: true };
        assert_eq!(task("disable a@b.c"), Ok(Task::Ask(disable)));
        let users = parse(&args("users --json --socket /x")).unwrap().unwrap();
        assert!(users.json);
        assert_eq!(users.socket, Some("/x".into()));

        // The relay's own, or nothing at all.
        assert!(parse(&args("healthcheck")).is_none());
        let approve = |approve| Request::Answer { email: "a@b.c".into(), approve };
        assert_eq!(task("approve a@b.c"), Ok(Task::Ask(approve(true))));
        assert_eq!(task("refuse a@b.c"), Ok(Task::Ask(approve(false))));
        assert!(parse(&[]).is_none());
        for wrong in ["disable", "disable a@b.c d@e.f", "disable --json a@b.c", "users bob", "status --socket", "invite --check"] {
            assert!(task(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_socket_is_beside_the_database_unless_told() {
        let db = Path::new("/data/hawk.db");
        assert_eq!(socket_path(None, db), Some("/data/admin.sock".into()));
        assert_eq!(socket_path(Some(" "), db), Some("/data/admin.sock".into()));
        assert_eq!(socket_path(Some("/run/hawk.sock"), db), Some("/run/hawk.sock".into()));
        assert_eq!(socket_path(Some("off"), db), None);
    }

    #[test]
    fn only_root_and_the_relays_user_are_answered() {
        assert!(allowed(0, 998));
        assert!(allowed(998, 998));
        assert!(!allowed(1000, 998));
        assert!(!allowed(1000, 0));
    }

    #[test]
    fn the_socket_is_private_and_replaced_only_when_nobody_answers() {
        let folder = Scratch::new();
        let path = folder.0.join("admin.sock");
        let listener = bind(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(bind(&path).unwrap_err().contains("another relay"));
        drop(listener);
        assert!(path.exists());
        bind(&path).unwrap();

        let file = folder.0.join("notes");
        std::fs::write(&file, "keep").unwrap();
        assert!(bind(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_command_goes_over_the_socket_and_back() {
        let folder = Scratch::new();
        let path = folder.0.join("admin.sock");
        let (relay, _events) = relay().await;
        spawn(relay, &path);
        let socket = path.clone();
        let users = tokio::task::spawn_blocking(move || ask(&[socket], &Request::Users)).await.unwrap().unwrap();
        assert_eq!(users[0]["email"], "admin@example.com");

        // What an older relay says to a command it doesn't have.
        let answer = tokio::task::spawn_blocking(move || {
            let mut stream = UnixStream::connect(path).unwrap();
            stream.write_all(b"{\"command\":\"dance\"}\n").unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        });
        assert!(answer.await.unwrap().contains("doesn't know that command"));
    }

    #[test]
    fn says_when_there_is_no_relay() {
        let folder = Scratch::new();
        let path = folder.0.join("admin.sock");
        assert!(connect(std::slice::from_ref(&path)).unwrap_err().contains("no relay found"));
        drop(bind(&path).unwrap());
        assert!(connect(&[path]).unwrap_err().contains("isn't running"));
    }

    #[tokio::test]
    async fn lists_every_machine_and_whose_it_is() {
        let (relay, _events) = relay().await;
        // Root goes by the settings too, and can change them.
        let hidden = ok(answer(&relay, Request::Machines).await);
        assert_eq!(hidden, json!(null));
        assert!(describe(&Request::Machines, hidden, 0).unwrap().contains("set operators.machines on"));
        assert_eq!(ok(answer(&relay, Request::Users).await)[0]["machinesOnline"], json!(null));
        for setting in [settings::SEE_MACHINES, settings::SEE_ACTIONS] {
            ok(answer(&relay, Request::Set { setting: setting.into(), value: Some("on".into()) }).await);
        }
        assert_eq!(ok(answer(&relay, Request::Users).await)[0]["machinesOnline"], 0);
        relay.state.db.call(|conn| conn.execute("UPDATE machines SET last_seen_at = 100 WHERE id = 1", [])).await.unwrap();
        let machines = ok(answer(&relay, Request::Machines).await);
        assert_eq!(machines[0]["name"], "b");
        assert_eq!(
            machines[1],
            json!({ "name": "secret-name", "owner": "admin@example.com", "online": false,
                    "lastSeenAt": 100, "version": null, "viewers": 0 })
        );
        let text = describe(&Request::Machines, machines, 100 + 2 * 3600).unwrap();
        assert!(text.contains("never connected"), "{text}");
        assert!(text.contains("2 hours ago"), "{text}");
    }

    #[tokio::test]
    async fn activity_says_who_did_what() {
        let (relay, mut events) = relay().await;
        ok(answer(&relay, Request::SetDisabled { email: "bob@example.com".into(), disabled: true }).await);
        let view = Event::new(Kind::ViewStarted).by(1).on("m1", Some("secret-name".into()), 1);
        let written = [events.try_recv().unwrap(), Event::new(Kind::SignIn).by(1), Event::new(Kind::SignInFailed), view];
        relay.state.db.call(move |conn| db::insert_audit_events(conn, &written)).await.unwrap();
        let text = describe(&Request::Activity, ok(answer(&relay, Request::Activity).await), 0).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 7);
        assert!(lines[6].contains("set operators.actions on") && !text.contains("view started"), "{text}");
        assert!(lines[1].contains("the relay's terminal") && lines[1].contains("user disabled"), "{text}");
        assert!(lines[1].contains("bob@example.com"), "{text}");
        assert!(lines[2].contains("admin@example.com"), "{text}");
        assert!(lines[3].contains("unknown account"), "{text}");

        ok(answer(&relay, Request::Set { setting: settings::SEE_ACTIONS.into(), value: Some("on".into()) }).await);
        let text = describe(&Request::Activity, ok(answer(&relay, Request::Activity).await), 0).unwrap();
        assert!(text.contains("view started") && !text.contains("secret-name"), "{text}");
        let changed = Event::new(Kind::RelaySettingChanged)
            .details(Details { value: Some("On".into()), terminal: Some(true), ..Details::name("A setting") });
        relay.state.db.call(move |conn| db::insert_audit_events(conn, &[changed])).await.unwrap();
        let text = describe(&Request::Activity, ok(answer(&relay, Request::Activity).await), 0).unwrap();
        assert!(text.contains("A setting, On"), "{text}");
    }

    #[tokio::test]
    async fn an_invite_is_a_link_that_works_and_is_in_the_log() {
        let (relay, mut events) = relay().await;
        let invite = ok(answer(&relay, Request::Invite).await);
        let token = invite["url"].as_str().unwrap().strip_prefix("https://relay.example.com/invite/").unwrap();
        let hash = auth::token_hash(token);
        let found = relay.state.db.call(move |conn| db::find_invite(conn, &hash, auth::now())).await.unwrap().unwrap();
        assert!(!found.grants_admin);
        let event = events.try_recv().unwrap();
        assert_eq!((event.kind, event.user_id, event.details.terminal), (Kind::InviteCreated, None, Some(true)));
    }

    #[tokio::test]
    async fn accounts_are_disabled_but_never_the_last_admin() {
        let (relay, mut events) = relay().await;
        let set = |email: &str, disabled| Request::SetDisabled { email: email.into(), disabled };
        assert_eq!(ok(answer(&relay, set("Bob@Example.com", true)).await), json!(null));
        let event = events.try_recv().unwrap();
        assert_eq!((event.kind, event.subject_id, event.details.terminal), (Kind::UserDisabled, Some(2), Some(true)));
        let users = ok(answer(&relay, Request::Users).await);
        assert_eq!(users[1]["disabled"], true);
        ok(answer(&relay, set("bob@example.com", false)).await);
        assert_eq!(events.try_recv().unwrap().kind, Kind::UserEnabled);

        assert!(error(answer(&relay, set("admin@example.com", true)).await).contains("may do everything"));
        assert!(error(answer(&relay, set("eve@example.com", true)).await).contains("no account eve@example.com"));
        assert!(error(answer(&relay, set("eve", true)).await).contains("isn't an email"));
        assert!(events.try_recv().is_err());

        // With another admin who can sign in, it's allowed.
        relay.state.db.call(|conn| relay_groups::give_everything(conn, 2)).await.unwrap();
        ok(answer(&relay, set("admin@example.com", true)).await);
        assert!(error(answer(&relay, set("bob@example.com", true)).await).contains("may do everything"));
    }

    #[tokio::test]
    async fn groups_are_shown_and_people_put_in_them() {
        let (relay, _events) = relay().await;
        let set = |group: &str, member| Request::SetMember { email: "bob@example.com".into(), group: group.into(), member };
        ok(answer(&relay, set("administrators", true)).await);
        let groups = ok(answer(&relay, Request::Groups).await);
        assert_eq!(groups[0]["people"], json!(["admin@example.com", "bob@example.com"]));
        let shown = describe(&Request::Groups, groups, 0).unwrap();
        assert!(shown.contains("Administrators") && shown.contains("everything"), "{shown}");
        let users = describe(&Request::Users, ok(answer(&relay, Request::Users).await), 0).unwrap();
        assert!(users.contains("Administrators, no two-factor"), "{users}");
        ok(answer(&relay, set("Administrators", false)).await);
        assert!(error(answer(&relay, set("Friends", true)).await).contains("no group \"Friends\""));

        let request = |line: &str| parse(&args(line)).unwrap().map(|invocation| invocation.task);
        assert_eq!(request("take-out bob@example.com Friends"), Ok(Task::Ask(set("Friends", false))));
        assert!(request("add-to-group bob@example.com").unwrap_err().contains("<email> <group>"));
    }

    #[tokio::test]
    async fn an_account_gets_limits_of_its_own() {
        let (relay, mut events) = relay().await;
        let limit = |value: Option<&str>| Request::Limit {
            email: "bob@example.com".into(),
            limit: limits::VIEWS.into(),
            value: value.map(str::to_owned),
        };
        let done = ok(answer(&relay, limit(Some("5"))).await);
        assert_eq!(describe(&limit(None), done, 0).unwrap(), "Machines open at once for bob@example.com: 5 machines");
        let event = events.try_recv().unwrap();
        assert_eq!((event.kind, event.subject_id), (Kind::AccountLimitsChanged, Some(2)));
        assert_eq!(event.details.value.as_deref(), Some("5 machines"));
        let shown = Request::Limits { email: "bob@example.com".into() };
        let shown = describe(&shown, ok(answer(&relay, shown.clone()).await), 0).unwrap();
        let line = shown.lines().find(|line| line.starts_with(limits::VIEWS)).unwrap();
        assert!(line.contains("5 machines") && line.contains("everyone's is No limit"), "{line}");
        assert!(describe_users(&users(&relay.state).await.unwrap()).contains("own limits"));
        let done = ok(answer(&relay, limit(None)).await);
        assert!(describe(&limit(None), done, 0).unwrap().ends_with("No limit, as everyone's"));
        assert!(error(answer(&relay, limit(Some("lots"))).await).contains("isn't a number"));

        let request = |line: &str| parse(&args(line)).unwrap().map(|invocation| invocation.task);
        assert_eq!(request("limit bob@example.com limits.views 5"), Ok(Task::Ask(limit(Some("5")))));
        assert_eq!(request("limit bob@example.com limits.views relay"), Ok(Task::Ask(limit(None))));
        assert!(request("limit bob@example.com").unwrap_err().contains("<email> <limit> <value>"));
    }

    /// Each command in the help is one there is.
    #[test]
    fn the_help_names_only_commands_there_are() {
        for line in USAGE.lines().filter_map(|line| line.strip_prefix("  ")) {
            let Some(command) = line.split_whitespace().next().filter(|_| !line.starts_with([' ', '-'])) else { continue };
            // These are main's.
            if !matches!(command, "clear-networks" | "healthcheck") {
                assert!(parse(&[command.to_owned()]).is_some(), "{command}");
            }
        }
    }

    #[tokio::test]
    async fn settings_are_shown_changed_and_set_back() {
        let (relay, _events) = relay().await;
        let set = |value: Option<&str>| Request::Set { setting: "keeping.activity".into(), value: value.map(str::to_owned) };
        let done = ok(answer(&relay, set(Some("365"))).await);
        assert_eq!(describe(&set(None), done, 0).unwrap(), "Activity: 365 days");
        let shown = describe(&Request::Settings, ok(answer(&relay, Request::Settings).await), 0).unwrap();
        let line = shown.lines().find(|line| line.starts_with("keeping.activity")).unwrap();
        assert!(line.contains("365 days") && line.contains("was 90 days"), "{line}");
        ok(answer(&relay, set(None)).await);
        assert_eq!(relay.state.settings.now().number("keeping.activity"), 90);
        assert!(error(answer(&relay, set(Some("lots"))).await).contains("isn't a number"));

        let request = |line: &str| parse(&args(line)).unwrap().map(|invocation| invocation.task);
        assert_eq!(request("set keeping.activity 365"), Ok(Task::Ask(set(Some("365")))));
        assert_eq!(request("unset keeping.activity"), Ok(Task::Ask(set(None))));
        assert!(request("set keeping.activity").unwrap_err().contains("<setting> <value>"));
        assert!(request("set keeping.activity 1 2").is_err());
    }

    /// Or whoever has the browser could still skip the second factor.
    #[tokio::test]
    async fn trusted_browsers_are_forgotten_with_the_account_or_its_factors() {
        for request in [
            Request::SetDisabled { email: "bob@example.com".into(), disabled: true },
            Request::ResetTwoFactor { email: "bob@example.com".into() },
        ] {
            let (relay, _events) = relay().await;
            let trust = |conn: &rusqlite::Connection| {
                conn.execute_batch(
                    "INSERT INTO trusted_devices (user_id, token_hash, ip, created_at, last_used_at, expires_at)
                         VALUES (1, x'01', '', 0, 0, 9e9), (2, x'02', '', 0, 0, 9e9);",
                )
            };
            relay.state.db.call(trust).await.unwrap();
            ok(answer(&relay, request).await);
            let left = |conn: &rusqlite::Connection| {
                conn.query_row("SELECT group_concat(user_id) FROM trusted_devices", [], |row| row.get::<_, String>(0))
            };
            assert_eq!(relay.state.db.call(left).await.unwrap(), "1");
        }
    }

    #[tokio::test]
    async fn second_factors_are_reset() {
        let (relay, mut events) = relay().await;
        relay
            .state
            .db
            .call(|conn| {
                conn.execute(
                    "INSERT INTO mfa_factors (user_id, kind, label, secret, created_at) VALUES (1, 'totp', 'phone', x'00', 0)",
                    [],
                )
            })
            .await
            .unwrap();
        assert_eq!(ok(answer(&relay, Request::Users).await)[0]["twoFactor"], true);
        ok(answer(&relay, Request::ResetTwoFactor { email: "admin@example.com".into() }).await);
        assert_eq!(ok(answer(&relay, Request::Users).await)[0]["twoFactor"], false);
        assert_eq!(events.try_recv().unwrap().kind, Kind::MfaReset);
    }

    #[tokio::test]
    async fn backs_up_when_backups_are_on() {
        let (mut relay, mut events) = relay().await;
        assert!(error(answer(&relay, Request::Backup).await).contains("HAWK_BACKUP_DIR"));
        let folder = Scratch::new();
        relay.db_path = folder.0.join("hawk.db");
        drop(db::Db::open(&relay.db_path).unwrap());
        let dir = folder.0.join("backups");
        relay.backup_dir = Some(dir);
        let written = ok(answer(&relay, Request::Backup).await);
        assert!(Path::new(written["path"].as_str().unwrap()).exists());
        assert_eq!(events.try_recv().unwrap().kind, Kind::BackupTaken);
        assert!(ok(answer(&relay, Request::Status).await)["backups"]["lastAt"].is_i64());
    }

    #[test]
    fn status_reads_well() {
        let day = 86400;
        let mut status = Status {
            version: "1.2.3".into(),
            protocol: 9,
            started_at: 0,
            address: "https://relay.example.com".into(),
            tls: Some(Tls { pin: "abc=".into(), expires_at: Some(40 * day), automatic: false, error: None, next_try: None }),
            users: 3,
            disabled_users: 1,
            pending_invites: 1,
            asking: 0,
            machines: 5,
            machines_online: 2,
            dashboards: 1,
            views: 1,
            database_bytes: 3 * 1024 * 1024,
            backups: Some(Backups { dir: "/b".into(), every_hours: 24, keep: 7, last_at: Some(9 * day) }),
            mail: false,
        };
        let text = describe_status(&status, 10 * day);
        for line in [
            "Relay        1.2.3 (protocol 9), up 10 days",
            "Certificate  until 1970-02-10 (30 days left)",
            "Users        3, 1 disabled, 1 open invite",
            "Machines     2 online of 5",
            "Database     3 MB",
            "Backups      last 24 hours ago, every 24 h, 7 kept in /b",
        ] {
            assert!(text.lines().any(|found| found == line), "{line:?} in\n{text}");
        }
        status.tls = Some(Tls {
            pin: "abc=".into(),
            expires_at: Some(10 * day),
            automatic: true,
            error: None,
            next_try: None,
        });
        assert!(describe_status(&status, 10 * day).contains("EXPIRED"));
        assert_eq!([span(-5), span(60), span(3 * 3600)], ["under a minute", "1 minute", "3 hours"]);
    }

    #[test]
    fn a_table_lines_up_and_control_characters_go() {
        let rows = [["a".to_owned(), "1".to_owned()], ["long".to_owned(), String::new()]];
        assert_eq!(table(["X", "Y"], rows.into_iter()), "X     Y\na     1\nlong");
        assert_eq!(printable("a\x1b[2Jb\nc\u{9b}\u{202e}"), "a[2Jbc");
        // A machine's name can't add a line of its own to the list, or colours.
        let name = json!([{ "name": "x\nroot  admin", "owner": "\u{1b}[31ma" }]);
        assert_eq!(clean(name), json!([{ "name": "xroot  admin", "owner": "[31ma" }]));
    }
}
