//! Whether the line is up: its plain port refuses a request it does not pass on, and its
//! internal TLS port presents the certificate it was handed. The media server is not asked.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::line::head::Refused;
use crate::line::reaching::presents;

/// What the plain port is asked, which names no host and so is never passed on.
const ASKED: &[u8] = b"GET / HTTP/1.1\r\n\r\n";

/// How long both ports together may take.
const PATIENCE: Duration = Duration::from_secs(4);

/// Whether the line answers at `plain`, and at `encrypted` with the certificate whose
/// SHA-256 is `pin`, within [`PATIENCE`].
///
/// # Errors
///
/// Which of the two did not.
pub(crate) async fn up(
    plain: SocketAddr,
    encrypted: SocketAddr,
    pin: String,
) -> Result<(), String> {
    let asked = async {
        if refused(plain).await.ok().as_deref() != Some(Refused::Unclear.answer()) {
            return Err(format!("nothing answers on {plain}"));
        }
        presents(encrypted, pin)
            .await
            .map(drop)
            .map_err(|why| format!("no certificate is presented on {encrypted}: {why}"))
    };
    tokio::time::timeout(PATIENCE, asked)
        .await
        .unwrap_or_else(|_| Err(format!("no answer on {plain} and {encrypted} in time")))
}

/// What the line at `at` answers [`ASKED`] with, as much of it as a refusal is long.
async fn refused(at: SocketAddr) -> std::io::Result<Vec<u8>> {
    let mut stream = TcpStream::connect(at).await?;
    stream.write_all(ASKED).await?;
    let mut answer = vec![0_u8; Refused::Unclear.answer().len()];
    stream.read_exact(&mut answer).await?;
    Ok(answer)
}

#[cfg(test)]
mod tests;
