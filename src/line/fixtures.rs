//! A media server on loopback that answers as a test says, the line in front of it, and
//! whoever asks.

use std::error::Error;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use lemonfiber_ports::resolve::Resolver;
use p12_keystore::{Certificate, KeyStore, KeyStoreEntry, PrivateKey, PrivateKeyChain};
use rustls::RootCertStore;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

use super::address::Address;
use super::carrying::{serve, Line};
use super::places::Places;
use super::reaching::{Duplex, Reaching};
use super::Saying;
use crate::machine::Machine;

/// How a test ends.
pub(crate) type Tested = Result<(), Box<dyn Error>>;

/// How long a test waits for what has to happen.
pub(crate) const SOON: Duration = Duration::from_secs(20);

/// A listener on any port of loopback.
pub(crate) async fn listening() -> std::io::Result<TcpListener> {
    TcpListener::bind("127.0.0.1:0").await
}

/// Lines kept in the order they were said.
#[derive(Clone, Default)]
pub(crate) struct Kept(Arc<Mutex<Vec<String>>>);

impl Kept {
    pub(crate) fn keep(&self, line: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line.to_owned());
    }

    pub(crate) fn all(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn saying(&self) -> Saying {
        let kept = self.clone();
        Arc::new(move |line| kept.keep(line))
    }
}

/// What a server does with a connection, once it was sent a head there.
type Doing =
    Arc<dyn Fn(Box<dyn Duplex>, String) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// A server, how many connections it was opened, and each head it was sent.
pub(crate) struct Server {
    pub(crate) at: SocketAddr,
    opened: Arc<AtomicUsize>,
    ended: Arc<AtomicUsize>,
    reading: Arc<AtomicBool>,
    pub(crate) heads: Kept,
}

impl Server {
    /// A server doing `with` with each connection, encrypted by `encrypting` if given.
    pub(crate) async fn doing<W, F>(
        encrypting: Option<TlsAcceptor>,
        with: W,
    ) -> Result<Self, Box<dyn Error>>
    where
        W: Fn(Box<dyn Duplex>, String) -> F + Send + Sync + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        let with: Doing = Arc::new(move |stream, head| Box::pin(with(stream, head)));
        Self::with(encrypting, with).await
    }

    /// A server doing `with` each connection, encrypted by `encrypting` if given.
    async fn with(encrypting: Option<TlsAcceptor>, with: Doing) -> Result<Self, Box<dyn Error>> {
        let listener = listening().await?;
        let at = listener.local_addr()?;
        let (opened, heads) = (Arc::new(AtomicUsize::new(0)), Kept::default());
        let (counted, kept) = (Arc::clone(&opened), heads.clone());
        tokio::spawn(async move {
            loop {
                let taken = listener.accept().await;
                counted.fetch_add(1, Ordering::SeqCst);
                let (encrypting, with, kept) =
                    (encrypting.clone(), Arc::clone(&with), kept.clone());
                tokio::spawn(async move {
                    let (stream, _) = taken?;
                    let mut stream: Box<dyn Duplex> = match encrypting {
                        None => Box::new(stream),
                        Some(encrypting) => Box::new(encrypting.accept(stream).await?),
                    };
                    let head = head_of(&mut stream).await;
                    kept.keep(&head);
                    with(stream, head).await;
                    std::io::Result::Ok(())
                });
            }
        });
        Ok(Self {
            at,
            opened,
            ended: Arc::default(),
            reading: Arc::default(),
            heads,
        })
    }

    /// A server answering every request with `answer`.
    pub(crate) async fn answering(answer: &str) -> Result<Self, Box<dyn Error>> {
        Self::presenting(None, answer).await
    }

    /// A server answering every request with `answer`, encrypted by `encrypting` if given.
    pub(crate) async fn presenting(
        encrypting: Option<TlsAcceptor>,
        answer: &str,
    ) -> Result<Self, Box<dyn Error>> {
        let answer = answer.to_owned();
        Self::doing(encrypting, move |mut stream, _| {
            let answer = answer.clone();
            async move {
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        })
        .await
    }

    /// A server that answers every request with `answer` and reads nothing after its head
    /// until [`Server::reads_on`], from when it reads until the other end is gone.
    pub(crate) async fn holding(answer: &'static str) -> std::io::Result<Self> {
        let listener = listening().await?;
        let held = Self {
            at: listener.local_addr()?,
            opened: Arc::default(),
            ended: Arc::default(),
            reading: Arc::default(),
            heads: Kept::default(),
        };
        let (opened, ended) = (Arc::clone(&held.opened), Arc::clone(&held.ended));
        let reading = Arc::clone(&held.reading);
        tokio::spawn(async move {
            loop {
                let taken = listener.accept().await;
                let (opened, ended) = (Arc::clone(&opened), Arc::clone(&ended));
                let reading = Arc::clone(&reading);
                tokio::spawn(async move {
                    let (mut stream, _) = taken?;
                    opened.fetch_add(1, Ordering::SeqCst);
                    head_of(&mut stream).await;
                    stream.write_all(answer.as_bytes()).await?;
                    while !reading.load(Ordering::SeqCst) {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    let _ = tokio::io::copy(&mut stream, &mut tokio::io::sink()).await;
                    ended.fetch_add(1, Ordering::SeqCst);
                    std::io::Result::Ok(())
                });
            }
        });
        Ok(held)
    }

    /// Have it read on what it was sent on each connection it holds.
    pub(crate) fn reads_on(&self) {
        self.reading.store(true, Ordering::SeqCst);
    }

    /// How many connections it held and saw end.
    pub(crate) fn ended(&self) -> usize {
        self.ended.load(Ordering::SeqCst)
    }

    /// How many connections it was opened.
    pub(crate) fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }

    /// The last head it was sent.
    pub(crate) fn last(&self) -> String {
        self.heads.all().pop().unwrap_or_default()
    }
}

/// What `stream` sends up to the end of a head.
pub(crate) async fn head_of(stream: &mut (impl AsyncRead + Unpin)) -> String {
    let mut read = Vec::new();
    while let Ok(byte) = stream.read_u8().await {
        read.push(byte);
        if read.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&read).into_owned()
}

/// Names standing for the addresses a test gives, the last one kept being answered on.
pub(crate) struct Names(Mutex<Vec<Vec<IpAddr>>>);

impl Names {
    /// Every name standing for each of `answers` in turn, and for the last from then on.
    pub(crate) fn standing_for(answers: &[&[&str]]) -> Arc<Self> {
        let read = |answer: &&[&str]| answer.iter().filter_map(|ip| ip.parse().ok()).collect();
        Arc::new(Self(Mutex::new(answers.iter().rev().map(read).collect())))
    }
}

#[async_trait]
impl Resolver for Names {
    async fn addresses(&self, host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
        let mut answers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = if answers.len() > 1 {
            answers.pop()
        } else {
            answers.last().cloned()
        };
        answer.ok_or_else(|| format!("{host} is not known"))
    }
}

/// This machine, as the line is handed it.
pub(crate) fn loopback() -> Result<Machine, &'static str> {
    Machine::of(&["127.0.0.1"])
}

/// What reaches `address` with loopback as this machine and each name standing there.
pub(crate) fn reaching(address: &str, pin: Option<String>) -> Result<Reaching, Box<dyn Error>> {
    let names = Names::standing_for(&[&["127.0.0.1"]]);
    let address = Address::read(address)?;
    let reaching = Reaching::to(address, loopback()?, pin, names)?;
    Ok(reaching)
}

/// The line, where it listens and what it said.
pub(crate) struct Running {
    pub(crate) at: SocketAddr,
    pub(crate) said: Kept,
    pub(crate) places: Places,
}

impl Running {
    /// The line to `address`, a server on this machine.
    pub(crate) async fn to(address: &str) -> Result<Self, Box<dyn Error>> {
        Self::over(reaching(address, None)?, None, Places::default()).await
    }

    /// The line to `server`, at its bare address.
    pub(crate) async fn before(server: &Server) -> Result<Self, Box<dyn Error>> {
        Self::to(&format!("http://{}", server.at)).await
    }

    /// The line over `reaching`, encrypted by `encrypting` if given, with `places`.
    pub(crate) async fn over(
        reaching: Reaching,
        encrypting: Option<TlsAcceptor>,
        places: Places,
    ) -> Result<Self, Box<dyn Error>> {
        let listener = listening().await?;
        let at = listener.local_addr()?;
        let said = Kept::default();
        let line = Arc::new(Line::new(reaching, said.saying()));
        tokio::spawn(serve(listener, line, encrypting, places.clone()));
        Ok(Self { at, said, places })
    }

    /// `line` itself, unencrypted, with `places`.
    pub(crate) async fn carrying(line: Line, places: Places) -> std::io::Result<Self> {
        let listener = listening().await?;
        let at = listener.local_addr()?;
        tokio::spawn(serve(listener, Arc::new(line), None, places.clone()));
        Ok(Self {
            at,
            said: Kept::default(),
            places,
        })
    }

    /// Everything the line answers `request` with until it closes.
    pub(crate) async fn asked(&self, request: &str) -> Result<String, Box<dyn Error>> {
        let mut stream = TcpStream::connect(self.at).await?;
        stream.write_all(request.as_bytes()).await?;
        let mut answer = Vec::new();
        tokio::time::timeout(SOON, stream.read_to_end(&mut answer)).await??;
        Ok(String::from_utf8_lossy(&answer).into_owned())
    }

    /// Everything the line answers a request for `target` with.
    pub(crate) async fn got(&self, target: &str) -> Result<String, Box<dyn Error>> {
        self.asked(&format!(
            "GET {target} HTTP/1.1\r\nHost: media:8096\r\n\r\n"
        ))
        .await
    }
}

/// A certificate made out to `media`, as the core writes one, in a file of its own that
/// goes with it.
pub(crate) struct Written {
    directory: PathBuf,
    pub(crate) file: PathBuf,
}

impl Written {
    /// A new certificate in a new file.
    pub(crate) fn new() -> Result<Self, Box<dyn Error>> {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::SeqCst);
        let directory =
            std::env::temp_dir().join(format!("lemonfiber-line-{}-{made}", std::process::id()));
        std::fs::create_dir_all(&directory)?;
        let file = directory.join("internal.p12");
        let written = Self { directory, file };
        written.replaced(&pkcs12()?)?;
        Ok(written)
    }

    /// `bytes` in place of what the file held.
    pub(crate) fn replaced(&self, bytes: &[u8]) -> std::io::Result<()> {
        let beside = self.directory.join("next");
        std::fs::write(&beside, bytes)?;
        std::fs::rename(beside, &self.file)
    }
}

impl Drop for Written {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// A new certificate made out to `media` with its key.
pub(crate) fn made() -> Result<rcgen::CertifiedKey<rcgen::KeyPair>, rcgen::Error> {
    rcgen::generate_simple_self_signed(vec!["media".to_owned()])
}

/// A new certificate and its key, stored together.
fn stored() -> Result<KeyStore, Box<dyn Error>> {
    let made = made()?;
    let chain = PrivateKeyChain::new(
        vec![1],
        PrivateKey::from_der(&made.signing_key.serialize_der())?,
        [Certificate::from_der(made.cert.der())?],
    );
    let mut store = KeyStore::new();
    store.add_entry("media", KeyStoreEntry::PrivateKeyChain(chain));
    Ok(store)
}

/// A new certificate and its key as a PKCS#12, as lemonfiber writes one.
pub(crate) fn pkcs12() -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(stored()?.writer("").write()?)
}

/// The same, locked otherwise than lemonfiber does.
pub(crate) fn locked_otherwise() -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(stored()?.writer(&std::process::id().to_string()).write()?)
}

/// A store vouching for `certificate` alone.
pub(crate) fn vouching(
    certificate: &rustls::pki_types::CertificateDer<'_>,
) -> Result<RootCertStore, rustls::Error> {
    let mut roots = RootCertStore::empty();
    roots.add(certificate.clone().into_owned())?;
    Ok(roots)
}
