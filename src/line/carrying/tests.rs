use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use super::{arrived, serve, Line, Places};
use crate::line::address::Address;
use crate::line::certificate::{fingerprint, presented};
use crate::line::fixtures::{
    head_of, listening, loopback, reaching, Kept, Names, Running, Server, Tested, Written, SOON,
};
use crate::line::reaching::Reaching;

const ANSWER: &str = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
const REFUSED: &str = "HTTP/1.1 400 Bad Request\r\n";

/// How much more is sent than the line may hold.
const LARGE: usize = 256 * 1024 * 1024;

/// More than every buffer between two ends of loopback holds together.
const BUFFERED: usize = 32 * 1024 * 1024;

/// One piece of a large body.
const PIECE: &[u8] = &[7; 64 * 1024];

#[tokio::test]
async fn another_host_an_absolute_form_target_and_connect_reach_nothing_else() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let other = Server::answering(ANSWER).await?;
    let line = Running::before(&server).await?;
    let to = other.at;
    for request in [
        format!("GET http://{to}/ HTTP/1.1\r\nHost: {to}\r\n\r\n"),
        format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n\r\n"),
        format!("GET {to}/ HTTP/1.1\r\nHost: {to}\r\n\r\n"),
        format!("GET /?a=\"b\" HTTP/1.1\r\nHost: {to}\r\n\r\n"),
        format!("GET /../ HTTP/1.1\r\nHost: {to}\r\n\r\n"),
        format!("POST / HTTP/1.1\r\nHost: {to}\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"),
        format!("POST / HTTP/1.1\r\nHost: {to}\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello"),
    ] {
        let answer = line.asked(&request).await?;
        assert!(answer.starts_with(REFUSED), "{request}: {answer}");
    }
    assert_eq!(server.opened(), 0);
    for target in ["/", &format!("//{to}/"), &format!("/http://{to}/")] {
        let request = format!("GET {target} HTTP/1.1\r\nHost: {to}\r\n\r\n");
        assert!(line.asked(&request).await?.ends_with("hello"));
        assert!(server
            .last()
            .starts_with(&format!("GET {target} HTTP/1.1\r\n")));
    }
    assert_eq!((server.opened(), other.opened()), (3, 0));
    Ok(())
}

#[tokio::test]
async fn a_redirect_is_never_followed_and_one_to_another_host_is_refused() -> Tested {
    let other = Server::answering(ANSWER).await?;
    let answer = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{}/\r\nContent-Length: 5\r\n\r\nhello",
        other.at
    );
    let server = Server::answering(&answer).await?;
    let line = Running::before(&server).await?;
    let answer = line.got("/").await?;
    assert!(answer.starts_with("HTTP/1.1 502 "), "{answer}");
    assert!(!answer.to_lowercase().contains("location"));
    assert!(!answer.contains("hello"));
    assert_eq!((server.opened(), other.opened()), (1, 0));

    let within =
        "HTTP/1.1 302 Found\r\nLocation: http://media:8096/films/web/\r\nContent-Length: 0\r\n\r\n";
    let server = Server::answering(within).await?;
    let line = Running::to(&format!("http://{}/films", server.at)).await?;
    let answer = line.got("/").await?;
    assert!(answer.contains("\r\nLocation: /web/\r\n"), "{answer}");
    assert_eq!(server.opened(), 1);
    Ok(())
}

#[tokio::test]
async fn the_base_url_stands_in_front_of_every_path_and_the_rest_is_byte_for_byte() -> Tested {
    let server = Server::answering(ANSWER).await?;
    for (base, put) in [
        ("", ""),
        ("/", ""),
        ("/films", "/films"),
        ("/films/", "/films"),
    ] {
        let line = Running::to(&format!("http://{}{base}", server.at)).await?;
        for target in [
            "/",
            "/films/a",
            "//a//b?",
            "/a%20%2F'()[]|;,~?b={c}&d=%zz&e=/../?",
        ] {
            assert!(line.got(target).await?.ends_with("hello"), "{target}");
            let line = format!("GET {put}{target} HTTP/1.1\r\n");
            assert!(
                server.last().starts_with(&line),
                "{line}: {}",
                server.last()
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn the_redirect_of_a_server_reached_by_name_comes_out_as_a_path() -> Tested {
    let answer = "HTTP/1.1 302 Found\r\nLocation: http://host.docker.internal:PORT/films/web/\r\nContent-Length: 0\r\n\r\n";
    let server = Server::doing(None, move |mut stream, head| async move {
        let named = head.to_lowercase();
        let (_, named) = named
            .split_once("host: host.docker.internal:")
            .unwrap_or_default();
        let port = named.split("\r\n").next().unwrap_or_default();
        let answer = answer.replace("PORT", port);
        let _ = stream.write_all(answer.as_bytes()).await;
    })
    .await?;
    let port = server.at.port();
    let line = Running::to(&format!("http://host.docker.internal:{port}/films")).await?;
    let answer = line.got("/").await?;
    assert!(answer.starts_with("HTTP/1.1 302 "), "{answer}");
    assert!(answer.contains("\r\nLocation: /web/\r\n"), "{answer}");
    Ok(())
}

#[tokio::test]
async fn an_answer_sent_in_chunks_passes_no_length_beside_them() -> Tested {
    let server = Server::answering("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n").await?;
    let line = Running::before(&server).await?;
    let answer = line.got("/").await?;
    assert!(
        !answer.to_lowercase().contains("content-length"),
        "{answer}"
    );
    assert!(
        answer.ends_with("\r\n\r\n5\r\nhello\r\n0\r\n\r\n"),
        "{answer}"
    );
    Ok(())
}

#[tokio::test]
async fn whoever_waits_to_be_told_to_send_a_body_is_told() -> Tested {
    let server = Server::doing(None, |mut stream, _| async move {
        let mut body = [0_u8; 5];
        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await;
        let _ = stream.read_exact(&mut body).await;
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n")
            .await;
        let _ = stream.write_all(&body).await;
    })
    .await?;
    let line = Running::before(&server).await?;
    let mut stream = TcpStream::connect(line.at).await?;
    stream
        .write_all(
            b"POST / HTTP/1.1\r\nHost: media\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
        )
        .await?;
    let told = timeout(SOON, head_of(&mut stream)).await?;
    assert!(told.starts_with("HTTP/1.1 100 "), "{told}");
    stream.write_all(b"hello").await?;
    let mut answer = String::new();
    timeout(SOON, stream.read_to_string(&mut answer)).await??;
    assert!(
        answer.starts_with("HTTP/1.1 200 ") && answer.ends_with("hello"),
        "{answer}"
    );
    Ok(())
}

#[tokio::test]
async fn what_is_meant_for_one_connection_stays_there_and_everything_else_passes() -> Tested {
    let server = Server::answering(
        "HTTP/1.1 200 OK\r\nX-Odd-Case: A\r\nSet-Cookie: a=b\r\nSet-Cookie: c=d\r\nKeep-Alive: timeout=5\r\nConnection: X-Own\r\nX-Own: 1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
    )
    .await?;
    let line = Running::before(&server).await?;
    let answer = line
        .asked("DELETE /a HTTP/1.1\r\nhOST: media:8096\r\nX-Odd-Case: B\r\nAuthorization: MediaBrowser Token=\"x\"\r\nCookie: a=b\r\nRange: bytes=1-\r\nX-Forwarded-For: 192.168.1.9\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Host: evil\r\nX-Real-IP: 192.168.1.9\r\nForwarded: for=192.168.1.9\r\nConnection: close, X-Own, X-Forwarded-For\r\nX-Own: 1\r\nKeep-Alive: 5\r\nTE: trailers\r\nProxy-Connection: close\r\nUpgrade: h2c\r\n\r\n")
        .await?;
    let sent = server.last();
    for kept in [
        "DELETE /a HTTP/1.1\r\n",
        ": media:8096\r\n",
        "\r\nX-Odd-Case: B\r\n",
        "\r\nAuthorization: MediaBrowser Token=\"x\"\r\n",
        "\r\nCookie: a=b\r\n",
        "\r\nRange: bytes=1-\r\n",
        "\r\nX-Forwarded-For: 127.0.0.1\r\n",
    ] {
        assert!(sent.contains(kept), "{kept}: {sent}");
    }
    assert_eq!(sent.matches("\r\n").count(), 8, "{sent}");
    for kept in [
        "\r\nX-Odd-Case: A\r\n",
        "\r\nSet-Cookie: a=b\r\n",
        "\r\nSet-Cookie: c=d\r\n",
    ] {
        assert!(answer.contains(kept), "{kept}: {answer}");
    }
    for gone in ["X-Own", "Keep-Alive", "timeout"] {
        assert!(!answer.contains(gone), "{gone}: {answer}");
    }
    assert!(answer.contains("hello"));
    assert!(!answer.to_lowercase().contains("\r\ndate:"), "{answer}");
    Ok(())
}

#[tokio::test]
async fn an_encrypted_server_named_by_name_is_asked_by_that_name_and_a_number_is_not() -> Tested {
    let written = Written::new()?;
    let accepting = presented(&written.file, Kept::default().saying())?;
    let server = Server::presenting(Some(accepting), ANSWER).await?;
    let pin = fingerprint(&written.file)?;
    let port = server.at.port();
    for (host, named) in [
        ("films", format!("films:{port}")),
        ("127.0.0.1", "media:8096".into()),
    ] {
        let reaching = reaching(&format!("https://{host}:{port}"), Some(pin.clone()))?;
        let line = Running::over(reaching, None, Places::default()).await?;
        assert!(line.got("/").await?.ends_with("hello"));
        let sent = server.last().to_lowercase();
        assert!(sent.contains(&format!("\r\nhost: {named}\r\n")), "{sent}");
        assert_eq!(sent.matches("host:").count(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn a_request_of_the_older_http_naming_no_host_names_the_servers() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let line = Running::before(&server).await?;
    let answer = line.asked("GET / HTTP/1.0\r\n\r\n").await?;
    assert!(answer.ends_with("hello"), "{answer}");
    let named = format!("\r\nhost: {}\r\n", server.at);
    assert!(server.last().to_lowercase().contains(&named));
    Ok(())
}

#[tokio::test]
async fn a_range_and_answers_without_a_body_go_through() -> Tested {
    for (method, answer) in [
        ("GET", "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-6/9\r\nContent-Length: 5\r\n\r\nhello"),
        ("GET", "HTTP/1.1 304 Not Modified\r\nETag: \"a\"\r\n\r\n"),
        ("GET", "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */9\r\nContent-Length: 0\r\n\r\n"),
        ("HEAD", "HTTP/1.1 200 OK\r\nContent-Length: 900\r\nAccept-Ranges: bytes\r\n\r\n"),
        ("POST", "HTTP/1.1 204 No Content\r\nX: y\r\n\r\n"),
    ] {
        let server = Server::answering(answer).await?;
        let line = Running::before(&server).await?;
        let request = format!("{method} /a HTTP/1.1\r\nHost: media\r\nRange: bytes=2-6\r\n\r\n");
        let got = line.asked(&request).await?;
        assert!(server.last().contains("\r\nRange: bytes=2-6\r\n"));
        for part in answer.split("\r\n") {
            assert!(got.contains(part), "{part}: {got}");
        }
        assert_eq!(got.split("\r\n\r\n").nth(1), answer.split("\r\n\r\n").nth(1));
    }
    Ok(())
}

/// A server that takes a body of `expected` bytes and then sends one as long.
async fn taking_and_sending(expected: usize) -> Result<Server, Box<dyn std::error::Error>> {
    Server::doing(None, move |mut stream, _| async move {
        let mut taken = (&mut stream).take(expected as u64);
        let taken = tokio::io::copy(&mut taken, &mut tokio::io::sink()).await;
        let head =
            format!("HTTP/1.1 200 OK\r\nX-Taken: {taken:?}\r\nContent-Length: {LARGE}\r\n\r\n");
        let _ = stream.write_all(head.as_bytes()).await;
        for _ in 0..LARGE / PIECE.len() {
            let _ = stream.write_all(PIECE).await;
        }
    })
    .await
}

#[tokio::test]
async fn a_body_far_larger_than_what_is_held_passes_both_ways() -> Tested {
    let server = taking_and_sending(LARGE).await?;
    let line = Running::before(&server).await?;
    let mut stream = TcpStream::connect(line.at).await?;
    let head = format!("POST / HTTP/1.1\r\nHost: media\r\nContent-Length: {LARGE}\r\n\r\n");
    stream.write_all(head.as_bytes()).await?;
    for _ in 0..LARGE / PIECE.len() {
        stream.write_all(PIECE).await?;
    }
    let head = timeout(SOON, head_of(&mut stream)).await?;
    assert!(head.contains(&format!("X-Taken: Ok({LARGE})")), "{head}");
    let got = tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
    assert_eq!(usize::try_from(got)?, LARGE);
    Ok(())
}

/// How much `stream` takes before it takes no more for a while.
async fn taken(stream: &mut (impl AsyncWriteExt + Unpin)) -> usize {
    let mut sent = 0;
    while let Ok(Ok(count)) = timeout(Duration::from_millis(500), stream.write(PIECE)).await {
        sent += count;
    }
    sent
}

#[tokio::test]
async fn no_more_of_a_body_is_taken_than_the_other_end_reads() -> Tested {
    let sent = Kept::default();
    let kept = sent.clone();
    let server = Server::doing(None, move |mut stream, head| {
        let kept = kept.clone();
        async move {
            if head.starts_with("GET") {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
                kept.keep(&taken(&mut stream).await.to_string());
            }
            tokio::time::sleep(SOON).await;
        }
    })
    .await?;
    let line = Running::before(&server).await?;

    let mut sending = TcpStream::connect(line.at).await?;
    let head = format!("POST / HTTP/1.1\r\nHost: media\r\nContent-Length: {LARGE}\r\n\r\n");
    sending.write_all(head.as_bytes()).await?;
    let sent_on = timeout(SOON, taken(&mut sending)).await?;
    assert!(sent_on < BUFFERED, "{sent_on}");

    let mut reading = TcpStream::connect(line.at).await?;
    reading
        .write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
        .await?;
    timeout(SOON, async {
        while sent.all().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    let sent_back: usize = sent.all().concat().parse()?;
    assert!(sent_back < BUFFERED, "{sent_back}");
    drop((sending, reading));
    Ok(())
}

const UPGRADING: &str = "GET /socket?a=b HTTP/1.1\r\nHost: media\r\nConnection: keep-alive, Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: a\r\n\r\n";

/// A server that switches to `protocol` and then sends back what it is sent.
async fn switching(protocol: &str) -> Result<Server, Box<dyn std::error::Error>> {
    let answer = format!("HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: {protocol}\r\nSec-WebSocket-Accept: b\r\n\r\n");
    Server::doing(None, move |mut stream, _| {
        let answer = answer.clone();
        async move {
            let _ = stream.write_all(answer.as_bytes()).await;
            let (mut from, mut to) = tokio::io::split(stream);
            let _ = tokio::io::copy(&mut from, &mut to).await;
            let _ = to.shutdown().await;
        }
    })
    .await
}

#[tokio::test]
async fn a_websocket_goes_through_both_ways_and_holds_its_place_until_it_ends() -> Tested {
    let server = switching("websocket").await?;
    let address = format!("http://{}", server.at);
    let line = Running::over(reaching(&address, None)?, None, Places::of(1, 1, 0)).await?;
    let mut stream = TcpStream::connect(line.at).await?;
    stream.write_all(UPGRADING.as_bytes()).await?;
    let head = timeout(SOON, head_of(&mut stream)).await?.to_lowercase();
    assert!(head.starts_with("http/1.1 101 "), "{head}");
    assert!(head.contains("\r\nupgrade: websocket\r\n"), "{head}");
    assert!(head.contains("\r\nsec-websocket-accept: b\r\n"), "{head}");
    let sent = server.last().to_lowercase();
    assert!(sent.contains("\r\nconnection: upgrade\r\n"), "{sent}");
    assert!(sent.contains("\r\nupgrade: websocket\r\n"), "{sent}");
    let mut back = [0_u8; 5];
    for said in [b"\x81\x03one", b"\0\xff\r\n\n"] {
        stream.write_all(said).await?;
        timeout(SOON, stream.read_exact(&mut back)).await??;
        assert_eq!(&back, said);
    }
    assert!(line.got("/").await?.starts_with("HTTP/1.1 503 "));
    drop(stream);
    timeout(SOON, async {
        while line
            .asked(UPGRADING)
            .await
            .is_ok_and(|answer| answer.contains(" 503 "))
        {}
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn a_websocket_the_server_ends_is_ended_for_whoever_asked() -> Tested {
    let server = Server::answering(
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\nlast",
    )
    .await?;
    let line = Running::before(&server).await?;
    let answer = line.asked(UPGRADING).await?;
    assert!(answer.ends_with("\r\n\r\nlast"), "{answer}");
    Ok(())
}

#[tokio::test]
async fn an_answer_switching_to_what_was_not_asked_is_not_passed_on() -> Tested {
    let server = switching("h2c").await?;
    let line = Running::before(&server).await?;
    assert_eq!(line.asked(UPGRADING).await?, "");
    assert_eq!(line.got("/").await?, "");
    let other = UPGRADING.replace("websocket", "h2c");
    assert_eq!(line.asked(&other).await?, "");
    assert!(!server.last().to_lowercase().contains("upgrade"));
    Ok(())
}

#[tokio::test]
async fn a_slow_first_byte_is_waited_for() -> Tested {
    let server = Server::doing(None, |mut stream, _| async move {
        tokio::time::sleep(Duration::from_secs(7)).await;
        let _ = stream.write_all(ANSWER.as_bytes()).await;
    })
    .await?;
    let line = Running::before(&server).await?;
    assert!(line.got("/").await?.ends_with("hello"));
    Ok(())
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_is_given_up_after_5_seconds_unanswered() -> Tested {
    let silent = listening().await?;
    let at = silent.local_addr()?;
    let reaching = reaching(&format!("https://{at}"), Some("0".repeat(64)))?;
    let line = Running::over(reaching, None, Places::default()).await?;
    let from = Instant::now();
    assert_eq!(line.got("/").await?, "");
    let took = from.elapsed();
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_secs(8),
        "{took:?}"
    );
    drop(silent);
    let from = Instant::now();
    assert_eq!(line.got("/").await?, "");
    assert!(from.elapsed() < Duration::from_secs(3));
    assert_eq!(line.said.all().len(), 1);
    Ok(())
}

#[tokio::test]
async fn nothing_of_a_request_is_said_in_the_log() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let names = Names::standing_for(&[
        &["127.0.0.1"],
        &["192.0.2.1"],
        &["192.0.2.1"],
        &["127.0.0.1"],
    ]);
    let address = Address::read(&format!("http://media:{}/films", server.at.port()))?;
    let reaching = Reaching::to(address, loopback()?, None, names)?;
    let line = Running::over(reaching, None, Places::default()).await?;
    let request = "GET /secret-path?api_key=secret-query HTTP/1.1\r\nHost: secret-host\r\nAuthorization: secret-token\r\nCookie: secret-cookie\r\n\r\n";
    for answered in [true, false, false, true] {
        assert_eq!(!line.asked(request).await?.is_empty(), answered);
    }
    let malformed = request.replace("HTTP/1.1", "HTTP/9");
    assert!(line.asked(&malformed).await?.starts_with(REFUSED));
    let said = line.said.all();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(!said.concat().contains("secret"), "{said:?}");
    Ok(())
}

#[tokio::test]
async fn a_second_request_on_one_connection_is_never_carried() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let line = Running::before(&server).await?;
    let one = "GET /one HTTP/1.1\r\nHost: media\r\n\r\n";
    let two = "GET /two HTTP/1.1\r\nHost: media\r\n\r\n";
    let answer = line.asked(&format!("{one}{two}")).await?;
    assert_eq!(answer.matches("HTTP/1.1 ").count(), 1, "{answer}");
    assert!(answer.to_lowercase().contains("\r\nconnection: close\r\n"));
    assert_eq!(server.opened(), 1);
    assert!(server.last().starts_with("GET /one "));
    Ok(())
}

/// A server that starts a film of ten bytes and sends the rest once `more` is said.
async fn a_film(more: &Kept) -> Result<Server, Box<dyn std::error::Error>> {
    let more = more.clone();
    Server::doing(None, move |mut stream, _| {
        let more = more.clone();
        async move {
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhello")
                .await;
            while more.all().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let _ = stream.write_all(b"hello").await;
        }
    })
    .await
}

#[tokio::test]
async fn while_every_place_is_taken_another_request_is_told_so_and_a_film_goes_on() -> Tested {
    let more = Kept::default();
    let server = a_film(&more).await?;
    let address = format!("http://{}", server.at);
    let line = Running::over(reaching(&address, None)?, None, Places::of(1, 1, 0)).await?;
    let mut film = TcpStream::connect(line.at).await?;
    film.write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
        .await?;
    assert!(timeout(SOON, head_of(&mut film)).await?.contains(" 200 "));

    assert!(line.got("/").await?.starts_with("HTTP/1.1 503 "));
    let waiting = TcpStream::connect(line.at).await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut closed = TcpStream::connect(line.at).await?;
    let mut nothing = [0_u8; 1];
    assert_eq!(
        timeout(SOON, closed.read(&mut nothing)).await?.unwrap_or(0),
        0
    );
    assert_eq!(server.opened(), 1);

    more.keep("more");
    let mut rest = String::new();
    timeout(SOON, film.read_to_string(&mut rest)).await??;
    assert_eq!(rest, "hellohello");
    drop(waiting);
    Ok(())
}

#[tokio::test]
async fn whoever_sends_no_whole_head_is_let_go_and_another_is_told_or_answered_meanwhile() -> Tested
{
    let server = Server::answering(ANSWER).await?;
    let written = Written::new()?;
    let encrypting = presented(&written.file, Kept::default().saying())?;
    let address = format!("http://{}", server.at);
    let places = Places::of(3, 1, 0);
    let shared = places.clone();
    let line = Arc::new(Line::new(
        reaching(&address, None)?,
        Kept::default().saying(),
    ));
    let (plain, encrypted) = (listening().await?, listening().await?);
    let (at, encrypted_at) = (plain.local_addr()?, encrypted.local_addr()?);
    tokio::spawn(serve(plain, Arc::clone(&line), None, places.clone()));
    tokio::spawn(serve(encrypted, line, Some(encrypting), places));
    let line = Running {
        at,
        said: Kept::default(),
        places: shared,
    };

    let from = Instant::now();
    let mut slow = vec![TcpStream::connect(at).await?];
    assert!(line.got("/").await?.ends_with("hello"));
    slow.push(TcpStream::connect(encrypted_at).await?);
    slow.push(TcpStream::connect(at).await?);
    for stream in slow.iter_mut().step_by(2) {
        stream.write_all(b"GET / HTT").await?;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(line.got("/").await?.starts_with("HTTP/1.1 503 "));
    assert!(from.elapsed() < super::PATIENCE);
    for stream in &mut slow {
        let _ = timeout(SOON, stream.read_to_end(&mut Vec::new())).await?;
    }
    assert!(from.elapsed() >= super::PATIENCE);
    assert!(line.got("/").await?.ends_with("hello"));
    Ok(())
}

#[tokio::test]
async fn whoever_asked_leaving_ends_it_at_the_server_too() -> Tested {
    let ended = Kept::default();
    let kept = ended.clone();
    let server = Server::doing(None, move |mut stream, head| {
        let kept = kept.clone();
        async move {
            if head.starts_with("GET /begun") {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nhello").await;
            }
            let _ = stream.read_to_end(&mut Vec::new()).await;
            kept.keep(&head);
        }
    })
    .await?;
    let there = reaching(&format!("http://{}", server.at), None)?;
    let mut carrying = Line::new(there, Kept::default().saying());
    carrying.waits.silent = Duration::from_secs(1);
    let line = Running::carrying(carrying, Places::default()).await?;
    for (count, target) in [(1, "/waiting"), (2, "/begun")] {
        let mut stream = TcpStream::connect(line.at).await?;
        let request = format!("GET {target} HTTP/1.1\r\nHost: media\r\n\r\n");
        stream.write_all(request.as_bytes()).await?;
        timeout(SOON, async {
            while server.heads.all().len() < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(ended.all().len(), count - 1);
        drop(stream);
        timeout(SOON, async {
            while ended.all().len() < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn an_answer_cut_off_never_looks_whole() -> Tested {
    for (cut, seen) in [
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhello",
            "hello",
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n",
            "\r\n5\r\nhello\r\n",
        ),
        ("HTTP/1.1 200 OK\r\nContent-Le", ""),
        ("", ""),
    ] {
        let server = Server::answering(cut).await?;
        let line = Running::before(&server).await?;
        let answer = line.got("/").await?;
        assert!(
            answer.ends_with(seen) && !answer.contains("\r\n0\r\n"),
            "{answer}"
        );
        assert_eq!(answer.is_empty(), seen.is_empty(), "{cut}");
    }
    Ok(())
}

#[tokio::test]
async fn a_head_too_long_is_answered_so_to_whoever_is_still_sending() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let line = Running::before(&server).await?;
    let answer = line.got(&format!("/{}", "a".repeat(200_000))).await?;
    assert!(answer.starts_with("HTTP/1.1 431 "), "{answer}");
    assert_eq!(server.opened(), 0);
    Ok(())
}

#[tokio::test]
async fn a_page_of_a_hundred_posters_is_answered_whole_over_encryption_on_both_sides() -> Tested {
    let written = Written::new()?;
    let encrypting = presented(&written.file, Kept::default().saying())?;
    let server = Server::presenting(Some(encrypting.clone()), ANSWER).await?;
    let pin = fingerprint(&written.file)?;
    let there = reaching(&format!("https://{}", server.at), Some(pin.clone()))?;
    let line = Running::over(there, Some(encrypting), Places::default()).await?;
    let asking = Arc::new(reaching(&format!("https://{}", line.at), Some(pin))?);
    let posters: Vec<_> = (0..100)
        .map(|poster| {
            let asking = Arc::clone(&asking);
            tokio::spawn(async move {
                let mut stream = asking.connected().await?.stream;
                let request = format!("GET /{poster} HTTP/1.1\r\nHost: media\r\n\r\n");
                stream.write_all(request.as_bytes()).await?;
                let mut answer = String::new();
                stream.read_to_string(&mut answer).await.map(|_| answer)
            })
        })
        .collect();
    for poster in posters {
        assert!(timeout(SOON, poster).await???.ends_with("hello"));
    }
    assert_eq!(server.opened(), 100);
    Ok(())
}

#[tokio::test]
async fn what_is_not_encrypted_on_the_encrypted_port_is_closed_unanswered() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let written = Written::new()?;
    let encrypting = presented(&written.file, Kept::default().saying())?;
    let there = reaching(&format!("http://{}", server.at), None)?;
    let line = Running::over(there, Some(encrypting), Places::default()).await?;
    let answer = line.got("/").await?;
    assert!(!answer.contains("HTTP"), "{answer:?}");
    assert_eq!(server.opened(), 0);
    Ok(())
}

#[tokio::test]
async fn a_connection_that_could_not_be_taken_is_let_go_after_a_rest() -> Tested {
    let line = Arc::new(Line::new(
        reaching("http://media", None)?,
        Kept::default().saying(),
    ));
    let from = Instant::now();
    let failed = Err(std::io::ErrorKind::ConnectionAborted.into());
    arrived(failed, &line, None, &Places::default()).await;
    assert!(from.elapsed() >= super::REST);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_log_says_once_that_the_server_is_away_or_back_and_never_at_length() -> Tested {
    let said = Kept::default();
    let line = Line::new(reaching("http://media", None)?, said.saying());
    let why = std::io::Error::other("a".repeat(5000));
    line.tell(None);
    assert!(said.all().is_empty());
    for _ in 0..5 {
        line.tell(Some(&why));
        line.tell(None);
    }
    assert_eq!(said.all().len(), 1);
    assert_eq!(said.all().concat().len(), super::LONGEST_SAID);
    tokio::time::sleep(super::QUIET).await;
    line.tell(Some(&why));
    assert_eq!(said.all().len(), 1);
    line.tell(None);
    line.tell(None);
    assert_eq!(said.all().len(), 2);
    Ok(())
}

/// Wait until `done`.
async fn until(done: impl Fn() -> bool) -> Tested {
    let waited = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(SOON, waited).await?;
    Ok(())
}

#[tokio::test]
async fn whoever_leaves_gives_the_place_back_whatever_they_sent_and_whatever_the_server_does(
) -> Tested {
    let unread = PIECE.repeat(48);
    let post = format!("POST / HTTP/1.1\r\nHost: media\r\nContent-Length: {LARGE}\r\n\r\n");
    let begun = "HTTP/1.1 200 OK\r\n\r\nbegun";
    let switched =
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";
    for (answer, request, more) in [
        ("", "GET / HTTP/1.1\r\nHost: media\r\n\r\n", &b"\n"[..]),
        ("", post.as_str(), &unread),
        (ANSWER, post.as_str(), &unread),
        (begun, post.as_str(), &unread),
        (switched, UPGRADING, &unread),
    ] {
        let server = Server::holding(answer).await?;
        let there = reaching(&format!("http://{}", server.at), None)?;
        let mut carrying = Line::new(there, Kept::default().saying());
        carrying.waits.silent = Duration::from_millis(500);
        let line = Running::carrying(carrying, Places::of(1, 1, 0)).await?;
        let mut stream = TcpStream::connect(line.at).await?;
        stream.write_all(request.as_bytes()).await?;
        until(|| server.opened() == 1).await?;
        let _ = timeout(Duration::from_millis(300), stream.write_all(more)).await;
        drop(stream);
        until(|| line.places.left() == 1)
            .await
            .map_err(|_| format!("after {answer:?} the place is kept"))?;
        server.reads_on();
        until(|| server.ended() == 1)
            .await
            .map_err(|_| format!("after {answer:?} the connection is kept"))?;
    }
    Ok(())
}

#[tokio::test]
async fn a_body_sent_in_chunks_passes_whatever_the_method() -> Tested {
    for method in ["GET", "POST", "DELETE"] {
        let server = Server::doing(None, |mut stream, _| async move {
            let mut body = [0_u8; 15];
            let _ = stream.read_exact(&mut body).await;
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
            let _ = stream.write_all(&body).await;
        })
        .await?;
        let line = Running::before(&server).await?;
        let request = format!("{method} / HTTP/1.1\r\nHost: media\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n");
        let answer = line.asked(&request).await?;
        assert!(answer.contains("hello"), "{method}: {answer}");
        let sent = server.last().to_lowercase();
        assert!(
            sent.contains("\r\ntransfer-encoding: chunked\r\n"),
            "{sent}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_answer_encoded_for_one_connection_in_another_way_is_not_passed_on() -> Tested {
    let server = Server::answering(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
    )
    .await?;
    let line = Running::before(&server).await?;
    assert_eq!(line.got("/").await?, "");
    Ok(())
}

#[tokio::test]
async fn whoever_says_they_send_nothing_more_is_still_answered() -> Tested {
    let server = Server::doing(None, |mut stream, _| async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nhel").await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let _ = stream.write_all(b"lo").await;
    })
    .await?;
    let line = Running::before(&server).await?;
    let mut stream = TcpStream::connect(line.at).await?;
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
        .await?;
    stream.shutdown().await?;
    let mut answer = String::new();
    timeout(SOON, stream.read_to_string(&mut answer)).await??;
    assert!(answer.contains("hel\r\n2\r\nlo\r\n0\r\n"), "{answer}");
    Ok(())
}

#[tokio::test]
async fn a_location_is_judged_whatever_the_status() -> Tested {
    for (location, status) in [("http://other/x", "502"), ("/films/x", "201")] {
        let answer =
            format!("HTTP/1.1 201 Created\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n");
        let server = Server::answering(&answer).await?;
        let line = Running::to(&format!("http://{}/films", server.at)).await?;
        let answer = line.got("/").await?;
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status} ")),
            "{answer}"
        );
        assert_eq!(
            answer.contains("\r\nLocation: /x\r\n"),
            status == "201",
            "{answer}"
        );
        assert!(!answer.contains("other"), "{answer}");
    }
    Ok(())
}

/// The line in front of `server`, waiting as `waits` changes it.
async fn waiting(
    server: &Server,
    waits: impl FnOnce(&mut super::Waits),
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
    let line = Running::carrying(line, Places::sized(4, 0, 1, 1, 0)).await?;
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
    let held: Vec<_> = std::iter::from_fn(|| line.places.roomy()).collect();
    held.len()
}

#[tokio::test]
async fn a_long_answer_is_carried_in_large_buffers_while_there_is_a_place_for_it() -> Tested {
    let more = Kept::default();
    let film = more.clone();
    let server = Server::doing(None, move |mut stream, _| {
        let film = film.clone();
        async move {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nhello").await;
            while film.all().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    })
    .await?;
    let line = Running::before(&server).await?;
    let left = || roomy(&line);
    let all = left();
    let mut film = TcpStream::connect(line.at).await?;
    film.write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
        .await?;
    timeout(SOON, head_of(&mut film)).await?;
    assert_eq!(left(), all - 1);
    more.keep("more");
    timeout(SOON, film.read_to_end(&mut Vec::new())).await??;
    until(|| left() == all).await?;

    let server = Server::doing(None, |mut stream, _| async move {
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1048575\r\n\r\n")
            .await;
        tokio::time::sleep(SOON).await;
    })
    .await?;
    let line = Running::before(&server).await?;
    let mut poster = TcpStream::connect(line.at).await?;
    poster
        .write_all(b"GET / HTTP/1.1\r\nHost: media\r\n\r\n")
        .await?;
    timeout(SOON, head_of(&mut poster)).await?;
    assert_eq!(roomy(&line), all);
    Ok(())
}

#[tokio::test]
async fn a_request_whose_turn_comes_is_carried_and_one_whose_turn_does_not_is_told() -> Tested {
    for (patience, status) in [(SOON, "200"), (Duration::from_millis(100), "503")] {
        let more = Kept::default();
        let server = a_film(&more).await?;
        let there = reaching(&format!("http://{}", server.at), None)?;
        let mut places = Places::sized(1, 2, 1, 1, 0);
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
    }
    Ok(())
}
