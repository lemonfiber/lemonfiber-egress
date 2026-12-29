//! The connection of whoever asks, and whether they are still there.

use std::io;
use std::net::Shutdown;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use socket2::SockRef;
use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf};
use tokio::net::TcpStream;

/// How long after one look at a connection with something to read the next is taken.
const LOOK: Duration = Duration::from_secs(1);

/// Whoever asks over `stream` having left, whether or not all they sent was read.
pub(crate) async fn left(stream: &TcpStream) {
    while stream
        .ready(Interest::READABLE)
        .await
        .is_ok_and(|ready| !ready.is_read_closed())
    {
        tokio::time::sleep(LOOK).await;
    }
}

/// A connection read and written here while [`left`] watches it.
pub(crate) struct Socket(pub(crate) Arc<TcpStream>);

/// Whether `done` has to wait for the connection to be ready again.
fn waits<T>(done: &io::Result<T>) -> bool {
    matches!(done, Err(why) if why.kind() == io::ErrorKind::WouldBlock)
}

impl AsyncRead for Socket {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            ready!(self.0.poll_read_ready(context))?;
            let read = self.0.try_read(into.initialize_unfilled());
            if !waits(&read) {
                return Poll::Ready(read.map(|count| into.advance(count)));
            }
        }
    }
}

impl AsyncWrite for Socket {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        loop {
            ready!(self.0.poll_write_ready(context))?;
            let written = self.0.try_write(bytes);
            if !waits(&written) {
                return Poll::Ready(written);
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(SockRef::from(&*self.0).shutdown(Shutdown::Write))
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
