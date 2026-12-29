//! The one address the line carries to: a scheme, a host, a port and a base URL, read once.

use url::{Host, Url};

use crate::line::head::climbs;

/// The longest base URL taken.
const LONGEST_BASE: usize = 1024;

/// The address of the one server requests are carried to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Address {
    /// Whether it is reached over TLS.
    encrypted: bool,
    /// Its host.
    host: Host,
    /// Its port.
    port: u16,
    /// Its base URL, without a slash at its end; empty where it has none.
    base: String,
}

impl Address {
    /// The address `text` writes.
    ///
    /// # Errors
    ///
    /// What is wrong with it, without repeating it.
    pub(crate) fn read(text: &str) -> Result<Self, &'static str> {
        if climbs(text) || !text.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err("is not written plainly");
        }
        let url = Url::parse(text).map_err(|_| "is not an address")?;
        let encrypted = match url.scheme() {
            "http" => false,
            "https" => true,
            _ => return Err("is neither http nor https"),
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err("names a user, and the line holds no credential");
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err("carries more than a host, a port and a base URL");
        }
        let base = url.path().trim_end_matches('/');
        if base.len() > LONGEST_BASE {
            return Err("has a base URL that is too long");
        }
        let (host, port) = url
            .host()
            .zip(url.port_or_known_default())
            .ok_or("names no host")?;
        Ok(Self {
            encrypted,
            host: host.to_owned(),
            port,
            base: base.to_owned(),
        })
    }

    /// Whether it is reached over TLS.
    pub(crate) const fn encrypted(&self) -> bool {
        self.encrypted
    }

    /// Its host.
    pub(crate) const fn host(&self) -> &Host {
        &self.host
    }

    /// Its port.
    pub(crate) const fn port(&self) -> u16 {
        self.port
    }

    /// Its scheme.
    pub(crate) const fn scheme(&self) -> &'static str {
        if self.encrypted {
            "https"
        } else {
            "http"
        }
    }

    /// Whether its host is a name rather than a number.
    pub(crate) const fn named(&self) -> bool {
        matches!(self.host, Host::Domain(_))
    }

    /// Its host as a request names it, with its port where that is not the scheme's own.
    pub(crate) fn authority(&self) -> String {
        match (self.encrypted, self.port) {
            (true, 443) | (false, 80) => self.host.to_string(),
            _ => format!("{}:{}", self.host, self.port),
        }
    }

    /// `target`, a path and its query, beneath its base URL.
    pub(crate) fn beneath(&self, target: &str) -> String {
        format!("{}{target}", self.base)
    }

    /// `target` without its base URL in front, or as it is where it does not begin with one.
    pub(crate) fn without_base(&self, target: &str) -> String {
        let rest = target.strip_prefix(self.base.as_str());
        match rest.filter(|_| !self.base.is_empty()) {
            Some(rest) if rest.starts_with('/') => rest.to_owned(),
            Some(rest) if rest.is_empty() || rest.starts_with(['?', '#']) => format!("/{rest}"),
            _ => target.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests;
