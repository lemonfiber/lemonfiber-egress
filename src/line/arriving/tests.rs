use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full};
use hyper::body::{Body, Frame};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::time::Instant;

use super::Arriving;
use crate::line::fixtures::Tested;
use crate::line::limits::{SILENT, SLOWEST};

/// A body arriving as a test sends it.
struct Sent(UnboundedReceiver<Bytes>);

impl Body for Sent {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        self.0
            .poll_recv(context)
            .map(|piece| piece.map(|piece| Ok(Frame::data(piece))))
    }
}

#[tokio::test(start_paused = true)]
async fn a_body_that_falls_silent_is_given_up_and_a_slow_one_is_not() -> Tested {
    let (sending, sent) = unbounded_channel();
    let mut body = Arriving::new(Sent(sent), SILENT);
    let sender = sending.clone();
    tokio::spawn(async move {
        for _ in 0..5 {
            tokio::time::sleep(SILENT * 9 / 10).await;
            let _ = sender.send(Bytes::from_static(b"piece"));
        }
    });
    for _ in 0..5 {
        let piece = body.frame().await.ok_or("it ended")??;
        assert_eq!(piece.data_ref().map(Bytes::len), Some(5));
    }
    let from = Instant::now();
    let given_up = body.frame().await.ok_or("it ended")?;
    let why = given_up.err().ok_or("it went on")?;
    assert_eq!(why.kind(), std::io::ErrorKind::TimedOut);
    assert_eq!(from.elapsed().as_secs(), SILENT.as_secs());
    drop(sending);
    Ok(())
}

/// How long a body is waited for whose sender sends `piece` every 29 seconds, and never ends.
async fn lasting(piece: &'static [u8]) -> Result<u64, Box<dyn std::error::Error>> {
    let (sending, sent) = unbounded_channel();
    let mut body = Arriving::paced(Sent(sent), SILENT, SLOWEST);
    let trickling = tokio::spawn(async move {
        for _ in 0..100 {
            let _ = sending.send(Bytes::from_static(piece));
            tokio::time::sleep(SILENT * 29 / 30).await;
        }
    });
    let from = Instant::now();
    while let Some(piece) = body.frame().await {
        if let Err(why) = piece {
            assert_eq!(why.kind(), std::io::ErrorKind::TimedOut);
            trickling.abort();
            return Ok(from.elapsed().as_secs());
        }
    }
    Err("it ended".into())
}

/// Sending a byte now and then holds a place no longer than sending nothing does, and
/// whoever sends on is waited for as long as what they sent takes at the slowest.
#[tokio::test(start_paused = true)]
async fn a_body_that_trickles_is_given_up_and_one_that_goes_on_is_not() -> Tested {
    const ENOUGH: &[u8] = &[7; 64 * 1024];
    assert_eq!(lasting(b"x").await?, SILENT.as_secs());
    assert_eq!(lasting(ENOUGH).await?, 46);
    let (sending, sent) = unbounded_channel();
    let mut body = Arriving::paced(Sent(sent), SILENT, 1024);
    tokio::spawn(async move {
        for _ in 0..20 {
            let _ = sending.send(Bytes::from_static(ENOUGH));
            tokio::time::sleep(SILENT * 29 / 30).await;
        }
    });
    let mut pieces = 0;
    while let Some(piece) = body.frame().await {
        let _ = piece?;
        pieces += 1;
    }
    assert_eq!(pieces, 20);
    Ok(())
}

#[tokio::test]
async fn a_body_says_how_long_it_is_and_where_it_ends() -> Tested {
    let mut body = Arriving::new(Full::new(Bytes::from_static(b"hello")), SILENT);
    assert_eq!(body.size_hint().exact(), Some(5));
    assert!(!body.is_end_stream());
    let _ = body.frame().await.ok_or("it ended")??;
    assert!(body.is_end_stream());
    Ok(())
}
