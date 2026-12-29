//! The body of a request on its way to the server, given up where whoever sends it falls
//! silent before its end.

use std::future::Future as _;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use hyper::body::{Body, Frame, SizeHint};
use tokio::time::{Instant, Sleep};

/// How long whoever sends a body may send nothing of it while the server waits for more.
pub(crate) const SILENT: Duration = Duration::from_secs(30);

/// A body as it arrives.
pub(crate) struct Arriving<B> {
    /// The body.
    body: B,
    /// When its silence has lasted too long.
    over: Pin<Box<Sleep>>,
    /// Whether it is silent.
    silent: bool,
}

impl<B> Arriving<B> {
    /// `body`, waited for no longer than [`SILENT`] at a time.
    pub(crate) fn new(body: B) -> Self {
        Self {
            body,
            over: Box::pin(tokio::time::sleep(SILENT)),
            silent: false,
        }
    }
}

impl<B> Body for Arriving<B>
where
    B: Body + Unpin,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Data = B::Data;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<B::Data>, io::Error>>> {
        if let Poll::Ready(frame) = Pin::new(&mut self.body).poll_frame(context) {
            self.silent = false;
            return Poll::Ready(frame.map(|frame| frame.map_err(io::Error::other)));
        }
        if !self.silent {
            self.silent = true;
            self.over.as_mut().reset(Instant::now() + SILENT);
        }
        self.over
            .as_mut()
            .poll(context)
            .map(|()| Some(Err(io::ErrorKind::TimedOut.into())))
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests;
