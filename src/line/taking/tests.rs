use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

use super::Taking;
use crate::line::fixtures::Tested;

/// How long nothing may be taken here.
const LONGEST: Duration = Duration::from_secs(30);

#[tokio::test(start_paused = true)]
async fn an_end_that_takes_nothing_is_given_up_and_a_slow_one_is_not() -> Tested {
    let (near, mut far) = tokio::io::duplex(4);
    let mut near = Taking::new(near, LONGEST);
    let slow = tokio::spawn(async move {
        let mut taken = [0_u8; 4];
        for _ in 0..5 {
            tokio::time::sleep(LONGEST * 9 / 10).await;
            far.read_exact(&mut taken).await?;
        }
        std::io::Result::Ok(far)
    });
    near.write_all(&[7; 24]).await?;
    let far = slow.await??;
    let from = Instant::now();
    let given_up = near.write_all(&[7; 24]).await.err().ok_or("it was taken")?;
    assert_eq!(given_up.kind(), std::io::ErrorKind::TimedOut);
    assert_eq!(from.elapsed().as_secs(), LONGEST.as_secs());
    drop(far);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn waiting_to_be_sent_something_is_never_given_up() -> Tested {
    let (near, mut far) = tokio::io::duplex(4);
    let mut near = Taking::new(near, LONGEST);
    let late = tokio::spawn(async move {
        tokio::time::sleep(LONGEST * 100).await;
        far.write_all(b"late").await
    });
    let mut said = [0_u8; 4];
    near.read_exact(&mut said).await?;
    assert_eq!(&said, b"late");
    near.flush().await?;
    near.shutdown().await?;
    late.await??;
    Ok(())
}
