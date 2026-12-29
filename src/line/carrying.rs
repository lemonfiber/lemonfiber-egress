//! Carrying each request that arrives to the one address, and its answer back.
//!
//! A connection carries one request, over one connection of its own to the server. Its
//! head is judged as it was written before anything else happens to it. Bodies pass
//! through as they arrive, and what a websocket carries passes through unread.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{Either, Empty};
use hyper::body::{Body as _, Incoming};
use hyper::header::{HeaderValue, HOST};
use hyper::service::service_fn;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper::{Request, Response, StatusCode, Uri, Version};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;

use crate::line::arriving::Arriving;
use crate::line::asking::{Asker, Begun, Socket};
use crate::line::reaching::{kept, Duplex, Reaching};
use crate::line::silence::SILENT;
use crate::line::taking::Taking;
use crate::line::{fields, head, redirect, Saying};

/// The most requests carried at once from both ports, each over one connection to the server.
const AT_ONCE: usize = 256;

/// The most connections past those that are told so at once; one more is closed.
const TOLD: usize = 64;

/// The places kept for the line's own health check, which asks from inside its container
/// and has to be answered however many others are carried or told.
const CHECKING: usize = 2;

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

/// How long the log says nothing more of the server being reached or not.
const QUIET: Duration = Duration::from_mins(1);

/// The most characters of a line in the log.
const LONGEST_SAID: usize = 300;

/// What a request is answered with while as many are carried as can be.
const FULL: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// What an answer carries: the server's own body, or none.
type Answer = Response<Either<Incoming, Empty<Bytes>>>;

/// The two ends of a websocket, that of whoever asked once they are told.
type Joined = (OnUpgrade, Upgraded);

/// Where the one request of a connection leaves what outlasts its answer.
struct Leaving {
    /// For the connection to the server it is asked over, which is let go with this.
    working: Mutex<JoinSet<()>>,
    /// For the websocket it opened.
    joined: UnboundedSender<Joined>,
}

impl Leaving {
    /// Have the connection to the server do its work, `working`, until this is let go.
    fn work(&self, working: impl Future<Output = ()> + Send + 'static) {
        let mut held = self.working.lock().unwrap_or_else(PoisonError::into_inner);
        held.spawn(working);
    }
}

/// The places both ports share.
#[derive(Clone)]
pub(crate) struct Places {
    /// Those for requests that are carried.
    carried: Arc<Semaphore>,
    /// Those for connections told that there is no such place.
    told: Arc<Semaphore>,
    /// Those for the line's own health check, where there is neither of the others.
    checking: Arc<Semaphore>,
}

impl Default for Places {
    fn default() -> Self {
        Self::of(AT_ONCE, TOLD, CHECKING)
    }
}

impl Places {
    /// Places for `carried` requests, for `told` connections told there are no more, and for
    /// `checking` ones of the line's own health check.
    pub(crate) fn of(carried: usize, told: usize, checking: usize) -> Self {
        Self {
            carried: Arc::new(Semaphore::new(carried)),
            told: Arc::new(Semaphore::new(told)),
            checking: Arc::new(Semaphore::new(checking)),
        }
    }
}

/// What carries requests to the one address.
pub(crate) struct Line {
    /// What opens each connection there.
    reaching: Reaching,
    /// What says a line in the log.
    saying: Saying,
    /// Whether the log last said that the server cannot be reached, and when it last said
    /// that it can or cannot.
    away: Mutex<(bool, Option<Instant>)>,
    /// How long the server may take nothing of what is sent to it, and whoever asked may be
    /// sent nothing once they said that they send nothing more.
    silent: Duration,
}

impl Line {
    /// What carries requests where `reaching` goes, saying in the log through `saying` when
    /// that server stops and starts being reached.
    pub(crate) fn new(reaching: Reaching, saying: Saying) -> Self {
        Self {
            reaching,
            saying,
            away: Mutex::new((false, None)),
            silent: SILENT,
        }
    }

    /// The server's answer to `request`, what outlasts it being left in `leaving`. Where
    /// it is an error, the connection is closed without a word.
    async fn answered(
        &self,
        mut request: Request<Incoming>,
        leaving: &Leaving,
    ) -> io::Result<Answer> {
        let upgrading = fields::websocket(request.headers())
            && request.version() == Version::HTTP_11
            && request.body().is_end_stream();
        let asker = hyper::upgrade::on(&mut request);
        let (request, host) = self.passed_on(request, upgrading)?;
        let mut answer = self.asked(request, leaving).await?;
        if !redirect::stays(answer.headers_mut(), self.reaching.address(), &host) {
            return Ok(refusal(StatusCode::BAD_GATEWAY));
        }
        if fields::encoded(answer.headers()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let switching = answer.status() == StatusCode::SWITCHING_PROTOCOLS;
        if switching && !(upgrading && fields::websocket(answer.headers())) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        fields::passed_on(answer.headers_mut());
        if switching {
            fields::upgrading(answer.headers_mut());
            let server = hyper::upgrade::on(&mut answer).await;
            let _ = leaving
                .joined
                .send((asker, server.map_err(io::Error::other)?));
        }
        Ok(answer.map(Either::Left))
    }

    /// `request` as the server is asked it, and the host it names there.
    fn passed_on(
        &self,
        mut request: Request<Incoming>,
        upgrading: bool,
    ) -> io::Result<(Request<Incoming>, String)> {
        let address = self.reaching.address();
        let target = request.uri().path_and_query().map_or("/", |it| it.as_str());
        let unmeasured = request.body().size_hint().exact().is_none();
        let target: Uri = address.beneath(target).parse().map_err(io::Error::other)?;
        *request.uri_mut() = target;
        *request.version_mut() = Version::HTTP_11;
        let fields = request.headers_mut();
        fields::passed_on(fields);
        if upgrading {
            fields::upgrading(fields);
        }
        if unmeasured {
            fields::in_chunks(fields);
        }
        let named = fields.get(HOST).and_then(|host| host.to_str().ok());
        let host = named
            .filter(|_| !address.named())
            .map_or_else(|| address.authority(), str::to_owned);
        let value = HeaderValue::from_str(&host).map_err(io::Error::other)?;
        fields.insert(HOST, value);
        Ok((request, host))
    }

    /// What the server answers `request`, asked over a connection of its own, which is left
    /// in `leaving`.
    async fn asked(
        &self,
        request: Request<Incoming>,
        leaving: &Leaving,
    ) -> io::Result<Response<Incoming>> {
        let connected = self.reaching.connected().await;
        self.tell(connected.as_ref().err());
        let stream = TokioIo::new(Taking::new(connected?, self.silent));
        let (mut asking, connection) = hyper::client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .max_headers(head::FIELDS)
            .max_buf_size(HELD)
            .handshake(stream)
            .await
            .map_err(io::Error::other)?;
        leaving.work(async {
            let _ = connection.with_upgrades().await;
        });
        let request = request.map(Arriving::new);
        asking.send_request(request).await.map_err(io::Error::other)
    }

    /// Say that the server cannot be reached, or can again, where that is new and nothing
    /// was said of it for [`QUIET`].
    fn tell(&self, why: Option<&io::Error>) {
        let mut away = self.away.lock().unwrap_or_else(PoisonError::into_inner);
        let lately = away.1.is_some_and(|said| said.elapsed() < QUIET);
        if away.0 == why.is_some() || lately {
            return;
        }
        *away = (why.is_some(), Some(Instant::now()));
        let said = why.map_or_else(
            || "the media server is reached again".to_owned(),
            |why| format!("the media server cannot be reached: {why}"),
        );
        (self.saying)(&said.chars().take(LONGEST_SAID).collect::<String>());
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
    let Ok((stream, from)) = taken else {
        tokio::time::sleep(REST).await;
        return;
    };
    let place = Arc::clone(&places.carried).try_acquire_owned();
    let carried = place.is_ok();
    let place = place.or_else(|_| Arc::clone(&places.told).try_acquire_owned());
    let place = match place {
        Err(_) if from.ip().to_canonical().is_loopback() => {
            Arc::clone(&places.checking).try_acquire_owned()
        }
        place => place,
    };
    if let Ok(place) = place {
        let line = carried.then(|| Arc::clone(line));
        tokio::spawn(opened(stream, line, encrypting.cloned(), place));
    }
}

/// Carry what `stream` asks over `line`, or tell it there is no place where there is none,
/// once `encrypting` agreed its encryption where it is given. Close it where its request's
/// head is not there within [`PATIENCE`].
async fn opened(
    stream: TcpStream,
    line: Option<Arc<Line>>,
    encrypting: Option<TlsAcceptor>,
    place: OwnedSemaphorePermit,
) {
    kept(&stream);
    let whoever = Asker::over(stream);
    let stream = Socket(Arc::clone(&whoever));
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
        (Ok(read), Some(line)) => tokio::select! {
            () = carried(stream, read, &line) => {}
            () = whoever.left(line.silent) => {}
        },
        (Ok(_), None) => turned_away(stream, FULL).await,
        (Err(refused), _) => turned_away(stream, refused.answer()).await,
    }
    drop(place);
}

/// Carry the one request `stream` makes, which begins with `read`, over `line`, and the
/// websocket it opens. The connection to the server is let go with this one.
async fn carried(stream: Box<dyn Duplex>, read: Vec<u8>, line: &Line) {
    let (rest, back) = tokio::io::split(stream);
    let whole = tokio::io::join(Begun::new(read, rest), back);
    let (joined, mut joining) = unbounded_channel::<Joined>();
    let leaving = Leaving {
        working: Mutex::default(),
        joined,
    };
    let service = service_fn(|request| line.answered(request, &leaving));
    let answering = hyper::server::conn::http1::Builder::new()
        .keep_alive(false)
        .half_close(true)
        .auto_date_header(false)
        .preserve_header_case(true)
        .max_headers(head::FIELDS)
        .max_buf_size(HELD)
        .serve_connection(TokioIo::new(whole), service)
        .with_upgrades();
    let _ = answering.await;
    if let Ok((asker, server)) = joining.try_recv() {
        let _ = passing(asker, server).await;
    }
}

/// Answer `stream` with `answer` and close it.
async fn turned_away(mut stream: Box<dyn Duplex>, answer: &[u8]) {
    let _ = stream.write_all(answer).await;
    let _ = stream.shutdown().await;
    let mut rest = stream.take(MOST_AWAY);
    let _ = tokio::time::timeout(AWAY, tokio::io::copy(&mut rest, &mut tokio::io::sink())).await;
}

/// Carry what each end of a websocket sends to the other until either is done.
async fn passing(asker: OnUpgrade, server: Upgraded) -> io::Result<()> {
    let asker = asker.await.map_err(io::Error::other)?;
    let (mut from_asker, mut to_asker) = tokio::io::split(TokioIo::new(asker));
    let (mut from_server, mut to_server) = tokio::io::split(TokioIo::new(server));
    let _ = tokio::select! {
        ended = tokio::io::copy(&mut from_asker, &mut to_server) => ended,
        ended = tokio::io::copy(&mut from_server, &mut to_asker) => ended,
    };
    let _ = tokio::time::timeout(AWAY, to_asker.shutdown()).await;
    Ok(())
}

#[cfg(test)]
mod tests;
