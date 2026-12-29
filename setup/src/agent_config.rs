//! Edits the machine's config.toml without disturbing what its owner wrote
//! there: only the tables the installer owns ([[relay]], [[update]]) are
//! touched, and comments and everything else stay as they were. The
//! service reads each table as an array of tables (`[[relay]]`), so that's
//! the shape written.

use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

use crate::recommended::{CHOICES, Said};
use crate::release::{Overrides, Source};

/// The update settings in a machine's config, as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateSettings {
    pub policy: Option<String>,
    pub channel: Option<String>,
    pub manifest_url: Option<String>,
    pub public_key: Option<String>,
}

impl UpdateSettings {
    /// Where to look for releases, with command-line choices on top.
    pub fn source(&self, overrides: &Overrides) -> Result<Source, String> {
        let channel_name = self.channel.clone().unwrap_or_default();
        let channel = hawk_update::Channel::parse(&channel_name)
            .ok_or_else(|| format!("the config's update channel \"{channel_name}\" isn't stable or beta"))?;
        Ok(overrides.over(
            self.manifest_url.as_deref().unwrap_or_default(),
            self.public_key.as_deref().unwrap_or_default(),
            channel,
        ))
    }
}

pub fn parse(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|error| format!("config.toml doesn't parse: {error}"))
}

/// The one table of an array-of-tables, created if missing. A config with
/// several (which the service refuses anyway) is reduced to the first.
fn single_table<'a>(document: &'a mut DocumentMut, name: &str) -> &'a mut Table {
    let keep = match document.get(name) {
        Some(Item::ArrayOfTables(array)) => array.get(0).cloned(),
        _ => None,
    };
    let mut array = ArrayOfTables::new();
    array.push(keep.unwrap_or_default());
    document.insert(name, Item::ArrayOfTables(array));
    document[name].as_array_of_tables_mut().and_then(|array| array.get_mut(0)).expect("just inserted")
}

pub fn set_relay_url(document: &mut DocumentMut, url: &str) {
    single_table(document, "relay")["url"] = value(url);
}

pub fn relay_url(document: &DocumentMut) -> Option<String> {
    first_table(document, "relay")?.get("url")?.as_str().map(str::to_owned)
}

fn first_table<'a>(document: &'a DocumentMut, name: &str) -> Option<&'a Table> {
    document.get(name)?.as_array_of_tables()?.get(0)
}

/// The settings setup asks about (client/src/recommended.rs), as they are here.
pub fn chosen(document: &DocumentMut) -> Said {
    let read = |key: &str, standard: &str| {
        let (table, name) = key.split_once('.')?;
        let item = first_table(document, table).and_then(|table| table.get(name));
        let said = item.and_then(|item| item.as_str().map(str::to_owned).or(item.as_bool().map(|on| on.to_string())));
        Some((key.to_owned(), said.filter(|said| !said.is_empty()).unwrap_or_else(|| standard.to_owned())))
    };
    // Hawk's own are what the agent goes by when it isn't told.
    CHOICES.iter().filter_map(|choice| read(choice.key, choice.hawk)).collect()
}

/// Sets those, keeping the rest of their tables.
pub fn choose(document: &mut DocumentMut, said: &Said) {
    for (key, said) in said {
        let Some((table, name)) = key.split_once('.') else { continue };
        single_table(document, table)[name] = match said.as_str() {
            "true" => value(true),
            "false" => value(false),
            text => value(text),
        };
    }
}

/// When people who are given something new here have it, as the agent reads it.
pub fn access(document: &DocumentMut) -> String {
    chosen(document).remove("remote.access").unwrap_or_default()
}

/// How long what's new waits, where it does.
pub fn wait_hours(document: &DocumentMut) -> i64 {
    first_table(document, "remote").and_then(|table| table.get("wait_hours")).and_then(Item::as_integer).unwrap_or(24)
}

/// Sets what was chosen; leaves what wasn't as it is.
pub fn set_update(document: &mut DocumentMut, settings: &UpdateSettings) {
    let table = single_table(document, "update");
    let fields = [
        ("policy", &settings.policy),
        ("channel", &settings.channel),
        ("manifest_url", &settings.manifest_url),
        ("public_key", &settings.public_key),
    ];
    for (key, setting) in fields {
        if let Some(setting) = setting {
            table[key] = value(setting.as_str());
        }
    }
}

pub fn update_settings(document: &DocumentMut) -> UpdateSettings {
    let Some(table) = first_table(document, "update") else { return UpdateSettings::default() };
    let text = |key: &str| table.get(key).and_then(Item::as_str).map(str::to_owned).filter(|text| !text.is_empty());
    UpdateSettings {
        policy: text("policy"),
        channel: text("channel"),
        manifest_url: text("manifest_url"),
        public_key: text("public_key"),
    }
}

/// What a new machine's config says before its owner changes anything: the
/// relay, update settings, and the off-by-default features spelled out so
/// they're easy to find.
pub const NEW_CONFIG: &str = r#"# Hawk machine settings. Changes take effect when the service restarts
# (`Restart-Service HawkAgent` in an elevated PowerShell).
# Only administrators of this PC can change this file. Those who may can change
# most of it from the dashboard, and what this PC's fleet says counts more than
# what's here.

# What viewers may do with this PC's clipboard: off, pull (paste in, and
# read it when asked) or sync (pull, plus every copy here is sent to them).
[[clipboard]]
mode = "pull"

# Sending files to and from one folder. Off unless turned on here.
[[files]]
enabled = false
drop_dir = ""        # empty: %USERPROFILE%\Downloads\Hawk

# Terminals as the signed-in user, for those who may open them. Off unless
# turned on.
[[shell]]
enabled = false
command = "powershell.exe -NoLogo"

# What can be done here from afar. Turning something off, or taking it away,
# always can.
#   loosen: turning on shells, files and the rest that lets people do more:
#     "auto", "wait" (this PC's fleet can, after wait_hours) or "machine" (only
#     here).
#   access: when people who are given something new here have it: "auto" (at
#     once), "wait" (after wait_hours) or "accept" (once it's accepted here, in
#     hawk-setup).
[[remote]]
loosen = "machine"
access = "auto"
wait_hours = 24
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommended::recommended;

    #[test]
    fn edits_keep_the_rest() {
        let mut document = parse("# mine\n[[shell]]\nenabled = true # really\n").unwrap();
        set_relay_url(&mut document, "wss://relay.example.com/v1/ws");
        set_update(&mut document, &UpdateSettings { policy: Some("auto".into()), ..UpdateSettings::default() });
        let text = document.to_string();
        assert!(text.contains("# mine") && text.contains("enabled = true # really"));
        assert!(text.contains("[[relay]]") && text.contains("[[update]]"));

        let reread = parse(&text).unwrap();
        assert_eq!(relay_url(&reread).as_deref(), Some("wss://relay.example.com/v1/ws"));
        assert_eq!(update_settings(&reread).policy.as_deref(), Some("auto"));

        // Changing the relay again replaces it rather than adding a second.
        let mut again = reread;
        set_relay_url(&mut again, "wss://other.example.com/v1/ws");
        assert_eq!(again.to_string().matches("[[relay]]").count(), 1);
        assert_eq!(update_settings(&again).policy.as_deref(), Some("auto"), "update settings kept");
    }

    #[test]
    fn new_config_parses() {
        let document = parse(NEW_CONFIG).unwrap();
        assert!(document.get("clipboard").is_some_and(Item::is_array_of_tables));
        assert_eq!(chosen(&document), recommended(&Said::new()));
        assert_eq!((access(&document).as_str(), wait_hours(&document)), ("auto", 24));
    }

    #[test]
    fn features_turn_on_in_place() {
        let mut document = parse(NEW_CONFIG).unwrap();
        let said = |all: &[(&str, &str)]| all.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect::<Said>();
        let wanted = said(&[
            ("shell.enabled", "true"),
            ("files.enabled", "false"),
            ("remote.loosen", "wait"),
            ("displays.shareable", "primary"),
        ]);
        choose(&mut document, &wanted);
        let text = document.to_string();
        assert_eq!(text.matches("[[shell]]").count(), 1);
        assert!(text.contains("command = \"powershell.exe -NoLogo\""), "the rest of the table kept");
        let reread = parse(&text).unwrap();
        assert_eq!(chosen(&reread), recommended(&Said::new()).into_iter().chain(wanted).collect::<Said>());
    }

    #[test]
    fn source_from_settings() {
        let settings = UpdateSettings { channel: Some("beta".into()), ..UpdateSettings::default() };
        let source = settings.source(&Overrides::default()).unwrap();
        assert_eq!(source.channel, hawk_update::Channel::Beta);
        let stable = Overrides { channel: Some(hawk_update::Channel::Stable), ..Overrides::default() };
        assert_eq!(settings.source(&stable).unwrap().channel, hawk_update::Channel::Stable);
        let bad = UpdateSettings { channel: Some("nightly".into()), ..UpdateSettings::default() };
        assert!(bad.source(&Overrides::default()).is_err());
    }
}
