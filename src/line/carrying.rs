//! Carrying each request that arrives to the one address, and its answer back.
//!
//! A connection carries one request, over one connection of its own to the server. Its
//! head is judged as it was written before anything else happens to it. Bodies pass
//! through as they arrive, and what a websocket carries passes through unread.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{Either, Empty};
use hyper::body::{Body as _, Incoming};
use hyper::header::{HeaderValue, HOST};
use hyper::service::service_fn;
use hyper::upgrade::OnUpgrade;
use hyper::{Request, Response, StatusCode, Uri, Version};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_rustls::TlsAcceptor;

use crate::line::arriving::Arriving;
use crate::line::reaching::{kept, Duplex, Reaching};
use crate::line::{fields, head, redirect, Saying};

/// The most requests carried at once from both ports, each over one connection to the server.
const AT_ONCE: usize = 512;

/// The most connections past those that are told so at once; one more is closed.
const TOLD: usize = 64;

/// The most bytes held of what either end sends before it is passed on.
const HELD: usize = head::LONGEST;

/// How long whoever connects may take to agree the encryption and send a whole head.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long a port rests where a connection could not be taken.
const REST: Duration = Duration::from_millis(100);

/// How long a connection that is done with may take to end: what a refused request still
/// sends is read away meanwhile, so its answer is not lost to whoever is still sending.
const AWAY: Duration = Duration::from_secs(1);

/// The most bytes read away so.
const MOST_AWAY: u64 = 1024 * 1024;

/// What a request is answered with while as many are carried as can be.
const FULL: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// What an answer carries: the server's own body, or none.
type Answer = Response<Either<Incoming, Empty<Bytes>>>;

/// A place among the requests carried at once, given back once nothing holds it.
type Place = Arc<OwnedSemaphorePermit>;

/// The places both ports share.
#[derive(Clone)]
pub(crate) struct Places {
    /// Those for requests that are carried.
    carried: Arc<Semaphore>,
    /// Those for connections told that there is no such place.
    told: Arc<Semaphore>,
}

impl Default for Places {
    fn default() -> Self {
        Self::of(AT_ONCE, TOLD)
    }
}

impl Places {
    /// Places for `carried` requests, and for `told` connections told there are no more.
    pub(crate) fn of(carried: usize, told: usize) -> Self {
        Self {
            carried: Arc::new(Semaphore::new(carried)),
            told: Arc::new(Semaphore::new(told)),
        }
    }
}

/// What carries requests to the one address.
pub(crate) struct Line {
    /// What opens each connection there.
    reaching: Reaching,
    /// What says a line in the log.
    saying: Saying,
    /// Whether the server could not be reached when last tried.
    away: AtomicBool,
}

impl Line {
    /// What carries requests where `reaching` goes, saying in the log through `saying` when
    /// that server stops and starts being reached.
    pub(crate) fn new(reaching: Reaching, saying: Saying) -> Self {
        Self {
            reaching,
            saying,
            away: AtomicBool::new(false),
        }
    }

    /// The server's answer to `request`, a websocket it opens holding on to `place`. Where
    /// it is an error, the connection is closed without a word.
    async fn answered(&self, mut request: Request<Incoming>, place: Place) -> io::Result<Answer> {
        let upgrading = fields::websocket(request.headers())
            && request.version() == Version::HTTP_11
            && request.body().is_end_stream();
        let asker = hyper::upgrade::on(&mut request);
        let Some((request, host)) = self.passed_on(request, upgrading) else {
            return Ok(refusal(StatusCode::BAD_REQUEST));
        };
        let mut answer = self.asked(request).await?;
        if answer.status().is_redirection()
            && !redirect::stays(answer.headers_mut(), self.reaching.address(), &host)
        {
            return Ok(refusal(StatusCode::BAD_GATEWAY));
        }
        let switching = answer.status() == StatusCode::SWITCHING_PROTOCOLS;
        if switching && !(upgrading && fields::websocket(answer.headers())) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        fields::passed_on(answer.headers_mut());
        if switching {
            fields::upgrading(answer.headers_mut());
            tokio::spawn(joined(asker, hyper::upgrade::on(&mut answer), place));
        }
        Ok(answer.map(Either::Left))
    }

    /// `request` as the server is asked it, and the host it names there; nothing where its
    /// path is too long beneath the base URL.
    fn passed_on(
        &self,
        mut request: Request<Incoming>,
        upgrading: bool,
    ) -> Option<(Request<Incoming>, String)> {
        let address = self.reaching.address();
        let target = request.uri().path_and_query().map_or("/", |it| it.as_str());
        let target: Uri = address.beneath(target).parse().ok()?;
        *request.uri_mut() = target;
        *request.version_mut() = Version::HTTP_11;
        let fields = request.headers_mut();
        fields::passed_on(fields);
        if upgrading {
            fields::upgrading(fields);
        }
        let named = fields.get(HOST).and_then(|host| host.to_str().ok());
        let host = named
            .filter(|_| !address.named())
            .map_or_else(|| address.authority(), str::to_owned);
        let value = HeaderValue::from_str(&host).ok()?;
        fields.insert(HOST, value);
        Some((request, host))
    }

    /// What the server answers `request`, asked over a connection of its own.
    async fn asked(&self, request: Request<Incoming>) -> io::Result<Response<Incoming>> {
        let connected = self.reaching.connected().await;
        self.tell(connected.as_ref().err());
        let stream = TokioIo::new(connected?);
        let (mut asking, connection) = hyper::client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .max_headers(head::FIELDS)
            .max_buf_size(HELD)
            .handshake(stream)
            .await
            .map_err(io::Error::other)?;
        tokio::spawn(connection.with_upgrades());
        let request = request.map(Arriving::new);
        asking.send_request(request).await.map_err(io::Error::other)
    }

    /// Say that the server cannot be reached, or can again, where that is new.
    fn tell(&self, why: Option<&io::Error>) {
        if self.away.swap(why.is_some(), Ordering::Relaxed) == why.is_some() {
            return;
        }
        match why {
            Some(why) => (self.saying)(&format!("the media server cannot be reached: {why}")),
            None => (self.saying)("the media server is reached again"),
        }
    }
}

/// An answer of `status` alone, made here.
fn refusal(status: StatusCode) -> Answer {
    let mut refused = Response::new(Either::Right(Empty::new()));
    *refused.status_mut() = status;
    refused
}

/// Carry every connection `listener` takes over `line`, encrypted by `encrypting` where it
/// is given, while `places` has one for it.
pub(crate) async fn serve(
    listener: TcpListener,
    line: Arc<Line>,
    encrypting: Option<TlsAcceptor>,
    places: Places,
) {
    loop {
        let taken = listener.accept().await;
        arrived(taken, &line, encrypting.as_ref(), &places).await;
    }
}

/// Carry the connection `taken` over `line` in a place of `places`; tell it where there is
/// none, and close it where there is none for telling either. Rest where it could not be
/// taken.
async fn arrived(
    taken: io::Result<(TcpStream, SocketAddr)>,
    line: &Arc<Line>,
    encrypting: Option<&TlsAcceptor>,
    places: &Places,
) {
    let Ok((stream, _)) = taken else {
        tokio::time::sleep(REST).await;
        return;
    };
    let place = Arc::clone(&places.carried).try_acquire_owned();
    let carried = place.is_ok();
    let place = place.or_else(|_| Arc::clone(&places.told).try_acquire_owned());
    if let Ok(place) = place {
        let line = carried.then(|| Arc::clone(line));
        tokio::spawn(opened(stream, line, encrypting.cloned(), Arc::new(place)));
    }
}

/// Carry what `stream` asks over `line`, or tell it there is no place where there is none,
/// once `encrypting` agreed its encryption where it is given. Close it where its request's
/// head is not there within [`PATIENCE`].
async fn opened(
    stream: TcpStream,
    line: Option<Arc<Line>>,
    encrypting: Option<TlsAcceptor>,
    place: Place,
) {
    kept(&stream);
    let asked = async {
        let mut stream: Box<dyn Duplex> = match encrypting {
            None => Box::new(stream),
            Some(encrypting) => Box::new(encrypting.accept(stream).await?),
        };
        let read = head::read(&mut stream).await;
        io::Result::Ok((stream, read))
    };
    let Ok(Ok((stream, read))) = tokio::time::timeout(PATIENCE, asked).await else {
        return;
    };
    match (read, line) {
        (Ok(read), Some(line)) => carried(stream, read, line, place).await,
        (Ok(_), None) => turned_away(stream, FULL).await,
        (Err(refused), _) => turned_away(stream, refused.answer()).await,
    }
}

/// Carry the one request `stream` makes, which begins with `read`, over `line`.
async fn carried(stream: Box<dyn Duplex>, read: Vec<u8>, line: Arc<Line>, place: Place) {
    let (rest, back) = tokio::io::split(stream);
    let whole = tokio::io::join(io::Cursor::new(read).chain(rest), back);
    let service = service_fn(|request| line.answered(request, Arc::clone(&place)));
    let _ = hyper::server::conn::http1::Builder::new()
        .keep_alive(false)
        .auto_date_header(false)
        .preserve_header_case(true)
        .max_headers(head::FIELDS)
        .max_buf_size(HELD)
        .serve_connection(TokioIo::new(whole), service)
        .with_upgrades()
        .await;
}

/// Answer `stream` with `answer` and close it.
async fn turned_away(mut stream: Box<dyn Duplex>, answer: &[u8]) {
    let _ = stream.write_all(answer).await;
    let _ = stream.shutdown().await;
    let mut rest = stream.take(MOST_AWAY);
    let _ = tokio::time::timeout(AWAY, tokio::io::copy(&mut rest, &mut tokio::io::sink())).await;
}

/// Carry what each end of a websocket sends to the other until either is done, holding on
/// to `place` for as long.
async fn joined(asker: OnUpgrade, server: OnUpgrade, place: Place) -> io::Result<()> {
    let (asker, server) = tokio::try_join!(asker, server).map_err(io::Error::other)?;
    let (mut from_asker, mut to_asker) = tokio::io::split(TokioIo::new(asker));
    let (mut from_server, mut to_server) = tokio::io::split(TokioIo::new(server));
    let _ = tokio::select! {
        ended = tokio::io::copy(&mut from_asker, &mut to_server) => ended,
        ended = tokio::io::copy(&mut from_server, &mut to_asker) => ended,
    };
    let _ = tokio::time::timeout(AWAY, to_asker.shutdown()).await;
    drop(place);
    Ok(())
}

#[cfg(test)]
mod tests;
