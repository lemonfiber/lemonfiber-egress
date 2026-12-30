//! Carrying each request that arrives to the one address, and its answer back.
//!
//! A connection carries one request, over one connection of its own to the server. Its
//! head is judged as it was written before anything else happens to it. Bodies pass
//! through as they arrive, and what a websocket carries passes through unread.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{Either, Empty};
use hyper::body::{Body as _, Incoming};
use hyper::header::{HeaderValue, HOST, RETRY_AFTER};
use hyper::service::service_fn;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper::{Request, Response, StatusCode, Uri, Version};
use hyper_util::rt::TokioIo;
use socket2::Socket;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;

use crate::line::arriving::Arriving;
use crate::line::asking::{Asker, Asking, Begun};
use crate::line::ending::{Ending, AWAY, MOST_AWAY};
use crate::line::limits::{
    FIELDS, HELD_ENCRYPTED, IDLE, LONG, LONGEST_HEAD, PATIENCE, SILENT, SLOWEST, STALLED, TURN,
    UNREAD,
};
use crate::line::places::{Place, Places, Roomy, Share, Turn};
use crate::line::reaching::{small, Connected, Duplex, Reaching};
use crate::line::taking::Taking;
use crate::line::{fields, head, redirect, Saying};

/// The most bytes held of what either end sends before it is passed on.
const HELD: usize = LONGEST_HEAD;

/// How long a port rests where a connection could not be taken.
const REST: Duration = Duration::from_millis(100);

/// The most bytes read at once of what an end of a websocket says.
const SAID: usize = 8 * 1024;

/// How long the log says nothing more of the server being reached or not.
const QUIET: Duration = Duration::from_mins(1);

/// The most characters of a line in the log.
const LONGEST_SAID: usize = 300;

/// What a request is answered with while as many are carried as can be.
fn full() -> String {
    format!(
        "HTTP/1.1 503 Service Unavailable\r\nRetry-After: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        TURN.as_secs()
    )
}

/// What an answer carries: the server's own body, or none.
type Answer = Response<Either<Arriving<Incoming>, Empty<Bytes>>>;

/// The two ends of a websocket, that of whoever asked once they are told.
type Joined = (OnUpgrade, Upgraded);

/// Where the one request of a connection leaves what outlasts its answer.
struct Leaving {
    /// For the connection to the server it is asked over, which is let go with this.
    working: Mutex<JoinSet<()>>,
    /// For the websocket it opened.
    joined: UnboundedSender<Joined>,
    /// For its turn to be carried.
    turn: Mutex<Option<Turn>>,
    /// For the place its long answer is carried in.
    roomy: Mutex<Option<Roomy>>,
}

impl Leaving {
    /// Have the connection to the server do its work, `working`, until this is let go.
    fn work(&self, working: impl Future<Output = ()> + Send + 'static) {
        let mut held = self.working.lock().unwrap_or_else(PoisonError::into_inner);
        held.spawn(working);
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
    /// The address of the stack's guarded door, the one proxy believed about who asks.
    guard: Option<IpAddr>,
    /// How long each end is waited for.
    waits: Waits,
}

/// How long each end is waited for.
#[derive(Debug, Clone, Copy)]
struct Waits {
    /// The server, taking nothing of what is sent to it; and whoever asked, being sent
    /// nothing once they said that they send nothing more.
    silent: Duration,
    /// Whoever asked, reading nothing of the answer.
    unread: Duration,
    /// The server, sending nothing more of an answer it began.
    stalled: Duration,
    /// Both ends of a websocket, saying nothing.
    idle: Duration,
}

/// Who asks for what one connection carries.
struct Client {
    /// The address that connected, where that is the client itself and not the stack's
    /// guarded door.
    itself: Option<IpAddr>,
    /// The address that connected.
    peer: IpAddr,
    /// The connection it asks over.
    asker: Arc<Asker>,
    /// The places it is carried in.
    places: Places,
    /// What it holds of them, once it is known who it is.
    share: Mutex<Option<Share>>,
}

impl Client {
    /// What it holds of the places.
    fn share(&self) -> MutexGuard<'_, Option<Share>> {
        self.share.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Line {
    /// What carries requests where `reaching` goes, saying in the log through `saying` when
    /// that server stops and starts being reached.
    pub(crate) fn new(reaching: Reaching, saying: Saying) -> Self {
        Self {
            reaching,
            saying,
            away: Mutex::new((false, None)),
            guard: None,
            waits: Waits {
                silent: SILENT,
                unread: UNREAD,
                stalled: STALLED,
                idle: IDLE,
            },
        }
    }

    /// The same, believing the stack's guarded door at `guard` about who asks.
    #[must_use]
    pub(crate) const fn behind(mut self, guard: Option<IpAddr>) -> Self {
        self.guard = guard;
        self
    }

    /// The server's answer to `request`, what outlasts it being left in `leaving`. Where
    /// it is an error, the connection is closed without a word.
    async fn answered(
        &self,
        mut request: Request<Incoming>,
        leaving: &Leaving,
        client: &Client,
    ) -> io::Result<Answer> {
        if client.itself.is_none() {
            let named = fields::asked_for(request.headers()).unwrap_or(client.peer);
            let Some(share) = client.places.shares().share(named) else {
                return Ok(no_turn());
            };
            *client.share() = Some(share);
        }
        let turns = client.share().as_ref().map(Share::turns);
        let turn = client.places.turn(turns).await;
        if turn.is_none() {
            return Ok(no_turn());
        }
        *leaving.turn.lock().unwrap_or_else(PoisonError::into_inner) = turn;
        let alone = request.body().is_end_stream();
        if !alone {
            client.asker.small();
        }
        let upgrading =
            fields::websocket(request.headers()) && request.version() == Version::HTTP_11 && alone;
        let asker = hyper::upgrade::on(&mut request);
        let (request, host) = self.passed_on(request, upgrading, client.itself)?;
        let (mut answer, socket) = self.asked(request, leaving).await?;
        let followed = answer.status().is_redirection();
        if !redirect::led(
            answer.headers_mut(),
            self.reaching.address(),
            &host,
            followed,
        ) {
            return Ok(refusal(StatusCode::BAD_GATEWAY));
        }
        if fields::encoded(answer.headers()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let switching = answer.status() == StatusCode::SWITCHING_PROTOCOLS;
        if switching && !(upgrading && fields::websocket(answer.headers())) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let size = answer.body().size_hint().exact();
        let long = alone && size.is_none_or(|size| size >= LONG);
        let place = long
            .then(|| client.places.roomy(client.share().as_ref()))
            .flatten();
        if place.is_none() {
            small(&socket);
            client.asker.small();
        }
        *leaving.roomy.lock().unwrap_or_else(PoisonError::into_inner) = place;
        fields::passed_on(answer.headers_mut());
        if switching {
            fields::upgrading(answer.headers_mut());
            let server = hyper::upgrade::on(&mut answer).await;
            let _ = leaving
                .joined
                .send((asker, server.map_err(io::Error::other)?));
        }
        Ok(answer.map(|body| Either::Left(Arriving::new(body, self.waits.stalled))))
    }

    /// `request` as the server is asked it, and the host it names there.
    fn passed_on(
        &self,
        mut request: Request<Incoming>,
        upgrading: bool,
        itself: Option<IpAddr>,
    ) -> io::Result<(Request<Incoming>, String)> {
        let address = self.reaching.address();
        let target = request.uri().path_and_query().map_or("/", |it| it.as_str());
        let unmeasured = request.body().size_hint().exact().is_none();
        let target: Uri = address.beneath(target).parse().map_err(io::Error::other)?;
        *request.uri_mut() = target;
        *request.version_mut() = Version::HTTP_11;
        let fields = request.headers_mut();
        fields::passed_on(fields);
        fields::naming(fields, itself);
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
    /// in `leaving`, and the socket beneath that.
    async fn asked(
        &self,
        request: Request<Incoming>,
        leaving: &Leaving,
    ) -> io::Result<(Response<Incoming>, Socket)> {
        let connected = self.reaching.connected().await;
        self.tell(connected.as_ref().err());
        let Connected { stream, socket } = connected?;
        if !request.body().is_end_stream() {
            small(&socket);
        }
        let stream = TokioIo::new(Taking::new(stream, self.waits.silent));
        let (mut asking, connection) = hyper::client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .max_headers(FIELDS)
            .max_buf_size(HELD)
            .handshake(stream)
            .await
            .map_err(io::Error::other)?;
        leaving.work(async {
            let _ = connection.with_upgrades().await;
        });
        let request = request.map(|body| Arriving::paced(body, SILENT, SLOWEST));
        let answer = asking.send_request(request).await;
        Ok((answer.map_err(io::Error::other)?, socket))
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

/// The answer to a request whose turn did not come, naming when to ask again.
fn no_turn() -> Answer {
    let mut refused = refusal(StatusCode::SERVICE_UNAVAILABLE);
    let after = HeaderValue::from(TURN.as_secs());
    refused.headers_mut().insert(RETRY_AFTER, after);
    refused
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
    let peer = from.ip().to_canonical();
    let itself = line.guard != Some(peer);
    if let Some(mut place) = places.taken(peer, itself) {
        let client = Client {
            itself: itself.then_some(peer),
            peer,
            asker: Asker::over(stream),
            places: places.clone(),
            share: Mutex::new(place.share.take()),
        };
        let line = Arc::clone(line);
        tokio::spawn(opened(line, encrypting.cloned(), (place, client)));
    }
}

/// Carry what `client` asks over `line`, or tell it there is no place where it has none to
/// be carried in, once `encrypting` agreed its encryption where it is given. Close it where its request's
/// head is not there within [`PATIENCE`].
async fn opened(
    line: Arc<Line>,
    encrypting: Option<TlsAcceptor>,
    (place, client): (Place, Client),
) {
    let stream = Taking::new(Asking(Arc::clone(&client.asker)), line.waits.unread);
    let asked = async {
        let mut stream: Box<dyn Duplex> = match encrypting {
            None => Box::new(stream),
            Some(encrypting) => {
                let mut stream = encrypting.accept(stream).await?;
                stream.get_mut().1.set_buffer_limit(Some(HELD_ENCRYPTED));
                Box::new(stream)
            }
        };
        let read = head::read(&mut stream).await;
        io::Result::Ok((stream, read))
    };
    let Ok(Ok((stream, read))) = tokio::time::timeout(PATIENCE, asked).await else {
        return;
    };
    match (read, place.carried) {
        (Ok(read), true) => tokio::select! {
            () = carried(stream, read, &line, &client) => {}
            () = client.asker.left(line.waits.silent) => {}
        },
        (Ok(_), false) => turned_away(stream, full().as_bytes()).await,
        (Err(refused), _) => turned_away(stream, refused.answer()).await,
    }
    drop(place);
}

/// Carry the one request `stream` makes, which begins with `read`, over `line`, and the
/// websocket it opens, for `client`. The connection to the server is let go with this one.
async fn carried(stream: Box<dyn Duplex>, read: Vec<u8>, line: &Line, client: &Client) {
    let (rest, back) = tokio::io::split(stream);
    let refused = Arc::new(AtomicBool::new(false));
    let whole = tokio::io::join(Begun::new(read, rest), back);
    let whole = Ending::new(whole, Arc::clone(&refused));
    let (joined, mut joining) = unbounded_channel::<Joined>();
    let leaving = Leaving {
        working: Mutex::default(),
        joined,
        turn: Mutex::default(),
        roomy: Mutex::default(),
    };
    let (leaving, refused) = (&leaving, &refused);
    let service = service_fn(move |request| async move {
        let answer = line.answered(request, leaving, client).await;
        let made_here = |answer: &Answer| matches!(answer.body(), Either::Right(_));
        refused.store(answer.as_ref().is_ok_and(made_here), Ordering::SeqCst);
        answer
    });
    let answering = hyper::server::conn::http1::Builder::new()
        .keep_alive(false)
        .half_close(true)
        .auto_date_header(false)
        .preserve_header_case(true)
        .max_headers(FIELDS)
        .max_buf_size(HELD)
        .serve_connection(TokioIo::new(whole), service)
        .with_upgrades();
    let _ = answering.await;
    if let Ok((asker, server)) = joining.try_recv() {
        let _ = passing(asker, server, line.waits.idle).await;
    }
}

/// Answer `stream` with `answer` and close it.
async fn turned_away(mut stream: Box<dyn Duplex>, answer: &[u8]) {
    let _ = stream.write_all(answer).await;
    let _ = stream.shutdown().await;
    let mut rest = stream.take(MOST_AWAY);
    let _ = tokio::time::timeout(AWAY, tokio::io::copy(&mut rest, &mut tokio::io::sink())).await;
}

/// Carry what each end of a websocket sends to the other until either is done, or neither
/// said anything for `idle`.
async fn passing(asker: OnUpgrade, server: Upgraded, idle: Duration) -> io::Result<()> {
    let asker = asker.await.map_err(io::Error::other)?;
    let (mut from_asker, mut to_asker) = tokio::io::split(TokioIo::new(asker));
    let (mut from_server, mut to_server) = tokio::io::split(TokioIo::new(server));
    let said = Mutex::new(Instant::now());
    let _ = tokio::select! {
        ended = saying(&mut from_asker, &mut to_server, &said) => ended,
        ended = saying(&mut from_server, &mut to_asker, &said) => ended,
        () = silence(&said, idle) => Ok(()),
    };
    let _ = tokio::time::timeout(AWAY, to_asker.shutdown()).await;
    Ok(())
}

/// Carry what `from` says to `to` until it is done, noting in `said` when it last said
/// something.
async fn saying(
    from: &mut (impl AsyncRead + Unpin),
    to: &mut (impl AsyncWrite + Unpin),
    said: &Mutex<Instant>,
) -> io::Result<()> {
    let mut held = vec![0_u8; SAID];
    loop {
        let count = from.read(&mut held).await?;
        if count == 0 {
            return Ok(());
        }
        *said.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        to.write_all(held.get(..count).unwrap_or_default()).await?;
        to.flush().await?;
    }
}

/// Nothing having been said since `said` for as long as `idle`.
async fn silence(said: &Mutex<Instant>, idle: Duration) {
    loop {
        let last = *said.lock().unwrap_or_else(PoisonError::into_inner);
        if last.elapsed() >= idle {
            return;
        }
        tokio::time::sleep_until(last + idle).await;
    }
}

#[cfg(test)]
mod tests;
