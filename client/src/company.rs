//! What a new relay is told of the company it's for: its name, its sites, and
//! who runs the relay first. hawk-setup asks, the relay keeps it
//! (relay/src/company.rs), and that person's device makes the fleet of it
//! ([`crate::fleets::set_up`]): what's in a fleet is signed by people.
//!
//! hawk-setup reads this file as its own, so it takes nothing else of this
//! crate.

use serde::{Deserialize, Serialize};

pub const NAME: &str = "HAWK_COMPANY";
pub const SITES: &str = "HAWK_SITES";
pub const FIRST_ADMIN: &str = "HAWK_FIRST_ADMIN";

/// Each takes a change to its fleet.
const MAX_SITES: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Company {
    /// Its fleet's.
    pub name: String,
    /// Each a fleet inside it.
    pub sites: Vec<String>,
}

/// Who and what a relay without any account starts with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct First {
    pub company: Option<Company>,
    /// Whom the first account is for: only their address can have it.
    pub admin: Option<String>,
}

impl First {
    /// `sites` have commas between them. What's empty isn't said.
    pub fn read(name: &str, sites: &str, admin: &str) -> Result<Self, String> {
        let name = name_of(name)?;
        let mut all: Vec<String> = Vec::new();
        for site in sites.split([',', '\n']) {
            let Some(site) = name_of(site)? else { continue };
            if all.iter().any(|other| other.to_lowercase() == site.to_lowercase()) {
                return Err(format!("{site:?} is there twice"));
            }
            all.push(site);
        }
        if all.len() > MAX_SITES {
            return Err(format!("at most {MAX_SITES} sites to begin with"));
        }
        let company = match name {
            Some(name) => Some(Company { name, sites: all }),
            None if all.is_empty() => None,
            None => return Err("the sites are in the company's fleet, which needs a name".to_owned()),
        };
        let admin = admin.trim().to_lowercase();
        if !admin.is_empty() && !is_email(&admin) {
            return Err(format!("{admin:?} isn't an email address"));
        }
        Ok(Self { company, admin: Some(admin).filter(|admin| !admin.is_empty()) })
    }

    /// As [`First::read`] takes them.
    pub fn variables(&self) -> [(&'static str, String); 3] {
        let company = self.company.clone().unwrap_or_default();
        [
            (NAME, company.name),
            (SITES, company.sites.join(", ")),
            (FIRST_ADMIN, self.admin.clone().unwrap_or_default()),
        ]
    }
}

/// None if it's empty. A fleet can't have any other name either
/// (crate::fleet).
fn name_of(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.len() > 200 || text.chars().any(char::is_control) {
        return Err(format!("{:?} is too long for a name, or has a line break in it", text.chars().take(40).collect::<String>()));
    }
    Ok(Some(text.to_owned()).filter(|text| !text.is_empty()))
}

pub fn is_email(text: &str) -> bool {
    text.len() <= 254
        && text.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.') && !host.contains('@'))
        && !text.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let first = First::read(" Example, Inc. ", "Paris, Lyon,\n , New York", "Kim@Example.com").unwrap();
        let company = Company { name: "Example, Inc.".into(), sites: ["Paris", "Lyon", "New York"].map(Into::into).into() };
        assert_eq!(first, First { company: Some(company), admin: Some("kim@example.com".into()) });
        let [name, sites, admin] = first.variables().map(|(_, value)| value);
        assert_eq!(First::read(&name, &sites, &admin), Ok(first));
        assert_eq!(First::read("", " , ", ""), Ok(First::default()));
        assert!(First::default().variables().iter().all(|(_, value)| value.is_empty()));
    }

    #[test]
    fn says_what_cant_be() {
        let many = (0..=MAX_SITES).map(|site| site.to_string()).collect::<Vec<_>>().join(",");
        for (name, sites, admin, why) in [
            ("", "Paris", "", "needs a name"),
            ("Example", "Paris, paris", "", "twice"),
            ("Example", &many, "", "at most"),
            ("Ex\u{7}ample", "", "", "line break"),
            (&"a".repeat(201), "", "", "too long"),
            ("", "", "kim", "isn't an email"),
            ("", "", "kim@ex ample.com", "isn't an email"),
            ("", "", "kim@lee@example.com", "isn't an email"),
        ] {
            let error = First::read(name, sites, admin).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
    }
}
