//! A body on its way through, given up where whoever sends it falls silent before its end.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Buf;
use hyper::body::{Body, Frame, SizeHint};
use tokio::time::Instant;

use crate::line::silence::Silence;

/// A body as it arrives.
pub(crate) struct Arriving<B> {
    /// The body.
    body: B,
    /// How long nothing of it arrived.
    silence: Silence,
    /// How long whoever sends it is waited for in all, where that is reckoned.
    pace: Option<Pace>,
}

/// How long whoever sends a body is waited for in all: as long as at one time, and a second
/// more for every so many bytes they sent.
struct Pace {
    /// How long they may be silent at one time.
    longest: Duration,
    /// How many bytes buy a second.
    slowest: u64,
    /// How many bytes they sent.
    sent: u64,
    /// How long they were waited for.
    waited: Duration,
    /// Since when they are waited for now.
    since: Option<Instant>,
}

impl Pace {
    /// How long they may be silent from now on.
    fn left(&self) -> Duration {
        let bought = Duration::from_secs(self.sent / self.slowest);
        let left = (self.longest + bought).saturating_sub(self.waited);
        left.min(self.longest)
    }

    /// They sent `bytes` more.
    fn arrived(&mut self, bytes: usize) {
        self.waited += self
            .since
            .take()
            .map_or(Duration::ZERO, |since| since.elapsed());
        self.sent += u64::try_from(bytes).unwrap_or(u64::MAX);
    }
}

impl<B> Arriving<B> {
    /// `body`, waited for no longer than `longest` at a time.
    pub(crate) fn new(body: B, longest: Duration) -> Self {
        Self {
            body,
            silence: Silence::of(longest),
            pace: None,
        }
    }

    /// `body` as [`Arriving::new`] has it, whoever sends it being waited for no longer than
    /// `longest` in all either, and a second more for every `slowest` bytes they sent.
    pub(crate) fn paced(body: B, longest: Duration, slowest: u64) -> Self {
        Self {
            pace: Some(Pace {
                longest,
                slowest,
                sent: 0,
                waited: Duration::ZERO,
                since: None,
            }),
            ..Self::new(body, longest)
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
        let this = &mut *self;
        if let Some(pace) = &mut this.pace {
            if let Poll::Ready(Some(Ok(frame))) = &frame {
                pace.arrived(frame.data_ref().map_or(0, Buf::remaining));
            } else if frame.is_pending() && pace.since.is_none() {
                pace.since = Some(Instant::now());
                this.silence.at_most(pace.left());
            }
        }
        this.silence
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
