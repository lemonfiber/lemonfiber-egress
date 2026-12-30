//! The connection to the server, given up where the server takes nothing of what is sent.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::line::silence::Silence;

/// A connection whose other end has to go on taking what is written to it.
pub(crate) struct Taking<S> {
    /// The connection.
    stream: S,
    /// How long nothing was taken.
    silence: Silence,
}

impl<S> Taking<S> {
    /// `stream`, given up where nothing written to it is taken for `longest`.
    pub(crate) fn new(stream: S, longest: Duration) -> Self {
        Self {
            stream,
            silence: Silence::of(longest),
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Taking<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(context, into)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Taking<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(context, bytes);
        self.silence.unless(written, context).map(Result::flatten)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let flushed = Pin::new(&mut self.stream).poll_flush(context);
        self.silence.unless(flushed, context).map(Result::flatten)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        let shut = Pin::new(&mut self.stream).poll_shutdown(context);
        self.silence.unless(shut, context).map(Result::flatten)
    }
}

#[cfg(test)]
mod tests;
