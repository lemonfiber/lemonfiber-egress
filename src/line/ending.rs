//! A connection that is closed only once whoever was refused on it had time to read so.

use std::future::Future as _;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

/// How long a connection that is done with may take to end: what a refused request still
/// sends is read away meanwhile, so its answer is not lost to whoever is still sending.
pub(crate) const AWAY: Duration = Duration::from_secs(1);

/// The most bytes read away so.
pub(crate) const MOST_AWAY: u64 = 64 * 1024 * 1024;

/// The most bytes read away at once.
const PIECE: usize = 8 * 1024;

/// A connection whose request may be refused before all of it was read.
pub(crate) struct Ending<S> {
    /// The connection.
    stream: S,
    /// Whether its request was refused.
    refused: Arc<AtomicBool>,
    /// Whether nothing more is sent on it.
    shut: bool,
    /// How many bytes more may be read away.
    left: u64,
    /// Until when what is still sent is read away, once that began.
    over: Option<Pin<Box<Sleep>>>,
}

impl<S> Ending<S> {
    /// `stream`, whose request is refused once `refused` says so.
    pub(crate) const fn new(stream: S, refused: Arc<AtomicBool>) -> Self {
        Self {
            stream,
            refused,
            shut: false,
            left: MOST_AWAY,
            over: None,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Ending<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(context, into)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for Ending<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if !this.shut {
            ready!(Pin::new(&mut this.stream).poll_shutdown(context))?;
            this.shut = true;
        }
        if !this.refused.load(Ordering::SeqCst) {
            return Poll::Ready(Ok(()));
        }
        let over = this
            .over
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(AWAY)));
        let mut held = [0_u8; PIECE];
        while this.left > 0 && over.as_mut().poll(context).is_pending() {
            let mut into = ReadBuf::new(&mut held);
            let read = ready!(Pin::new(&mut this.stream).poll_read(context, &mut into));
            let count = u64::try_from(into.filled().len()).unwrap_or(u64::MAX);
            if read.is_err() || count == 0 {
                break;
            }
            this.left = this.left.saturating_sub(count);
        }
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests;
