//! What a machine tells its owner with nobody looking, and by which ways. The
//! relay keeps the ways and notices when a machine is offline; the rest the
//! machine checks by itself. As dashboard/src/analytics/machineAlerts.ts and
//! dashboard/src/pages/AlertWays.tsx: change them together.

use std::time::{Duration, Instant};

use hawk_client::api::{Api, ApiError, Method};
use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::session::Message;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::change::{Change, Panel};
use crate::machines::{ago, clean};
use crate::ui::{BOLD, DIM, KEY, WARN, draw_titled, hints, step, steps};

pub mod commands;

mod op {
    pub const ALERTS: u8 = 5;
    pub const SET_ALERTS: u8 = 6;
    pub const ERROR: u8 = 23;
    pub const ALERTS_NOW: u8 = 24;
}

/// What happened meanwhile isn't told by itself.
const AGAIN: Duration = Duration::from_secs(10);
/// How long a machine gets to answer to a change.
const PATIENCE: Duration = Duration::from_secs(10);
const MOST_SECONDS: u32 = 3600;
const MOST_MINUTES: u32 = 1440;

struct Field {
    label: &'static str,
    /// "Over", in its own menu.
    side: &'static str,
    unit: &'static str,
    min: f64,
    max: f64,
    /// A disk doesn't fill for a moment.
    timed: bool,
}

const FIELDS: [Field; 4] = [
    Field { label: "CPU over", side: "Over", unit: "%", min: 1.0, max: 100.0, timed: true },
    Field { label: "Memory over", side: "Over", unit: "%", min: 1.0, max: 100.0, timed: true },
    Field { label: "A drive's free space under", side: "Under", unit: "%", min: 1.0, max: 99.0, timed: false },
    Field { label: "Temperature over", side: "Over", unit: " °C", min: 20.0, max: 130.0, timed: true },
];

struct WayKind {
    name: &'static str,
    label: &'static str,
    hint: &'static str,
    example: &'static str,
}

/// A phone adds itself, so it isn't one of them.
const WAY_KINDS: [WayKind; 6] = [
    WayKind { name: "email", label: "Email", hint: "To this account's own address.", example: "" },
    WayKind {
        name: "ntfy",
        label: "ntfy",
        hint: "The address of a topic. Anyone who knows it can read it, so choose a name nobody would guess.",
        example: "https://ntfy.sh/your-topic",
    },
    WayKind {
        name: "sms",
        label: "Text message",
        hint: "Your number, with its country. It gets a code to type in here.",
        example: "+33 6 12 34 56 78",
    },
    WayKind {
        name: "discord",
        label: "Discord",
        hint: "In Discord: the channel's settings, Integrations, Webhooks, Copy webhook URL.",
        example: "https://discord.com/api/webhooks/…",
    },
    WayKind {
        name: "slack",
        label: "Slack",
        hint: "The address of an incoming webhook, from your Slack app's settings.",
        example: "https://hooks.slack.com/services/…",
    },
    WayKind {
        name: "webhook",
        label: "Webhook",
        hint: "Called with a POST and JSON: event, machine, message, details, at.",
        example: "https://example.com/hook",
    },
];

fn way_label(kind: &str) -> String {
    match WAY_KINDS.iter().find(|one| one.name == kind) {
        Some(one) => one.label.into(),
        None if kind == "app" => "Phone app".into(),
        None => clean(kind),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Rule {
    enabled: bool,
    limit: f64,
    seconds: u32,
    tell: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Rules {
    cpu: Rule,
    memory: Rule,
    disk: Rule,
    temperature: Rule,
    /// The ways that aren't told what happened.
    discreet: Vec<String>,
    /// Whether to say when it's back to normal.
    over: bool,
}

impl Rules {
    fn all(&self) -> [&Rule; 4] {
        [&self.cpu, &self.memory, &self.disk, &self.temperature]
    }

    fn all_mut(&mut self) -> [&mut Rule; 4] {
        [&mut self.cpu, &mut self.memory, &mut self.disk, &mut self.temperature]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offline {
    enabled: bool,
    seconds: u32,
    tell: Vec<String>,
    over: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct Entry {
    /// Unix milliseconds.
    t: i64,
    message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Way {
    id: String,
    kind: String,
    name: String,
    /// Or a number's last digits.
    host: Option<String>,
    /// Not yet for a number whose code hasn't been typed in.
    confirmed: bool,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Ways {
    ways: Vec<Way>,
    /// Whether the relay can send this account email, and texts.
    email: bool,
    sms: bool,
}

impl Ways {
    /// Those that can be told.
    fn usable(&self) -> impl Iterator<Item = &Way> {
        self.ways.iter().filter(|way| way.confirmed)
    }

    fn known(&self, ids: &mut Vec<String>) {
        ids.retain(|id| self.ways.iter().any(|way| way.id == *id));
    }

    fn offered(&self) -> Vec<&'static WayKind> {
        let can = |kind: &&WayKind| match kind.name {
            "email" => self.email,
            "sms" => self.sms,
            _ => true,
        };
        WAY_KINDS.iter().filter(can).collect()
    }
}

/// Something for the relay.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The ways, and the rule it keeps.
    Look,
    Offline(Offline),
    Add { kind: &'static str, name: String, address: String },
    Confirm { id: String, code: String },
    Remove(String),
    Test(String),
}

#[derive(Debug)]
pub struct Answer {
    ask: Ask,
    /// What's true now, where it was looked at.
    ways: Option<Ways>,
    offline: Option<Offline>,
    /// Why it wasn't done.
    no: Option<String>,
    /// It wants a fresh code first.
    code: bool,
}

pub async fn ask(api: &Api, machine: &str, ask: Ask) -> Answer {
    let rule = format!("/api/machines/{machine}/offline-alert");
    let done = match &ask {
        Ask::Look => Ok(()),
        Ask::Offline(offline) => api.submit(Method::PUT, &rule, offline).await,
        Ask::Add { kind, name, address } => {
            api.submit(Method::POST, "/api/alert-ways", &json!({ "kind": kind, "name": name, "address": address })).await
        }
        Ask::Confirm { id, code } => api.submit(Method::POST, &format!("/api/alert-ways/{id}/confirm"), &json!({ "code": code })).await,
        Ask::Remove(id) => api.submit(Method::DELETE, &format!("/api/alert-ways/{id}"), &json!({})).await,
        Ask::Test(id) => api.submit(Method::POST, &format!("/api/alert-ways/{id}/test"), &json!({})).await,
    };
    let mut no = done.err();
    let (mut ways, mut offline) = (None, None);
    if ask == Ask::Look {
        let (told, kept) = tokio::join!(api.get::<Ways>("/api/alert-ways"), api.get::<Offline>(&rule));
        match (told, kept) {
            (Ok(told), Ok(kept)) => (ways, offline) = (Some(told), Some(kept)),
            (Err(why), _) | (_, Err(why)) => no = Some(why),
        }
    } else if !matches!(ask, Ask::Offline(_)) {
        // How a test went is written there too.
        ways = api.get("/api/alert-ways").await.ok();
    }
    let code = matches!(no, Some(ApiError::Refused { step_up: true, .. }));
    Answer { ask, ways, offline, no: no.map(|why| clean(&why.to_string())), code }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Kept {
    offline: Option<Offline>,
    rules: Option<Rules>,
}

/// What a line of the list is about.
#[derive(Debug, Clone, PartialEq)]
enum On {
    Offline,
    Rule(usize),
    Over,
    Discreet,
    Way(String),
    Add,
    /// It happened.
    Past(String),
}

/// A line opened.
#[derive(Debug)]
struct Menu {
    on: On,
    at: TableState,
}

/// A line of it.
#[derive(Debug, Clone, PartialEq)]
enum Item {
    Enabled,
    Limit,
    Time,
    Back,
    Tell(String),
    Kind(&'static str),
    Test,
    Code,
    Remove,
}

#[derive(Debug, Clone)]
enum Into {
    Limit,
    Time,
    Address(&'static WayKind),
    Name(&'static WayKind, String),
    Code(String),
}

struct Typing {
    into: Into,
    title: String,
    hint: String,
    text: String,
    why: Option<String>,
}

impl std::fmt::Debug for WayKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

/// What a key did.
pub enum Key {
    /// It wasn't for this.
    Other,
    Done,
    /// Something to be asked about first.
    Sure(Panel),
}

#[derive(Default)]
pub struct Alerts {
    mine: bool,
    /// They may change the machine's.
    editable: bool,
    /// They may see them.
    sees: bool,
    online: bool,
    /// It let us in, and watches its numbers.
    ready: bool,
    off: bool,
    had: Kept,
    draft: Kept,
    ways: Option<Ways>,
    log: Vec<Entry>,
    looked: bool,
    /// Why the relay didn't say.
    pub unread: Option<String>,
    asked: Option<Instant>,
    saving: Option<(Instant, Rules)>,
    says: Vec<(u8, Value)>,
    asks: Vec<Ask>,
    at: usize,
    lines: TableState,
    menu: Option<Menu>,
    typing: Option<Typing>,
    /// How the last thing went, for the page to say.
    pub note: Option<String>,
}

fn on_off(on: bool) -> String {
    if on { "On" } else { "Off" }.into()
}

/// "90% for 60 s".
fn value(rule: &Rule, field: &Field) -> String {
    let lasts = if field.timed { format!(" for {} s", rule.seconds) } else { String::new() };
    format!("{}{}{lasts}", rule.limit, field.unit)
}

fn minutes(seconds: u32) -> String {
    format!("{} min", (seconds + 30) / 60)
}

fn toggle(ids: &mut Vec<String>, id: &str) {
    if ids.iter().any(|one| one == id) {
        ids.retain(|one| one != id);
    } else {
        ids.push(id.to_owned());
    }
}

/// Whether there's anything for them under a machine's alerts.
pub fn there(machine: &Machine) -> bool {
    machine.fleet.is_some() && (machine.owner || machine.has_metrics() && machine.permissions.has(may::ALERTS_SEE))
}

impl Alerts {
    pub fn of(&mut self, machine: &Machine) {
        self.mine = machine.owner;
        self.sees = machine.has_metrics() && machine.permissions.has(may::ALERTS_SEE);
        self.editable = self.sees && machine.permissions.has(may::ALERTS_CHANGE);
        self.online = machine.online;
    }

    /// The machine lets us in.
    pub fn start(&mut self, analytics: bool) {
        (self.ready, self.off, self.asked) = (analytics, !analytics, None);
    }

    /// It's gone. True if that was before it had a change.
    pub fn stop(&mut self) -> bool {
        self.ready = false;
        self.says.clear();
        self.saving.take().is_some()
    }

    pub fn retry(&mut self) {
        if self.unread.take().is_some() {
            self.looked = false;
        }
    }

    /// What to ask the machine now: op and header.
    pub fn says(&mut self, open: bool, now: Instant) -> Vec<(u8, Value)> {
        let mut says = std::mem::take(&mut self.says);
        if self.saving.take_if(|(since, _)| now.duration_since(*since) >= PATIENCE).is_some() {
            self.note = Some("It didn't answer, so it may not have that.".into());
        }
        let due = self.asked.is_none_or(|asked| now.duration_since(asked) >= AGAIN);
        if open && self.ready && self.sees && due {
            self.asked = Some(now);
            says.push((op::ALERTS, json!({})));
        }
        says
    }

    /// What to ask the relay now.
    pub fn asks(&mut self, open: bool) -> Vec<Ask> {
        if open && self.mine && !self.looked {
            self.looked = true;
            self.asks.push(Ask::Look);
        }
        std::mem::take(&mut self.asks)
    }

    pub fn push(&mut self, ask: Ask) {
        self.asks.push(ask);
    }

    /// Whether the machine's message was about this.
    pub fn hear(&mut self, message: &Message) -> bool {
        #[derive(Deserialize)]
        struct Told {
            rules: Rules,
            log: Vec<Entry>,
        }
        if message.op == op::ERROR && self.saving.take().is_some() {
            self.note = Some(format!("Not saved: {}", clean(message.header["message"].as_str().unwrap_or("it didn't say why"))));
            return true;
        }
        if message.op != op::ALERTS_NOW {
            return false;
        }
        let Ok(Told { rules, log }) = serde_json::from_slice(&message.data) else { return true };
        self.log = log;
        let saved = self.saving.take_if(|(_, sent)| *sent == rules);
        // What was changed here meanwhile stays.
        if self.draft.rules == self.had.rules || saved.as_ref().is_some_and(|(_, sent)| self.draft.rules.as_ref() == Some(sent)) {
            self.draft.rules = Some(rules.clone());
        }
        self.had.rules = Some(rules);
        if saved.is_some() {
            self.saved();
        }
        true
    }

    fn saved(&mut self) {
        // The other half may not have been.
        if !self.changed() {
            self.note = Some("Saved.".into());
        }
    }

    /// What the relay said. What it wants a code for comes back.
    pub fn answered(&mut self, answer: Answer) -> Option<Ask> {
        if let Some(ways) = answer.ways {
            self.ways = Some(ways);
        }
        if let Some(offline) = answer.offline {
            if self.draft.offline == self.had.offline {
                self.draft.offline = Some(offline.clone());
            }
            self.had.offline = Some(offline);
        }
        if answer.code {
            return Some(answer.ask);
        }
        self.note = match (answer.ask, answer.no) {
            (Ask::Look, no) => {
                self.unread = no;
                return None;
            }
            (Ask::Offline(_), Some(why)) => Some(format!("Not saved: {why}")),
            (Ask::Offline(sent), None) => {
                self.had.offline = Some(sent);
                self.saved();
                return None;
            }
            (ask, Some(why)) => {
                // To be typed again, where there's something to correct.
                match ask {
                    Ask::Add { kind, address, .. } if !address.is_empty() => {
                        if let Some(kind) = WAY_KINDS.iter().find(|one| one.name == kind) {
                            self.typing = Some(Typing { why: Some(why), text: address, ..typing_address(kind) });
                            return None;
                        }
                    }
                    Ask::Confirm { id, .. } => {
                        self.typing = Some(Typing { why: Some(why), ..typing_code(id) });
                        return None;
                    }
                    _ => {}
                }
                Some(why)
            }
            (Ask::Add { kind: "sms", .. }, None) => {
                let new = self.ways.iter().flat_map(|ways| &ways.ways).rfind(|way| !way.confirmed);
                self.typing = new.map(|way| typing_code(way.id.clone()));
                return None;
            }
            (Ask::Add { .. }, None) => Some("Added. Open it to send a test, and choose what it's told above.".into()),
            (Ask::Confirm { .. }, None) => Some("Confirmed: it can be told now.".into()),
            (Ask::Remove(_), None) => Some("Removed.".into()),
            (Ask::Test(_), None) => Some("Sent. It should be there in a moment.".into()),
        };
        None
    }

    pub fn changed(&self) -> bool {
        self.had != self.draft
    }

    fn name_of(&self, id: &str) -> Option<String> {
        self.ways.as_ref()?.usable().find(|way| way.id == id).map(|way| clean(&way.name))
    }

    /// "Phone, ntfy": who's told of something that's on.
    fn told(&self, enabled: bool, ids: &[String]) -> String {
        let names: Vec<_> = ids.iter().filter_map(|id| self.name_of(id)).collect();
        match (enabled && self.ways.is_some(), names.is_empty()) {
            (false, _) => String::new(),
            (true, true) => "nobody yet".into(),
            (true, false) => names.join(", "),
        }
    }

    /// Every line, or a title or a remark that the cursor skips.
    fn rows(&self, now: i64) -> Vec<(Option<On>, [String; 4])> {
        let title = |text: &str| (None, [text.to_owned(), String::new(), String::new(), String::new()]);
        let mark = |changed: bool| if changed { "changed".to_owned() } else { String::new() };
        let mut rows = vec![title(if self.mine { "Tell me when" } else { "Its owner is told when" })];
        if let Some(offline) = &self.draft.offline {
            let value = if offline.enabled { minutes(offline.seconds) } else { on_off(false) };
            let told = self.told(offline.enabled, &offline.tell);
            let changed = mark(self.draft.offline != self.had.offline);
            rows.push((Some(On::Offline), ["  Offline for".into(), value, told, changed]));
        }
        if let (Some(rules), Some(had)) = (&self.draft.rules, &self.had.rules) {
            for (at, ((field, rule), old)) in FIELDS.iter().zip(rules.all()).zip(had.all()).enumerate() {
                let value = if rule.enabled { value(rule, field) } else { on_off(false) };
                rows.push((Some(On::Rule(at)), [format!("  {}", field.label), value, self.told(rule.enabled, &rule.tell), mark(rule != old)]));
            }
            rows.push((Some(On::Over), ["  Back to normal, too".into(), on_off(rules.over), String::new(), mark(rules.over != had.over)]));
            if self.ways.as_ref().is_some_and(|ways| ways.usable().next().is_some()) {
                let names: Vec<_> = rules.discreet.iter().filter_map(|id| self.name_of(id)).collect();
                let names = if names.is_empty() { "nobody".into() } else { names.join(", ") };
                rows.push((Some(On::Discreet), ["  Told without details".into(), String::new(), names, mark(rules.discreet != had.discreet)]));
            }
        }
        if let Some(ways) = &self.ways {
            rows.push(title("Ways to tell you"));
            for way in &ways.ways {
                let state = if !way.confirmed { "waits for its code" } else if way.last_error.is_some() { "didn't get through" } else { "" };
                let about = [Some(way_label(&way.kind)), way.host.as_deref().map(clean)].into_iter().flatten().collect::<Vec<_>>().join(", ");
                rows.push((Some(On::Way(way.id.clone())), [format!("  {}", clean(&way.name)), about, state.into(), String::new()]));
            }
            rows.push((Some(On::Add), ["  Add a way…".into(), String::new(), String::new(), String::new()]));
        }
        if self.had.rules.is_some() {
            rows.push(title("What happened"));
            for entry in &self.log {
                let (when, message) = (ago(now - entry.t / 1000), clean(&entry.message));
                rows.push((Some(On::Past(message.clone())), [format!("  {message}"), when, String::new(), String::new()]));
            }
            if self.log.is_empty() {
                rows.push(title("  Nothing so far."));
            }
        }
        rows
    }

    /// Why the machine's own aren't there.
    fn no_rules(&self) -> &'static str {
        if !self.sees {
            "The rest is for the machine to check, and it can't."
        } else if !self.online {
            "It's offline: the rest can be seen once it's back."
        } else if self.off {
            "Its settings have its numbers off, so it can't check them."
        } else {
            "Asking the machine…"
        }
    }

    fn lines(&self) -> Vec<On> {
        self.rows(0).into_iter().filter_map(|(on, _)| on).collect()
    }

    fn rule(&self, on: &On) -> Option<(&Rule, &'static Field)> {
        let On::Rule(at) = on else { return None };
        Some((self.draft.rules.as_ref()?.all()[*at], &FIELDS[*at]))
    }

    fn rule_mut(&mut self, on: &On) -> Option<&mut Rule> {
        let On::Rule(at) = on else { return None };
        self.draft.rules.as_mut()?.all_mut().into_iter().nth(*at)
    }

    /// What's in a menu, and what each is now.
    fn items(&self, on: &On) -> Vec<(Item, String, String)> {
        let tells = |ids: &[String], said: &str| -> Vec<_> {
            let told = |way: &Way| if ids.contains(&way.id) { said.to_owned() } else { "No".into() };
            self.ways.iter().flat_map(Ways::usable).map(|way| (Item::Tell(way.id.clone()), format!("Tell {}", clean(&way.name)), told(way))).collect()
        };
        match on {
            On::Offline => {
                let Some(rule) = &self.draft.offline else { return Vec::new() };
                let mut items = vec![
                    (Item::Enabled, "Watch for it".into(), on_off(rule.enabled)),
                    (Item::Time, "For".into(), minutes(rule.seconds)),
                    (Item::Back, "Say when it's back, too".into(), on_off(rule.over)),
                ];
                items.extend(tells(&rule.tell, "Yes"));
                items
            }
            On::Rule(_) => {
                let Some((rule, field)) = self.rule(on) else { return Vec::new() };
                let mut items = vec![
                    (Item::Enabled, "Watch for it".into(), on_off(rule.enabled)),
                    (Item::Limit, field.side.into(), format!("{}{}", rule.limit, field.unit)),
                ];
                if field.timed {
                    items.push((Item::Time, "For".into(), format!("{} s", rule.seconds)));
                }
                items.extend(tells(&rule.tell, "Yes"));
                items
            }
            On::Discreet => {
                let Some(rules) = &self.draft.rules else { return Vec::new() };
                let mut items = tells(&rules.discreet, "Without details");
                for (_, _, told) in &mut items {
                    if told == "No" {
                        *told = "All of it".into();
                    }
                }
                items
            }
            On::Add => {
                let offered = self.ways.as_ref().map(Ways::offered).unwrap_or_default();
                offered.into_iter().map(|kind| (Item::Kind(kind.name), kind.label.into(), String::new())).collect()
            }
            On::Way(id) => {
                let Some(way) = self.ways.iter().flat_map(|ways| &ways.ways).find(|way| way.id == *id) else { return Vec::new() };
                let first = if way.confirmed { (Item::Test, "Send a test") } else { (Item::Code, "Type in the code it was sent") };
                [first, (Item::Remove, "Remove it")].into_iter().map(|(item, label)| (item, label.into(), String::new())).collect()
            }
            On::Over | On::Past(_) => Vec::new(),
        }
    }

    fn title(&self, on: &On) -> String {
        match on {
            On::Offline => "Offline".into(),
            On::Rule(at) => FIELDS[*at].label.rsplit_once(' ').map_or("", |(what, _)| what).into(),
            On::Discreet => "Told without details".into(),
            On::Add => "Tell me by".into(),
            On::Way(id) => self.ways.iter().flat_map(|ways| &ways.ways).find(|way| way.id == *id).map(|way| clean(&way.name)).unwrap_or_default(),
            On::Over | On::Past(_) => String::new(),
        }
    }

    /// Whether they may change what this is about: the relay's is its owner's.
    fn can_change(&self, on: &On) -> bool {
        match on {
            On::Rule(_) | On::Over | On::Discreet => self.editable,
            _ => self.mine,
        }
    }

    pub fn key(&mut self, key: KeyCode) -> Key {
        if self.typing.is_some() {
            self.type_in(key);
            return Key::Done;
        }
        if let Some(mut menu) = self.menu.take() {
            let items = self.items(&menu.on);
            if let Some(by) = steps(key) {
                step(&mut menu.at, items.len(), by);
            } else if matches!(key, KeyCode::Enter | KeyCode::Char(' ')) {
                let item = items.get(menu.at.selected().unwrap_or(0)).map(|(item, ..)| item.clone());
                return item.map_or(Key::Done, |item| self.choose(menu, &item));
            } else if matches!(key, KeyCode::Esc | KeyCode::Backspace | KeyCode::Left) {
                return Key::Done;
            }
            self.menu = Some(menu);
            return Key::Done;
        }
        let lines = self.lines();
        if let Some(by) = steps(key) {
            self.at = self.at.saturating_add_signed(by).min(lines.len().saturating_sub(1));
            return Key::Done;
        }
        match key {
            KeyCode::Enter | KeyCode::Char(' ') => {
                let Some(on) = lines.get(self.at).filter(|on| !matches!(on, On::Past(_))) else { return Key::Done };
                if !self.can_change(on) {
                    self.note = Some("You can see it, not change it.".into());
                } else if *on == On::Over {
                    self.draft.rules.iter_mut().for_each(|rules| rules.over ^= true);
                } else {
                    self.menu = Some(Menu { on: on.clone(), at: TableState::default().with_selected(Some(0)) });
                }
            }
            KeyCode::Char('w') => self.save(),
            KeyCode::Esc if self.changed() => self.draft = self.had.clone(),
            _ => return Key::Other,
        }
        Key::Done
    }

    /// The menu stays, unless it was for choosing one thing.
    fn choose(&mut self, menu: Menu, item: &Item) -> Key {
        let on = menu.on.clone();
        if let On::Way(id) = on {
            let ask = match item {
                Item::Code => {
                    self.typing = Some(typing_code(id));
                    return Key::Done;
                }
                Item::Remove => {
                    let title = format!("Remove {}?", self.title(&menu.on));
                    let lines = vec!["Nothing is told by it any more, whichever machine it's about.".into()];
                    return Key::Sure(Panel::Sure { title, lines, change: Change::Way(Ask::Remove(id)) });
                }
                _ => Ask::Test(id),
            };
            self.note = Some("Sending…".into());
            self.asks.push(ask);
            return Key::Done;
        }
        if let Item::Kind(name) = item {
            let Some(kind) = WAY_KINDS.iter().find(|one| one.name == *name) else { return Key::Done };
            self.typing = Some(if kind.example.is_empty() { typing_name(kind, String::new()) } else { typing_address(kind) });
            return Key::Done;
        }
        self.menu = Some(menu);
        let typing = |into, title: &str, hint: String, text: String| Some(Typing { into, title: title.into(), hint, text, why: None });
        if on == On::Discreet {
            if let (Item::Tell(id), Some(rules)) = (item, &mut self.draft.rules) {
                toggle(&mut rules.discreet, id);
            }
        } else if on == On::Offline {
            let Some(rule) = &mut self.draft.offline else { return Key::Done };
            match item {
                Item::Enabled => rule.enabled ^= true,
                Item::Back => rule.over ^= true,
                Item::Tell(id) => toggle(&mut rule.tell, id),
                _ => {
                    let text = ((rule.seconds + 30) / 60).to_string();
                    self.typing = typing(Into::Time, "Offline for how many minutes", format!("From 1 to {MOST_MINUTES}."), text);
                }
            }
        } else if let Some(field) = self.rule(&on).map(|(_, field)| field)
            && let Some(rule) = self.rule_mut(&on)
        {
            match item {
                Item::Enabled => rule.enabled ^= true,
                Item::Tell(id) => toggle(&mut rule.tell, id),
                Item::Limit => {
                    let (hint, text) = (format!("From {} to {}{}.", field.min, field.max, field.unit), rule.limit.to_string());
                    self.typing = typing(Into::Limit, field.label, hint, text);
                }
                _ => {
                    let text = rule.seconds.to_string();
                    self.typing = typing(Into::Time, "For how many seconds", format!("From 1 to {MOST_SECONDS}."), text);
                }
            }
        }
        Key::Done
    }

    fn type_in(&mut self, key: KeyCode) {
        let Some(typing) = &mut self.typing else { return };
        match key {
            KeyCode::Esc => self.typing = None,
            KeyCode::Char(one) => typing.text.push(one),
            KeyCode::Backspace => drop(typing.text.pop()),
            KeyCode::Enter => {
                let (into, text) = (typing.into.clone(), typing.text.trim().to_owned());
                match self.typed(into, text) {
                    Ok(next) => self.typing = next,
                    Err(why) => self.typing.iter_mut().for_each(|typing| typing.why = Some(why.clone())),
                }
            }
            _ => {}
        }
    }

    /// Takes it, and what's to be typed next.
    fn typed(&mut self, into: Into, text: String) -> Result<Option<Typing>, String> {
        let on = self.menu.as_ref().map(|menu| menu.on.clone());
        match into {
            Into::Limit => {
                let Some((_, field)) = on.as_ref().and_then(|on| self.rule(on)) else { return Ok(None) };
                let wrong = || format!("A number from {} to {}.", field.min, field.max);
                let limit = text.parse::<f64>().ok().filter(|limit| (field.min..=field.max).contains(limit)).ok_or_else(wrong)?;
                if let Some(rule) = on.as_ref().and_then(|on| self.rule_mut(on)) {
                    rule.limit = limit;
                }
            }
            Into::Time => {
                let most = if on == Some(On::Offline) { MOST_MINUTES } else { MOST_SECONDS };
                let wrong = || format!("A whole number from 1 to {most}.");
                let time = text.parse::<u32>().ok().filter(|time| (1..=most).contains(time)).ok_or_else(wrong)?;
                if let (Some(On::Offline), Some(rule)) = (&on, &mut self.draft.offline) {
                    rule.seconds = time * 60;
                } else if let Some(rule) = on.as_ref().and_then(|on| self.rule_mut(on)) {
                    rule.seconds = time;
                }
            }
            Into::Address(_) if text.is_empty() => return Err("It needs one.".into()),
            Into::Address(kind) => return Ok(Some(typing_name(kind, text))),
            Into::Name(kind, address) => {
                let name = if text.is_empty() { kind.label.to_owned() } else { text };
                self.note = Some("Adding it…".into());
                self.asks.push(Ask::Add { kind: kind.name, name, address });
            }
            Into::Code(_) if text.is_empty() => return Err("It's in the message it was sent.".into()),
            Into::Code(id) => {
                self.note = Some("Checking the code…".into());
                self.asks.push(Ask::Confirm { id, code: text });
            }
        }
        Ok(None)
    }

    fn save(&mut self) {
        if !self.changed() || self.saving.is_some() {
            return;
        }
        // The machine refuses more than a few ways, and can't know which are
        // still there.
        if let Some(ways) = &self.ways {
            self.draft.offline.iter_mut().for_each(|rule| ways.known(&mut rule.tell));
            if let Some(rules) = &mut self.draft.rules {
                rules.all_mut().into_iter().for_each(|rule| ways.known(&mut rule.tell));
                ways.known(&mut rules.discreet);
            }
        }
        if let Some(rules) = self.draft.rules.clone().filter(|_| self.draft.rules != self.had.rules) {
            if self.ready {
                self.says.push((op::SET_ALERTS, json!({ "rules": rules })));
                self.saving = Some((Instant::now(), rules));
            } else {
                self.note = Some("The machine isn't connected right now, so it can't be told.".into());
            }
        }
        if let Some(offline) = self.draft.offline.clone().filter(|_| self.draft.offline != self.had.offline) {
            self.asks.push(Ask::Offline(offline));
        }
    }

    /// What there is to know of a line, and what to heed.
    fn about(&self, on: &On) -> (String, Option<String>) {
        let silent = |enabled: bool, told: &[String]| {
            let nobody = self.mine && self.ways.is_some() && enabled && !told.iter().any(|id| self.name_of(id).is_some());
            let none = self.ways.as_ref().is_some_and(|ways| ways.usable().next().is_none());
            nobody.then(|| if none { "Nobody is told: first add a way to tell you, below." } else { "Nobody is told: open it to choose who." }.to_owned())
        };
        match on {
            On::Offline => {
                let heed = self.draft.offline.as_ref().and_then(|rule| silent(rule.enabled, &rule.tell));
                ("The relay notices this one, so it can be changed while the machine is off.".into(), heed)
            }
            On::Rule(_) => {
                let heed = self.rule(on).and_then(|(rule, _)| silent(rule.enabled, &rule.tell));
                ("The machine checks this by itself, whether or not anyone is connected.".into(), heed)
            }
            On::Over => ("Whether those who were told hear it once it's over.".into(), None),
            On::Discreet => ("These only hear that the machine needs attention, not why.".into(), None),
            On::Add => ("What's sent is read by this relay and by the service that carries it. A phone adds itself, in Hawk's app.".into(), None),
            On::Way(id) => {
                let way = self.ways.iter().flat_map(|ways| &ways.ways).find(|way| way.id == *id);
                let heed = way.and_then(|way| way.last_error.as_deref()).map(|why| format!("The last alert didn't get through: {}", clean(why)));
                ("For every machine of yours that's told to use it.".into(), heed)
            }
            On::Past(message) => (message.clone(), None),
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, now: i64) {
        if let Some(typing) = &self.typing {
            let typed = Line::from(vec![Span::styled("> ", KEY), Span::raw(clean(&typing.text)), Span::raw("_")]);
            let mut lines = vec![Line::styled(typing.title.as_str(), BOLD), Line::styled(typing.hint.as_str(), DIM), Line::raw(""), typed];
            lines.extend(typing.why.iter().flat_map(|why| [Line::raw(""), Line::styled(why.as_str(), WARN)]));
            return frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
        }
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(3)]).areas(area);
        // What it was about may be gone.
        if self.menu.as_ref().is_some_and(|menu| self.items(&menu.on).is_empty()) {
            self.menu = None;
        }
        if let Some(menu) = &self.menu {
            let items = self.items(&menu.on);
            let chosen = menu.at.selected().unwrap_or(0).min(items.len() - 1);
            let about = match &items[chosen].0 {
                Item::Kind(name) => WAY_KINDS.iter().find(|one| one.name == *name).map_or("", |one| one.hint).to_owned(),
                _ => self.about(&menu.on).0,
            };
            let mut rows = vec![(false, Row::new([Line::styled(self.title(&menu.on), BOLD)]))];
            rows.extend(items.into_iter().map(|(_, label, value)| (true, Row::new([format!("  {label}"), value]))));
            draw_titled(frame, list, rows, &[Constraint::Fill(1), Constraint::Fill(1)], chosen, &mut TableState::default());
            return frame.render_widget(Paragraph::new(about).style(DIM).wrap(Wrap { trim: true }), below);
        }
        if let Some(why) = &self.unread {
            let text = format!("The relay can't be asked who's told: {why}");
            return frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
        }
        let all = self.rows(now);
        let lines: Vec<&On> = all.iter().filter_map(|(on, _)| on.as_ref()).collect();
        self.at = self.at.min(lines.len().saturating_sub(1));
        let (about, heed) = lines.get(self.at).map(|on| self.about(on)).unwrap_or_default();
        let rows = all.iter().map(|(on, [label, value, told, mark])| {
            let style = match on {
                None if !label.starts_with(' ') => BOLD,
                None => DIM,
                Some(_) => Style::new(),
            };
            let cells = [Line::raw(label.clone()), Line::raw(value.clone()), Line::raw(told.clone()), Line::styled(mark.clone(), WARN)];
            (on.is_some(), Row::new(cells).style(style))
        });
        let widths = [Constraint::Fill(5), Constraint::Fill(4), Constraint::Fill(4), Constraint::Length(8)];
        draw_titled(frame, list, rows.collect(), &widths, self.at, &mut self.lines);
        let missing = self.had.rules.is_none().then(|| Line::raw(self.no_rules()));
        let notes: Vec<Line> = [missing, Some(Line::raw(about)), heed.map(|heed| Line::styled(heed, WARN))].into_iter().flatten().collect();
        frame.render_widget(Paragraph::new(notes).style(DIM).wrap(Wrap { trim: true }), below);
    }

    /// The keys while they're all its own, or what it adds to the page's.
    pub fn hints(&self) -> Result<Line<'static>, Vec<(&'static str, &'static str)>> {
        if self.typing.is_some() {
            return Ok(hints(&[("Enter", "done"), ("Esc", "cancel")]));
        }
        if self.menu.is_some() {
            return Ok(hints(&[("Enter", "change"), ("Esc", "back")]));
        }
        if self.changed() {
            return Ok(hints(&[("← →", "pages"), ("Enter", "change"), ("w", "save"), ("Esc", "drop changes")]));
        }
        Err(if self.mine || self.editable { vec![("Enter", "change")] } else { Vec::new() })
    }
}

fn typing_address(kind: &'static WayKind) -> Typing {
    let title = if kind.name == "sms" { "Its number" } else { "Its address" };
    let hint = format!("{} Like {}", kind.hint, kind.example);
    Typing { into: Into::Address(kind), title: title.into(), hint, text: String::new(), why: None }
}

fn typing_name(kind: &'static WayKind, address: String) -> Typing {
    let hint = "What you call it, to choose it by.".into();
    Typing { into: Into::Name(kind, address), title: "Its name".into(), hint, text: kind.label.into(), why: None }
}

fn typing_code(id: String) -> Typing {
    let hint = "Six digits, sent to that number.".into();
    Typing { into: Into::Code(id), title: "The code it was sent".into(), hint, text: String::new(), why: None }
}

#[cfg(test)]
pub mod tests {
    use hawk_client::fleet::Permissions;

    use super::*;
    use crate::machines::tests::machine;

    pub fn rules() -> Value {
        let rule = |enabled: bool, limit: f64, seconds: u32, tell: &[&str]| json!({ "enabled": enabled, "limit": limit, "seconds": seconds, "tell": tell });
        json!({
            "cpu": rule(true, 90.0, 60, &["w1", "gone"]), "memory": rule(false, 90.0, 10, &[]), "disk": rule(true, 10.0, 0, &[]),
            "temperature": rule(false, 90.0, 10, &[]), "discreet": [], "over": true,
        })
    }

    pub fn told(rules: &Value) -> Message {
        let log = json!([{ "t": 8_000_000, "kind": "cpu", "fired": true, "message": "CPU over 90% (now 97%)" }]);
        Message { op: op::ALERTS_NOW, header: json!({}), data: json!({ "rules": rules, "log": log, "active": ["cpu"] }).to_string().into_bytes() }
    }

    pub fn looked() -> Answer {
        let way = |id: &str, kind: &str, name: &str, host: Option<&str>, confirmed: bool| {
            json!({ "id": id, "kind": kind, "name": name, "host": host, "confirmed": confirmed, "lastAt": null, "lastError": null })
        };
        let ways = json!({
            "ways": [way("w1", "app", "My phone", None, true), way("w2", "ntfy", "ntfy", Some("ntfy.sh"), true), way("w3", "sms", "Text", Some("…78"), false)],
            "email": false, "sms": true, "app": true, "private": false,
        });
        let offline = json!({ "enabled": true, "seconds": 300, "tell": ["w1"], "over": true });
        Answer {
            ask: Ask::Look,
            ways: Some(serde_json::from_value(ways).unwrap()),
            offline: Some(serde_json::from_value(offline).unwrap()),
            no: None,
            code: false,
        }
    }

    impl Answer {
        pub fn wants_code(ask: Ask) -> Self {
            Self { code: true, ..done(ask, Some("a code")) }
        }
    }

    fn owned() -> Alerts {
        let mut pc = machine("PC", true);
        pc.owner = true;
        pc.permissions = Permissions::read("alerts.see,alerts.change").unwrap();
        let mut alerts = Alerts::default();
        alerts.of(&pc);
        alerts.start(true);
        assert_eq!(alerts.asks(true), [Ask::Look]);
        assert!(alerts.asks(true).is_empty());
        assert_eq!(alerts.says(true, Instant::now()), [(op::ALERTS, json!({}))]);
        assert!(alerts.says(true, Instant::now()).is_empty());
        alerts.answered(looked());
        assert!(alerts.hear(&told(&rules())));
        alerts
    }

    fn press(alerts: &mut Alerts, keys: &str) {
        for key in keys.chars() {
            alerts.key(match key {
                '\n' => KeyCode::Enter,
                '\x1b' => KeyCode::Esc,
                '\x08' => KeyCode::Backspace,
                key => KeyCode::Char(key),
            });
        }
    }

    fn row(alerts: &Alerts, label: &str) -> String {
        alerts.rows(8_200).into_iter().find(|(_, cells)| cells[0].trim() == label).map(|(_, cells)| cells.join("|")).unwrap()
    }

    fn done(ask: Ask, no: Option<&str>) -> Answer {
        Answer { ask, ways: None, offline: None, no: no.map(str::to_owned), code: false }
    }

    #[test]
    fn whats_told_and_to_whom() {
        let mut alerts = owned();
        assert_eq!(row(&alerts, "Offline for"), "  Offline for|5 min|My phone|");
        assert_eq!(row(&alerts, "CPU over"), "  CPU over|90% for 60 s|My phone|");
        assert_eq!(row(&alerts, "Memory over"), "  Memory over|Off||");
        assert_eq!(row(&alerts, "A drive's free space under"), "  A drive's free space under|10%|nobody yet|");
        assert_eq!(row(&alerts, "Text"), "  Text|Text message, …78|waits for its code|");
        assert_eq!(row(&alerts, "CPU over 90% (now 97%)"), "  CPU over 90% (now 97%)|3 min ago||");
        assert!(alerts.about(&On::Rule(2)).1.unwrap().contains("choose who"));
        assert!(alerts.about(&On::Rule(0)).1.is_none());

        // Memory over 85% for 10 s, by ntfy.
        press(&mut alerts, "jj\n\n");
        press(&mut alerts, "j\n\x08\x08x\n");
        assert!(alerts.typing.as_ref().unwrap().why.as_ref().unwrap().contains("from 1 to 100"));
        press(&mut alerts, "\x0885\n");
        press(&mut alerts, "jjj\n\x1b");
        assert_eq!(row(&alerts, "Memory over"), "  Memory over|85% for 10 s|ntfy|changed");
        // And offline for 10 minutes, which is the relay's.
        press(&mut alerts, "g\nj\n\x0810\n\x1b");
        press(&mut alerts, "w");
        let says = alerts.says(false, Instant::now());
        let [(op::SET_ALERTS, sent)] = &says[..] else { panic!("{says:?}") };
        // Without the way that's gone.
        assert_eq!((&sent["rules"]["cpu"]["tell"], &sent["rules"]["memory"]["limit"]), (&json!(["w1"]), &json!(85.0)));
        let asks = alerts.asks(false);
        let [Ask::Offline(offline)] = &asks[..] else { panic!("{asks:?}") };
        assert_eq!(offline.seconds, 600);
        assert!(alerts.answered(done(asks[0].clone(), None)).is_none());
        // Half of it isn't all of it.
        assert_eq!(alerts.note, None);
        assert!(alerts.hear(&told(&sent["rules"])));
        assert_eq!(alerts.note.as_deref(), Some("Saved."));
        assert!(!alerts.changed());
    }

    #[test]
    fn whats_changed_here_outlasts_what_the_machine_says() {
        let mut alerts = owned();
        press(&mut alerts, "j\n\n\x1b");
        assert_eq!(row(&alerts, "CPU over"), "  CPU over|Off||changed");
        alerts.hear(&told(&rules()));
        assert!(alerts.changed());
        press(&mut alerts, "w");
        assert_eq!(alerts.says(false, Instant::now()).len(), 1);
        let no = Message { op: op::ERROR, header: json!({ "message": "these alerts make no sense" }), data: Vec::new() };
        assert!(alerts.hear(&no));
        assert!(alerts.note.take().unwrap().contains("make no sense") && alerts.changed());
        // One that's about something else.
        assert!(!alerts.hear(&no));
        press(&mut alerts, "w");
        alerts.says(false, Instant::now() + PATIENCE);
        assert!(alerts.note.take().unwrap().contains("didn't answer"));
        press(&mut alerts, "w");
        assert!(alerts.stop());
        press(&mut alerts, "w");
        assert!(alerts.note.take().unwrap().contains("isn't connected"));
        press(&mut alerts, "\x1b");
        assert!(!alerts.changed());
        assert!(matches!(alerts.key(KeyCode::Esc), Key::Other));
    }

    #[test]
    fn a_way_is_added_tested_and_removed() {
        let mut alerts = owned();
        let at = alerts.lines().iter().position(|on| *on == On::Add).unwrap();
        alerts.at = at;
        press(&mut alerts, "\n");
        // Not by email, which this relay doesn't send.
        assert_eq!(alerts.items(&On::Add)[0].1, "ntfy");
        press(&mut alerts, "\n\n");
        assert!(alerts.typing.as_ref().unwrap().why.is_some());
        press(&mut alerts, "ntfy.sh/x\n!\n");
        let add = Ask::Add { kind: "ntfy", name: "ntfy!".into(), address: "ntfy.sh/x".into() };
        assert_eq!(alerts.asks(false), std::slice::from_ref(&add));
        // What's wrong with it is said where it can be corrected, and a code is the page's to ask for.
        alerts.answered(done(add.clone(), Some("write the whole address")));
        assert_eq!(alerts.typing.as_ref().unwrap().text, "ntfy.sh/x");
        press(&mut alerts, "\x1b");
        assert_eq!(alerts.answered(Answer::wants_code(add.clone())), Some(add));

        // A number waits for its code.
        alerts.answered(Answer { ask: Ask::Add { kind: "sms", name: "Text".into(), address: "+33".into() }, ..looked() });
        press(&mut alerts, "123456\n");
        assert_eq!(alerts.asks(false), [Ask::Confirm { id: "w3".into(), code: "123456".into() }]);

        alerts.at = at - 2;
        press(&mut alerts, "\n\n");
        assert_eq!(alerts.asks(false), [Ask::Test("w2".into())]);
        press(&mut alerts, "\nj");
        let Key::Sure(Panel::Sure { title, change, .. }) = alerts.key(KeyCode::Enter) else { panic!("it doesn't ask") };
        assert_eq!((title.as_str(), change), ("Remove ntfy?", Change::Way(Ask::Remove("w2".into()))));
    }

    #[test]
    fn each_of_its_screens_fits_anywhere() {
        use ratatui::{Terminal, backend::TestBackend};
        for keys in ["", "\n", "jj\n", "jjjjjj\n", "jjjjjjj\n", "jjjjjjjjj\n", "jjjjjjjjjj\n", "jjjjjjjjjj\n\n", "G"] {
            let mut alerts = owned();
            press(&mut alerts, keys);
            for (width, height) in [(1, 1), (10, 3), (40, 8), (250, 70)] {
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal.draw(|frame| alerts.draw(frame, frame.area(), 8_200)).unwrap();
            }
        }
    }

    #[test]
    fn somebody_elses_machine() {
        let mut pc = machine("PC", true);
        pc.owner = false;
        pc.permissions = Permissions::read("alerts.see").unwrap();
        assert!(there(&pc));
        let mut alerts = Alerts::default();
        alerts.of(&pc);
        assert!(alerts.asks(true).is_empty());
        alerts.start(true);
        alerts.hear(&told(&rules()));
        // Whose ways those are is the owner's business.
        assert_eq!(row(&alerts, "CPU over"), "  CPU over|90% for 60 s||");
        press(&mut alerts, "\n");
        assert!(alerts.note.take().unwrap().contains("not change it") && !alerts.changed());
        pc.permissions = Permissions::read("alerts.see,alerts.change").unwrap();
        alerts.of(&pc);
        press(&mut alerts, "\n\n\x1b");
        assert!(alerts.changed());
        pc.permissions = Permissions::default();
        assert!(!there(&pc));
    }
}
