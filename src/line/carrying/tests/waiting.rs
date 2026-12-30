//! Who asks, how many are carried for each, and how long each end is waited for.

use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use super::{a_film, taken, until, Line, Places, ANSWER, PIECE, UPGRADING};
use crate::line::fixtures::{head_of, reaching, Kept, Running, Server, Tested, SOON};

/// Send on `stream` until it is closed, however long nothing of it is taken.
async fn endless(stream: &mut (impl AsyncWriteExt + Unpin)) {
    while stream.write_all(PIECE).await.is_ok() {}
}

/// The line in front of `server`, waiting as `waits` changes it.
async fn waiting(
    server: &Server,
    waits: impl FnOnce(&mut crate::line::carrying::Waits),
) -> Result<Running, Box<dyn std::error::Error>> {
    let there = reaching(&format!("http://{}", server.at), None)?;
    let mut line = Line::new(there, Kept::default().saying());
    waits(&mut line.waits);
    Ok(Running::carrying(line, Places::of(1, 1, 0)).await?)
}

#[tokio::test]
async fn the_stacks_own_door_is_believed_about_who_asks_and_nobody_else_is() -> Tested {
    let asking = "GET / HTTP/1.1\r\nHost: media\r\nX-Forwarded-For: 203.0.113.7\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Host: home\r\nX-Real-IP: 6.6.6.6\r\nForwarded: for=6.6.6.6\r\n\r\n";
    for (guard, passed, named) in [
        (Some("127.0.0.1"), true, "203.0.113.7"),
        (Some("10.80.96.18"), false, "127.0.0.1"),
        (None, false, "127.0.0.1"),
    ] {
        let server = Server::answering(ANSWER).await?;
        let there = reaching(&format!("http://{}", server.at), None)?;
        let guard = guard.map(str::parse).transpose()?;
        let line = Line::new(there, Kept::default().saying()).behind(guard);
        let line = Running::carrying(line, Places::default()).await?;
        assert!(line.asked(asking).await?.ends_with("hello"));
        let sent = server.last().to_lowercase();
        assert_eq!(sent.matches("x-forwarded-for").count(), 1, "{sent}");
        assert!(
            sent.contains(&format!("\r\nx-forwarded-for: {named}\r\n")),
            "{sent}"
        );
        assert_eq!(
            sent.contains("\r\nx-forwarded-proto: https\r\n"),
            passed,
            "{sent}"
        );
        assert_eq!(
            sent.contains("\r\nx-forwarded-host: home\r\n"),
            passed,
            "{sent}"
        );
        assert!(!sent.contains("6.6.6.6"), "{sent}");
    }
    Ok(())
}

#[tokio::test]
async fn one_client_behind_the_door_leaves_places_for_the_others() -> Tested {
    let more = Kept::default();
    let server = a_film(&more).await?;
    let there = reaching(&format!("http://{}", server.at), None)?;
    let line = Line::new(there, Kept::default().saying()).behind(Some("127.0.0.1".parse()?));
    let line = Running::carrying(line, Places::sized((4, 1), (0, 0), 1, 0)).await?;
    let mut films = Vec::new();
    for (client, status) in [
        ("X-Forwarded-For: 10.0.0.1", "200"),
        ("X-Forwarded-For: 10.0.0.1", "503"),
        ("X-Forwarded-For: 10.0.0.1, 10.0.0.2", "200"),
        ("X-Other: 1", "200"),
        ("X-Forwarded-For: nobody", "503"),
    ] {
        let mut film = TcpStream::connect(line.at).await?;
        let asked = format!("GET / HTTP/1.1\r\nHost: media\r\n{client}\r\n\r\n");
        film.write_all(asked.as_bytes()).await?;
        let head = timeout(SOON, head_of(&mut film)).await?;
        assert!(
            head.starts_with(&format!("HTTP/1.1 {status} ")),
            "{client}: {head}"
        );
        films.push(film);
    }
    more.keep("more");
    for film in &mut films {
        timeout(SOON, film.read_to_end(&mut Vec::new())).await??;
    }
    assert!(line.got("/").await?.starts_with("HTTP/1.1 200 "));
    Ok(())
}

#[tokio::test]
async fn an_answer_nobody_reads_is_given_up_in_the_end() -> Tested {
    let server = Server::doing(None, |mut stream, _| async move {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
        let _ = taken(&mut stream).await;
    })
    .await?;
    let line = waiting(&server, |waits| waits.unread = Duration::from_secs(2)).await?;
    let mut film = TcpStream::connect(line.at).await?;
    film.write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
        .await?;
    until(|| server.opened() == 1).await?;
    assert_eq!(line.places.left(), 0);
    until(|| line.places.left() == 1).await?;
    drop(film);
    Ok(())
}

#[tokio::test]
async fn a_websocket_nobody_speaks_on_is_closed_and_one_somebody_speaks_on_is_not() -> Tested {
    let server = Server::doing(None, |mut stream, _| async move {
        let _ = stream
            .write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n")
            .await;
        let mut heard = [0_u8; 1];
        while stream.read(&mut heard).await.is_ok_and(|count| count > 0) {}
    })
    .await?;
    let idle = Duration::from_millis(800);
    let line = waiting(&server, |waits| waits.idle = idle).await?;
    let mut stream = TcpStream::connect(line.at).await?;
    stream.write_all(UPGRADING.as_bytes()).await?;
    assert!(timeout(SOON, head_of(&mut stream)).await?.contains(" 101 "));
    for _ in 0..4 {
        tokio::time::sleep(idle / 2).await;
        stream.write_all(b"x").await?;
    }
    assert_eq!(line.places.left(), 0);
    let from = Instant::now();
    assert_eq!(timeout(SOON, stream.read(&mut [0_u8; 1])).await??, 0);
    assert!(from.elapsed() >= idle / 2);
    Ok(())
}

/// How many more long answers `line` has a place for, holding each until all are counted.
fn roomy(line: &Running) -> usize {
    let held: Vec<_> = (1_u32..)
        .map_while(|client| {
            let client = std::net::Ipv4Addr::from(client).into();
            let share = line.places.shares().share(client)?;
            let place = line.places.roomy(Some(&share))?;
            Some((place, share))
        })
        .collect();
    held.len()
}

#[tokio::test]
async fn a_long_answer_is_carried_in_large_buffers_while_there_is_a_place_for_it() -> Tested {
    let sending = "Content-Length: 1\r\n\r\na";
    for (length, rest, taken) in [
        ("", "\r\n", 1),
        ("Content-Length: 1048576\r\n", "\r\n", 1),
        ("Content-Length: 1048575\r\n", "\r\n", 0),
        ("", sending, 0),
    ] {
        let over = Kept::default();
        let ending = over.clone();
        let server = Server::doing(None, move |mut stream, _| {
            let ending = ending.clone();
            async move {
                let head = format!("HTTP/1.1 200 OK\r\n{length}\r\n");
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = until(|| !ending.all().is_empty()).await;
            }
        })
        .await?;
        let line = Running::before(&server).await?;
        let all = roomy(&line);
        let mut film = TcpStream::connect(line.at).await?;
        let asked = format!("GET / HTTP/1.1\r\nHost: media\r\n{rest}");
        film.write_all(asked.as_bytes()).await?;
        timeout(SOON, head_of(&mut film)).await?;
        assert_eq!(roomy(&line), all - taken, "{length}{rest}");
        over.keep("over");
        until(|| roomy(&line) == all).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_request_whose_turn_comes_is_carried_and_one_whose_turn_does_not_is_told() -> Tested {
    for (patience, status) in [(SOON, "200"), (Duration::from_millis(100), "503")] {
        let more = Kept::default();
        let server = a_film(&more).await?;
        let there = reaching(&format!("http://{}", server.at), None)?;
        let mut places = Places::sized((1, 1), (2, 1), 1, 0);
        places.patience = patience;
        let line = Running::carrying(Line::new(there, Kept::default().saying()), places).await?;
        let mut film = TcpStream::connect(line.at).await?;
        film.write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
            .await?;
        timeout(SOON, head_of(&mut film)).await?;
        let ending = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(server.opened(), 1);
            more.keep("more");
        };
        let (answer, ()) = tokio::join!(line.got("/"), ending);
        let answer = answer?;
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status} ")),
            "{answer}"
        );
        let again = answer.to_lowercase().contains("\r\nretry-after: 10\r\n");
        assert_eq!(again, status == "503", "{answer}");
    }
    Ok(())
}

#[tokio::test]
async fn a_transfer_that_stands_still_is_closed_at_both_ends_whoever_it_waits_for() -> Tested {
    let soon = Duration::from_secs(1);
    let post = "POST / HTTP/1.1\r\nHost: media\r\nContent-Length: 268435456\r\n\r\n";
    let get = "GET / HTTP/1.1\r\nHost: media\r\n\r\n";
    for (answer, request, sending) in [
        ("", post, true),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nbegun",
            get,
            false,
        ),
    ] {
        let server = Server::holding(answer).await?;
        let line = waiting(&server, |waits| {
            waits.silent = soon;
            waits.stalled = soon;
        })
        .await?;
        let mut stream = TcpStream::connect(line.at).await?;
        stream.write_all(request.as_bytes()).await?;
        if sending {
            let filling = async { while stream.write_all(PIECE).await.is_ok() {} };
            timeout(SOON, filling).await?;
        }
        let _ = timeout(SOON, stream.read_to_end(&mut Vec::new())).await?;
        until(|| line.places.left() == 1).await?;
        server.reads_on();
        until(|| server.ended() == 1).await?;
    }

    let gone = Kept::default();
    let noting = gone.clone();
    let server = Server::doing(None, move |mut stream, _| {
        let noting = noting.clone();
        async move {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
            endless(&mut stream).await;
            noting.keep("gone");
        }
    })
    .await?;
    let line = waiting(&server, |waits| waits.unread = soon).await?;
    let mut film = TcpStream::connect(line.at).await?;
    film.write_all(get.as_bytes()).await?;
    until(|| gone.all() == ["gone"]).await?;
    until(|| line.places.left() == 1).await?;
    let _ = timeout(SOON, film.read_to_end(&mut Vec::new())).await?;
    Ok(())
}

#[tokio::test]
async fn whoever_pauses_longer_than_a_server_may_be_silent_reads_on_where_they_were() -> Tested {
    let server = Server::doing(None, |mut stream, _| async move {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
        endless(&mut stream).await;
    })
    .await?;
    let stalled = Duration::from_millis(500);
    let line = waiting(&server, |waits| waits.stalled = stalled).await?;
    let mut film = TcpStream::connect(line.at).await?;
    film.write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
        .await?;
    timeout(SOON, head_of(&mut film)).await?;
    tokio::time::sleep(stalled * 6).await;
    assert_eq!(line.places.left(), 0);
    let mut held = vec![0_u8; 64 * 1024 * 1024];
    timeout(SOON, film.read_exact(&mut held)).await??;
    Ok(())
}
