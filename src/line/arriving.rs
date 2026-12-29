//! The body of a request on its way to the server, given up where whoever sends it falls
//! silent before its end.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use hyper::body::{Body, Frame, SizeHint};

use crate::line::limits::SILENT;
use crate::line::silence::Silence;

/// A body as it arrives.
pub(crate) struct Arriving<B> {
    /// The body.
    body: B,
    /// How long nothing of it arrived.
    silence: Silence,
}

impl<B> Arriving<B> {
    /// `body`, waited for no longer than [`SILENT`] at a time.
    pub(crate) fn new(body: B) -> Self {
        Self {
            body,
            silence: Silence::of(SILENT),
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
        let frame = Pin::new(&mut self.body).poll_frame(context);
        self.silence
            .unless(frame, context)
            .map(|arrived| match arrived {
                Ok(frame) => frame.map(|frame| frame.map_err(io::Error::other)),
                Err(why) => Some(Err(why)),
            })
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
