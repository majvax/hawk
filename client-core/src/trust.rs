//! Whether to believe the relay about a machine's key: only if the machine's
//! owner signed it, with a key this account already trusts.

use crate::account::Identity;
use crate::crypto::{from_base64, is_public_key};
use crate::protocol::{Machine, Role};
use crate::statement;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TrustError {
    #[error("this machine has to be enrolled again")]
    ReEnroll,
    #[error("the owner hasn't confirmed this machine's key yet")]
    Unendorsed,
    /// Either they really have a new key, or someone is in the middle:
    /// for people to settle by comparing fingerprints.
    #[error("the owner's key isn't the one seen before")]
    OwnerKeyChanged,
    #[error("this machine's key isn't signed by its owner")]
    BadEndorsement,
}

/// A machine key its owner vouched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedMachine {
    pub(crate) id: String,
    pub(crate) key: Vec<u8>,
    /// The owner's key when it was seen for the first time. Store it under
    /// `owner_email` and pass it to [`check`] from then on.
    pub first_seen_owner: Option<Vec<u8>>,
}

impl TrustedMachine {
    pub fn key(&self) -> &[u8] {
        &self.key
    }
}

/// `pinned_owner` is the key stored for the machine's `owner_email`, if any;
/// it isn't used for one's own machines.
pub fn check(identity: &Identity, machine: &Machine, pinned_owner: Option<&[u8]>) -> Result<TrustedMachine, TrustError> {
    let (Some(public_key), Some(owner_key)) = (&machine.public_key, &machine.owner_public_key) else {
        return Err(TrustError::ReEnroll);
    };
    let endorsement = machine.endorsement.as_ref().ok_or(TrustError::Unendorsed)?;
    let owner = from_base64(owner_key).map_err(|_| TrustError::BadEndorsement)?;
    let expected = if machine.role == Role::Owner { Some(identity.public_key()) } else { pinned_owner };
    if expected.is_some_and(|expected| expected != owner) {
        return Err(TrustError::OwnerKeyChanged);
    }
    let key = from_base64(public_key).map_err(|_| TrustError::BadEndorsement)?;
    if !is_public_key(&key) || !statement::verify(&owner, &statement::machine(&machine.id, public_key), endorsement) {
        return Err(TrustError::BadEndorsement);
    }
    Ok(TrustedMachine { id: machine.id.clone(), key, first_seen_owner: expected.is_none().then_some(owner) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::to_base64;

    fn machine(owner: &Identity, role: &str) -> Machine {
        let key = to_base64(Identity::generate().public_key());
        serde_json::from_value(serde_json::json!({
            "id": "m1", "name": "PC", "hostname": "PC", "ownerEmail": "o@example.com", "role": role, "online": true,
            "publicKey": key, "ownerPublicKey": to_base64(owner.public_key()),
            "endorsement": owner.sign(statement::machine("m1", &key)).signature,
        }))
        .unwrap()
    }

    #[test]
    fn owners_trust_only_their_own_signature() {
        let (me, other) = (Identity::generate(), Identity::generate());
        assert_eq!(check(&me, &machine(&me, "owner"), None).unwrap().first_seen_owner, None);
        assert_eq!(check(&me, &machine(&other, "owner"), None), Err(TrustError::OwnerKeyChanged));
    }

    #[test]
    fn others_pin_the_owner_on_first_sight() {
        let (me, owner, attacker) = (Identity::generate(), Identity::generate(), Identity::generate());
        let first = check(&me, &machine(&owner, "control"), None).unwrap().first_seen_owner.unwrap();
        assert_eq!(first, owner.public_key());
        assert_eq!(check(&me, &machine(&owner, "control"), Some(&first)).unwrap().first_seen_owner, None);
        assert_eq!(check(&me, &machine(&attacker, "control"), Some(&first)), Err(TrustError::OwnerKeyChanged));
    }

    #[test]
    fn a_swapped_machine_key_or_id_is_refused() {
        let me = Identity::generate();
        let mut swapped = machine(&me, "owner");
        swapped.public_key = Some(to_base64(Identity::generate().public_key()));
        assert_eq!(check(&me, &swapped, None), Err(TrustError::BadEndorsement));
        let mut renamed = machine(&me, "owner");
        renamed.id = "m2".into();
        assert_eq!(check(&me, &renamed, None), Err(TrustError::BadEndorsement));
        let mut unsigned = machine(&me, "owner");
        unsigned.endorsement = None;
        assert_eq!(check(&me, &unsigned, None), Err(TrustError::Unendorsed));
    }
}
