use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

use super::{Ending, AWAY, PIECE};
use crate::line::fixtures::Tested;

/// Whoever is refused while still sending can send on for a while and read why, and whoever
/// was answered is not waited for.
#[tokio::test(start_paused = true)]
async fn whoever_is_refused_while_sending_is_read_away_and_nobody_else() -> Tested {
    for refused in [true, false] {
        let (here, mut there) = tokio::io::duplex(PIECE);
        let mut here = Ending::new(here, Arc::new(AtomicBool::new(refused)));
        let sending = tokio::spawn(async move {
            let sent = there.write_all(&vec![7; 8 * PIECE]).await.is_ok();
            let mut answer = String::new();
            let _ = there.read_to_string(&mut answer).await;
            (sent, answer)
        });
        here.write_all(b"no").await?;
        here.flush().await?;
        here.shutdown().await?;
        drop(here);
        assert_eq!(sending.await?, (refused, "no".to_owned()));
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn whoever_is_refused_and_stays_is_waited_for_no_longer_than_a_while() -> Tested {
    let (here, there) = tokio::io::duplex(PIECE);
    let mut here = Ending::new(here, Arc::new(AtomicBool::new(true)));
    let from = Instant::now();
    here.shutdown().await?;
    assert_eq!(from.elapsed().as_secs(), AWAY.as_secs());
    drop(there);
    Ok(())
}
