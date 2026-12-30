//! `hawk-setup install relay` without options: asks for the address, the
//! certificate, mail and updates on one screen, and on a new relay what it's
//! for, its settings and the company. It checks each answer against this
//! server, and then runs the same [`relay::install`] as the options do.
//!
//! [`Wizard`] holds the answers and decides what a key does, without
//! touching a terminal; [`run`] is the loop around it. Checks look things up
//! (DNS, ports, files), so they run on a thread of their own. The install
//! itself runs with the screen gone, printing as usual: the pin and the
//! admin's link have to stay readable afterwards.

use std::io::IsTerminal;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

use ratatui::Frame;
use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{Clear, ClearType};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding, Paragraph, Wrap};

use crate::company::{FIRST_ADMIN, First, NAME, SITES};
use crate::probe::RelayAddress;
use crate::proxy;
use crate::relay_settings::{self, ALL, Kind, Part, Setting, Start, Values};
use crate::relay::{self, Current, DnsFile, Firewall, Frontend, InstallOptions, Mail, NameCheck, Tls};
use crate::release::Overrides;
use crate::report::Report;

/// What the command line already answered.
pub struct Given {
    pub port: Option<u16>,
    pub tls: Option<Certificate>,
    pub email: Option<String>,
    /// The file with the keys to the domain's DNS.
    pub dns: Option<PathBuf>,
    pub cert: Option<PathBuf>,
    pub key: Option<PathBuf>,
    pub pages: Option<Frontend>,
    pub mail: Option<Mail>,
    pub policy: Option<String>,
    pub start: Option<Start>,
    /// Settings of the relay's.
    pub settings: Values,
    pub first: Option<First>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Certificate {
    Keep,
    LetsEncrypt,
    /// Let's Encrypt too, checking the name in the domain's DNS.
    Dns,
    SelfSigned,
    Own,
    /// A proxy on this server has it.
    Proxy,
}

/// Who hosts the domain's DNS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    /// As the installed relay has it.
    Keep,
    Ovh,
    Cloudflare,
    /// Any other, in a file they wrote.
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// On a new relay only, as its settings.
    Start,
    Address,
    Certificate,
    Pages,
    Mail,
    Updates,
    Settings,
    /// A company's name and sites, and who runs the relay first.
    Company,
    Review,
}

impl Step {
    const ALL: [Self; 9] = [
        Self::Start,
        Self::Address,
        Self::Certificate,
        Self::Pages,
        Self::Mail,
        Self::Updates,
        Self::Settings,
        Self::Company,
        Self::Review,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|step| *step == self).unwrap_or(0)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Start => "What it's for",
            Self::Address => "Address",
            Self::Certificate => "Certificate",
            Self::Pages => "Web pages",
            Self::Mail => "Mail",
            Self::Updates => "Updates",
            Self::Settings => "Settings",
            Self::Company => "Company",
            Self::Review => "Review and install",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Address,
    Port,
    Email,
    OvhEndpoint,
    OvhKey,
    OvhSecret,
    OvhConsumer,
    CloudflareToken,
    DnsFile,
    Cert,
    Key,
    SmtpUrl,
    MailFrom,
    Company,
    Sites,
    FirstAdmin,
}

impl Field {
    const COUNT: usize = 16;

    fn label(self) -> &'static str {
        match self {
            Self::Address => "Address",
            Self::Port => "Port to listen on",
            Self::Email => "Email",
            Self::OvhEndpoint => "API",
            Self::OvhKey => "Application key",
            Self::OvhSecret => "Application secret",
            Self::OvhConsumer => "Consumer key",
            Self::CloudflareToken => "API token",
            Self::DnsFile => "Settings file",
            Self::Cert => "Certificate file",
            Self::Key => "Key file",
            Self::SmtpUrl => "Mail server",
            Self::MailFrom => "Sent from",
            Self::Company => "Company",
            Self::Sites => "Sites",
            Self::FirstAdmin => "First account for",
        }
    }

    /// Shown while it's empty.
    fn example(self) -> &'static str {
        match self {
            Self::Address => "relay.example.com",
            Self::Port => "optional",
            Self::Email => "optional, for Let's Encrypt to reach you",
            Self::OvhEndpoint => "ovh-eu, ovh-ca or ovh-us",
            Self::OvhKey => "from eu.api.ovh.com/createToken",
            Self::OvhSecret | Self::OvhConsumer => "from the same page",
            Self::CloudflareToken => "with the right to edit the zone's DNS",
            Self::DnsFile => "/path/to/dns.toml, see the docs on certificates",
            Self::Cert => "/path/to/fullchain.pem",
            Self::Key => "/path/to/privkey.pem",
            Self::SmtpUrl => "smtp://user:password@smtp.example.com:587?tls=required",
            Self::MailFrom => "Hawk <hawk@example.com>",
            Self::Company => "Example Ltd. Empty: made later, in the dashboard",
            Self::Sites => "Paris, Lyon. Or none",
            Self::FirstAdmin => "kim@example.com. Empty: whoever has the link",
        }
    }
}

impl Field {
    /// Shown only while it's being typed.
    fn is_secret(self) -> bool {
        matches!(self, Self::OvhKey | Self::OvhSecret | Self::OvhConsumer | Self::CloudflareToken)
    }
}

/// What's typed in a field, and where the cursor is, in characters.
#[derive(Debug, Clone, Default)]
struct Text {
    typed: Vec<char>,
    cursor: usize,
}

impl Text {
    fn new(text: &str) -> Self {
        let typed: Vec<char> = text.chars().collect();
        Self { cursor: typed.len(), typed }
    }

    fn value(&self) -> String {
        self.typed.iter().collect::<String>().trim().to_owned()
    }

    fn key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char(character) => {
                self.typed.insert(self.cursor, character);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.typed.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < self.typed.len() => drop(self.typed.remove(self.cursor)),
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.typed.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.typed.len(),
            _ => {}
        }
    }
}

/// One line of a step that the arrows stop at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Start(Start),
    /// Whether to go through the settings, or keep them all.
    Look(bool),
    /// One of the relay's, by its place in [`ALL`].
    Setting(usize),
    Certificate(Certificate),
    Provider(Provider),
    Pages(Frontend),
    Mail(bool),
    Updates(&'static str),
    Field(Field),
}

const PAGES: [Frontend; 4] = [Frontend::DASHBOARD, Frontend::WEBSITE, Frontend::BOTH, Frontend::NONE];
const UPDATES: [&str; 3] = ["notify", "auto", "off"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Ok,
    /// May be right all the same: a second Enter goes on.
    Warn,
    /// The install would fail.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Check {
    verdict: Verdict,
    /// It's that another program, likely a proxy, has the address's port.
    fronted: bool,
    text: String,
}

impl Check {
    fn ok(text: impl Into<String>) -> Self {
        Self { verdict: Verdict::Ok, fronted: false, text: text.into() }
    }
    fn warn(text: impl Into<String>) -> Self {
        Self { verdict: Verdict::Warn, fronted: false, text: text.into() }
    }
    fn stop(text: impl Into<String>) -> Self {
        Self { verdict: Verdict::Stop, fronted: false, text: text.into() }
    }
}

/// The answers, as the checks and the install take them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answers {
    address: RelayAddress,
    /// The port typed, if any.
    port: Option<u16>,
    certificate: Certificate,
    email: String,
    /// With [`Certificate::Dns`].
    dns: DnsFile,
    cert: PathBuf,
    key: PathBuf,
    pages: Frontend,
    mail: Option<(String, String)>,
    updates: &'static str,
    /// What the relay's settings start as; none on one that's there.
    settings: Option<Values>,
    /// None if it wasn't asked.
    first: Option<First>,
}

impl Answers {
    fn listen_port(&self) -> u16 {
        listen_port(&self.address, self.port, self.certificate)
    }
}

fn listen_port(address: &RelayAddress, typed: Option<u16>, certificate: Certificate) -> u16 {
    typed.unwrap_or(if certificate == Certificate::Proxy { relay::PROXIED_PORT } else { address.port })
}

/// What [`run`] has to do after a key.
#[derive(Debug, PartialEq, Eq)]
enum Effect {
    None,
    Quit,
    Check(Step, Box<Answers>),
    Install(Box<Answers>),
}

struct Wizard {
    step: Step,
    /// The chosen line of the step, in its [`Wizard::items`].
    focus: usize,
    fields: [Text; Field::COUNT],
    certificate: Certificate,
    provider: Provider,
    pages: Frontend,
    mail: bool,
    updates: &'static str,
    /// Asked what it's for, and how it's set: a new relay.
    asks_settings: bool,
    start: Start,
    /// Told about the company as an option: it's asked whatever the start is.
    has_company: bool,
    /// What's typed or chosen for each setting; none for those still to answer.
    settings: Vec<Option<Text>>,
    /// From the command line: they count whatever the relay is for.
    given: Values,
    look: bool,
    /// Of the settings: which part, from 1. 0 shows what was filled in.
    page: usize,
    /// There are DNS settings to keep.
    has_dns: bool,
    /// An installed relay's release: this is a reinstall.
    installed: Option<String>,
    /// There's a certificate to keep.
    has_certificate: bool,
    firewall: Option<&'static str>,
    /// How to get the certificate was settled before, or suggested once:
    /// what's found on the server no longer changes it.
    settled: bool,
    /// What the checks said about each step, last time.
    checks: [Vec<Check>; Step::ALL.len()],
    checking: bool,
    /// The warnings on screen were seen: Enter goes on.
    warned: bool,
    quitting: bool,
}

impl Wizard {
    fn new(given: Given, current: &Current, has_certificate: bool, firewall: Option<&'static str>) -> Self {
        let settled = given.tls.is_some() || current.is_proxied() || current.is_automatic();
        let certificate = given.tls.unwrap_or(match has_certificate {
            _ if current.is_proxied() => Certificate::Proxy,
            _ if current.uses_dns() => Certificate::Dns,
            _ if current.is_automatic() => Certificate::LetsEncrypt,
            true => Certificate::Keep,
            false => Certificate::LetsEncrypt,
        });
        // One that's there keeps its settings, unless told as an option.
        let asks_settings = !current.has_data || given.start.is_some() || !given.settings.is_empty();
        let mut wizard = Self {
            step: if asks_settings { Step::Start } else { Step::Address },
            focus: 0,
            fields: Default::default(),
            certificate,
            provider: match given.dns {
                Some(_) => Provider::File,
                None if current.uses_dns() => Provider::Keep,
                None => Provider::Ovh,
            },
            has_dns: current.uses_dns(),
            pages: given.pages.unwrap_or_else(|| Frontend::of(current)),
            mail: false,
            updates: UPDATES[0],
            asks_settings,
            start: given.start.unwrap_or(Start::Private),
            has_company: given.first.is_some(),
            settings: Vec::new(),
            given: match given.start {
                None if given.settings.is_empty() => current.chosen(),
                _ => given.settings,
            },
            look: false,
            page: 0,
            installed: current.version.clone(),
            // Its own isn't files that could be kept.
            has_certificate: has_certificate && !current.is_automatic(),
            firewall,
            settled,
            checks: Default::default(),
            checking: false,
            warned: false,
            quitting: false,
        };
        let address = current.setting("PUBLIC_URL").and_then(|url| RelayAddress::parse(url).ok());
        if let Some(address) = &address {
            wizard.set(Field::Address, &address.display());
        }
        // Only when it isn't what it'd be anyway.
        let usual = if current.is_proxied() { Some(relay::PROXIED_PORT) } else { address.as_ref().map(|it| it.port) };
        if let Some(port) = given.port.or(current.port().filter(|port| Some(*port) != usual)) {
            wizard.set(Field::Port, &port.to_string());
        }
        let email = given.email.or_else(|| current.setting("HAWK_ACME_EMAIL").map(str::to_owned));
        wizard.set(Field::Email, &email.unwrap_or_default());
        let path = |path: Option<PathBuf>| path.map(|path| path.display().to_string()).unwrap_or_default();
        wizard.set(Field::OvhEndpoint, "ovh-eu");
        wizard.set(Field::DnsFile, &path(given.dns));
        wizard.set(Field::Cert, &path(given.cert));
        wizard.set(Field::Key, &path(given.key));
        let mail = match given.mail {
            Some(Mail::Server { url, from }) => Some((url, from)),
            _ => current
                .setting("HAWK_SMTP_URL")
                .zip(current.setting("HAWK_MAIL_FROM"))
                .map(|(url, from)| (url.to_owned(), from.to_owned())),
        };
        if let Some((url, from)) = mail {
            wizard.mail = true;
            wizard.set(Field::SmtpUrl, &url);
            wizard.set(Field::MailFrom, &from);
        }
        let first = given.first.map(|first| first.variables());
        for (name, field) in [(NAME, Field::Company), (SITES, Field::Sites), (FIRST_ADMIN, Field::FirstAdmin)] {
            let value = match &first {
                Some(first) => first.iter().find(|(one, _)| *one == name).map(|(_, value)| value.as_str()),
                None => current.setting(name),
            };
            wizard.set(field, value.unwrap_or_default());
        }
        let policy = given.policy.or_else(|| current.policy.clone());
        if let Some(known) = UPDATES.into_iter().find(|known| Some(*known) == policy.as_deref()) {
            wizard.updates = known;
        }
        wizard.fill();
        wizard.go(wizard.step);
        wizard
    }

    /// The steps there are: a relay that's there keeps its settings.
    fn steps(&self) -> Vec<Step> {
        let asked = |step: &Step| match step {
            Step::Start | Step::Settings => self.asks_settings,
            Step::Company => self.asks_company(),
            _ => true,
        };
        Step::ALL.into_iter().filter(asked).collect()
    }

    /// Whoever starts from nothing is asked for it all.
    fn asks_company(&self) -> bool {
        self.has_company || self.asks_settings && matches!(self.start, Start::Managed | Start::Custom)
    }

    fn first(&self) -> Result<First, String> {
        First::read(&self.value(Field::Company), &self.value(Field::Sites), &self.value(Field::FirstAdmin))
    }

    /// Every setting as the chosen start has it.
    fn fill(&mut self) {
        let filled = ALL.iter().map(|setting| {
            let given = self.given.get(&setting.id).map(String::as_str);
            given.or(setting.at(self.start)).map(Text::new)
        });
        self.settings = filled.collect();
    }

    fn setting(&self, at: usize) -> Option<String> {
        self.settings[at].as_ref().map(Text::value)
    }

    /// Those somebody made something else than the start has.
    fn differs(&self, at: usize) -> bool {
        let value = self.setting(at).and_then(|value| ALL[at].kind.read(&value).ok());
        ALL[at].at(self.start).is_some_and(|start| value.as_deref() != Some(start))
    }

    fn first_page(&self) -> usize {
        usize::from(self.start == Start::Custom)
    }

    /// A key on a setting; false if it's not for it.
    fn setting_key(&mut self, at: usize, code: KeyCode) -> bool {
        let values: Vec<&str> = match &ALL[at].kind {
            Kind::Switch => vec![relay_settings::OFF, relay_settings::ON],
            Kind::Choice { options } => options.iter().map(|(value, _)| value.as_str()).collect(),
            Kind::Number { .. } | Kind::Networks => {
                let typed = matches!(code, KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete);
                let moved = matches!(code, KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End);
                if typed || moved && self.settings[at].is_some() {
                    self.settings[at].get_or_insert_default().key(code);
                }
                return typed || moved;
            }
        };
        let now = self.setting(at).and_then(|value| values.iter().position(|one| *one == value));
        let next = match (code, now) {
            (KeyCode::Left, None) => values.len() - 1,
            (KeyCode::Left, Some(now)) => (now + values.len() - 1) % values.len(),
            (KeyCode::Right | KeyCode::Char(' '), now) => now.map_or(0, |now| (now + 1) % values.len()),
            _ => return false,
        };
        self.settings[at] = Some(Text::new(values[next]));
        true
    }

    /// Enter among the settings: to the next that needs something, or the
    /// next part, or past them.
    fn enter_settings(&mut self, items: &[Item]) {
        if self.page == 0 && !self.look {
            return self.advance();
        }
        // Nothing typed is an answer too: no network.
        if let Some(Item::Setting(at)) = items.get(self.focus)
            && matches!(ALL[*at].kind, Kind::Networks)
        {
            self.settings[*at].get_or_insert_default();
        }
        let wrong = |item: &Item| {
            let Item::Setting(at) = item else { return None };
            let setting = &ALL[*at];
            match self.setting(*at) {
                Some(value) => setting.kind.read(&value).err().map(|error| format!("{}: {error}", setting.label)),
                None => Some(match setting.kind {
                    Kind::Number { .. } => format!("{}: type a number", setting.label),
                    Kind::Networks => format!("{}: type them, or Enter for none", setting.label),
                    Kind::Switch | Kind::Choice { .. } => format!("{}: choose with ← and →", setting.label),
                }),
            }
        };
        if let Some((focus, error)) = items.iter().enumerate().find_map(|(at, item)| Some((at, wrong(item)?))) {
            // Getting to one that has no answer yet isn't a mistake.
            if focus == self.focus {
                self.checks[Step::Settings.index()] = vec![Check::stop(error)];
            }
            self.focus = focus;
        } else if self.page < Part::ALL.len() {
            self.page += 1;
            self.focus = 0;
        } else {
            self.advance();
        }
    }

    fn set(&mut self, field: Field, text: &str) {
        self.fields[field as usize] = Text::new(text);
    }

    fn value(&self, field: Field) -> String {
        self.fields[field as usize].value()
    }

    // ---- what a step has -------------------------------------------------

    /// A choice's own fields come right under it, only while it's chosen.
    fn items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        match self.step {
            Step::Start => items.extend(Start::ALL.map(Item::Start)),
            Step::Settings if self.page == 0 => items.extend([Item::Look(false), Item::Look(true)]),
            Step::Settings => {
                let part = Part::ALL[self.page - 1];
                let of_it = ALL.iter().enumerate().filter(|(_, setting)| setting.part == part);
                items.extend(of_it.map(|(at, _)| Item::Setting(at)));
            }
            Step::Address => items.extend([Item::Field(Field::Address), Item::Field(Field::Port)]),
            Step::Certificate => {
                let choices = [
                    Certificate::Keep,
                    Certificate::LetsEncrypt,
                    Certificate::Dns,
                    Certificate::Proxy,
                    Certificate::SelfSigned,
                    Certificate::Own,
                ];
                for choice in choices.into_iter().filter(|choice| *choice != Certificate::Keep || self.has_certificate) {
                    items.push(Item::Certificate(choice));
                    match choice {
                        _ if choice != self.certificate => {}
                        Certificate::LetsEncrypt => items.push(Item::Field(Field::Email)),
                        Certificate::Dns => self.add_dns_items(&mut items),
                        Certificate::Own => items.extend([Item::Field(Field::Cert), Item::Field(Field::Key)]),
                        Certificate::Keep | Certificate::SelfSigned | Certificate::Proxy => {}
                    }
                }
            }
            Step::Pages => items.extend(PAGES.map(Item::Pages)),
            Step::Mail => {
                items.extend([Item::Mail(false), Item::Mail(true)]);
                if self.mail {
                    items.extend([Item::Field(Field::SmtpUrl), Item::Field(Field::MailFrom)]);
                }
            }
            Step::Updates => items.extend(UPDATES.map(Item::Updates)),
            Step::Company => items.extend([Field::Company, Field::Sites, Field::FirstAdmin].map(Item::Field)),
            Step::Review => {}
        }
        items
    }

    fn add_dns_items(&self, items: &mut Vec<Item>) {
        items.push(Item::Field(Field::Email));
        let providers = [Provider::Keep, Provider::Ovh, Provider::Cloudflare, Provider::File];
        for provider in providers.into_iter().filter(|provider| *provider != Provider::Keep || self.has_dns) {
            items.push(Item::Provider(provider));
            if provider == self.provider {
                items.extend(self.dns_fields().iter().map(|field| Item::Field(*field)));
            }
        }
    }

    /// What the chosen provider needs.
    fn dns_fields(&self) -> &'static [Field] {
        match self.provider {
            Provider::Keep => &[],
            Provider::Ovh => &[Field::OvhEndpoint, Field::OvhKey, Field::OvhSecret, Field::OvhConsumer],
            Provider::Cloudflare => &[Field::CloudflareToken],
            Provider::File => &[Field::DnsFile],
        }
    }

    /// The settings file, as the relay reads it.
    fn dns(&self) -> DnsFile {
        let written = |provider: &str, fields: &[(&str, Field)]| {
            let mut table = toml::Table::from_iter([("provider".to_owned(), provider.into())]);
            table.extend(fields.iter().map(|(name, field)| ((*name).to_owned(), self.value(*field).into())));
            DnsFile::Text(table.to_string())
        };
        match self.provider {
            Provider::Keep => DnsFile::Keep,
            Provider::File => DnsFile::From(self.value(Field::DnsFile).into()),
            Provider::Cloudflare => written("cloudflare", &[("api_token", Field::CloudflareToken)]),
            Provider::Ovh => written(
                "ovh",
                &[
                    ("endpoint", Field::OvhEndpoint),
                    ("application_key", Field::OvhKey),
                    ("application_secret", Field::OvhSecret),
                    ("consumer_key", Field::OvhConsumer),
                ],
            ),
        }
    }

    fn is_chosen(&self, item: Item) -> bool {
        match item {
            Item::Provider(provider) => provider == self.provider,
            Item::Certificate(choice) => choice == self.certificate,
            Item::Pages(pages) => pages == self.pages,
            Item::Mail(on) => on == self.mail,
            Item::Updates(policy) => policy == self.updates,
            Item::Start(start) => start == self.start,
            Item::Look(look) => look == self.look,
            Item::Field(_) | Item::Setting(_) => false,
        }
    }

    /// Puts the arrows on `item`; on a choice, that chooses it.
    fn focus_on(&mut self, item: Item) {
        match item {
            Item::Certificate(choice) => self.certificate = choice,
            Item::Provider(provider) => self.provider = provider,
            Item::Pages(pages) => self.pages = pages,
            Item::Mail(on) => self.mail = on,
            Item::Updates(policy) => self.updates = policy,
            Item::Start(start) => {
                if start != self.start {
                    self.start = start;
                    self.fill();
                }
            }
            Item::Look(look) => self.look = look,
            Item::Field(_) | Item::Setting(_) => {}
        }
        self.focus = self.items().iter().position(|other| *other == item).unwrap_or(0);
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.warned = false;
        self.page = self.first_page();
        let items = self.items();
        self.focus = items.iter().position(|item| self.is_chosen(*item)).unwrap_or(0);
    }

    // ---- answers ---------------------------------------------------------

    /// What's plainly missing or mistyped in this step.
    fn complaint(&self) -> Option<String> {
        let empty = |field: Field| self.value(field).is_empty();
        match self.step {
            Step::Address => self.address().err(),
            Step::Certificate => match self.certificate {
                Certificate::LetsEncrypt | Certificate::Dns
                    if !empty(Field::Email) && !is_email(&self.value(Field::Email)) =>
                {
                    Some("That isn't an email address. It can stay empty".into())
                }
                Certificate::Dns => {
                    let field = self.dns_fields().iter().find(|field| empty(**field))?;
                    Some(format!("\"{}\" is still empty", field.label()))
                }
                Certificate::Own if empty(Field::Cert) || empty(Field::Key) => {
                    Some("Say where the certificate and its key are".into())
                }
                _ => None,
            },
            Step::Mail if self.mail => {
                let url = self.value(Field::SmtpUrl);
                if !url.starts_with("smtp://") && !url.starts_with("smtps://") {
                    Some("The mail server is an address like smtp://… or smtps://…".into())
                } else if !self.value(Field::MailFrom).contains('@') {
                    Some("Say which address the mail comes from".into())
                } else {
                    None
                }
            }
            Step::Company => self.first().err(),
            Step::Start | Step::Pages | Step::Mail | Step::Updates | Step::Settings | Step::Review => None,
        }
    }

    fn address(&self) -> Result<(RelayAddress, Option<u16>), String> {
        let typed = self.value(Field::Address);
        if typed.is_empty() {
            return Err("Where will people reach this relay? A name like relay.example.com, or an IP address".into());
        }
        if typed.starts_with("http://") {
            return Err("The relay is always reached over https".into());
        }
        let address = RelayAddress::parse(&typed)?;
        let plain = |character: char| character.is_ascii_alphanumeric() || ".-:".contains(character);
        if !address.host.chars().all(plain) {
            return Err(format!("\"{}\" isn't a name computers can look up", address.host));
        }
        let port = self.value(Field::Port);
        let port = match port.as_str() {
            "" => None,
            port => {
                Some(port.parse().ok().filter(|port| *port != 0).ok_or_else(|| format!("\"{port}\" isn't a port"))?)
            }
        };
        Ok((address, port))
    }

    fn answers(&self) -> Result<Answers, String> {
        let (address, port) = self.address()?;
        Ok(Answers {
            address,
            port,
            certificate: self.certificate,
            email: self.value(Field::Email),
            dns: self.dns(),
            cert: self.value(Field::Cert).into(),
            key: self.value(Field::Key).into(),
            pages: self.pages,
            mail: self.mail.then(|| (self.value(Field::SmtpUrl), self.value(Field::MailFrom))),
            updates: self.updates,
            settings: self.asks_settings.then(|| {
                let value = |(at, setting): (usize, &Setting)| {
                    let value = self.setting(at)?;
                    Some((setting.id.clone(), setting.kind.read(&value).unwrap_or(value)))
                };
                ALL.iter().enumerate().filter_map(value).collect()
            }),
            first: self.asks_company().then(|| self.first()).transpose()?,
        })
    }

    /// The checks of the step on screen came back.
    fn checked(&mut self, step: Step, checks: Vec<Check>) {
        self.checking = false;
        if checks.iter().any(|check| check.fronted) && !self.settled {
            self.certificate = Certificate::Proxy;
            self.settled = true;
        }
        let worst = checks.iter().map(|check| check.verdict).max_by_key(|verdict| *verdict as u8);
        self.checks[step.index()] = checks;
        match worst {
            Some(Verdict::Stop) => {}
            Some(Verdict::Warn) => self.warned = true,
            Some(Verdict::Ok) | None => self.advance(),
        }
    }

    fn advance(&mut self) {
        if let Some(next) = self.steps().into_iter().find(|step| step.index() > self.step.index()) {
            self.go(next);
        }
    }

    // ---- keys ------------------------------------------------------------

    fn key(&mut self, key: KeyEvent) -> Effect {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return if key.code == KeyCode::Char('c') { Effect::Quit } else { Effect::None };
        }
        if self.quitting {
            self.quitting = false;
            return if key.code == KeyCode::Char('y') { Effect::Quit } else { Effect::None };
        }
        if self.checking {
            return Effect::None;
        }
        let items = self.items();
        let field = match items.get(self.focus) {
            Some(Item::Field(field)) => Some(*field),
            _ => None,
        };
        let first = self.steps()[0];
        match key.code {
            KeyCode::Enter => return self.enter(&items),
            KeyCode::Esc if self.step == first => self.quitting = true,
            KeyCode::Esc if self.step == Step::Settings && self.page > self.first_page() => {
                self.page -= 1;
                self.focus = usize::from(self.page == 0 && self.look);
            }
            KeyCode::Esc => {
                let before = self.steps().into_iter().rev().find(|step| step.index() < self.step.index());
                self.go(before.unwrap_or(first));
            }
            KeyCode::Up | KeyCode::BackTab if self.focus > 0 => self.focus_on(items[self.focus - 1]),
            KeyCode::Down | KeyCode::Tab if self.focus + 1 < items.len() => self.focus_on(items[self.focus + 1]),
            KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab => {}
            code => {
                if let Some(Item::Setting(at)) = items.get(self.focus)
                    && self.setting_key(*at, code)
                {
                    // It's what the key was for.
                } else if let Some(field) = field {
                    self.fields[field as usize].key(code);
                } else if code == KeyCode::Char('q') {
                    self.quitting = true;
                }
            }
        }
        // Something may have changed: what the checks said no longer holds.
        if self.step != Step::Review && !matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
            self.checks[self.step.index()].clear();
            self.warned = false;
        }
        Effect::None
    }

    fn enter(&mut self, items: &[Item]) -> Effect {
        // First to a field that still has to be filled in.
        let missing = items.iter().enumerate().skip(self.focus + 1).find(|(_, item)| {
            matches!(item, Item::Field(field) if !matches!(field, Field::Port | Field::Email) && self.value(*field).is_empty())
        });
        if let Some((focus, _)) = missing {
            self.focus = focus;
            return Effect::None;
        }
        if self.step == Step::Settings {
            self.checks[self.step.index()].clear();
            self.enter_settings(items);
            return Effect::None;
        }
        if self.warned || self.step == Step::Start {
            self.advance();
            return Effect::None;
        }
        let answers = match self.complaint().map_or_else(|| self.answers(), Err) {
            Ok(answers) => Box::new(answers),
            Err(complaint) => {
                self.checks[self.step.index()] = vec![Check::stop(complaint)];
                return Effect::None;
            }
        };
        match self.step {
            Step::Review => Effect::Install(answers),
            step => {
                self.checking = true;
                Effect::Check(step, answers)
            }
        }
    }

    // ---- drawing ---------------------------------------------------------

    fn draw(&self, frame: &mut Frame) {
        let title = match &self.installed {
            Some(version) => format!(" Install a Hawk relay, over {version} "),
            None => " Install a Hawk relay ".to_owned(),
        };
        let keys = match self.step {
            _ if self.quitting => " Stop here? Nothing was installed.   y yes   any other key no ",
            first if self.warned && first == self.steps()[0] => " Enter go on anyway   ↑↓ change it   Esc quit ",
            _ if self.warned => " Enter go on anyway   ↑↓ change it   Esc back ",
            first if first == self.steps()[0] => " ↑↓ choose   Enter next   Esc quit ",
            Step::Settings if self.page > 0 => " ↑↓ which   ←→ or type to change   Enter next   Esc back ",
            Step::Review => " Enter install   Esc back ",
            _ => " ↑↓ choose   Enter next   Esc back ",
        };
        let steps = self.steps();
        let at = steps.iter().position(|step| *step == self.step).unwrap_or(0) + 1;
        let block = Block::bordered()
            .title(title)
            .title_top(Line::from(format!(" {at} of {} ", steps.len())).right_aligned())
            .title_bottom(Line::styled(keys, if self.quitting || self.warned { ACCENT } else { DIM }))
            .border_style(DIM)
            .padding(Padding::horizontal(2));
        let area = frame.area();
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let mut lines = Vec::new();
        let (mut cursor, mut focused) = (None, 0);
        for step in steps {
            if step == self.step {
                lines.push(Line::styled(format!("▸ {}", step.name()), ACCENT.add_modifier(Modifier::BOLD)));
                (cursor, focused) = self.draw_step(&mut lines, inner.width);
            } else if step.index() < self.step.index() {
                lines.push(Line::from(vec![
                    Span::styled("✓ ", Style::new().fg(Color::Green)),
                    Span::raw(format!("{:<15}", step.name())),
                    Span::raw(self.answer(step)),
                ]));
            } else {
                lines.push(Line::styled(format!("  {}", step.name()), DIM));
            }
        }

        let notes = self.notes();
        let needed = notes.iter().map(|note| rows(note.width(), inner.width)).sum::<u16>();
        let [body, bottom] = Layout::vertical([Constraint::Min(4), Constraint::Max(needed)]).areas(inner);
        // On a short terminal, what's being asked matters more than the start.
        let hidden = (focused + 2).saturating_sub(body.height);
        frame.render_widget(Paragraph::new(lines).scroll((hidden, 0)), body);
        frame.render_widget(Paragraph::new(notes).wrap(Wrap { trim: false }), bottom);
        if let Some((column, row)) = cursor
            && !self.checking
            && !self.quitting
            && row >= hidden
            && row - hidden < body.height
            && column < body.width
        {
            frame.set_cursor_position((body.x + column, body.y + row - hidden));
        }
    }

    /// The step's lines, and where the cursor goes, from the top left. Then
    /// the row the arrows are on.
    fn draw_step(&self, lines: &mut Vec<Line<'static>>, width: u16) -> (Option<(u16, u16)>, u16) {
        const INDENT: usize = 6;
        const LABEL: usize = 19;
        let (mut cursor, mut row) = (None, 0);
        if self.step == Step::Settings {
            self.draw_settings_top(lines);
        }
        for (index, item) in self.items().into_iter().enumerate() {
            let focused = index == self.focus;
            if focused {
                row = u16::try_from(lines.len()).unwrap_or(u16::MAX);
            }
            if let Item::Setting(at) = item {
                let (line, column) = self.draw_setting(at, focused, usize::from(width));
                if focused {
                    cursor = Some((column, row));
                }
                lines.push(line);
                continue;
            }
            let Item::Field(field) = item else {
                let mark = if self.is_chosen(item) { "●" } else { "○" };
                let style = if focused { ACCENT } else { Style::new() };
                // A choice within a choice.
                let indent = if matches!(item, Item::Provider(_)) { INDENT } else { INDENT - 2 };
                lines.push(Line::styled(format!("{:indent$}{mark} {}", "", self.describe(item)), style));
                continue;
            };
            let text = &self.fields[field as usize];
            let label = Span::styled(
                format!("{:INDENT$}{:<LABEL$}", "", field.label()),
                if focused { ACCENT } else { Style::new() },
            );
            let room = usize::from(width).saturating_sub(INDENT + LABEL + 1).max(1);
            let value = if text.typed.is_empty() {
                Span::styled(field.example(), DIM)
            } else if focused {
                // Scrolled so the cursor shows.
                let from = text.cursor.saturating_sub(room);
                Span::raw(text.typed.iter().skip(from).take(room).collect::<String>())
            } else if field.is_secret() {
                Span::raw("•••")
            } else if field == Field::SmtpUrl {
                Span::raw(without_password(&self.value(field)))
            } else {
                Span::raw(self.value(field))
            };
            if focused {
                cursor = Some((u16::try_from(INDENT + LABEL + text.cursor.min(room)).unwrap_or(u16::MAX), row));
            }
            lines.push(Line::from(vec![label, value]));
        }
        if self.step == Step::Review {
            lines.extend(self.review().into_iter().map(|line| Line::raw(format!("    {line}"))));
        }
        (cursor, row)
    }

    /// What's above the settings to change: the part they're of, or how they
    /// were filled in.
    fn draw_settings_top(&self, lines: &mut Vec<Line<'static>>) {
        if let Some(part) = self.page.checked_sub(1).and_then(|at| Part::ALL.get(at)) {
            lines.push(Line::styled(format!("    {}, {} of {}", part.name(), self.page, Part::ALL.len()), Modifier::BOLD));
            return;
        }
        for (at, setting) in ALL.iter().enumerate().filter(|(at, setting)| setting.varies() || self.differs(*at)) {
            let value = setting.kind.shown(&self.setting(at).unwrap_or_default());
            let changed = if self.differs(at) { " (changed)" } else { "" };
            lines.push(Line::raw(format!("    {:<42}{value}{changed}", setting.label)));
        }
        lines.push(Line::default());
    }

    /// A setting's line, and the cursor's column.
    fn draw_setting(&self, at: usize, focused: bool, width: usize) -> (Line<'static>, u16) {
        const LABEL: usize = 46;
        let setting = &ALL[at];
        let typed = matches!(setting.kind, Kind::Number { .. } | Kind::Networks);
        let style = if focused { ACCENT } else { Style::new() };
        let mut column = LABEL;
        let value = match &self.settings[at] {
            None => Span::styled(if focused { "?" } else { "still to answer" }, Style::new().fg(Color::Yellow)),
            Some(text) if focused && typed => {
                let room = width.saturating_sub(LABEL + 1).max(1);
                column += text.cursor.min(room);
                let from = text.cursor.saturating_sub(room);
                Span::raw(text.typed.iter().skip(from).take(room).collect::<String>())
            }
            Some(text) => {
                let shown = setting.kind.read(&text.value()).map_or_else(|_| text.value(), |value| setting.kind.shown(&value));
                if focused { Span::styled(format!("◂ {shown} ▸"), ACCENT) } else { Span::raw(shown) }
            }
        };
        let label = Span::styled(format!("{:6}{:<40}", "", setting.label), style);
        (Line::from(vec![label, value]), u16::try_from(column).unwrap_or(u16::MAX))
    }

    /// About the setting the arrows are on, and what others start with.
    fn about_setting(&self) -> Vec<Line<'static>> {
        let Some(Item::Setting(at)) = self.items().get(self.focus).copied() else { return Vec::new() };
        let setting = &ALL[at];
        let mut said = setting.hint.to_owned();
        if let Kind::Number { least, most, unit, .. } = &setting.kind {
            said = format!("{said} From {least} to {most} {unit}.").trim().to_owned();
        }
        let mut lines = Vec::new();
        if !said.is_empty() {
            lines.push(Line::styled(said, DIM));
        }
        if self.start == Start::Custom || setting.varies() {
            let has = |start: Start| Some(format!("{} {}", start.id(), setting.kind.shown(setting.at(start)?).to_lowercase()));
            let all = Start::ALL.into_iter().filter_map(has).collect::<Vec<_>>().join("   ");
            lines.push(Line::styled(format!("To begin with:  {all}"), DIM));
        }
        lines
    }

    fn describe(&self, item: Item) -> &'static str {
        match item {
            Item::Start(Start::Private) => "Private: you, and people you invite",
            Item::Start(Start::Public) => "Public: anyone can ask to join, with limits for each",
            Item::Start(Start::Managed) => "Managed: a company's machines, looked after by a team",
            Item::Start(Start::Custom) => "Custom: nothing is filled in, and you answer every setting",
            Item::Look(false) => "Keep these",
            Item::Look(true) => "Go through every setting",
            Item::Setting(_) => "",
            Item::Certificate(Certificate::Keep) => "Keep the certificate that's there",
            Item::Certificate(Certificate::LetsEncrypt) => "Let's Encrypt, free and renewed for you",
            Item::Certificate(Certificate::Dns) => "Let's Encrypt through your DNS, if the internet can't reach the relay",
            Item::Provider(Provider::Keep) => "With the keys that are there",
            Item::Provider(Provider::Ovh) => "OVH",
            Item::Provider(Provider::Cloudflare) => "Cloudflare",
            Item::Provider(Provider::File) => "Another provider, with a settings file",
            Item::Certificate(Certificate::Proxy) => "Behind nginx, Caddy or another proxy, which has it",
            Item::Certificate(Certificate::SelfSigned) => "Self-signed: browsers warn, and the desktop app refuses it",
            Item::Certificate(Certificate::Own) => "I have my own files",
            Item::Pages(Frontend::DASHBOARD) => "The dashboard, to use your PCs from a browser",
            Item::Pages(Frontend::WEBSITE) => "The website: what Hawk is, and its docs",
            Item::Pages(Frontend::BOTH) => "Both: the website, and the dashboard at /dashboard",
            Item::Pages(_) => "None: PCs are used from the Hawk app only",
            Item::Mail(false) => "No mail",
            Item::Mail(true) => "Send security notices and check addresses, through a mail server",
            Item::Updates("notify") => "Tell me when there's one",
            Item::Updates("auto") => "Install them by themselves",
            Item::Updates(_) => "Don't look",
            Item::Field(_) => "",
        }
    }

    /// A step's answer in a few words.
    fn answer(&self, step: Step) -> String {
        match step {
            Step::Address => match self.address() {
                Ok((address, Some(port))) if port != address.port => {
                    format!("{}, listening on {port}", address.display())
                }
                Ok((address, _)) => address.display(),
                Err(_) => String::new(),
            },
            Step::Certificate => match self.certificate {
                Certificate::Keep => "the one that's there".into(),
                Certificate::LetsEncrypt => "Let's Encrypt".into(),
                Certificate::Dns => match self.provider {
                    Provider::Keep => "Let's Encrypt through DNS, as it is".into(),
                    Provider::Ovh => "Let's Encrypt, through OVH".into(),
                    Provider::Cloudflare => "Let's Encrypt, through Cloudflare".into(),
                    Provider::File => format!("Let's Encrypt, with {}", self.value(Field::DnsFile)),
                },
                Certificate::SelfSigned => "self-signed".into(),
                Certificate::Proxy => "the proxy's".into(),
                Certificate::Own => self.value(Field::Cert),
            },
            Step::Pages => match (self.pages.dashboard, self.pages.website) {
                (true, true) => "the website and the dashboard",
                (true, false) => "the dashboard",
                (false, true) => "the website",
                (false, false) => "none",
            }
            .into(),
            Step::Mail if self.mail => {
                format!("{}, from {}", without_password(&self.value(Field::SmtpUrl)), self.value(Field::MailFrom))
            }
            Step::Mail => "none".into(),
            Step::Updates => self.describe(Item::Updates(self.updates)).to_lowercase(),
            Step::Start => self.start.id().into(),
            Step::Settings => match (0..ALL.len()).filter(|at| self.differs(*at)).count() {
                _ if self.start == Start::Custom => "each as you answered".into(),
                0 => format!("as {} has them", self.start.id()),
                changed => format!("as {} has them, but for {changed}", self.start.id()),
            },
            Step::Company => match self.first().unwrap_or_default().company {
                None => "made later".into(),
                Some(company) if company.sites.is_empty() => company.name,
                Some(company) => format!("{}, with {}", company.name, company.sites.join(", ")),
            },
            Step::Review => String::new(),
        }
    }

    fn review(&self) -> Vec<String> {
        let mut lines = Vec::new();
        match &self.installed {
            Some(version) => {
                lines.push(format!("Installs the newest release over {version}, and restarts the relay."));
                lines.push("Accounts, PCs and other settings stay.".into());
                if self.certificate == Certificate::Own {
                    lines.push("If the certificate comes with a new key, PCs that check a pin need the new one.".into());
                }
            }
            None => lines.push("Installs in /opt/hawk, with its data in /var/lib/hawk.".into()),
        }
        if self.asks_settings {
            lines.push("Every setting can be changed later, in the Admin tab or hawk-relay manage.".into());
            if self.start != Start::Private && !self.mail {
                lines.push("Without a mail server, nobody's address is checked.".into());
            }
        }
        if self.asks_company() {
            let First { company, admin } = self.first().unwrap_or_default();
            let who = admin.unwrap_or_else(|| "whoever opens the link shown at the end".into());
            let makes = if company.is_some() { ", and makes the company's fleet" } else { "" };
            lines.push(format!("The first account is for {who}{makes}."));
        }
        let port = self.address().map(|(address, typed)| listen_port(&address, typed, self.certificate));
        let port = port.unwrap_or_default();
        if self.certificate == Certificate::Proxy {
            lines.push(format!("Listens on port {port} for the proxy, and shows what to add to the proxy's settings."));
        } else if let Some(firewall) = self.firewall {
            lines.push(format!("Opens port {port} in {firewall}."));
        }
        if !self.pages.dashboard {
            lines.push("Without the dashboard, accounts are made and PCs used in the Hawk app.".into());
        }
        lines
    }

    /// What's under the steps: the checks, or that they're running.
    fn notes(&self) -> Vec<Line<'static>> {
        if self.checking {
            return vec![Line::styled("Checking…", ACCENT)];
        }
        let about = match self.step {
            Step::Settings => self.about_setting(),
            Step::Company => ABOUT_COMPANY.map(|line| Line::styled(line, DIM)).into(),
            _ => Vec::new(),
        };
        let steps = if self.step == Step::Review { &Step::ALL[..] } else { &Step::ALL[self.step.index()..=self.step.index()] };
        let checks = steps
            .iter()
            .flat_map(|step| &self.checks[step.index()])
            // Settled in the next step: the relay goes behind it.
            .filter(|check| self.step != Step::Review || !check.fronted)
            .map(|check| {
                let (mark, color) = match check.verdict {
                    Verdict::Ok => ("ok", Color::Green),
                    Verdict::Warn => ("!!", Color::Yellow),
                    Verdict::Stop => ("no", Color::Red),
                };
                Line::from(vec![
                    Span::styled(format!("{mark}  "), Style::new().fg(color)),
                    Span::raw(check.text.clone()),
                ])
            });
        about.into_iter().chain(checks).collect()
    }
}

const ABOUT_COMPANY: [&str; 2] = [
    "The company is a fleet, with one inside for each site. The first administrator makes it when they sign in: this \
     server can't, since people sign what's in a fleet.",
    "Only their address can have the first account. With a mail server, they get the invite by email.",
];

const DIM: Style = Style::new().fg(Color::DarkGray);
const ACCENT: Style = Style::new().fg(Color::Cyan);

/// The most rows a line of `width` takes: words are kept whole, so each row
/// may lose some of its end.
fn rows(width: usize, area: u16) -> u16 {
    let usable = usize::from(area).saturating_sub(12).max(1);
    if width <= usize::from(area) { 1 } else { u16::try_from(width.div_ceil(usable)).unwrap_or(u16::MAX) }
}

fn is_email(text: &str) -> bool {
    text.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.'))
        && !text.contains(char::is_whitespace)
}

/// `smtp://user:•••@host`.
fn without_password(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_owned() };
    let Some((account, host)) = rest.rsplit_once('@') else { return url.to_owned() };
    let user = account.split(':').next().unwrap_or_default();
    if account.contains(':') { format!("{scheme}://{user}:•••@{host}") } else { url.to_owned() }
}

// ---- checks --------------------------------------------------------------

fn check(step: Step, answers: &Answers) -> Vec<Check> {
    match step {
        Step::Address => vec![check_name(&answers.address), check_first_port(answers)],
        Step::Certificate => check_certificate(answers),
        Step::Mail => answers.mail.as_ref().and_then(|(url, _)| check_mail(url)).into_iter().collect(),
        Step::Start | Step::Pages | Step::Updates | Step::Settings | Step::Company | Step::Review => Vec::new(),
    }
}

/// Whether an address is one of this computer's: only then can it be
/// listened on.
fn is_ours(ip: IpAddr) -> bool {
    UdpSocket::bind((ip, 0)).is_ok()
}

fn check_name(address: &RelayAddress) -> Check {
    let host = &address.host;
    if let Ok(ip) = host.parse::<IpAddr>() {
        return if ip.is_loopback() {
            Check::warn(format!("Only this computer can reach {host}"))
        } else if is_ours(ip) {
            Check::ok(format!("{host} is this server's"))
        } else {
            Check::warn(format!(
                "{host} isn't an address of this server itself. That's right behind a router or on most cloud servers"
            ))
        };
    }
    let found: Vec<IpAddr> = match (host.as_str(), address.port).to_socket_addrs() {
        Ok(found) => found.map(|address| address.ip()).collect(),
        Err(_) => Vec::new(),
    };
    let Some(first) = found.first() else {
        return Check::warn(format!(
            "{host} doesn't lead anywhere yet. Add a DNS record for it that points to this server's public address"
        ));
    };
    if let Some(ours) = found.iter().find(|ip| is_ours(**ip)) {
        return if ours.is_loopback() {
            Check::warn(format!(
                "{host} is this computer itself when looked up here, perhaps because /etc/hosts says so. Make sure it \
                 leads here for everyone else"
            ))
        } else {
            Check::ok(format!("{host} points to this server"))
        };
    }
    Check::warn(format!(
        "{host} points to {first}, which isn't an address of this server itself. That's right behind a router, a proxy \
         or on most cloud servers. Otherwise, fix its DNS record first"
    ))
}

fn in_use(port: u16) -> bool {
    let taken = |address: SocketAddr| {
        TcpListener::bind(address).is_err_and(|error| error.kind() == std::io::ErrorKind::AddrInUse)
    };
    taken(([0, 0, 0, 0], port).into()) || taken(([0u16; 8], port).into())
}

fn check_port(port: u16) -> Check {
    if !in_use(port) {
        Check::ok(format!("Port {port} is free"))
    } else if relay::is_running() && relay::listen_port() == port {
        Check::ok(format!("Port {port} is the relay's that's here now"))
    } else {
        Check::stop(format!("{} is listening on port {port}. Stop it, or give the relay another port", who(port)))
    }
}

fn who(port: u16) -> String {
    proxy::listener(port).unwrap_or_else(|| "Another program".into())
}

/// The port, before it's known who has the certificate.
fn check_first_port(answers: &Answers) -> Check {
    let check = check_port(answers.listen_port());
    let own = answers.port.is_none() && answers.certificate != Certificate::Proxy;
    if check.verdict != Verdict::Stop || !own {
        return check;
    }
    let port = answers.address.port;
    let check = Check::warn(format!(
        "{} is listening on port {port}. The relay can go behind it, if it's a proxy like nginx or Caddy: that's \
         chosen for you in the next step. Otherwise, stop it first",
        who(port)
    ));
    Check { fronted: true, ..check }
}

fn check_certificate(answers: &Answers) -> Vec<Check> {
    let host = &answers.address.host;
    let port = check_port(answers.listen_port());
    if answers.certificate == Certificate::Proxy {
        return vec![port, check_proxy(answers)];
    }
    // The first step only looked at it, or was about another choice.
    if port.verdict == Verdict::Stop {
        return vec![port];
    }
    match answers.certificate {
        Certificate::Proxy => Vec::new(),
        Certificate::SelfSigned => Vec::new(),
        Certificate::Dns => check_dns(answers),
        Certificate::LetsEncrypt => vec![match relay::check_automatic(&answers.address, &NameCheck::Port443) {
            Err(error) => Check::stop(error),
            Ok(()) => Check::ok(format!("Let's Encrypt will check {host} on port 443, from the internet")),
        }],
        Certificate::Own => files(&answers.cert, &answers.key, host),
        Certificate::Keep => files(&relay::cert_path(), &relay::key_path(), host),
    }
}

/// The keys themselves are tried by the relay: that takes a real record.
fn check_dns(answers: &Answers) -> Vec<Check> {
    if let Err(error) = relay::check_automatic(&answers.address, &NameCheck::Dns(answers.dns.clone())) {
        return vec![Check::stop(error)];
    }
    if let DnsFile::From(path) = &answers.dns {
        let read = std::fs::read_to_string(path).map_err(|error| error.to_string());
        let read = read.and_then(|text| text.parse::<toml::Table>().map_err(|error| error.message().to_owned()));
        match read {
            Err(error) => return vec![Check::stop(format!("{}: {error}", path.display()))],
            Ok(table) if !table.contains_key("provider") => {
                return vec![Check::stop(format!("{} doesn't say which provider", path.display()))];
            }
            Ok(_) => {}
        }
    }
    vec![Check::ok(format!(
        "Let's Encrypt will look in the DNS of {}. The relay itself doesn't have to be reached from the internet",
        answers.address.host
    ))]
}

fn check_proxy(answers: &Answers) -> Check {
    let public = answers.address.port;
    if answers.listen_port() == public {
        return Check::stop(format!("The proxy needs port {public} itself: give the relay another one"));
    }
    match proxy::listener(public) {
        Some(program) if proxy::in_a_container(&program) => Check::warn(format!(
            "What's on port {public} seems to run in a container, which can't reach this server's 127.0.0.1. Unless it \
             uses the host's network, change HOST and HAWK_TRUSTED_PROXIES in /etc/hawk/relay.env after the install"
        )),
        // The relay's, until this install moves it out of the way.
        Some(program) if program == "hawk-relay" => {
            Check::ok(format!("The relay leaves port {public} to the proxy: start it after the install"))
        }
        Some(program) => Check::ok(format!("{program} is on port {public}. You'll get the lines to add to it")),
        None if in_use(public) => Check::ok(format!("Something is on port {public}, for the relay to go behind")),
        None => Check::warn(format!("Nothing is listening on port {public} yet: start the proxy after the install")),
    }
}

fn files(cert: &Path, key: &Path, host: &str) -> Vec<Check> {
    let found = match relay::check_certificate(cert, key) {
        Ok(found) => found,
        Err(error) => return vec![Check::stop(error)],
    };
    vec![if relay::covers(&found, host) {
        Check::ok(format!("The certificate is for {host}, and the key is its own"))
    } else {
        Check::warn(format!("The certificate isn't for {host}: browsers and the desktop app will refuse it"))
    }]
}

/// Whether the mail server is there, when its address says which port.
fn check_mail(url: &str) -> Option<Check> {
    let rest = url.split_once("://")?.1;
    let server = rest.rsplit_once('@').map_or(rest, |(_, server)| server);
    let server = server.split(['/', '?']).next()?;
    server.rsplit_once(':')?.1.parse::<u16>().ok()?;
    let reached = server
        .to_socket_addrs()
        .map_err(|error| error.to_string())
        .and_then(|mut found| found.next().ok_or_else(|| "it has no address".to_owned()))
        .and_then(|found| {
            TcpStream::connect_timeout(&found, Duration::from_secs(5)).map(drop).map_err(|error| error.to_string())
        });
    Some(match reached {
        Ok(()) => Check::ok(format!("{server} answers")),
        Err(error) => Check::warn(format!("Can't reach {server}: {error}")),
    })
}

// ---- the loop ------------------------------------------------------------

pub fn run(given: Given, origins: Vec<String>, overrides: Overrides, report: &Report) -> Result<(), String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("say where the relay will be reached with --public-url: there's no terminal to ask in".into());
    }
    if !relay::is_root() {
        return Err("run hawk-setup as root (sudo)".into());
    }
    let has_certificate = relay::cert_path().exists() && relay::key_path().exists();
    let firewall = Firewall::running().map(Firewall::name);
    let mut wizard = Wizard::new(given, &Current::read(), has_certificate, firewall);
    loop {
        let Some(answers) = ask(&mut wizard).map_err(|error| format!("the terminal: {error}"))? else {
            println!("Nothing was installed.");
            return Ok(());
        };
        let options = install_options(*answers, origins.clone(), overrides.clone());
        let Err(error) = relay::install(options, report) else { return Ok(()) };
        eprintln!("error: {error}");
        println!("\nPress Enter to go back to your answers, or Ctrl+C to stop.");
        if std::io::stdin().read_line(&mut String::new()).map_err(|error| error.to_string())? == 0 {
            return Err("not installed".into());
        }
        wizard.go(Step::Review);
    }
}

fn install_options(answers: Answers, origins: Vec<String>, overrides: Overrides) -> InstallOptions {
    InstallOptions {
        public_url: format!("https://{}", answers.address.display()),
        listen_port: Some(answers.listen_port()),
        tls: match answers.certificate {
            Certificate::Keep => Tls::Keep,
            Certificate::LetsEncrypt | Certificate::Dns => Tls::Automatic {
                email: Some(answers.email).filter(|email| !email.is_empty()),
                check: match answers.certificate {
                    Certificate::Dns => NameCheck::Dns(answers.dns),
                    _ => NameCheck::Port443,
                },
            },
            Certificate::SelfSigned => Tls::SelfSigned,
            Certificate::Proxy => Tls::Proxy,
            Certificate::Own => Tls::Existing { cert: answers.cert, key: answers.key },
        },
        origins,
        mail: answers.mail.map_or(Mail::Off, |(url, from)| Mail::Server { url, from }),
        policy: Some(answers.updates.to_owned()),
        settings: answers.settings,
        first: answers.first,
        frontend: Some(answers.pages),
        overrides,
    }
}

/// The screen, until there's something to install. None: they stopped.
fn ask(wizard: &mut Wizard) -> std::io::Result<Option<Box<Answers>>> {
    let mut terminal = ratatui::try_init()?;
    let answered = (|| {
        // The Linux console has no second screen: this one starts with what the
        // shell, or a failed install, left on it.
        ratatui::crossterm::execute!(std::io::stdout(), Clear(ClearType::All))?;
        let (checks, checked) = channel();
        loop {
            terminal.draw(|frame| wizard.draw(frame))?;
            if let Ok((step, checks)) = checked.try_recv() {
                wizard.checked(step, checks);
                continue;
            }
            if !event::poll(Duration::from_millis(100))? {
                continue;
            }
            let Input::Key(key) = event::read()? else { continue };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match wizard.key(key) {
                Effect::None => {}
                Effect::Quit => return Ok(None),
                Effect::Install(answers) => return Ok(Some(answers)),
                Effect::Check(step, answers) => {
                    let checks = checks.clone();
                    std::thread::spawn(move || {
                        let _ = checks.send((step, check(step, &answers)));
                    });
                }
            }
        }
    })();
    ratatui::restore();
    answered
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    fn nothing_given() -> Given {
        Given { port: None, tls: None, email: None, dns: None, cert: None, key: None, pages: None, mail: None, policy: None, start: None, settings: Values::new(), first: None }
    }

    /// Private, and at the address.
    fn new() -> Wizard {
        let mut wizard = Wizard::new(nothing_given(), &Current::default(), false, None);
        assert_eq!((wizard.step, press(&mut wizard, KeyCode::Enter)), (Step::Start, Effect::None));
        wizard
    }

    fn press(wizard: &mut Wizard, code: KeyCode) -> Effect {
        wizard.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn type_in(wizard: &mut Wizard, text: &str) {
        for character in text.chars() {
            assert_eq!(press(wizard, KeyCode::Char(character)), Effect::None);
        }
    }

    /// Enter, with the checks finding nothing wrong.
    fn next(wizard: &mut Wizard) {
        let Effect::Check(step, _) = press(wizard, KeyCode::Enter) else { panic!("no check: {:?}", wizard.checks) };
        wizard.checked(step, vec![Check::ok("fine")]);
    }

    fn drawn(wizard: &Wizard, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| wizard.draw(frame)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn from_the_address_to_the_install() {
        let mut wizard = new();
        type_in(&mut wizard, "relay.example.com");
        next(&mut wizard);
        assert_eq!(wizard.step, Step::Certificate);
        // Let's Encrypt is chosen; the email is optional.
        press(&mut wizard, KeyCode::Down);
        type_in(&mut wizard, "you@example.com");
        next(&mut wizard);
        assert_eq!((wizard.step, wizard.pages), (Step::Pages, Frontend::DASHBOARD));
        press(&mut wizard, KeyCode::Down);
        press(&mut wizard, KeyCode::Down);
        next(&mut wizard);
        next(&mut wizard);
        next(&mut wizard);
        assert_eq!((wizard.step, press(&mut wizard, KeyCode::Enter)), (Step::Settings, Effect::None));
        assert_eq!(wizard.step, Step::Review);
        let Effect::Install(answers) = press(&mut wizard, KeyCode::Enter) else { panic!() };
        let options = install_options(*answers, Vec::new(), Overrides::default());
        assert_eq!(options.public_url, "https://relay.example.com");
        assert_eq!(options.listen_port, Some(443));
        assert_eq!(
            options.tls,
            Tls::Automatic { email: Some("you@example.com".into()), check: NameCheck::Port443 }
        );
        assert_eq!(options.mail, Mail::Off);
        assert_eq!(options.policy.as_deref(), Some("notify"));
        assert_eq!(options.frontend, Some(Frontend::BOTH));
    }

    fn settings(wizard: &Wizard) -> Values {
        wizard.answers().unwrap().settings.unwrap()
    }

    /// To the settings, with everything before them answered.
    fn at_settings(start: Start) -> Wizard {
        let mut wizard = Wizard::new(nothing_given(), &Current::default(), false, None);
        wizard.focus_on(Item::Start(start));
        wizard.set(Field::Address, "relay.example.com");
        wizard.go(Step::Updates);
        next(&mut wizard);
        assert_eq!(wizard.step, Step::Settings);
        wizard
    }

    #[test]
    fn what_its_for_fills_in_the_settings() {
        let mut wizard = Wizard::new(nothing_given(), &Current::default(), false, None);
        for start in ["Private", "Public", "Managed", "Custom"] {
            assert!(drawn(&wizard, 80, 24).contains(start));
        }
        press(&mut wizard, KeyCode::Down);
        assert_eq!(wizard.start, Start::Public);
        let mut wizard = at_settings(Start::Public);
        let shown = drawn(&wizard, 80, 30);
        for expected in ["Who can join", "Anyone, once approved", "10 machines", "50 Mbit/s", "● Keep these"] {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
        assert!(drawn(&wizard, 80, 20).contains("● Keep these"), "on a small terminal too");
        press(&mut wizard, KeyCode::Enter);
        assert_eq!(wizard.step, Step::Review);
        let shown = drawn(&wizard, 80, 30);
        assert!(shown.contains("as public has them") && shown.contains("nobody's address is checked"), "{shown}");
        assert_eq!(settings(&wizard), relay_settings::fill(Start::Public, &Values::new()).unwrap());
    }

    #[test]
    fn each_setting_can_be_changed_on_its_page() {
        let mut wizard = at_settings(Start::Public);
        press(&mut wizard, KeyCode::Down);
        press(&mut wizard, KeyCode::Enter);
        assert!(drawn(&wizard, 80, 30).contains("Joining, 1 of 7"));
        press(&mut wizard, KeyCode::Right);
        assert_eq!(settings(&wizard)["joining.who"], "anyone");
        press(&mut wizard, KeyCode::Right);
        press(&mut wizard, KeyCode::Left);
        while !drawn(&wizard, 80, 30).contains("Limits, 5 of 7") {
            press(&mut wizard, KeyCode::Enter);
        }
        press(&mut wizard, KeyCode::Backspace);
        press(&mut wizard, KeyCode::Backspace);
        type_in(&mut wizard, "many");
        press(&mut wizard, KeyCode::Enter);
        let shown = drawn(&wizard, 80, 30);
        assert!(shown.contains("isn't a number from 0 to 100000") && shown.contains("Limits, 5 of 7"), "{shown}");
        for _ in 0..4 {
            press(&mut wizard, KeyCode::Backspace);
        }
        type_in(&mut wizard, "25");
        assert!(drawn(&wizard, 80, 30).contains("public 10 machines"));
        for _ in 0..3 {
            press(&mut wizard, KeyCode::Enter);
        }
        assert_eq!(wizard.step, Step::Review);
        assert!(drawn(&wizard, 80, 30).contains("as public has them, but for 2"));
        assert_eq!(settings(&wizard)["limits.machines"], "25");
        // Back through them, and choosing again what it's for starts over.
        press(&mut wizard, KeyCode::Esc);
        assert!(drawn(&wizard, 80, 30).contains("25 machines (changed)"));
        wizard.focus_on(Item::Start(Start::Managed));
        assert_eq!(settings(&wizard)["limits.machines"], "0");
    }

    #[test]
    fn custom_asks_for_every_one() {
        let mut wizard = at_settings(Start::Custom);
        assert_eq!((wizard.page, settings(&wizard).len()), (1, 0));
        // Not past one without an answer.
        press(&mut wizard, KeyCode::Enter);
        let shown = drawn(&wizard, 90, 30);
        assert!(shown.contains("choose with") && shown.contains("Joining, 1 of 7"), "{shown}");
        assert!(shown.contains("still to answer") && shown.contains("To begin with:  private only who's invited"), "{shown}");
        for _ in 0..ALL.len() * 2 {
            let items = wizard.items();
            let Some(Item::Setting(at)) = items.get(wizard.focus).copied() else { break };
            match ALL[at].kind {
                Kind::Number { .. } if wizard.settings[at].is_none() => type_in(&mut wizard, "7"),
                Kind::Networks | Kind::Number { .. } => {}
                Kind::Switch | Kind::Choice { .. } => assert_eq!(press(&mut wizard, KeyCode::Right), Effect::None),
            }
            press(&mut wizard, KeyCode::Enter);
        }
        assert_eq!(wizard.step, Step::Company);
        let answered = settings(&wizard);
        assert_eq!(answered.len(), ALL.len());
        assert_eq!((&*answered["limits.views"], &*answered["security.denied-networks"]), ("7", ""));
        assert!(relay_settings::fill(Start::Custom, &answered).is_ok());
    }

    #[test]
    fn a_company_says_its_name_sites_and_who_runs_it() {
        let mut wizard = at_settings(Start::Managed);
        press(&mut wizard, KeyCode::Enter);
        assert_eq!(wizard.step, Step::Company);
        // Enter goes to each that's empty.
        for typed in ["Example, Inc.", "Paris, Lyon", "kim"] {
            type_in(&mut wizard, typed);
            assert_eq!(press(&mut wizard, KeyCode::Enter), Effect::None);
        }
        let shown = drawn(&wizard, 100, 30);
        assert!(shown.contains("isn't an email address") && shown.contains("one inside for each site"), "{shown}");
        type_in(&mut wizard, "@example.com");
        next(&mut wizard);
        let shown = drawn(&wizard, 100, 30);
        for expected in ["Example, Inc., with Paris, Lyon", "The first account is for kim@example.com, and makes the company's fleet"] {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
        let Effect::Install(answers) = press(&mut wizard, KeyCode::Enter) else { panic!() };
        let first = install_options(*answers, Vec::new(), Overrides::default()).first.unwrap();
        assert_eq!(first, First::read("Example, Inc.", "Paris, Lyon", "kim@example.com").unwrap());

        // It can all be left for later, but sites are in something.
        let mut wizard = at_settings(Start::Managed);
        wizard.go(Step::Company);
        wizard.focus_on(Item::Field(Field::FirstAdmin));
        next(&mut wizard);
        assert_eq!((wizard.step, wizard.answers().unwrap().first), (Step::Review, Some(First::default())));
        assert!(drawn(&wizard, 100, 30).contains("made later"));
        wizard.set(Field::Sites, "Paris");
        wizard.go(Step::Company);
        wizard.focus_on(Item::Field(Field::FirstAdmin));
        press(&mut wizard, KeyCode::Enter);
        assert!(drawn(&wizard, 100, 30).contains("needs a name"));

        // Nobody else is asked, unless it's said as an option.
        assert_eq!(at_settings(Start::Public).answers().unwrap().first, None);
        let first = First::read("Example", "", "").unwrap();
        let given = Given { first: Some(first.clone()), ..nothing_given() };
        let mut wizard = Wizard::new(given, &Current::default(), false, None);
        wizard.set(Field::Address, "relay.example.com");
        assert!(wizard.steps().contains(&Step::Company));
        assert_eq!(wizard.answers().unwrap().first, Some(first));
    }

    #[test]
    fn the_command_line_answers_some() {
        let given = Values::from([("limits.machines".to_owned(), "25".to_owned())]);
        let given = Given { start: Some(Start::Managed), settings: given, ..nothing_given() };
        let mut wizard = Wizard::new(given, &Current::default(), false, None);
        assert_eq!(wizard.start, Start::Managed);
        wizard.focus_on(Item::Start(Start::Public));
        wizard.set(Field::Address, "relay.example.com");
        assert_eq!((&*settings(&wizard)["limits.machines"], &*settings(&wizard)["limits.views"]), ("25", "3"));
    }

    #[test]
    fn a_relay_thats_there_keeps_its_settings() {
        let current = Current::from_settings("1.0.0", "PORT=443\nPUBLIC_URL=https://relay.example.com", "auto");
        let wizard = Wizard::new(nothing_given(), &current, true, None);
        assert_eq!((wizard.step, wizard.steps().len()), (Step::Address, 6));
        assert!(drawn(&wizard, 80, 24).contains("1 of 6"));
        assert_eq!(wizard.answers().unwrap().settings, None);
        // Told as an option, it isn't dropped without a word.
        let given = Given { start: Some(Start::Public), ..nothing_given() };
        let wizard = Wizard::new(given, &current, true, None);
        assert_eq!((wizard.step, wizard.steps().len(), wizard.start), (Step::Start, 8, Start::Public));
    }

    #[test]
    fn does_not_go_on_without_an_answer_that_works() {
        let mut wizard = new();
        for (typed, complaint) in [
            ("", "Where will people"),
            ("http://relay.example.com", "over https"),
            ("relay example", "isn't a relay address"),
            ("rel\u{e4}y.example.com", "can look up"),
            ("relay.example.com:99999", "isn't a port"),
        ] {
            wizard.set(Field::Address, typed);
            assert_eq!(press(&mut wizard, KeyCode::Enter), Effect::None, "{typed}");
            assert!(drawn(&wizard, 90, 24).contains(complaint), "{typed}: {:?}", wizard.checks);
        }
        wizard.set(Field::Address, "relay.example.com");
        wizard.set(Field::Port, "0");
        assert_eq!(press(&mut wizard, KeyCode::Enter), Effect::None);
        assert_eq!(wizard.step, Step::Address);

        for email in ["you", "you@host", "a b@example.com"] {
            assert!(!is_email(email), "{email}");
        }
    }

    #[test]
    fn a_failed_check_stops_and_a_doubtful_one_asks_again() {
        let mut wizard = new();
        type_in(&mut wizard, "relay.example.com");
        press(&mut wizard, KeyCode::Enter);
        // Checking: keys do nothing meanwhile.
        press(&mut wizard, KeyCode::Char('x'));
        assert_eq!(wizard.value(Field::Address), "relay.example.com");
        wizard.checked(Step::Address, vec![Check::warn("hm"), Check::stop("taken")]);
        assert_eq!(wizard.step, Step::Address);
        // It's checked again, not skipped.
        assert!(matches!(press(&mut wizard, KeyCode::Enter), Effect::Check(..)));
        wizard.checked(Step::Address, vec![Check::ok("free"), Check::warn("hm")]);
        assert_eq!(wizard.step, Step::Address);
        assert!(drawn(&wizard, 90, 24).contains("go on anyway"));
        // A change means checking anew.
        press(&mut wizard, KeyCode::Backspace);
        assert!(matches!(press(&mut wizard, KeyCode::Enter), Effect::Check(..)));
        wizard.checked(Step::Address, vec![Check::warn("hm")]);
        press(&mut wizard, KeyCode::Enter);
        assert_eq!(wizard.step, Step::Certificate);
    }

    #[test]
    fn the_arrows_choose_and_show_what_the_choice_needs() {
        let mut wizard = new();
        wizard.go(Step::Certificate);
        assert_eq!(wizard.items().len(), 6);
        press(&mut wizard, KeyCode::Down);
        assert_eq!(wizard.items()[wizard.focus], Item::Field(Field::Email));
        // DNS, its email, OVH and its four fields, Cloudflare and its token,
        // a file and its path, and out of it again.
        for _ in 0..11 {
            press(&mut wizard, KeyCode::Down);
            assert_eq!(wizard.certificate, Certificate::Dns);
        }
        assert_eq!((wizard.provider, wizard.items()[wizard.focus]), (Provider::File, Item::Field(Field::DnsFile)));
        press(&mut wizard, KeyCode::Down);
        assert_eq!(wizard.certificate, Certificate::Proxy);
        press(&mut wizard, KeyCode::Down);
        assert_eq!(wizard.certificate, Certificate::SelfSigned);
        press(&mut wizard, KeyCode::Down);
        assert_eq!(wizard.certificate, Certificate::Own);
        press(&mut wizard, KeyCode::Down);
        press(&mut wizard, KeyCode::Down);
        press(&mut wizard, KeyCode::Down);
        assert_eq!(wizard.items()[wizard.focus], Item::Field(Field::Key));
        for _ in 0..25 {
            press(&mut wizard, KeyCode::Up);
        }
        assert_eq!((wizard.certificate, wizard.focus), (Certificate::LetsEncrypt, 0));
    }

    #[test]
    fn going_back_keeps_the_answers() {
        let mut wizard = new();
        type_in(&mut wizard, "relay.example.com:8443");
        next(&mut wizard);
        wizard.focus_on(Item::Certificate(Certificate::SelfSigned));
        next(&mut wizard);
        press(&mut wizard, KeyCode::Esc);
        assert_eq!((wizard.step, wizard.certificate), (Step::Certificate, Certificate::SelfSigned));
        assert!(wizard.is_chosen(wizard.items()[wizard.focus]));
        press(&mut wizard, KeyCode::Esc);
        assert_eq!(wizard.value(Field::Address), "relay.example.com:8443");
        // From the first step, only after asking.
        press(&mut wizard, KeyCode::Esc);
        assert_eq!(press(&mut wizard, KeyCode::Char('n')), Effect::None);
        press(&mut wizard, KeyCode::Esc);
        assert_eq!(press(&mut wizard, KeyCode::Char('y')), Effect::Quit);
    }

    #[test]
    fn a_reinstall_starts_from_what_is_there() {
        let folder = "HAWK_SMTP_URL=smtp://u:secret@mail.example.com:587\nHAWK_MAIL_FROM=h@example.com\n\
                      HAWK_FRONTEND=none\nPUBLIC_URL=https://relay.example.com\nPORT=8443\nTLS_CERT_PATH=/c\n";
        let current = Current::from_settings("1.0.0", folder, "auto");
        let mut wizard = Wizard::new(nothing_given(), &current, true, Some("ufw"));
        assert_eq!(wizard.certificate, Certificate::Keep);
        next(&mut wizard);
        next(&mut wizard);
        next(&mut wizard);
        next(&mut wizard);
        assert_eq!(wizard.updates, "auto");
        next(&mut wizard);
        let text = drawn(&wizard, 90, 24);
        for shown in ["over 1.0.0", "listening on 8443", "smtp://u:•••@mail.example.com", "Opens port 8443 in ufw", "in the Hawk app"] {
            assert!(text.contains(shown), "{shown:?} in\n{text}");
        }
        assert!(!text.contains("secret"), "{text}");
        let Effect::Install(answers) = press(&mut wizard, KeyCode::Enter) else { panic!() };
        assert_eq!(answers.mail.unwrap().0, "smtp://u:secret@mail.example.com:587");
    }

    #[test]
    fn a_proxy_on_the_port_is_suggested_once() {
        let mut wizard = new();
        type_in(&mut wizard, "relay.example.com");
        press(&mut wizard, KeyCode::Enter);
        wizard.checked(Step::Address, vec![Check { fronted: true, ..Check::warn("nginx") }]);
        press(&mut wizard, KeyCode::Enter);
        assert_eq!((wizard.step, wizard.certificate), (Step::Certificate, Certificate::Proxy));
        next(&mut wizard);
        next(&mut wizard);
        next(&mut wizard);
        next(&mut wizard);
        press(&mut wizard, KeyCode::Enter);
        let text = drawn(&wizard, 100, 24);
        assert!(text.contains("Listens on port 8080 for the proxy") && !text.contains("nginx"), "{text}");
        let Effect::Install(answers) = press(&mut wizard, KeyCode::Enter) else { panic!() };
        let options = install_options(*answers, Vec::new(), Overrides::default());
        assert_eq!((options.tls, options.listen_port), (Tls::Proxy, Some(8080)));

        // Another choice made since stands.
        wizard.certificate = Certificate::Own;
        wizard.go(Step::Address);
        press(&mut wizard, KeyCode::Enter);
        wizard.checked(Step::Address, vec![Check { fronted: true, ..Check::warn("nginx") }]);
        assert_eq!(wizard.certificate, Certificate::Own);
    }

    #[test]
    fn dns_keys_are_asked_for_and_written() {
        let mut wizard = new();
        type_in(&mut wizard, "relay.example.com:8443");
        next(&mut wizard);
        wizard.focus_on(Item::Certificate(Certificate::Dns));
        // Enter goes to each that's missing; the API is filled in.
        for typed in ["app-key", "a\"secret\\", "consumer"] {
            assert_eq!(press(&mut wizard, KeyCode::Enter), Effect::None);
            type_in(&mut wizard, typed);
        }
        next(&mut wizard);
        let shown = drawn(&wizard, 100, 30);
        assert!(shown.contains("Let's Encrypt, through OVH") && !shown.contains("app-key"), "{shown}");
        press(&mut wizard, KeyCode::Esc);
        let shown = drawn(&wizard, 100, 30);
        assert!(shown.contains("•••") && !shown.contains("consumer"), "{shown}");

        let options = install_options(wizard.answers().unwrap(), Vec::new(), Overrides::default());
        let Tls::Automatic { check: NameCheck::Dns(DnsFile::Text(text)), .. } = options.tls else { panic!() };
        let table: toml::Table = text.parse().unwrap();
        for (name, value) in [
            ("provider", "ovh"),
            ("endpoint", "ovh-eu"),
            ("application_key", "app-key"),
            ("application_secret", "a\"secret\\"),
            ("consumer_key", "consumer"),
        ] {
            assert_eq!(table[name].as_str(), Some(value));
        }
        assert_eq!(table.len(), 5);

        // Skipping back over an empty one isn't a way past it.
        wizard.set(Field::OvhKey, "");
        wizard.focus_on(Item::Field(Field::OvhConsumer));
        assert_eq!(press(&mut wizard, KeyCode::Enter), Effect::None);
        assert!(drawn(&wizard, 100, 30).contains("\"Application key\" is still empty"));
    }

    #[test]
    fn a_reinstall_keeps_its_dns_keys() {
        let env = "PORT=443\nPUBLIC_URL=https://relay.example.com\nTLS_CERT_PATH=/c\nHAWK_ACME=on\n\
                   HAWK_ACME_DNS=/etc/hawk/dns.toml\n";
        let mut wizard = Wizard::new(nothing_given(), &Current::from_settings("1.0.0", env, "notify"), true, None);
        assert_eq!((wizard.certificate, wizard.provider), (Certificate::Dns, Provider::Keep));
        next(&mut wizard);
        next(&mut wizard);
        let options = install_options(wizard.answers().unwrap(), Vec::new(), Overrides::default());
        assert_eq!(options.tls, Tls::Automatic { email: None, check: NameCheck::Dns(DnsFile::Keep) });
    }

    #[test]
    fn a_reinstall_stays_behind_its_proxy() {
        let env = "HOST=127.0.0.1\nPORT=8080\nPUBLIC_URL=https://relay.example.com\n";
        let mut wizard =
            Wizard::new(nothing_given(), &Current::from_settings("1.0.0", env, "notify"), true, Some("ufw"));
        assert_eq!((wizard.certificate, wizard.value(Field::Port).as_str()), (Certificate::Proxy, ""));
        // Going without it, the relay takes the address's own port again.
        assert_eq!(wizard.answers().unwrap().listen_port(), 8080);
        wizard.certificate = Certificate::Keep;
        assert_eq!(wizard.answers().unwrap().listen_port(), 443);
    }

    #[test]
    fn typing_goes_where_the_cursor_is() {
        let mut wizard = new();
        type_in(&mut wizard, "relay.exmple.com");
        for _ in 0.."mple.com".len() {
            press(&mut wizard, KeyCode::Left);
        }
        type_in(&mut wizard, "a");
        press(&mut wizard, KeyCode::Home);
        press(&mut wizard, KeyCode::Delete);
        type_in(&mut wizard, "R");
        press(&mut wizard, KeyCode::Backspace);
        type_in(&mut wizard, "r");
        // q types a q here: it only quits where there's nothing to type in.
        press(&mut wizard, KeyCode::End);
        type_in(&mut wizard, "q");
        assert_eq!(wizard.value(Field::Address), "relay.example.comq");
    }

    #[test]
    fn fits_any_terminal() {
        let mut wizard = new();
        wizard.set(Field::Address, &"a".repeat(300));
        for step in Step::ALL {
            wizard.go(step);
            wizard.checks[step.index()] = vec![Check::warn("long ".repeat(60))];
            for (width, height) in [(1, 1), (8, 4), (40, 10), (300, 80)] {
                drawn(&wizard, width, height);
            }
        }
        // Short, the line being filled in still shows.
        wizard.go(Step::Mail);
        wizard.checks = Default::default();
        press(&mut wizard, KeyCode::Down);
        press(&mut wizard, KeyCode::Down);
        press(&mut wizard, KeyCode::Down);
        assert!(drawn(&wizard, 60, 6).contains("Sent from"));
        // Also with more to say about it than fits.
        wizard.checks[Step::Mail.index()] = vec![Check::stop("long ".repeat(60))];
        let text = drawn(&wizard, 44, 10);
        assert!(text.contains("Sent from") && text.contains("no  long"), "{text}");
    }

    #[test]
    fn checks_look_at_this_computer() {
        assert_eq!(check_name(&RelayAddress::parse("127.0.0.1").unwrap()).verdict, Verdict::Warn);
        assert!(check_name(&RelayAddress::parse("localhost").unwrap()).text.contains("/etc/hosts"));
        // Set aside for documentation: nobody has it.
        assert_eq!(check_name(&RelayAddress::parse("192.0.2.1").unwrap()).verdict, Verdict::Warn);
        let taken = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        assert_eq!(check_port(port).verdict, Verdict::Stop);
        let mut answers = Answers {
            address: RelayAddress::parse(&format!("127.0.0.1:{port}")).unwrap(),
            port: None,
            certificate: Certificate::LetsEncrypt,
            email: String::new(),
            dns: DnsFile::Keep,
            cert: PathBuf::new(),
            key: PathBuf::new(),
            pages: Frontend::DASHBOARD,
            mail: None,
            updates: "off",
            settings: None,
            first: None,
        };
        // Something has the address's port: maybe a proxy. But not to
        // serve on, nor for both.
        assert!(check_first_port(&answers).fronted);
        assert_eq!(check(Step::Certificate, &answers)[0].verdict, Verdict::Stop);
        answers.port = Some(port);
        assert!(!check_first_port(&answers).fronted);
        answers.certificate = Certificate::Proxy;
        assert_eq!(check_proxy(&answers).verdict, Verdict::Stop);
        assert_eq!(check_mail(&format!("smtp://u:p@127.0.0.1:{port}?tls=required")).unwrap().verdict, Verdict::Ok);
        drop(taken);
        assert_eq!(check_port(port).verdict, Verdict::Ok);
        assert_eq!(check_mail("smtp://mail.example.com"), None);
    }
}
