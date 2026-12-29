//! Whether to believe the relay about a machine's key: only if it's in its
//! fleet's list, and that's the fleet of someone this account knows.

use crate::account::Identity;
use crate::crypto::{from_base64, to_base64};
use crate::fleet::Fleet;
use crate::protocol::Machine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TrustError {
    /// Whoever enrolled it hasn't put it in their fleet yet.
    #[error("this machine hasn't been added yet")]
    NotAdded,
    #[error("the fleet it's said to be in doesn't have this machine")]
    NotListed,
    /// Either they really have a new key, or someone is in the middle:
    /// for people to settle by comparing fingerprints.
    #[error("the owner's key isn't the one seen before")]
    OwnerKeyChanged,
    /// The relay says it's somebody's, and their fleet that it's another's.
    #[error("this machine isn't in its owner's fleet")]
    NotTheirs,
}

/// A machine key its fleet vouches for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedMachine {
    pub(crate) id: String,
    pub(crate) key: Vec<u8>,
    /// The newest change to its fleet this device knows, for the machine to
    /// have it too before it lets anyone in.
    pub(crate) number: u64,
    /// The owner's key when it was seen for the first time. Store it under
    /// `owner_email` and pass it to [`check`] from then on.
    pub first_seen_owner: Option<Vec<u8>>,
}

impl TrustedMachine {
    pub fn key(&self) -> &[u8] {
        &self.key
    }
}

/// `fleet` is the one the machine is said to be in, from its list, and
/// `pinned_owner` the key stored for the machine's `owner_email`, if any; it
/// isn't used for one's own machines.
pub fn check(
    identity: &Identity,
    machine: &Machine,
    fleet: &Fleet,
    pinned_owner: Option<&[u8]>,
) -> Result<TrustedMachine, TrustError> {
    if machine.fleet.is_none() {
        return Err(TrustError::NotAdded);
    }
    let mine = fleet.owner == to_base64(identity.public_key());
    // Whose it says it is, is what people go by.
    if mine != machine.owner || !mine && fleet.owner_address != machine.owner_email {
        return Err(if machine.owner { TrustError::OwnerKeyChanged } else { TrustError::NotTheirs });
    }
    let owner = from_base64(&fleet.owner).map_err(|_| TrustError::NotTheirs)?;
    if !mine && pinned_owner.is_some_and(|pinned| pinned != owner) {
        return Err(TrustError::OwnerKeyChanged);
    }
    let listed = fleet.machines.get(&machine.id).filter(|_| machine.fleet.as_ref() == Some(&fleet.id));
    let key = listed.and_then(|listed| from_base64(&listed.key).ok()).ok_or(TrustError::NotListed)?;
    let first_seen_owner = (!mine && pinned_owner.is_none()).then_some(owner);
    Ok(TrustedMachine { id: machine.id.clone(), key, number: fleet.number, first_seen_owner })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fleet;

    /// Their fleet, `home`, with a machine called `m1` that has this key.
    pub fn fleet(owner: &Identity, email: &str, key: &str) -> Vec<crate::statement::Signed> {
        let person = to_base64(owner.public_key());
        let first = owner.sign(fleet::create("home", &person, email, email, 0));
        let fields = [("id", "m1"), ("key", key), ("into", "home")];
        let add = owner.sign(Fleet::start(&first).unwrap().next(&person, 0, "add-machine", &fields));
        vec![first, add]
    }

    fn machine(owner: bool) -> Machine {
        serde_json::from_value(serde_json::json!({
            "id": "m1", "name": "PC", "hostname": "PC", "ownerEmail": "o@example.com", "owner": owner, "online": true,
            "fleet": "home", "permissions": [], "publicKey": "what the relay says",
        }))
        .unwrap()
    }

    fn theirs(owner: &Identity, email: &str) -> (Fleet, Vec<u8>) {
        let key = Identity::generate().public_key().to_vec();
        (Fleet::read(&fleet(owner, email, &to_base64(&key))).0.unwrap(), key)
    }

    #[test]
    fn owners_trust_only_their_own_fleet() {
        let (me, other) = (Identity::generate(), Identity::generate());
        let (mine, key) = theirs(&me, "o@example.com");
        let trusted = check(&me, &machine(true), &mine, None).unwrap();
        assert_eq!((trusted.first_seen_owner, trusted.key, trusted.number), (None, key, 2));
        let (another, _) = theirs(&other, "o@example.com");
        assert_eq!(check(&me, &machine(true), &another, None), Err(TrustError::OwnerKeyChanged));
        // Nor does one's own pass for somebody else's.
        assert_eq!(check(&me, &machine(false), &mine, None), Err(TrustError::NotTheirs));
    }

    #[test]
    fn others_pin_the_owner_on_first_sight() {
        let (me, owner, attacker) = (Identity::generate(), Identity::generate(), Identity::generate());
        let ((good, _), (bad, _)) = (theirs(&owner, "o@example.com"), theirs(&attacker, "o@example.com"));
        let first = check(&me, &machine(false), &good, None).unwrap().first_seen_owner.unwrap();
        assert_eq!(first, owner.public_key());
        assert_eq!(check(&me, &machine(false), &good, Some(&first)).unwrap().first_seen_owner, None);
        assert_eq!(check(&me, &machine(false), &bad, Some(&first)), Err(TrustError::OwnerKeyChanged));
        let (renamed, _) = theirs(&attacker, "someone@example.com");
        assert_eq!(check(&me, &machine(false), &renamed, None), Err(TrustError::NotTheirs));
    }

    #[test]
    fn only_what_the_list_has_counts() {
        let me = Identity::generate();
        let (mine, _) = theirs(&me, "o@example.com");
        let with = |change: fn(&mut Machine)| {
            let mut machine = machine(true);
            change(&mut machine);
            check(&me, &machine, &mine, None).map(drop)
        };
        assert_eq!(with(|_| {}), Ok(()));
        assert_eq!(with(|machine| machine.id = "m2".into()), Err(TrustError::NotListed));
        assert_eq!(with(|machine| machine.fleet = Some("another".into())), Err(TrustError::NotListed));
        assert_eq!(with(|machine| machine.fleet = None), Err(TrustError::NotAdded));
    }
}
