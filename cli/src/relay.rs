//! Running the relay from afar: the pages and commands of `hawk-relay`, asked
//! over the API as the account that's signed in, for what it may. The pages
//! and the words are the same ones (client/src/relay_pages); here is only how
//! each thing is asked.

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Subcommand;
use hawk_client::api::{Api, ApiError, Method};
use hawk_client::relay_pages::screen::{self, No, Who};
use hawk_client::relay_pages::{Activity, ActivityLine, AskingView, GroupLine, Invite, MachineLine, Request, SettingView, UserLine, clean, describe};
use ratatui::DefaultTerminal;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use crate::run;

const PROGRAM: &str = "hawk relay";
/// As far back as `hawk-relay activity` goes.
const EVENTS: usize = 100;

const USERS: &str = "/api/admin/users";
const GROUPS: &str = "/api/admin/groups";
const ASKING: &str = "/api/admin/asking";
const INVITES: &str = "/api/admin/invites";
const SETTINGS: &str = "/api/admin/settings";
const MACHINES: &str = "/api/admin/machines";

// ---- what the API answers ------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    id: i64,
    email: String,
    above: bool,
    disabled: bool,
    created_at: i64,
    mfa: bool,
    networks: bool,
    limits: bool,
}

#[derive(Deserialize)]
struct Person {
    id: i64,
    email: String,
}

#[derive(Deserialize)]
struct Group {
    id: i64,
    name: String,
    permissions: Vec<String>,
    people: Vec<Person>,
}

#[derive(Deserialize)]
struct Groups {
    groups: Vec<Group>,
}

#[derive(Deserialize)]
struct Asking {
    asking: Vec<AskingView>,
}

#[derive(Deserialize)]
struct Settings {
    settings: Vec<SettingView>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    at: i64,
    kind: String,
    user_id: Option<i64>,
    user_email: Option<String>,
    subject_id: Option<i64>,
    subject_email: Option<String>,
    machine_name: Option<String>,
    ip: Option<String>,
    details: Map<String, Value>,
}

#[derive(Deserialize)]
struct Sees {
    actions: bool,
}

#[derive(Deserialize)]
struct Events {
    events: Vec<Event>,
    sees: Option<Sees>,
}

impl From<Event> for ActivityLine {
    fn from(event: Event) -> Self {
        let text = |name: &str| event.details.get(name).and_then(Value::as_str).map(str::to_owned);
        Self {
            from_terminal: event.details.get("terminal") == Some(&Value::Bool(true)),
            reason: text("reason"),
            name: text("name"),
            value: text("value"),
            at: event.at,
            kind: event.kind,
            who: event.user_email,
            about: event.subject_email.filter(|_| event.subject_id != event.user_id),
            machine: event.machine_name,
            ip: event.ip,
        }
    }
}

fn no(error: ApiError) -> No {
    match error {
        ApiError::Refused { step_up: true, .. } => No::Code,
        ApiError::Refused { status: 403, .. } => No::Because("your account may not do that on this relay".into()),
        error => No::Because(error.to_string()),
    }
}

/// Nothing where they may not see it: the rest is worth showing without.
fn if_allowed<T>(answer: Result<T, ApiError>) -> Result<Option<T>, ApiError> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(ApiError::Refused { status: 403, step_up: false, .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

// ---- asking --------------------------------------------------------------

/// The relay, as an account that may run it.
struct Afar(Arc<Api>);

impl Afar {
    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, No> {
        self.0.get(path).await.map_err(no)
    }

    async fn submit(&self, method: Method, path: &str, body: &Value) -> Result<(), No> {
        self.0.submit(method, path, body).await.map_err(no)
    }

    /// With an answer worth reading.
    async fn send<T: DeserializeOwned>(&self, method: Method, path: &str, body: &Value) -> Result<T, No> {
        let text = self.0.text(method, path, Some(body)).await.map_err(no)?;
        serde_json::from_str(&text).map_err(|error| No::Because(format!("the relay's answer: {error}")))
    }

    async fn user(&self, email: &str) -> Result<i64, No> {
        by_email(self.get::<Vec<Person>>(USERS).await?, email).ok_or_else(|| No::Because(format!("no account {email}")))
    }

    async fn group(&self, name: &str) -> Result<Group, No> {
        let all = self.get::<Groups>(GROUPS).await?.groups;
        let found = all.into_iter().find(|group| group.name.to_lowercase() == name.trim().to_lowercase());
        found.ok_or_else(|| No::Because(format!("no group {name:?}: see {PROGRAM} groups")))
    }

    async fn users(&self) -> Result<Vec<UserLine>, No> {
        let (users, groups, machines) =
            tokio::join!(self.0.get::<Vec<User>>(USERS), self.0.get::<Groups>(GROUPS), self.0.get::<Option<Vec<MachineLine>>>(MACHINES));
        let groups = if_allowed(groups).map_err(no)?.map(|all| all.groups).unwrap_or_default();
        let machines = if_allowed(machines).map_err(no)?.flatten();
        Ok(lines(users.map_err(no)?, &groups, machines.as_deref()))
    }

    async fn ask(&self, request: &Request) -> Result<Value, No> {
        let value = |value: Result<Value, serde_json::Error>| value.map_err(|error| No::Because(error.to_string()));
        match request {
            Request::Status => self.get("/api/admin/status").await,
            Request::Users => value(serde_json::to_value(self.users().await?)),
            Request::Machines => self.get(MACHINES).await,
            Request::Activity => {
                let Events { events, sees } = self.get(&format!("/api/admin/audit?limit={EVENTS}")).await?;
                let events = events.into_iter().map(ActivityLine::from).collect();
                value(serde_json::to_value(Activity { events, machines: sees.is_some_and(|sees| sees.actions) }))
            }
            Request::Invite => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Made {
                    token: String,
                    expires_at: i64,
                }
                let Made { token, expires_at } = self.send(Method::POST, INVITES, &json!({})).await?;
                value(serde_json::to_value(Invite { url: format!("{}/invite/{token}", self.0.relay()), expires_at }))
            }
            Request::Invites => self.get(INVITES).await,
            Request::Revoke { id } => self.submit(Method::DELETE, &format!("{INVITES}/{id}"), &json!({})).await.map(|()| Value::Null),
            Request::Asking => value(serde_json::to_value(self.get::<Asking>(ASKING).await?.asking)),
            Request::Answer { email, approve } => {
                let all = self.get::<Asking>(ASKING).await?.asking.into_iter().map(|one| Person { id: one.id, email: one.email });
                let id = by_email(all.collect(), email).ok_or_else(|| No::Because(format!("{email} isn't waiting for an answer")))?;
                let method = if *approve { Method::POST } else { Method::DELETE };
                self.submit(method, &format!("{ASKING}/{id}"), &json!({})).await.map(|()| Value::Null)
            }
            Request::SetDisabled { email, disabled } => {
                let path = format!("{USERS}/{}/disabled", self.user(email).await?);
                self.submit(Method::POST, &path, &json!({ "disabled": disabled })).await.map(|()| Value::Null)
            }
            Request::ResetTwoFactor { email } => {
                let path = format!("{USERS}/{}/reset-mfa", self.user(email).await?);
                self.submit(Method::POST, &path, &json!({})).await.map(|()| Value::Null)
            }
            Request::ClearNetworks { email } => {
                let path = format!("{USERS}/{}/networks", self.user(email).await?);
                self.submit(Method::DELETE, &path, &json!({})).await.map(|()| Value::Null)
            }
            Request::Limits { email } => self.get(&format!("{USERS}/{}/limits", self.user(email).await?)).await,
            Request::Limit { email, limit, value: to } => {
                let path = format!("{USERS}/{}/limits", self.user(email).await?);
                let all: Vec<SettingView> = self.send(Method::PUT, &path, &json!({ limit: to })).await?;
                value(serde_json::to_value(all.into_iter().find(|one| one.id == *limit)))
            }
            Request::Groups => {
                let all = self.get::<Groups>(GROUPS).await?.groups.into_iter();
                let line = |group: Group| GroupLine {
                    name: group.name,
                    permissions: group.permissions,
                    people: group.people.into_iter().map(|person| person.email).collect(),
                };
                value(serde_json::to_value(all.map(line).collect::<Vec<_>>()))
            }
            Request::SetMember { email, group, member } => {
                let Group { id, name, people, .. } = self.group(group).await?;
                let path = format!("{GROUPS}/{id}/people");
                let done = if *member {
                    self.submit(Method::POST, &path, &json!({ "email": email })).await
                } else {
                    let person = by_email(people, email).ok_or_else(|| No::Because(format!("{email} isn't in {name}")))?;
                    self.submit(Method::DELETE, &format!("{path}/{person}"), &json!({})).await
                };
                done.map(|()| Value::Null)
            }
            Request::Settings => value(serde_json::to_value(self.get::<Settings>(SETTINGS).await?.settings)),
            Request::Set { setting, value: to } => {
                let all: Settings = self.send(Method::PUT, SETTINGS, &json!({ setting: to })).await?;
                value(serde_json::to_value(all.settings.into_iter().find(|one| one.id == *setting)))
            }
            Request::Backup => self.send(Method::POST, "/api/admin/backup", &json!({})).await,
        }
    }
}

fn by_email(all: Vec<Person>, email: &str) -> Option<i64> {
    let email = email.trim().to_lowercase();
    all.into_iter().find(|person| person.email.to_lowercase() == email).map(|person| person.id)
}

/// The accounts, with what else may be seen of each.
fn lines(users: Vec<User>, groups: &[Group], machines: Option<&[MachineLine]>) -> Vec<UserLine> {
    let mut has: HashMap<&str, (usize, usize)> = HashMap::new();
    for machine in machines.unwrap_or_default() {
        let (all, online) = has.entry(&machine.owner).or_default();
        *all += 1;
        *online += usize::from(machine.online);
    }
    let line = |user: User| {
        let counted = machines.map(|_| has.get(user.email.as_str()).copied().unwrap_or_default());
        let is_in = |group: &&Group| group.people.iter().any(|person| person.id == user.id);
        UserLine {
            groups: groups.iter().filter(is_in).map(|group| group.name.clone()).collect(),
            machines: counted.map(|(all, _)| all),
            machines_online: counted.map(|(_, online)| online),
            email: user.email,
            disabled: user.disabled,
            two_factor: user.mfa,
            limited_networks: user.networks,
            own_limits: user.limits,
            created_at: user.created_at,
            above: user.above,
        }
    };
    users.into_iter().map(line).collect()
}

// ---- the pages -----------------------------------------------------------

/// For the screen's own threads, which wait for each answer.
struct Waits {
    afar: Afar,
    runtime: Handle,
}

impl screen::Relay for Waits {
    fn ask(&self, request: &Request) -> Result<Value, No> {
        self.runtime.block_on(self.afar.ask(request))
    }

    fn prove(&self, code: &str) -> Result<(), String> {
        self.runtime.block_on(self.afar.0.step_up(code)).map_err(|error| error.to_string())
    }
}

/// What this account may do on the relay itself: nothing, for most.
pub async fn may(api: &Api) -> Result<Vec<String>, String> {
    let user = api.session().await.map_err(|error| error.to_string())?;
    user.map(|user| user.relay).ok_or_else(|| "signed out: run `hawk login` again".into())
}

pub const NOT_YOURS: &str = "Your account has no part in running this relay. Those who run it can give it one.";

/// Until they leave them, or `beside` says it's over.
pub fn pages(
    terminal: &mut DefaultTerminal,
    runtime: &Handle,
    api: &Arc<Api>,
    may: Vec<String>,
    beside: impl FnMut() -> bool,
) -> std::io::Result<()> {
    let relay = Arc::new(Waits { afar: Afar(Arc::clone(api)), runtime: runtime.clone() });
    screen::run(terminal, &relay, Who { may, program: PROGRAM, beside: false }, |_| Ok(()), beside)
}

/// `hawk relay`, by itself.
pub fn open(runtime: &Handle, api: &Arc<Api>) -> Result<ExitCode, String> {
    let may = runtime.block_on(may(api))?;
    if may.is_empty() {
        return Err(NOT_YOURS.into());
    }
    let ended = screen::start().and_then(|mut terminal| pages(&mut terminal, runtime, api, may, || true));
    ratatui::restore();
    ended.map(|()| ExitCode::SUCCESS).map_err(|error| format!("the terminal: {error}"))
}

// ---- the commands --------------------------------------------------------

#[derive(clap::Args)]
pub struct Shown {
    /// As JSON, for scripts
    #[arg(long)]
    json: bool,
}

/// The same as `hawk-relay`'s on its own computer.
#[derive(Subcommand)]
pub enum Task {
    /// Version, address, certificate, connections and backups
    Status(Shown),
    /// The accounts
    Users(Shown),
    /// Everyone's machines, if the relay's settings show them
    Machines(Shown),
    /// What happened lately: sign-ins, and changes
    Activity(Shown),
    /// Make an invite link, for one new account
    Invite(Shown),
    /// The invite links nobody has used yet
    Invites(Shown),
    /// Stop an invite link from working, by its number in `hawk relay invites`
    Revoke { invite: i64 },
    /// Those who asked for an account and wait for an answer
    Asking(Shown),
    /// Let one of them in
    Approve { email: String },
    /// Or not, which deletes what they entered
    Refuse { email: String },
    /// Sign someone out and keep them out
    Disable { email: String },
    /// Let them back in
    Enable { email: String },
    /// Who may run the relay, and which part of it
    Groups(Shown),
    /// Put someone in one of those groups
    AddToGroup { email: String, group: String },
    /// And take them out
    TakeOut { email: String, group: String },
    /// What the relay is set to
    Settings(Shown),
    /// Change one: `hawk relay set keeping.activity 365`
    Set { setting: String, value: String },
    /// Back to what it was before anybody changed it
    Unset { setting: String },
    /// What an account can take up
    Limits {
        email: String,
        #[command(flatten)]
        shown: Shown,
    },
    /// Give it its own: `hawk relay limit kim@example.com limits.views 5`, or `relay` for the same as everyone
    Limit { email: String, limit: String, value: String },
    /// For someone who lost their second factor and recovery codes
    ResetTwoFactor { email: String },
    /// Lift an account's limits on where it can be used from
    ClearNetworks { email: String },
    /// Back up the relay's database now, on the relay
    Backup(Shown),
}

impl Task {
    /// And whether as JSON.
    fn request(self) -> (Request, bool) {
        let listed = |request, shown: Shown| (request, shown.json);
        let done = |request| (request, false);
        match self {
            Self::Status(shown) => listed(Request::Status, shown),
            Self::Users(shown) => listed(Request::Users, shown),
            Self::Machines(shown) => listed(Request::Machines, shown),
            Self::Activity(shown) => listed(Request::Activity, shown),
            Self::Invite(shown) => listed(Request::Invite, shown),
            Self::Invites(shown) => listed(Request::Invites, shown),
            Self::Asking(shown) => listed(Request::Asking, shown),
            Self::Groups(shown) => listed(Request::Groups, shown),
            Self::Settings(shown) => listed(Request::Settings, shown),
            Self::Backup(shown) => listed(Request::Backup, shown),
            Self::Limits { email, shown } => listed(Request::Limits { email }, shown),
            Self::Revoke { invite } => done(Request::Revoke { id: invite }),
            Self::Approve { email } => done(Request::Answer { email, approve: true }),
            Self::Refuse { email } => done(Request::Answer { email, approve: false }),
            Self::Disable { email } => done(Request::SetDisabled { email, disabled: true }),
            Self::Enable { email } => done(Request::SetDisabled { email, disabled: false }),
            Self::AddToGroup { email, group } => done(Request::SetMember { email, group, member: true }),
            Self::TakeOut { email, group } => done(Request::SetMember { email, group, member: false }),
            Self::Set { setting, value } => done(Request::Set { setting, value: Some(value) }),
            Self::Unset { setting } => done(Request::Set { setting, value: None }),
            Self::Limit { email, limit, value } => {
                done(Request::Limit { email, limit, value: Some(value).filter(|value| value != "relay") })
            }
            Self::ResetTwoFactor { email } => done(Request::ResetTwoFactor { email }),
            Self::ClearNetworks { email } => done(Request::ClearNetworks { email }),
        }
    }
}

pub async fn one(api: Arc<Api>, task: Task) -> Result<ExitCode, String> {
    let (request, as_json) = task.request();
    let afar = Afar(Arc::clone(&api));
    let answer = match afar.ask(&request).await {
        Err(No::Code) if run::confirm(api).await => afar.ask(&request).await,
        answer => answer,
    };
    let value = answer.map_err(|no| match no {
        No::Code => "it takes a code from your authenticator app".into(),
        No::Because(why) => why,
    })?;
    let broken = |error: serde_json::Error| format!("the relay's answer: {error}");
    let text = if as_json {
        serde_json::to_string_pretty(&value).map_err(broken)?
    } else {
        describe(&request, clean(value), crate::now(), PROGRAM).map_err(broken)?
    };
    crate::print(&format!("{text}\n"));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn users() -> Vec<User> {
        let one = |id: i64, email: &str| json!({ "id": id, "email": email, "operator": true, "above": id == 1, "disabled": false, "createdAt": 0,
            "mfa": true, "emailVerified": true, "networks": false, "limits": true });
        serde_json::from_value(json!([one(1, "ana@example.com"), one(2, "kim@example.com")])).unwrap()
    }

    #[test]
    fn accounts_with_what_else_may_be_seen() {
        let groups: Groups = serde_json::from_value(json!({ "permissions": [], "groups": [
            { "id": 1, "name": "Administrators", "permissions": ["*"], "people": [{ "id": 1, "email": "ana@example.com" }] },
        ] }))
        .unwrap();
        let machine = |online: bool| MachineLine {
            name: "web".into(),
            owner: "kim@example.com".into(),
            online,
            last_seen_at: None,
            version: None,
            viewers: None,
        };
        let all = lines(users(), &groups.groups, Some(&[machine(true), machine(false)]));
        assert!(all[0].above && !all[1].above);
        assert_eq!((all[0].groups.as_slice(), all[0].machines()), (&["Administrators".to_owned()][..], "0 of 0".into()));
        assert_eq!((all[1].machines().as_str(), all[1].notes().as_str()), ("1 of 2", "own limits"));
        // Nothing is made up of what isn't shown.
        let all = lines(users(), &[], None);
        assert_eq!((all[1].machines, all[1].machines().as_str()), (None, ""));
    }

    #[test]
    fn what_happened_as_the_relay_has_it() {
        let event = |user: i64| json!({ "id": 1, "at": 5, "kind": "setting_changed", "userId": user, "userEmail": "ana@example.com", "subjectId": 2,
            "subjectEmail": "kim@example.com", "machineId": null, "machineName": null, "through": null, "ip": "192.0.2.1", "userAgent": null,
            "details": { "name": "Keeping", "value": "90 days", "terminal": true } });
        let read = |user| ActivityLine::from(serde_json::from_value::<Event>(event(user)).unwrap());
        assert_eq!(read(1).about(), "kim@example.com, Keeping, 90 days");
        assert!(read(1).from_terminal && read(2).about.is_none());
    }

    #[test]
    fn nothing_where_they_may_not_look() {
        let refused = |status, step_up| ApiError::Refused { status, message: "no".into(), step_up, mfa_setup: false };
        assert_eq!(if_allowed::<()>(Err(refused(403, false))).unwrap(), None);
        assert!(if_allowed::<()>(Err(refused(500, false))).is_err());
        assert_eq!(no(refused(403, true)), No::Code);
        assert!(matches!(no(refused(403, false)), No::Because(why) if why.contains("may not")));
    }
}
