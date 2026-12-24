//! Proving to the authority that the relay's name is ours with a DNS record
//! (DNS-01, RFC 8555 section 8.4), for relays it can't reach on port 443.
//!
//! `HAWK_ACME_DNS` names a file that says who hosts the domain, and with
//! which keys:
//!
//! ```toml
//! provider = "ovh"
//! application_key = "…"
//! application_secret = "…"
//! consumer_key = "…"
//! ```
//!
//! A built-in provider is a file here with two functions, `add` and `remove`
//! a TXT record, and an entry in [`Settings`]. [`script`] has the rest:
//! acme.sh's providers, and a program of the admin's own.

mod cloudflare;
mod http;
pub mod lookup;
mod ovh;
mod script;

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

/// Adding or removing a record.
const TIMEOUT: Duration = Duration::from_secs(120);
/// How long others may keep a record, in seconds. It's gone within minutes.
const TTL: u32 = 120;

/// The file, whole.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "provider", deny_unknown_fields)]
pub enum Settings {
    #[serde(rename = "ovh")]
    Ovh(ovh::Keys),
    #[serde(rename = "cloudflare")]
    Cloudflare(cloudflare::Keys),
    #[serde(rename = "acme.sh")]
    AcmeSh(script::AcmeSh),
    #[serde(rename = "program")]
    Program(script::Program),
}

/// Never the keys: this ends up in logs.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Settings({})", self.name())
    }
}

/// A record that was added, for removing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub value: String,
    /// The provider's own name for it, if it has one.
    id: String,
}

impl Settings {
    pub fn read(path: &Path) -> Result<Self, String> {
        let at = |error: String| format!("{}: {error}", path.display());
        let text = std::fs::read_to_string(path).map_err(|error| at(error.to_string()))?;
        Self::parse(&text).map_err(at)
    }

    fn parse(text: &str) -> Result<Self, String> {
        // Only the message: the whole error quotes the line, and its key.
        let settings: Self = toml::from_str(text).map_err(|error| error.message().to_owned())?;
        match &settings {
            Self::Ovh(keys) => keys.check(),
            Self::Cloudflare(keys) => keys.check(),
            Self::AcmeSh(script) => script.check(),
            Self::Program(program) => program.check(),
        }?;
        Ok(settings)
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Ovh(_) => "OVH",
            Self::Cloudflare(_) => "Cloudflare",
            Self::AcmeSh(_) => "acme.sh",
            Self::Program(_) => "a program",
        }
    }

    /// Publishes a TXT record. `scratch` is a folder scripts may write in.
    pub async fn add(&self, name: &str, value: &str, scratch: &Path) -> Result<Record, String> {
        let add = async {
            match self {
                Self::Ovh(keys) => ovh::add(keys, name, value).await,
                Self::Cloudflare(keys) => cloudflare::add(keys, name, value).await,
                Self::AcmeSh(script) => script.run("add", name, value, scratch).await.map(|()| String::new()),
                Self::Program(program) => program.run("add", name, value, scratch).await.map(|()| String::new()),
            }
        };
        let id = self.in_time(add).await?;
        Ok(Record { name: name.to_owned(), value: value.to_owned(), id })
    }

    pub async fn remove(&self, record: &Record, scratch: &Path) -> Result<(), String> {
        let Record { name, value, id } = record;
        let remove = async {
            match self {
                Self::Ovh(keys) => ovh::remove(keys, id).await,
                Self::Cloudflare(keys) => cloudflare::remove(keys, id).await,
                Self::AcmeSh(script) => script.run("rm", name, value, scratch).await,
                Self::Program(program) => program.run("remove", name, value, scratch).await,
            }
        };
        self.in_time(remove).await
    }

    async fn in_time<T>(&self, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        tokio::time::timeout(TIMEOUT, work).await.unwrap_or_else(|_| Err(format!("{} took too long", self.name())))
    }
}

/// The zones `name` may be in, the longest first, with what's left of the
/// name. Asked one by one: a key limited to one zone can't list them.
fn zones(name: &str) -> impl Iterator<Item = (&str, &str)> {
    name.match_indices('.')
        .map(|(dot, _)| (&name[..dot], &name[dot + 1..]))
        .filter(|(_, zone)| zone.contains('.'))
}

/// A key as it can go in a request.
fn check_key(field: &str, key: &str) -> Result<(), String> {
    if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(format!("{field} is empty, or has characters a key doesn't"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_provider() {
        let ovh = "provider = \"ovh\"\napplication_key = \"a\"\napplication_secret = \"b\"\nconsumer_key = \"c\"\n";
        for (text, name) in [
            (ovh, "OVH"),
            (&format!("{ovh}endpoint = \"ovh-ca\""), "OVH"),
            ("provider = \"cloudflare\"\napi_token = \"t\"", "Cloudflare"),
            ("provider = \"acme.sh\"\napi = \"dns_gandi_livedns\"\n[env]\nGANDI_LIVEDNS_TOKEN = \"t\"", "acme.sh"),
            ("provider = \"program\"\npath = \"/usr/local/bin/dns\"", "a program"),
        ] {
            assert_eq!(Settings::parse(text).unwrap().name(), name, "{text}");
        }
    }

    #[test]
    fn says_what_is_wrong_without_the_keys() {
        for (text, said) in [
            ("", "provider"),
            ("provider = \"gandi\"", "`ovh`, `cloudflare`, `acme.sh`, `program`"),
            ("provider = \"ovh\"\napplication_key = \"hunter2\"\nconsumer_key = \"hunter2\"", "application_secret"),
            ("provider = \"cloudflare\"\napi_token = \"hunter2\"\ntoken = \"hunter2\"", "`token`"),
            ("provider = \"cloudflare\"\napi_token = \"hunter2", "string"),
            ("provider = \"cloudflare\"\napi_token = \"hunter2 \"", "api_token"),
            ("provider = \"cloudflare\"\napi_token = \"\"", "api_token"),
            (
                "provider = \"ovh\"\nendpoint = \"ovh\"\napplication_key = \"hunter2\"\napplication_secret = \"b\"\nconsumer_key = \"c\"",
                "ovh-eu",
            ),
            ("provider = \"acme.sh\"\napi = \"gandi; reboot\"", "dns_"),
            ("provider = \"program\"\npath = \"dns\"", "whole path"),
        ] {
            let error = Settings::parse(text).unwrap_err();
            assert!(error.contains(said), "{text}: {error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
        let settings = Settings::parse("provider = \"cloudflare\"\napi_token = \"hunter2\"").unwrap();
        assert!(!format!("{settings:?}").contains("hunter2"));
    }

    #[test]
    fn looks_for_the_zone_from_the_longest() {
        let found: Vec<_> = zones("_acme-challenge.relay.example.com").collect();
        assert_eq!(
            found,
            [("_acme-challenge", "relay.example.com"), ("_acme-challenge.relay", "example.com")]
        );
    }
}
