//! The addresses of the engine's host, as lemonfiber hands them over: no tunnel is carried
//! to one, since a name standing for the host's own address would carry the service to
//! the host at an address no range of the inside covers.

use std::fmt;
use std::net::IpAddr;

/// The variable lemonfiber hands the engine's host's addresses over in.
pub(crate) const VARIABLE: &str = "EGRESS_HOST_ADDRESSES";

/// The addresses of the engine's host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Machine(Vec<IpAddr>);

/// Why the addresses handed over cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unreadable {
    /// The variable is not set.
    Unset,
    /// It names no address.
    Empty,
    /// It names something that is not an address.
    NotAnAddress(String),
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unset => write!(
                f,
                "{VARIABLE} is not set, so the host's own addresses cannot be refused"
            ),
            Self::Empty => write!(
                f,
                "{VARIABLE} names no address, so the host's own addresses cannot be refused"
            ),
            Self::NotAnAddress(named) => {
                write!(f, "{VARIABLE} names {named:?}, which is not an address")
            }
        }
    }
}

impl Machine {
    /// The addresses `handed` names, comma-separated, or why they cannot be read.
    pub(crate) fn read(handed: Option<&str>) -> Result<Self, Unreadable> {
        let handed = handed.ok_or(Unreadable::Unset)?;
        let named: Vec<&str> = handed.split(',').filter(|one| !one.is_empty()).collect();
        if named.is_empty() {
            return Err(Unreadable::Empty);
        }
        Self::of(&named).map_err(|one| Unreadable::NotAnAddress(one.to_owned()))
    }

    /// The addresses `named` writes, or the first that is not one.
    pub(crate) fn of<'a>(named: &[&'a str]) -> Result<Self, &'a str> {
        named
            .iter()
            .map(|one| {
                one.parse::<IpAddr>()
                    .map(|address| address.to_canonical())
                    .map_err(|_| *one)
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }

    /// Whether it has no address.
    pub(crate) const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `address` is one of the host's, an IPv6 address carrying an IPv4 one read
    /// as that IPv4 address.
    pub(crate) fn holds(&self, address: IpAddr) -> bool {
        self.0.contains(&address.to_canonical())
    }
}

#[cfg(test)]
mod tests;
