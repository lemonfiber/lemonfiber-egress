//! What lemonfiber hands the line, read once when it starts.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use crate::line::address::Address;
use crate::line::reaching::stands_somewhere;
use crate::machine::Machine;

/// The variable the server's one address is handed over in.
pub(crate) const ADDRESS: &str = "LINE_ADDRESS";

/// The variable the SHA-256 of the one certificate accepted from that server is handed
/// over in, where no public authority answers for it.
pub(crate) const PIN: &str = "LINE_CERTIFICATE_SHA256";

/// The variable this machine's own addresses are handed over in, the only ones reached
/// without encryption.
pub(crate) const THIS_MACHINE: &str = "LINE_THIS_MACHINE";

/// The variable the one place to go through is handed over in, where a program beside the
/// server carries requests to it.
pub(crate) const THROUGH: &str = "LINE_THROUGH";

/// The variable the SHA-256 of the one certificate accepted there is handed over in.
pub(crate) const THROUGH_PIN: &str = "LINE_THROUGH_CERTIFICATE_SHA256";

/// The variable the address of the stack's guarded door is handed over in, the one proxy
/// that is believed about who asks.
pub(crate) const GUARD: &str = "LINE_GUARD";

/// The variable the plain port is handed over in.
pub(crate) const PORT: &str = "LINE_PORT";

/// The variable the internal TLS port is handed over in.
pub(crate) const TLS_PORT: &str = "LINE_TLS_PORT";

/// The variable the PKCS#12 holding the internal certificate is handed over in, by its path.
pub(crate) const CERTIFICATE: &str = "LINE_CERTIFICATE";

/// How many hexadecimal digits a SHA-256 is written in.
const DIGITS: usize = 64;

/// The one place every connection is opened to instead of the server's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Through {
    /// Where it is.
    pub(crate) at: SocketAddr,
    /// The SHA-256 of the one certificate accepted there.
    pub(crate) pin: String,
}

impl Through {
    /// The place `handed` holds for `address`, or none where it holds neither part of one.
    ///
    /// # Errors
    ///
    /// Which part of it is missing or cannot be read, or that `address` needs none.
    pub(crate) fn read(
        handed: impl Fn(&str) -> Option<String> + Copy,
        address: &Address,
    ) -> Result<Option<Self>, String> {
        let set = |name: &str| handed(name).is_some_and(|value| !value.is_empty());
        if !set(THROUGH) && !set(THROUGH_PIN) {
            return Ok(None);
        }
        let at = required(handed, THROUGH)?
            .parse::<SocketAddr>()
            .ok()
            .filter(|at| at.port() != 0 && stands_somewhere(at.ip().to_canonical()))
            .ok_or_else(|| format!("{THROUGH} is not an address and a port to go through"))?;
        let pin = required(handed, THROUGH_PIN)?;
        if !is_pin(&pin) {
            return Err(format!(
                "{THROUGH_PIN} is not a SHA-256 in lower-case hexadecimal"
            ));
        }
        if address.encrypted() {
            return Err(format!("{THROUGH} is set for an address that is https"));
        }
        Ok(Some(Self { at, pin }))
    }
}

/// What the line was handed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The one address requests are carried to.
    pub(crate) address: Address,
    /// The addresses reached without encryption.
    pub(crate) this_machine: Machine,
    /// The SHA-256 of the one certificate accepted there, where one was agreed to.
    pub(crate) pin: Option<String>,
    /// The one place to go through, where a program beside the server carries to it.
    pub(crate) through: Option<Through>,
    /// The address of the stack's guarded door, where it has one.
    pub(crate) guard: Option<IpAddr>,
    /// The plain port.
    pub(crate) port: u16,
    /// The internal TLS port.
    pub(crate) tls_port: u16,
    /// The PKCS#12 holding the certificate the internal TLS port presents.
    pub(crate) certificate: PathBuf,
}

impl Settings {
    /// What `handed` holds under each name.
    ///
    /// # Errors
    ///
    /// Which of them is missing or cannot be read, never the value handed over.
    pub(crate) fn read(handed: impl Fn(&str) -> Option<String> + Copy) -> Result<Self, String> {
        let address =
            Address::read(&required(handed, ADDRESS)?).map_err(|why| format!("{ADDRESS} {why}"))?;
        let pin = handed(PIN).filter(|pin| !pin.is_empty());
        if pin.as_deref().is_some_and(|pin| !is_pin(pin)) {
            return Err(format!("{PIN} is not a SHA-256 in lower-case hexadecimal"));
        }
        if pin.is_some() && !address.encrypted() {
            return Err(format!("{PIN} is set for an address that is not https"));
        }
        let through = Through::read(handed, &address)?;
        let named = handed(THIS_MACHINE).ok_or_else(|| format!("{THIS_MACHINE} is not set"))?;
        let named: Vec<&str> = named.split(',').filter(|one| !one.is_empty()).collect();
        let this_machine = Machine::of(&named)
            .map_err(|_| format!("{THIS_MACHINE} names something that is not an address"))?;
        if through.is_some() && !this_machine.is_empty() {
            return Err(format!(
                "{THIS_MACHINE} names an address, and {THROUGH} is set"
            ));
        }
        if this_machine.is_empty() && !address.encrypted() && through.is_none() {
            return Err(format!(
                "{THIS_MACHINE} names no address, and {ADDRESS} is not https"
            ));
        }
        let guard = handed(GUARD)
            .filter(|guard| !guard.is_empty())
            .map(|guard| guard.parse::<IpAddr>())
            .transpose()
            .map_err(|_| format!("{GUARD} is not one address"))?;
        let port = self::port(handed, PORT)?;
        let tls_port = self::port(handed, TLS_PORT)?;
        if port == tls_port {
            return Err(format!("{PORT} and {TLS_PORT} are the same port"));
        }
        Ok(Self {
            address,
            this_machine,
            pin,
            through,
            guard: guard.map(|guard| guard.to_canonical()),
            port,
            tls_port,
            certificate: PathBuf::from(required(handed, CERTIFICATE)?),
        })
    }
}

/// The port `handed` holds under `name`.
///
/// # Errors
///
/// Where there is none, or it is not a port.
fn port(handed: impl Fn(&str) -> Option<String>, name: &str) -> Result<u16, String> {
    required(handed, name)?
        .parse()
        .ok()
        .filter(|port| *port != 0)
        .ok_or_else(|| format!("{name} is not a port"))
}

/// What `handed` holds under `name`, or that it holds nothing.
fn required(handed: impl Fn(&str) -> Option<String>, name: &str) -> Result<String, String> {
    handed(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{name} is not set"))
}

/// Whether `text` is written as a pin is.
pub(crate) fn is_pin(text: &str) -> bool {
    text.len() == DIGITS
        && text
            .bytes()
            .all(|digit| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit))
}

#[cfg(test)]
mod tests;
