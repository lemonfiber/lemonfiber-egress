//! The connection of whoever asks, and whether they are still there.

use std::io;
use std::net::Shutdown;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{ready, Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use socket2::SockRef;
use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::line::reaching::{kept, roomy};

/// How long after one look at a connection with something to read the next is taken.
const LOOK: Duration = Duration::from_secs(1);

/// The connection of whoever asks, and when something was last written to it.
pub(crate) struct Asker {
    /// The connection.
    stream: TcpStream,
    /// When something was last written to it, or it was opened.
    written: Mutex<Instant>,
}

impl Asker {
    /// Whoever asks over `stream`.
    pub(crate) fn over(stream: TcpStream) -> Arc<Self> {
        kept(&stream);
        Arc::new(Self {
            stream,
            written: Mutex::new(Instant::now()),
        })
    }

    /// Having left, whether or not all they sent was read. Whoever only said they send
    /// nothing more may still be waiting for an answer, and has left once nothing was
    /// written to them for `longest` since.
    pub(crate) async fn left(&self, longest: Duration) {
        let mut said = None;
        while let Ok(ready) = self
            .stream
            .ready(Interest::READABLE | Interest::WRITABLE)
            .await
        {
            if ready.is_write_closed() {
                return;
            }
            if ready.is_read_closed() {
                let since = said.get_or_insert_with(Instant::now).elapsed();
                if since.min(self.written().elapsed()) >= longest {
                    return;
                }
            }
            tokio::time::sleep(LOOK).await;
        }
    }

    /// Have the kernel hold as much for them as a long answer needs.
    pub(crate) fn roomy(&self) {
        roomy(&SockRef::from(&self.stream));
    }

    /// When something was last written to them.
    fn written(&self) -> Instant {
        *self.written.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something was written to them just now.
    fn wrote(&self) {
        *self.written.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }
}

/// A connection read and written here while [`Asker::left`] watches it.
pub(crate) struct Asking(pub(crate) Arc<Asker>);

/// Whether `done` has to wait for the connection to be ready again.
fn waits<T>(done: &io::Result<T>) -> bool {
    matches!(done, Err(why) if why.kind() == io::ErrorKind::WouldBlock)
}

impl AsyncRead for Asking {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            ready!(self.0.stream.poll_read_ready(context))?;
            let read = self.0.stream.try_read(into.initialize_unfilled());
            if !waits(&read) {
                return Poll::Ready(read.map(|count| into.advance(count)));
            }
        }
    }
}

impl AsyncWrite for Asking {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        loop {
            ready!(self.0.stream.poll_write_ready(context))?;
            let written = self.0.stream.try_write(bytes);
            if !waits(&written) {
                self.0.wrote();
                return Poll::Ready(written);
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(SockRef::from(&self.0.stream).shutdown(Shutdown::Write))
    }
}

/// What was already read of a connection, and then the rest of it.
pub(crate) struct Begun<R> {
    /// What was read and not yet handed on.
    read: Bytes,
    /// The rest.
    rest: R,
}

impl<R> Begun<R> {
    /// `read`, and then `rest`.
    pub(crate) fn new(read: Vec<u8>, rest: R) -> Self {
        Self {
            read: read.into(),
            rest,
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for Begun<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.read.is_empty() {
            return Pin::new(&mut self.rest).poll_read(context, into);
        }
        let count = self.read.len().min(into.remaining());
        into.put_slice(&self.read.split_to(count));
        if self.read.is_empty() {
            self.read = Bytes::new();
        }
        Poll::Ready(Ok(()))
    }
}
