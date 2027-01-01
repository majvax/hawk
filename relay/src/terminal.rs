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

use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hawk_client::relay_pages::screen::{self, No, Who};
use hawk_client::relay_pages::{Activity, ActivityLine, GroupLine, Invite, Request, UserLine, clean, describe, printable};
use ratatui::DefaultTerminal;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tracing::{info, warn};

use crate::admin::{self, Actor};
use crate::audit::{Details, Kind};
use crate::error::ApiError;
use crate::joining;
use crate::limits;
use crate::relay_groups::Powers;
use crate::settings;
use crate::sight::{self, Sight};
use crate::running::{self, Running as Relay};
use crate::{AppState, account_networks, auth, db, relay_groups};

pub const USAGE: &str = "\
hawk-relay                      run the relay

Manage the relay running on this computer, as root or as its own user:
  manage                        all of this on one screen, kept up to date
  status                        version, address, certificate, connections, backups
  users                         the accounts
  machines                      the machines, whose they are, and which are online
  activity                      what happened lately: sign-ins, views, changes
  invite                        make an invite link, for one new account
  invites                       those nobody has used yet
  revoke <invite>               stop one of them from working, by its number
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

  --json                        status, users, limits, asking, groups, settings, machines, activity, invite, invites,
                                backup: for scripts
  --socket <path>               the relay's admin socket, when it isn't found by itself

  --version                     the version
  healthcheck                   exit 0 if the relay answers, 1 if not";

/// Where hawk-setup and the Docker image keep the relay's data. Looked in
/// when the environment doesn't say, as in a plain `sudo hawk-relay users`.
pub const INSTALLED_DATA_DIR: &str = "/var/lib/hawk";
/// What they type for a command.
const PROGRAM: &str = "hawk-relay";
const SOCKET_NAME: &str = "admin.sock";
/// A request is one line, at most a full list of networks; an answer lists
/// every account.
const MAX_REQUEST: u64 = 32 * 1024;
const MAX_ANSWER: u64 = 64 * 1024 * 1024;
/// How far back `activity` goes. The dashboard has the rest, with filters.
const ACTIVITY_LINES: i64 = 100;
/// For the request to come, and the answer to be read.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// A backup of a large database takes a while.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Ok(serde_json::Value),
    Error(String),
}

// ---- the relay's side ----------------------------------------------------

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
pub fn spawn(relay: Arc<Relay>, path: &Path) {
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
            Request::Status => to_value(running::status(relay).await?),
            Request::Users => to_value(users(&relay.state).await?),
            Request::Machines => to_value(sight::machines(&relay.state, seen(&relay.state)).await?),
            Request::Activity => to_value(activity(&relay.state).await?),
            Request::Invite => {
                let invite = admin::create_invite(&relay.state, Actor::Terminal).await?;
                info!("invite created from the terminal");
                let url = format!("{}/invite/{}", relay.base_url, invite.token);
                to_value(Invite { url, expires_at: invite.expires_at })
            }
            Request::Invites => to_value(admin::invites(&relay.state).await?),
            Request::Revoke { id } => {
                admin::revoke_invite(&relay.state, Actor::Terminal, id).await.map_err(|error| match error {
                    ApiError::NotFound => ApiError::bad_request("that invite was used, or is gone already"),
                    error => error,
                })?;
                info!(invite_id = id, "invite revoked from the terminal");
                to_value(())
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
            Request::ClearNetworks { email } => {
                let user = account(&relay.state, &email).await?;
                account_networks::lift(&relay.state, Actor::Terminal, user).await?;
                info!(user_id = user, "an account's networks cleared from the terminal");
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
                to_value(running::back_up(relay, Actor::Terminal).await?)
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
            machines: Some(machines.iter().find(|(owner, _)| *owner == row.user.id).map_or(0, |(_, count)| *count)),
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
            above: false,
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
        "revoke" => &["invite"],
        "unset" => &["setting"],
        "manage" | "status" | "users" | "groups" | "settings" | "machines" | "activity" | "invite" | "invites" | "asking"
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
            "invites" => Request::Invites,
            "revoke" => Request::Revoke { id: next().parse().map_err(|_| "which one? `hawk-relay invites` has their numbers")? },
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
        Task::Manage => manage(sockets(invocation.socket.clone(), default_db)).map(|()| 0),
        Task::Ask(request) => {
            let value = ask(&sockets(invocation.socket.clone(), default_db), request)?;
            let value = if invocation.json { value } else { clean(value) };
            let text = if invocation.json {
                serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?
            } else {
                describe(request, value, auth::now(), PROGRAM).map_err(|error| format!("the relay's answer: {error}"))?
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

/// A relay beside this, over its socket.
struct Beside(Vec<PathBuf>);

impl screen::Relay for Beside {
    fn ask(&self, request: &Request) -> Result<serde_json::Value, No> {
        ask(&self.0, request).map_err(No::Because)
    }
}

/// All of it on one screen.
fn manage(sockets: Vec<PathBuf>) -> Result<(), String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("`manage` needs a terminal. In a script, use status, users, machines and the others".into());
    }
    // Before the screen is taken over: no relay, or not allowed.
    ask(&sockets, &Request::Status)?;
    let who = Who { may: vec!["*".into()], program: PROGRAM, beside: true };
    let relay = Arc::new(Beside(sockets));
    let ended = screen::start().and_then(|mut terminal| screen::run(&mut terminal, &relay, who, update_there, || true));
    ratatui::restore();
    ended.map_err(|error| format!("the terminal: {error}"))
}

/// hawk-setup prints what it does, so it gets the terminal for a while.
fn update_there(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    ratatui::try_restore()?;
    if let Err(error) = update(false) {
        println!("{error}");
    }
    println!("\nPress Enter to go back.");
    std::io::stdin().read_line(&mut String::new())?;
    *terminal = screen::start()?;
    Ok(())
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
            certificate: running::Certificate::File(None),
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
        assert_eq!(task("revoke 3"), Ok(Task::Ask(Request::Revoke { id: 3 })));
        for wrong in ["revoke", "revoke all", "disable", "disable a@b.c d@e.f", "disable --json a@b.c", "users bob", "status --socket", "invite --check"] {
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
        spawn(Arc::new(relay), &path);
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
        assert!(describe(&Request::Machines, hidden, 0, PROGRAM).unwrap().contains("set operators.machines on"));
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
        let text = describe(&Request::Machines, machines, 100 + 2 * 3600, PROGRAM).unwrap();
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
        let text = describe(&Request::Activity, ok(answer(&relay, Request::Activity).await), 0, PROGRAM).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 7);
        assert!(lines[6].contains("set operators.actions on") && !text.contains("view started"), "{text}");
        assert!(lines[1].contains("the relay's terminal") && lines[1].contains("user disabled"), "{text}");
        assert!(lines[1].contains("bob@example.com"), "{text}");
        assert!(lines[2].contains("admin@example.com"), "{text}");
        assert!(lines[3].contains("unknown account"), "{text}");

        ok(answer(&relay, Request::Set { setting: settings::SEE_ACTIONS.into(), value: Some("on".into()) }).await);
        let text = describe(&Request::Activity, ok(answer(&relay, Request::Activity).await), 0, PROGRAM).unwrap();
        assert!(text.contains("view started") && !text.contains("secret-name"), "{text}");
        let changed = Event::new(Kind::RelaySettingChanged)
            .details(Details { value: Some("On".into()), terminal: Some(true), ..Details::name("A setting") });
        relay.state.db.call(move |conn| db::insert_audit_events(conn, &[changed])).await.unwrap();
        let text = describe(&Request::Activity, ok(answer(&relay, Request::Activity).await), 0, PROGRAM).unwrap();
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
        // Until it's used, or not wanted any more.
        let open = ok(answer(&relay, Request::Invites).await);
        let id = open[0]["id"].as_i64().unwrap();
        assert!(describe(&Request::Invites, open, auth::now(), PROGRAM).unwrap().contains("under a minute ago"));
        ok(answer(&relay, Request::Revoke { id }).await);
        assert_eq!(events.try_recv().unwrap().kind, Kind::InviteRevoked);
        assert!(error(answer(&relay, Request::Revoke { id }).await).contains("gone already"));
        assert_eq!(ok(answer(&relay, Request::Invites).await), json!([]));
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
        let shown = describe(&Request::Groups, groups, 0, PROGRAM).unwrap();
        assert!(shown.contains("Administrators") && shown.contains("everything"), "{shown}");
        let users = describe(&Request::Users, ok(answer(&relay, Request::Users).await), 0, PROGRAM).unwrap();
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
        assert_eq!(describe(&limit(None), done, 0, PROGRAM).unwrap(), "Machines open at once for bob@example.com: 5 machines");
        let event = events.try_recv().unwrap();
        assert_eq!((event.kind, event.subject_id), (Kind::AccountLimitsChanged, Some(2)));
        assert_eq!(event.details.value.as_deref(), Some("5 machines"));
        let shown = Request::Limits { email: "bob@example.com".into() };
        let shown = describe(&shown, ok(answer(&relay, shown.clone()).await), 0, PROGRAM).unwrap();
        let line = shown.lines().find(|line| line.starts_with(limits::VIEWS)).unwrap();
        assert!(line.contains("5 machines") && line.contains("everyone's is No limit"), "{line}");
        assert!(hawk_client::relay_pages::describe_users(&users(&relay.state).await.unwrap()).contains("own limits"));
        let done = ok(answer(&relay, limit(None)).await);
        assert!(describe(&limit(None), done, 0, PROGRAM).unwrap().ends_with("No limit, as everyone's"));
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
        assert_eq!(describe(&set(None), done, 0, PROGRAM).unwrap(), "Activity: 365 days");
        let shown = describe(&Request::Settings, ok(answer(&relay, Request::Settings).await), 0, PROGRAM).unwrap();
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
}
