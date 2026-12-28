//! Who may come in: the machine's owner, and whoever the owner signed a grant
//! for. What each may do then, hub.rs says. The relay only passes the signatures on; every rule here is
//! agent/windows/service/e2e.cpp's.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use hawk_client::crypto::{from_base64, sha256, to_base64};
use hawk_client::statement::{self, Signed};
use serde::{Deserialize, Serialize};

/// How long a one-viewing share still works after its viewer left, for a
/// dashboard that lost its connection.
const SINGLE_VIEW_GRACE: i64 = 60;

/// What the owner's signatures have said so far, kept so that a relay can't
/// bring back an old grant after a newer one or a revocation.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Access {
    /// By viewer's key: when their newest grant was issued (ms).
    latest_grant: BTreeMap<String, i64>,
    /// By viewer's key: when their newest revocation was issued (ms).
    revoked: BTreeMap<String, i64>,
    /// One-viewing grants, by hash: when they were used (s).
    used: BTreeMap<String, i64>,
}

/// Someone let in, and on what terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// Their identity key, base64.
    pub key: String,
    pub role: &'static str,
    /// When their grant was issued (ms); 0 for the owner.
    pub issued: i64,
    /// When it ends (unix seconds).
    pub not_after: Option<i64>,
    /// The hash of a one-viewing grant.
    pub single_view: Option<String>,
    /// Whether they may read this computer's numbers.
    pub analytics: bool,
}

impl Admission {
    /// What a shell needs, and a script, whichever way it comes.
    pub fn may_open_shells(&self) -> bool {
        matches!(self.role, "owner" | "dev")
    }
}

pub fn unix_seconds() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

fn get(map: &BTreeMap<String, i64>, key: &str) -> i64 {
    map.get(key).copied().unwrap_or(0)
}

impl Access {
    /// Whether the holder of `viewer_key` may come in, and whether that's
    /// something new to save.
    pub fn admit(
        &mut self,
        machine: &str,
        owner_key: &str,
        viewer_key: &str,
        grant: Option<&Signed>,
        now: i64,
    ) -> Result<(Admission, bool), &'static str> {
        if viewer_key == owner_key {
            let admission = Admission {
                key: viewer_key.into(),
                role: "owner",
                issued: 0,
                not_after: None,
                single_view: None,
                analytics: true,
            };
            return Ok((admission, false));
        }
        const MALFORMED: &str = "the grant is malformed";
        let grant = grant.ok_or("the owner hasn't signed a grant for this account")?;
        let owner = from_base64(owner_key).map_err(|_| "this machine doesn't know its owner")?;
        if !statement::verify(&owner, &grant.statement, &grant.signature) {
            return Err("the grant isn't signed by the owner");
        }
        let fields = statement::parse(&grant.statement, "hawk-grant-v1").ok_or(MALFORMED)?;
        let field = |name| fields.get(name).copied().unwrap_or("");
        // Eight with analytics, which grants from before it don't have.
        if !matches!(fields.len(), 7 | 8) || field("machine") != machine || field("viewer") != viewer_key {
            return Err("the grant is for someone or something else");
        }
        if fields.len() == 8 && !matches!(field("analytics"), "0" | "1") {
            return Err(MALFORMED);
        }
        let issued: i64 = field("issued").parse().map_err(|_| MALFORMED)?;
        let role = match field("role") {
            "dev" => "dev",
            "view" => "view",
            "control" => "control",
            _ => return Err(MALFORMED),
        };
        let time = |name| match field(name) {
            "-" => Ok(None),
            time => time.parse::<i64>().map(Some).map_err(|_| MALFORMED),
        };
        if time("not_before")?.is_some_and(|start| now < start) {
            return Err("this share hasn't started yet");
        }
        let not_after = time("not_after")?;
        if not_after.is_some_and(|end| now >= end) {
            return Err("this share has expired");
        }
        if issued < get(&self.latest_grant, viewer_key) {
            return Err("a newer grant replaced this one");
        }
        if issued <= get(&self.revoked, viewer_key) {
            return Err("access was revoked");
        }
        let single_view = (field("single_view") == "1").then(|| to_base64(&sha256(grant.statement.as_bytes())));
        if let Some(used) = single_view.as_ref().and_then(|id| self.used.get(id))
            && now - used > SINGLE_VIEW_GRACE
        {
            return Err("this one-viewing share was already used");
        }
        let newer = issued > get(&self.latest_grant, viewer_key);
        if newer {
            self.latest_grant.insert(viewer_key.into(), issued);
        }
        let analytics = field("analytics") == "1";
        Ok((Admission { key: viewer_key.into(), role, issued, not_after, single_view, analytics }, newer))
    }

    /// Takes in the owner's revocations; whether any was news.
    pub fn revoke(&mut self, machine: &str, owner_key: &str, revocations: &[Signed]) -> bool {
        let Ok(owner) = from_base64(owner_key) else { return false };
        let mut news = false;
        for revocation in revocations {
            let fields = statement::parse(&revocation.statement, "hawk-revoke-v1")
                .filter(|fields| fields.len() == 3 && fields.get("machine") == Some(&machine))
                .filter(|_| statement::verify(&owner, &revocation.statement, &revocation.signature));
            let Some(fields) = fields else {
                tracing::warn!("ignoring a revocation that isn't the owner's, or isn't for this machine");
                continue;
            };
            let (Some(viewer), Some(Ok(issued))) = (fields.get("viewer"), fields.get("issued").map(|at| at.parse()))
            else {
                continue;
            };
            if issued > get(&self.revoked, viewer) {
                self.revoked.insert((*viewer).to_owned(), issued);
                news = true;
            }
        }
        news
    }

    /// A viewer left: a one-viewing share is used from now; whether that's
    /// something new to save.
    pub fn left(&mut self, admission: &Admission, now: i64) -> bool {
        match &admission.single_view {
            Some(id) if !self.used.contains_key(id) => self.used.insert(id.clone(), now).is_none(),
            _ => false,
        }
    }

    /// Why someone let in earlier may not stay, if so.
    pub fn ended(&self, admission: &Admission, now: i64) -> Option<&'static str> {
        if admission.role == "owner" {
            None
        } else if admission.issued <= get(&self.revoked, &admission.key) {
            Some("access was revoked")
        } else if admission.not_after.is_some_and(|end| now >= end) {
            Some("this share has expired")
        } else if admission.issued < get(&self.latest_grant, &admission.key) {
            Some("a newer grant replaced this one")
        } else {
            None
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use hawk_client::account::Identity;

    const NOW: i64 = 1_800_000_000;

    /// A grant for `viewer`, with some of the usual fields replaced.
    pub fn grant(owner: &Identity, viewer: &str, changes: &[(&str, &str)]) -> Signed {
        let mut fields = vec![
            ("machine", "m1"),
            ("viewer", viewer),
            ("role", "dev"),
            ("not_before", "-"),
            ("not_after", "-"),
            ("single_view", "0"),
            ("issued", "1000"),
            ("analytics", "0"),
        ];
        for (name, value) in changes {
            fields.iter_mut().find(|(field, _)| field == name).unwrap().1 = value;
        }
        owner.sign(statement::build("hawk-grant-v1", &fields))
    }

    pub fn revocation(owner: &Identity, viewer: &str, issued: &str) -> Signed {
        let fields = [("machine", "m1"), ("viewer", viewer), ("issued", issued)];
        owner.sign(statement::build("hawk-revoke-v1", &fields))
    }

    struct Setting {
        owner: Identity,
        owner_key: String,
        viewer: String,
        access: Access,
    }

    impl Setting {
        fn new() -> Self {
            let (owner, viewer) = (Identity::generate(), Identity::generate());
            let (owner_key, viewer) = (to_base64(owner.public_key()), to_base64(viewer.public_key()));
            Self { owner, owner_key, viewer, access: Access::default() }
        }

        fn admit(&mut self, changes: &[(&str, &str)]) -> Result<Admission, &'static str> {
            let grant = grant(&self.owner, &self.viewer, changes);
            self.access.admit("m1", &self.owner_key, &self.viewer, Some(&grant), NOW).map(|(admission, _)| admission)
        }
    }

    #[test]
    fn only_what_the_owner_signed_lets_anyone_in() {
        let mut setting = Setting::new();
        let admission = setting.admit(&[]).unwrap();
        assert_eq!((admission.role, admission.issued, admission.analytics), ("dev", 1000, false));
        assert!(setting.admit(&[("analytics", "1")]).unwrap().analytics);
        for role in ["view", "control"] {
            assert_eq!(setting.admit(&[("role", role)]).unwrap().role, role);
        }

        let Setting { owner_key, viewer, access, .. } = &mut setting;
        assert!(access.admit("m1", owner_key, &owner_key.clone(), None, NOW).is_ok_and(|(who, _)| who.role == "owner"));
        assert!(access.admit("m1", owner_key, viewer, None, NOW).is_err());
        let forged = grant(&Identity::generate(), viewer, &[]);
        assert_eq!(
            access.admit("m1", owner_key, viewer, Some(&forged), NOW),
            Err("the grant isn't signed by the owner")
        );

        let someone_else = to_base64(Identity::generate().public_key());
        for refused in [
            ("machine", "m2"),
            ("viewer", someone_else.as_str()),
            ("role", "owner"),
            ("issued", "soon"),
            ("analytics", "2"),
            ("not_before", "1800000001"),
            ("not_after", "1800000000"),
            ("not_after", ""),
        ] {
            assert!(setting.admit(&[refused]).is_err(), "{refused:?} was let in");
        }
        assert!(setting.admit(&[("not_before", "1800000000"), ("not_after", "1800000001")]).is_ok());
    }

    #[test]
    fn an_old_grant_stays_dead() {
        let mut setting = Setting::new();
        let first = setting.admit(&[]).unwrap();
        assert_eq!(setting.access.ended(&first, NOW), None);
        let second = setting.admit(&[("issued", "2000"), ("not_after", "1800000009")]).unwrap();
        assert!(setting.access.ended(&first, NOW).is_some());
        assert_eq!(setting.admit(&[]), Err("a newer grant replaced this one"));
        assert_eq!(setting.access.ended(&second, NOW), None);
        assert!(setting.access.ended(&second, NOW + 9).is_some());

        let forged = revocation(&Identity::generate(), &setting.viewer, "3000");
        assert!(!setting.access.revoke("m1", &setting.owner_key, &[forged]));
        let revoked = revocation(&setting.owner, &setting.viewer, "3000");
        assert!(!setting.access.revoke("m2", &setting.owner_key, std::slice::from_ref(&revoked)));
        assert!(setting.access.revoke("m1", &setting.owner_key, std::slice::from_ref(&revoked)));
        assert!(!setting.access.revoke("m1", &setting.owner_key, &[revoked]), "nothing new the second time");
        assert_eq!(setting.access.ended(&second, NOW), Some("access was revoked"));
        assert_eq!(setting.admit(&[("issued", "3000")]), Err("access was revoked"));
        assert!(setting.admit(&[("issued", "3001")]).is_ok());
    }

    #[test]
    fn one_viewing_is_one_viewing() {
        let mut setting = Setting::new();
        let once = [("single_view", "1")];
        let admission = setting.admit(&once).unwrap();
        assert!(setting.access.left(&admission, NOW - SINGLE_VIEW_GRACE));
        assert!(setting.admit(&once).is_ok(), "a dropped connection may come back");
        assert!(!setting.access.left(&admission, NOW), "it was used the first time");
        setting.access.used.values_mut().for_each(|used| *used -= 1);
        assert!(setting.admit(&once).is_err());
    }
}
