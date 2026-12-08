//! The egress: it carries one service of the stack to the hosts it was handed, and holds
//! nothing.
//!
//! The service it carries has no route off the host. It reaches outside only through this,
//! as an HTTPS proxy: it asks for a tunnel to a listed host's port 443 and runs its own TLS
//! to that host through it, so nothing here reads what it carries. A tunnel to anywhere
//! else, and every other request, is refused and carried nowhere, its health asked for
//! included: the image's health check reads that refusal as the egress being up.
//!
//! A listed host is resolved before a tunnel to it is opened, and refused where any
//! address it stands for is not out on the internet, as the core's `lemonfiber-outward`
//! classes addresses: the name is somebody else's to answer for, and an answer naming this
//! machine or the network it sits on would carry the service inside. The tunnel connects to
//! the addresses that check passed, never to the name, so the name is not asked again. A
//! host standing for an address of the engine's host is refused the same way, since an
//! address the host took on the internet is out there as far as any range says.

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use lemonfiber_outward::{outward, Inward};
use lemonfiber_ports::resolve::Resolver;

use crate::hosts::{Hosts, PORT as REACHED};
use crate::machine::Machine;

/// Where the egress listens inside its container, which only the service it carries
/// reaches.
pub(crate) const PORT: u16 = 3128;

/// The most of a request's head it reads before it refuses it.
const HEAD: usize = 8 * 1024;

/// How long a request's head may take to arrive.
const PATIENCE: Duration = Duration::from_secs(10);

/// What a tunnel opened is answered with.
const OPENED: &[u8] = b"HTTP/1.1 200 Connection established\r\n\r\n";

/// What every request but a tunnel to a listed host is answered with.
pub(crate) const REFUSED: &[u8] =
    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// What a tunnel to a listed host that could not be opened is answered with.
const UNREACHED: &[u8] =
    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// What one request asks of the egress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// A tunnel to this listed host's port 443.
    Tunnel(String),
    /// Anything else.
    Other,
}

/// What the request whose head is `head` asks: a tunnel to port 443 of one of `hosts`,
/// named exactly, or anything else.
pub(crate) fn asked(head: &str, hosts: &Hosts) -> Asked {
    let mut words = head.lines().next().unwrap_or_default().split(' ');
    match (words.next(), words.next(), words.next(), words.next()) {
        (Some("CONNECT"), Some(authority), Some(version), None)
            if version.starts_with("HTTP/1.") =>
        {
            hosts
                .carried(authority)
                .map_or(Asked::Other, |host| Asked::Tunnel(host.to_owned()))
        }
        _ => Asked::Other,
    }
}

/// Every address `host` stands for at its port 443, each out on the internet, as
/// `resolver` answers it.
///
/// # Errors
///
/// Where `resolver` cannot say what the name stands for, it stands for nothing, or any
/// address it stands for is not out on the internet, even beside one that is.
pub(crate) async fn reached(
    resolver: &dyn Resolver,
    host: &str,
) -> Result<Vec<SocketAddr>, Inward> {
    let addresses = outward(resolver, host, REACHED).await?;
    Ok(addresses
        .into_iter()
        .map(|address| SocketAddr::new(address, REACHED))
        .collect())
}

/// What opens a tunnel's connection to the addresses its host was just checked against.
pub(crate) trait Connecting: Send + Sync {
    /// A connection to the first of `to` that takes one, or why none did.
    fn connected<'a>(
        &'a self,
        to: &'a [SocketAddr],
    ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + 'a>>;
}

/// Straight to the addresses, over the container's own network.
pub(crate) struct Direct;

impl Connecting for Direct {
    fn connected<'a>(
        &'a self,
        to: &'a [SocketAddr],
    ) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + 'a>> {
        Box::pin(TcpStream::connect(to))
    }
}

/// What a tunnel to a listed host standing for `address`, one of the engine's host's own,
/// is answered with.
pub(crate) fn at_home(host: &str, address: IpAddr) -> Vec<u8> {
    answered(
        "403 Forbidden",
        &format!("{host} stands for {address}, an address of this machine's host"),
    )
}

/// What a tunnel to a listed host is answered with where it is not opened, and why, said
/// in the answer's body.
pub(crate) fn declined(host: &str, why: &Inward) -> Vec<u8> {
    let (status, said) = match why {
        Inward::Internal(address) => (
            "403 Forbidden",
            format!("{host} stands for {address}, which is not out on the internet"),
        ),
        Inward::Unresolved(said) => (
            "502 Bad Gateway",
            format!("{host} could not be resolved: {said}"),
        ),
        Inward::Nowhere | Inward::Nameless => {
            ("502 Bad Gateway", format!("{host} stands for no address"))
        }
    };
    answered(status, &said)
}

/// An answer of `status` saying `said` in its body, closing the connection.
fn answered(status: &str, said: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{said}",
        said.len()
    )
    .into_bytes()
}

/// What tells the egress to stop.
pub(crate) type Stopping = Pin<Box<dyn Future<Output = ()> + Send>>;

/// What hands the egress each connection to carry.
pub(crate) trait Accepting: Sync {
    /// The next connection, or why none can be taken.
    fn accepted(&self) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>>;
}

impl Accepting for TcpListener {
    fn accepted(&self) -> Pin<Box<dyn Future<Output = std::io::Result<TcpStream>> + Send + '_>> {
        Box::pin(async move { self.accept().await.map(|(stream, _)| stream) })
    }
}

/// What the egress carries, what tells it where each host is and what opens each tunnel.
#[derive(Clone)]
pub(crate) struct Carrying {
    /// The hosts a tunnel may be opened to.
    pub(crate) hosts: Arc<Hosts>,
    /// The engine's host's own addresses, which no tunnel is opened to.
    pub(crate) machine: Arc<Machine>,
    /// What says which addresses each host stands for.
    pub(crate) resolver: Arc<dyn Resolver>,
    /// What connects a tunnel to the addresses its host was checked against.
    pub(crate) connecting: Arc<dyn Connecting>,
}

/// Carry tunnels to `carrying`'s hosts for each connection on `at`, until one cannot be
/// taken or `stopped` resolves; why it stopped, or nothing where it was told to.
pub(crate) async fn serve_at(
    at: SocketAddr,
    carrying: Carrying,
    stopped: Stopping,
) -> Option<std::io::Error> {
    match TcpListener::bind(at).await {
        Ok(listener) => serve(&listener, carrying, stopped).await,
        Err(error) => Some(error),
    }
}

/// Carry tunnels to `carrying`'s hosts for each connection `accepting` hands over, until
/// one cannot be taken or `stopped` resolves; why it stopped, or nothing where it was told
/// to.
pub(crate) async fn serve(
    accepting: &dyn Accepting,
    carrying: Carrying,
    mut stopped: Stopping,
) -> Option<std::io::Error> {
    loop {
        tokio::select! {
            () = &mut stopped => return None,
            accepted = accepting.accepted() => match accepted {
                Ok(stream) => {
                    let carrying = carrying.clone();
                    tokio::spawn(async move { carried(stream, &carrying).await });
                }
                Err(error) => return Some(error),
            },
        }
    }
}

/// Answer the one request `stream` makes, carrying it where it asks for a tunnel to one of
/// `carrying`'s hosts.
async fn carried(mut stream: TcpStream, carrying: &Carrying) {
    let Ok(Some((head, rest))) = tokio::time::timeout(PATIENCE, head_of(&mut stream))
        .await
        .unwrap_or(Ok(None))
    else {
        let _ = stream.write_all(REFUSED).await;
        return;
    };
    match asked(&head, &carrying.hosts) {
        Asked::Other => {
            let _ = stream.write_all(REFUSED).await;
        }
        Asked::Tunnel(host) => {
            let addresses = match reached(carrying.resolver.as_ref(), &host).await {
                Ok(addresses) => addresses,
                Err(why) => {
                    if let Inward::Internal(address) = &why {
                        eprintln!("egress: refused {host}, which stands for {address}");
                    }
                    let _ = stream.write_all(&declined(&host, &why)).await;
                    return;
                }
            };
            if let Some(own) = addresses
                .iter()
                .map(SocketAddr::ip)
                .find(|address| carrying.machine.holds(*address))
            {
                eprintln!("egress: refused {host}, which stands for {own}, the host's own");
                let _ = stream.write_all(&at_home(&host, own)).await;
                return;
            }
            let Ok(mut upstream) = carrying.connecting.connected(&addresses).await else {
                let _ = stream.write_all(UNREACHED).await;
                return;
            };
            let _ = tunnelled(&mut stream, &mut upstream, &rest).await;
        }
    }
}

/// Open the tunnel on `stream`, hand `upstream` what came after the request's head, then
/// carry each side to the other until either closes.
async fn tunnelled(
    stream: &mut TcpStream,
    upstream: &mut TcpStream,
    rest: &[u8],
) -> std::io::Result<(u64, u64)> {
    stream.write_all(OPENED).await?;
    upstream.write_all(rest).await?;
    tokio::io::copy_bidirectional(stream, upstream).await
}

/// The head of the request `stream` makes, and whatever came after it, or none where it
/// does not end within [`HEAD`] bytes.
async fn head_of(stream: &mut TcpStream) -> std::io::Result<Option<(String, Vec<u8>)>> {
    let mut read = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        if let Some(end) = read.windows(4).position(|window| window == b"\r\n\r\n") {
            let rest = read.split_off(end + 4);
            return Ok(String::from_utf8(read).ok().map(|head| (head, rest)));
        }
        if read.len() > HEAD {
            return Ok(None);
        }
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            return Ok(None);
        }
        read.extend_from_slice(chunk.get(..count).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests;
