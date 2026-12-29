use std::net::SocketAddr;

use tokio::net::TcpStream;

use super::up;
use crate::line::carrying::Places;
use crate::line::certificate::{fingerprint, presented};
use crate::line::fixtures::{listening, reaching, Kept, Running, Server, Tested, Written};

/// Where nothing listens.
async fn nobody() -> std::io::Result<SocketAddr> {
    listening().await?.local_addr()
}

#[tokio::test]
async fn it_is_up_where_both_ports_answer_whether_the_server_does_or_not() -> Tested {
    let written = Written::new()?;
    let pin = fingerprint(&written.file)?;
    let away = format!("http://{}", nobody().await?);
    let plain = Running::to(&away).await?;
    let accepting = presented(&written.file, Kept::default().saying())?;
    let encrypted =
        Running::over(reaching(&away, None)?, Some(accepting), Places::default()).await?;

    assert_eq!(up(plain.at, encrypted.at, pin.clone()).await, Ok(()));
    assert!(plain.said.all().is_empty());

    let nobody = nobody().await?;
    assert!(up(nobody, encrypted.at, pin.clone()).await.is_err());
    assert!(up(plain.at, nobody, pin.clone()).await.is_err());
    assert!(up(plain.at, plain.at, pin).await.is_err());
    assert!(up(plain.at, encrypted.at, "0".repeat(64)).await.is_err());
    Ok(())
}

#[tokio::test]
async fn something_answering_otherwise_or_never_is_not_up() -> Tested {
    let answer = format!("HTTP/1.1 200 OK\r\nX: {}\r\n\r\n", "a".repeat(99));
    let other = Server::answering(&answer).await?;
    assert!(up(other.at, other.at, String::new()).await.is_err());
    let silent = listening().await?;
    let at = silent.local_addr()?;
    let why = up(at, at, String::new()).await.err().unwrap_or_default();
    assert!(why.contains("in time"), "{why}");
    Ok(())
}

#[tokio::test]
async fn it_is_up_while_every_place_is_taken() -> Tested {
    let written = Written::new()?;
    let pin = fingerprint(&written.file)?;
    let away = format!("http://{}", nobody().await?);
    let full = |checking| Places::of(1, 1, checking);
    for (checking, expected) in [(2, true), (0, false)] {
        let accepting = presented(&written.file, Kept::default().saying())?;
        let plain = Running::over(reaching(&away, None)?, None, full(checking)).await?;
        let encrypted =
            Running::over(reaching(&away, None)?, Some(accepting), full(checking)).await?;
        let mut held = Vec::new();
        for at in [plain.at, plain.at, encrypted.at, encrypted.at] {
            held.push(TcpStream::connect(at).await?);
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let up = up(plain.at, encrypted.at, pin.clone()).await;
        assert_eq!(up.is_ok(), expected, "{up:?}");
    }
    Ok(())
}
