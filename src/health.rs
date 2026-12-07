//! Whether the egress is up: it answers a request that is not a tunnel with its refusal.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::tunnel::REFUSED;

/// What the health check asks, which the egress refuses as it refuses any request but a
/// tunnel to a listed host.
const ASKED: &[u8] = b"GET /health HTTP/1.1\r\nHost: egress\r\n\r\n";

/// How long the answer may take.
const PATIENCE: Duration = Duration::from_secs(3);

/// Whether the egress at `at` answers with its refusal within [`PATIENCE`].
pub(crate) async fn answered(at: SocketAddr) -> bool {
    tokio::time::timeout(PATIENCE, refused(at))
        .await
        .unwrap_or(false)
}

/// Whether the egress at `at` answers [`ASKED`] with [`REFUSED`].
async fn refused(at: SocketAddr) -> bool {
    let Ok(mut stream) = TcpStream::connect(at).await else {
        return false;
    };
    let mut answer = Vec::new();
    let _ = stream.write_all(ASKED).await;
    let _ = stream.read_to_end(&mut answer).await;
    answer == REFUSED
}

#[cfg(test)]
mod tests;
