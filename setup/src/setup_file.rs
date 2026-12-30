//! The file the dashboard saves under *Add machine*: the relay, its pin and
//! the one-time code or the key for many machines, so nobody has to copy them
//! by hand (client/src/setup_file.rs). It sits beside hawk-setup rather than
//! inside it, so a signed exe stays signed.
//!
//! Any web page can put a file in Downloads, and whoever made the code
//! controls the PC that uses it. So a file that was only found is an offer:
//! the window names its relay, and nothing happens until the person agrees.

use std::io::Read;
use std::path::Path;

use serde::Serialize;

use crate::probe::{self, RelayAddress};
use crate::recommended::{self, Said};
use crate::setup_contents::{Contents, MAX_SIZE, is_key};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetupFile {
    pub relay: String,
    pub pin: Option<String>,
    pub code: String,
    pub expires_at: i64,
    /// It's for many machines.
    pub many: bool,
    /// What a new machine allows, by the names the config has.
    pub settings: Said,
}

/// The setup files in a folder.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    /// Those that can still work: for each relay, one with a code and one for
    /// many machines.
    pub usable: Vec<SetupFile>,
    /// There are some, but every code has expired.
    pub expired: bool,
}

impl SetupFile {
    pub fn read(path: &Path) -> Result<Self, String> {
        let failed = |error: std::io::Error| format!("reading {}: {error}", path.display());
        let mut text = String::new();
        std::fs::File::open(path).map_err(failed)?.take(MAX_SIZE + 1).read_to_string(&mut text).map_err(failed)?;
        Self::parse(&text).map_err(|problem| format!("{} {problem}", path.display()))
    }

    fn parse(text: &str) -> Result<Self, String> {
        let contents = Contents::parse(text)?;
        // As the installer reads it, so what's shown is what's connected to.
        let relay = RelayAddress::parse(&contents.relay)?.display();
        if contents.pin.as_deref().is_some_and(|pin| !probe::valid_pin(pin)) {
            return Err("has a damaged relay pin: make a new one".into());
        }
        if let Some((key, value)) = contents.settings.iter().find(|(key, value)| !recommended::can_be(key, value)) {
            return Err(format!("says {key} is {value}, which this hawk-setup doesn't know: download the latest"));
        }
        let Contents { pin, code, expires_at, settings, .. } = contents;
        Ok(Self { relay, pin, many: is_key(&code), code, expires_at, settings })
    }

    pub fn expired(&self, now: i64) -> bool {
        self.expires_at <= now
    }
}

/// `hawk-setup-relay.example.com.json`, or what a browser makes of a second
/// one: `hawk-setup-relay.example.com (1).json`.
fn is_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("hawk-setup-") && name.ends_with(".json")
}

/// The setup files in `folder`. Anything that isn't one is passed over.
pub fn find(folder: &Path, now: i64) -> Found {
    let mut found = Found::default();
    let Ok(entries) = std::fs::read_dir(folder) else { return found };
    for entry in entries.flatten() {
        let regular = entry.file_type().is_ok_and(|kind| kind.is_file());
        if !regular || !entry.file_name().to_str().is_some_and(is_name) {
            continue;
        }
        let Ok(file) = SetupFile::read(&entry.path()) else { continue };
        if file.expired(now) {
            found.expired = true;
            continue;
        }
        // Add machine pressed twice: the later code is the one still shown.
        let same = |other: &&mut SetupFile| other.relay == file.relay && other.pin == file.pin && other.many == file.many;
        match found.usable.iter_mut().find(same) {
            Some(other) if other.expires_at < file.expires_at => *other = file,
            Some(_) => {}
            None => found.usable.push(file),
        }
    }
    found.usable.sort_by(|a, b| a.relay.cmp(&b.relay).then_with(|| a.pin.cmp(&b.pin)).then(a.many.cmp(&b.many)));
    found.expired &= found.usable.is_empty();
    found
}

pub fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exactly what dashboard/src/setupFile.test.ts expects the dashboard to
    // write: change both together.
    const FROM_DASHBOARD: &str = r#"{
  "hawkSetup": 1,
  "relay": "relay.example.com:8443",
  "pin": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
  "code": "7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J",
  "expiresAt": 1800000000
}
"#;

    /// And one for many machines.
    const FOR_MANY: &str = r#"{
  "hawkSetup": 1,
  "relay": "relay.example.com",
  "pin": null,
  "code": "hawk-key-1.f1.a-b_c.Dd",
  "expiresAt": 1800000000,
  "settings": {
    "remote.loosen": "auto"
  }
}
"#;

    #[test]
    fn reads_one_for_many_machines() {
        let read = SetupFile::parse(FOR_MANY).unwrap();
        assert!(read.many && read.code == "hawk-key-1.f1.a-b_c.Dd" && read.settings["remote.loosen"] == "auto");
        assert!(SetupFile::parse(&FOR_MANY.replace("auto", "always")).unwrap_err().contains("remote.loosen is always"));
        assert!(!SetupFile::parse(FROM_DASHBOARD).unwrap().many);
    }

    fn file(relay: &str, expires_at: i64) -> String {
        format!(r#"{{"hawkSetup":1,"relay":"{relay}","pin":null,"code":"AB-{expires_at}","expiresAt":{expires_at}}}"#)
    }

    #[test]
    fn reads_what_the_dashboard_writes() {
        let read = SetupFile::parse(FROM_DASHBOARD).unwrap();
        assert_eq!(read.relay, "relay.example.com:8443");
        assert_eq!(read.pin.as_deref(), Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="));
        assert_eq!(read.code, "7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J");
        assert!(!read.expired(1_799_999_999));
        assert!(read.expired(1_800_000_000));
    }

    #[test]
    fn refuses_anything_else() {
        assert!(SetupFile::parse("{}").is_err());
        assert!(SetupFile::parse("not json").is_err());
        assert!(SetupFile::parse(&" ".repeat(5000)).is_err());
        assert!(SetupFile::parse(&FROM_DASHBOARD.replace("AAA=", "AAA")).unwrap_err().contains("pin"));
        assert!(SetupFile::parse(&FROM_DASHBOARD.replace("7K3QD", "7K3 & ")).unwrap_err().contains("code"));
        assert!(SetupFile::parse(&FROM_DASHBOARD.replace("relay.example.com:8443", "http://x")).is_err());
        assert!(SetupFile::parse(&FROM_DASHBOARD.replace("\"hawkSetup\": 1", "\"hawkSetup\": 2")).unwrap_err().contains("newer"));
    }

    #[test]
    fn finds_the_ones_beside_it() {
        let folder = std::env::temp_dir().join(format!("hawk-setup-files-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        assert_eq!(find(&folder, 100), Found::default());

        write("hawk-setup-a.example.json", &file("a.example", 50));
        assert_eq!(find(&folder, 100), Found { usable: vec![], expired: true });

        write("hawk-setup-a.example (1).json", &file("a.example", 200));
        write("hawk-setup-a.example (2).json", &file("a.example", 300));
        write("hawk-setup-b.example.json", &file("b.example", 200));
        write("hawk-setup-b.example (1).json", &FOR_MANY.replace("relay.example.com", "b.example"));
        write("hawk-setup-broken.json", "{");
        write("other.json", &file("c.example", 200));
        let found = find(&folder, 100);
        std::fs::remove_dir_all(&folder).unwrap();
        let relays: Vec<_> = found.usable.iter().map(|file| (file.relay.as_str(), file.expires_at)).collect();
        assert_eq!(relays, [("a.example", 300), ("b.example", 200), ("b.example", 1_800_000_000)]);
        assert!(!found.expired);
    }
}
