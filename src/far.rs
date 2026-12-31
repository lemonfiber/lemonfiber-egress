//! The stack's end of the connection a program beside a media server on another machine calls
//! with: what lemonfiber hands it, and whether it is up.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::net::TcpStream;

use crate::line::reaching::presents;

/// The variable the port that program calls on is handed over in.
pub(crate) const PORT: &str = "FAR_PORT";

/// The variable the one address and port the line asks on is handed over in.
pub(crate) const ASKED: &str = "FAR_ASKED";

/// The variable the one address the line asks from is handed over in.
pub(crate) const LINE: &str = "FAR_LINE";

/// The variable the PKCS#12 holding the certificate both ports present is handed over in, by
/// its path.
pub(crate) const CERTIFICATE: &str = "FAR_CERTIFICATE";

/// The variable the path of what lemonfiber offers is handed over in.
pub(crate) const OFFERED: &str = "FAR_OFFERED";

/// The variable the path of what this end met is handed over in.
pub(crate) const MET: &str = "FAR_MET";

/// How long both ports together may take to answer.
const PATIENCE: Duration = Duration::from_secs(4);

/// What the stack's end was handed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The port the program calls on.
    pub(crate) port: u16,
    /// Where the line asks.
    pub(crate) asked: SocketAddr,
    /// Where the line asks from.
    pub(crate) line: IpAddr,
    /// The PKCS#12 holding the certificate both ports present.
    pub(crate) certificate: PathBuf,
    /// What lemonfiber offers.
    pub(crate) offered: PathBuf,
    /// What this end met.
    pub(crate) met: PathBuf,
}

impl Settings {
    /// What `handed` holds under each name.
    ///
    /// # Errors
    ///
    /// Which of them is missing or cannot be read, never the value handed over.
    pub(crate) fn read(handed: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let required = |name: &str| {
            handed(name)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("{name} is not set"))
        };
        let port = required(PORT)?.parse().ok().filter(|port| *port != 0);
        let asked = required(ASKED)?.parse::<SocketAddr>().ok();
        let line = required(LINE)?.parse::<IpAddr>().ok();
        Ok(Self {
            port: port.ok_or_else(|| format!("{PORT} is not a port"))?,
            asked: asked
                .filter(|asked| asked.port() != 0 && !asked.ip().is_unspecified())
                .ok_or_else(|| format!("{ASKED} is not one address and a port"))?,
            line: line.ok_or_else(|| format!("{LINE} is not one address"))?,
            certificate: PathBuf::from(required(CERTIFICATE)?),
            offered: PathBuf::from(required(OFFERED)?),
            met: PathBuf::from(required(MET)?),
        })
    }
}

/// The time, in seconds since the epoch.
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Whether the stack's end presents the certificate whose SHA-256 is `pin` at `called`, and
/// takes a connection at `asked`, within [`PATIENCE`].
///
/// # Errors
///
/// Which of the two did not.
pub(crate) async fn up(called: SocketAddr, asked: SocketAddr, pin: String) -> Result<(), String> {
    let asking = async {
        presents(called, pin)
            .await
            .map_err(|why| format!("no certificate is presented on {called}: {why}"))?;
        TcpStream::connect(asked)
            .await
            .map(drop)
            .map_err(|why| format!("nothing answers on {asked}: {why}"))
    };
    tokio::time::timeout(PATIENCE, asking)
        .await
        .unwrap_or_else(|_| Err(format!("no answer on {called} and {asked} in time")))
}

#[cfg(test)]
mod tests;
