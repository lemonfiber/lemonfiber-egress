//! The hosts an egress carries its service to, as lemonfiber hands them over.

use std::fmt;

/// The variable lemonfiber hands the hosts over in.
pub(crate) const VARIABLE: &str = "EGRESS_HOSTS";

/// The one port a tunnel is carried to.
pub(crate) const PORT: u16 = 443;

/// The longest a host name may be.
const LONGEST: usize = 253;

/// The longest one label of a host name may be.
const LONGEST_LABEL: usize = 63;

/// The hosts a tunnel may be opened to, each a lowercase DNS name of two labels or more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hosts(Vec<String>);

/// Why the hosts handed over cannot be carried to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unreadable {
    /// The variable is not set.
    Unset,
    /// It names no host.
    Empty,
    /// It names something that is not a lowercase DNS name of two labels or more.
    NotAHost(String),
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unset => write!(f, "{VARIABLE} is not set, so there is nowhere to carry"),
            Self::Empty => write!(f, "{VARIABLE} names no host, so there is nowhere to carry"),
            Self::NotAHost(named) => write!(
                f,
                "{VARIABLE} names {named:?}, which is not a lowercase host name of two labels or more"
            ),
        }
    }
}

impl Hosts {
    /// The hosts `handed` names, comma-separated, or why they cannot be carried to.
    pub(crate) fn read(handed: Option<&str>) -> Result<Self, Unreadable> {
        let handed = handed.ok_or(Unreadable::Unset)?;
        let named: Vec<&str> = handed.split(',').filter(|one| !one.is_empty()).collect();
        if named.is_empty() {
            return Err(Unreadable::Empty);
        }
        named
            .into_iter()
            .map(|one| {
                if is_host(one) {
                    Ok(one.to_owned())
                } else {
                    Err(Unreadable::NotAHost(one.to_owned()))
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }

    /// The host `authority` names, where it is one of these at [`PORT`], named exactly
    /// save for case.
    pub(crate) fn carried(&self, authority: &str) -> Option<&str> {
        let (host, port) = authority.rsplit_once(':')?;
        if port != PORT.to_string() {
            return None;
        }
        self.0
            .iter()
            .find(|one| one.eq_ignore_ascii_case(host))
            .map(String::as_str)
    }
}

/// Whether `name` is a lowercase DNS name of two labels or more, and not an address.
fn is_host(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    name.len() <= LONGEST
        && labels.len() >= 2
        && labels.iter().all(|label| is_label(label))
        && labels
            .last()
            .is_some_and(|top| !top.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether `label` is one label of a lowercase DNS name.
fn is_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= LONGEST_LABEL
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(test)]
mod tests;
