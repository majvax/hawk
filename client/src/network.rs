//! Networks and addresses, as the relay's settings have them. hawk-setup reads
//! this file as its own, so it only takes the standard library.

use std::net::IpAddr;

/// A network in CIDR notation, or a single address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    base: IpAddr,
    prefix: u8,
}

impl Network {
    /// Strict: a typo here changes who is believed, so anything odd is an
    /// error rather than a guess.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let base: IpAddr = address.parse().map_err(|_| format!("{text:?} isn't an IP address or a CIDR network"))?;
        if base.to_canonical() != base {
            return Err(format!("{text:?}: write IPv4 networks as IPv4"));
        }
        let bits = if base.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            None => bits,
            Some(prefix) => prefix
                .parse()
                .ok()
                .filter(|prefix| *prefix <= bits)
                .ok_or_else(|| format!("{text:?}: the prefix has to be 0 to {bits}"))?,
        };
        let first = mask(base, prefix);
        if first != base {
            return Err(format!("{text:?} has bits set past its prefix: did you mean {first}/{prefix}?"));
        }
        Ok(Self { base, prefix })
    }

    /// A /0: every address there is.
    pub fn is_everything(&self) -> bool {
        self.prefix == 0
    }

    /// The network an address is likely to move within: its /24, or for
    /// IPv6 its /48.
    pub fn around(address: IpAddr) -> Self {
        let address = address.to_canonical();
        let prefix = if address.is_ipv4() { 24 } else { 48 };
        Self { base: mask(address, prefix), prefix }
    }

    /// Comma separated, as the settings have them; empty when unset.
    pub fn parse_list(text: Option<&str>) -> Result<Vec<Self>, String> {
        text.unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(Self::parse)
            .collect()
    }

    /// `address` has to be canonical (IPv4, not IPv4-mapped IPv6).
    pub fn contains(&self, address: IpAddr) -> bool {
        address.is_ipv4() == self.base.is_ipv4() && mask(address, self.prefix) == self.base
    }
}

/// As [`Network::parse`] reads it: a single address without its prefix.
impl std::fmt::Display for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let whole = if self.base.is_ipv4() { 32 } else { 128 };
        if self.prefix == whole { write!(f, "{}", self.base) } else { write!(f, "{}/{}", self.base, self.prefix) }
    }
}

/// The address with every bit past the prefix cleared.
fn mask(address: IpAddr, prefix: u8) -> IpAddr {
    let prefix = u32::from(prefix);
    match address {
        IpAddr::V4(v4) => IpAddr::V4((v4.to_bits() & u32::MAX.checked_shl(32 - prefix).unwrap_or(0)).into()),
        IpAddr::V6(v6) => IpAddr::V6((v6.to_bits() & u128::MAX.checked_shl(128 - prefix).unwrap_or(0)).into()),
    }
}
