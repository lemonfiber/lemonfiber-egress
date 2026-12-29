//! How long the line waits for an end that takes or gives nothing more of a body.

use std::future::Future as _;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::time::{Instant, Sleep};

/// How long whoever sends a body may send nothing of it while the server waits for more,
/// and the server may take nothing of what is sent to it.
pub(crate) const SILENT: Duration = Duration::from_secs(30);

/// A silence, which has lasted too long once it goes on for as long as it was given.
pub(crate) struct Silence {
    /// How long it may last.
    longest: Duration,
    /// When it has lasted too long.
    over: Pin<Box<Sleep>>,
    /// Whether it has begun.
    begun: bool,
}

impl Silence {
    /// One that may last for `longest`, and has not begun.
    pub(crate) fn of(longest: Duration) -> Self {
        Self {
            longest,
            over: Box::pin(tokio::time::sleep(longest)),
            begun: false,
        }
    }

    /// `done`, which ends the silence where it is ready, or why it is given up once the
    /// silence it goes on has lasted too long.
    pub(crate) fn unless<T>(
        &mut self,
        done: Poll<T>,
        context: &mut Context<'_>,
    ) -> Poll<Result<T, io::Error>> {
        if let Poll::Ready(done) = done {
            self.begun = false;
            return Poll::Ready(Ok(done));
        }
        if !self.begun {
            self.begun = true;
            self.over.as_mut().reset(Instant::now() + self.longest);
        }
        self.over
            .as_mut()
            .poll(context)
            .map(|()| Err(io::ErrorKind::TimedOut.into()))
    }
}
