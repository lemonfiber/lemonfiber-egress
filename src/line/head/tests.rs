use tokio::io::AsyncWriteExt;

use super::{read, Refused, FIELDS, LONGEST_HEAD};
use crate::line::fixtures::Tested;

/// What becomes of `request`, arriving at once and then ending.
async fn judged(request: &str) -> Result<Vec<u8>, Refused> {
    read(&mut request.as_bytes()).await
}

#[tokio::test]
async fn a_clear_request_is_read_whole_and_as_it_was_written() {
    for request in [
        "GET / HTTP/1.1\r\nHost: media:8096\r\n\r\n",
        "GET /Items?a=../b&c=%2e%2e/&d=http://x/ HTTP/1.1\r\nhost: [fd00::1]:80\r\n\r\n",
        "GET /a..b/...//c%20d HTTP/1.1\r\nHost: media\r\nX-Odd:  a  \r\n\r\n",
        "GET / HTTP/1.0\r\n\r\n",
        "POST /x HTTP/1.1\r\nHost: media\r\nContent-Length: 5\r\n\r\nhello",
        "POST /x HTTP/1.1\r\nHost: media\r\nTransfer-Encoding: Chunked\r\n\r\n0\r\n\r\n",
        "POST /x HTTP/1.1\r\nHost: media\r\nContent-Length: 2\r\n\r\n\n\n",
        "GET / HTTP/1.1\r\nHost: media\r\nConnection: keep-alive, x-odd\r\n\r\n",
    ] {
        assert_eq!(
            judged(request).await,
            Ok(request.as_bytes().to_vec()),
            "{request}"
        );
    }
}

#[tokio::test]
async fn a_request_whose_length_can_be_read_two_ways_is_refused() {
    for fields in [
        "Content-Length: 5\r\nTransfer-Encoding: chunked",
        "Transfer-Encoding: chunked\r\nContent-Length: 5",
        "Content-Length: 5\r\nContent-Length: 5",
        "Content-Length: 5\r\ncontent-length: 6",
        "Content-Length: 5, 5",
        "Content-Length: +5",
        "Content-Length: -5",
        "Content-Length: 0x5",
        "Content-Length:",
        "Content-Length: 1234567890123456789",
        "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
        "Transfer-Encoding: gzip, chunked",
        "Transfer-Encoding: identity",
        "Transfer-Encoding: xchunked",
        "Transfer-Encoding : chunked",
        "Content-Length : 5",
        "X: y\r\n Transfer-Encoding: chunked",
        "X: y\nTransfer-Encoding: chunked",
        "X: y\rTransfer-Encoding: chunked",
        "X: y\0Transfer-Encoding: chunked",
        "Content-Length: 5\r\nConnection: content-length",
        "Connection: close, Host",
    ] {
        let request = format!("POST / HTTP/1.1\r\nHost: media\r\n{fields}\r\n\r\nhello");
        assert_eq!(judged(&request).await, Err(Refused::Unclear), "{fields}");
    }
    let old = "POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
    assert_eq!(judged(old).await, Err(Refused::Unclear));
}

#[tokio::test]
async fn a_request_for_anything_but_a_path_here_is_refused() {
    for line in [
        "CONNECT other:443 HTTP/1.1",
        "CONNECT /other HTTP/1.1",
        "GET http://other/ HTTP/1.1",
        "GET other/ HTTP/1.1",
        "OPTIONS * HTTP/1.1",
        "GET /a#b HTTP/1.1",
        "GET /a/../b HTTP/1.1",
        "GET /.. HTTP/1.1",
        "GET /./a HTTP/1.1",
        "GET /a/%2e%2E/b HTTP/1.1",
        "GET /a/.%2e/b HTTP/1.1",
        "GET /a%2f..%2fb HTTP/1.1",
        "GET /a/..\\b HTTP/1.1",
        "GET /a/..%5cb HTTP/1.1",
        "GET /a/%252e%252e/b HTTP/1.1",
        "GET /a/%25252e%25252e/b HTTP/1.1",
        "GET /a/..;/b HTTP/1.1",
        "GET /a b HTTP/1.1",
        "GET  / HTTP/1.1",
        "GET / HTTP/2.0",
        "GET / HTTP/1.1 ",
        "GET /",
        "",
        "\r\nGET / HTTP/1.1",
    ] {
        let request = format!("{line}\r\nHost: media\r\n\r\n");
        assert_eq!(judged(&request).await, Err(Refused::Unclear), "{line}");
    }
}

#[tokio::test]
async fn a_request_naming_no_host_two_or_something_else_is_refused() {
    for fields in [
        "X: y",
        "Host:",
        "Host: media\r\nHost: media",
        "Host: media/other",
        "Host: someone@media",
        "Host: media other",
        "Host: media,other",
    ] {
        let request = format!("GET / HTTP/1.1\r\n{fields}\r\n\r\n");
        assert_eq!(judged(&request).await, Err(Refused::Unclear), "{fields}");
    }
}

#[tokio::test]
async fn a_head_too_long_or_of_too_many_fields_is_refused_wherever_it_ends() {
    let start = "GET / HTTP/1.1\r\nHost: media\r\nX: ";
    let filled = |length: usize| {
        let fill = "a".repeat(length - start.len() - 4);
        format!("{start}{fill}\r\n\r\n")
    };
    assert!(judged(&filled(LONGEST_HEAD)).await.is_ok());
    assert_eq!(judged(&filled(LONGEST_HEAD + 1)).await, Err(Refused::Long));
    assert_eq!(
        judged(&"a".repeat(LONGEST_HEAD * 2)).await,
        Err(Refused::Long)
    );
    let fields = |count: usize| {
        let fields = "X: y\r\n".repeat(count - 1);
        format!("GET / HTTP/1.1\r\nHost: media\r\n{fields}\r\n")
    };
    assert!(judged(&fields(FIELDS)).await.is_ok());
    assert_eq!(judged(&fields(FIELDS + 1)).await, Err(Refused::Long));
}

#[tokio::test]
async fn a_head_arriving_a_byte_at_a_time_is_read_and_judged_alike() -> Tested {
    for (request, clear) in [
        ("GET / HTTP/1.1\r\nHost: media\r\n\r\n", true),
        ("GET / HTTP/1.1\r\nHost: media\n\r\n\r\n", false),
    ] {
        let (mut asking, mut asked) = tokio::io::duplex(1);
        let sending = tokio::spawn(async move { asking.write_all(request.as_bytes()).await });
        let read = read(&mut asked).await;
        assert_eq!(read.is_ok(), clear, "{request}");
        drop(asked);
        sending.await?.ok();
    }
    Ok(())
}

#[tokio::test]
async fn a_head_that_ends_too_soon_is_not_answered() {
    assert_eq!(judged("GET / HTTP/1.1\r\n").await, Err(Refused::Gone));
    assert!(Refused::Gone.answer().is_empty());
}
