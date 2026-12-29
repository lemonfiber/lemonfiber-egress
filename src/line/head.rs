//! A request's head, read whole and judged as it was written, before anything of it is
//! passed on.

use percent_encoding::percent_decode;
use tokio::io::{AsyncRead, AsyncReadExt};

/// The most bytes a head may take.
pub(crate) const LONGEST: usize = 32 * 1024;

/// The most header fields a head may hold.
pub(crate) const FIELDS: usize = 100;

/// The most digits a length may be written in.
const LENGTH: usize = 18;

/// How many times over a path may be percent-encoded and still be read.
const ENCODED: usize = 4;

/// What ends a head.
const END: &[u8] = b"\r\n\r\n";

/// Why a request is not passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// Whoever asked left before the head ended.
    Gone,
    /// It cannot be read one way only, or asks for something other than a path here.
    Unclear,
    /// It is longer, or holds more fields, than is read.
    Long,
}

impl Refused {
    /// What it is answered with.
    pub(crate) const fn answer(self) -> &'static [u8] {
        match self {
            Self::Gone => b"",
            Self::Unclear => {
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
            Self::Long => {
                b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
        }
    }
}

/// The head `stream` begins with, judged, and whatever arrived after it, as one run of
/// bytes.
///
/// # Errors
///
/// Why the request is not passed on.
pub(crate) async fn read<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Vec<u8>, Refused> {
    let (read, end) = whole(stream).await?;
    judged(read.get(..end).unwrap_or_default())?;
    Ok(read)
}

/// Everything read from `stream` until a head ended, and where it did.
async fn whole<S: AsyncRead + Unpin>(stream: &mut S) -> Result<(Vec<u8>, usize), Refused> {
    let mut read = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let count = stream.read(&mut chunk).await.map_err(|_| Refused::Gone)?;
        if count == 0 {
            return Err(Refused::Gone);
        }
        let from = read.len().saturating_sub(END.len() - 1);
        read.extend_from_slice(chunk.get(..count).unwrap_or_default());
        let added = read.get(from..).unwrap_or_default();
        let found = added.windows(END.len()).position(|window| window == END);
        let end = found.map_or(read.len(), |at| from + at + END.len());
        if broken(read.get(from..end).unwrap_or_default()) {
            return Err(Refused::Unclear);
        }
        if end > LONGEST {
            return Err(Refused::Long);
        }
        if found.is_some() {
            return Ok((read, end));
        }
    }
}

/// Whether a line in `bytes` ends in a line feed with no carriage return before it.
fn broken(bytes: &[u8]) -> bool {
    bytes
        .windows(2)
        .any(|pair| matches!(pair, [before, b'\n'] if *before != b'\r'))
}

/// Judge `head`, whole.
fn judged(head: &[u8]) -> Result<(), Refused> {
    let mut fields = [httparse::EMPTY_HEADER; FIELDS];
    let mut request = httparse::Request::new(&mut fields);
    let parsed = request.parse(head);
    if parsed == Err(httparse::Error::TooManyHeaders) {
        return Err(Refused::Long);
    }
    let latest = request.version == Some(1);
    let clear = parsed.is_ok_and(|parsed| parsed.is_complete())
        && head.first().is_some_and(u8::is_ascii_alphabetic)
        && request.method != Some("CONNECT")
        && request.path.is_some_and(is_a_path)
        && framed_once(request.headers, latest)
        && names_one_host(request.headers, latest);
    if clear {
        Ok(())
    } else {
        Err(Refused::Unclear)
    }
}

/// Whether `target` is a path on this server, with or without a query, which stays
/// beneath wherever it is put.
fn is_a_path(target: &str) -> bool {
    let path = target.split('?').next().unwrap_or_default();
    path.starts_with('/') && !target.contains('#') && !climbs(path)
}

/// Whether any step of `path` stands still or goes up, percent-encoded or not.
pub(crate) fn climbs(path: &str) -> bool {
    let mut read = path.as_bytes().to_vec();
    for _ in 0..ENCODED {
        read = percent_decode(&read).collect();
    }
    read.split(|byte| matches!(byte, b'/' | b'\\' | b';'))
        .any(|step| step == b"." || step == b"..")
}

/// Whether `fields` say one way only how long the body is; `chunks` where the version of
/// HTTP spoken knows bodies sent in chunks.
fn framed_once(fields: &[httparse::Header<'_>], chunks: bool) -> bool {
    let lengths = values(fields, "content-length");
    let encodings = values(fields, "transfer-encoding");
    match (lengths.as_slice(), encodings.as_slice()) {
        ([], []) => true,
        ([length], []) => {
            (1..=LENGTH).contains(&length.len()) && length.iter().all(u8::is_ascii_digit)
        }
        ([], [encoding]) => chunks && encoding.eq_ignore_ascii_case(b"chunked"),
        _ => false,
    }
}

/// Whether `fields` name one host, or none where `required` is not set, and mark neither
/// it nor the body's length as meant for this connection alone.
fn names_one_host(fields: &[httparse::Header<'_>], required: bool) -> bool {
    let named = match values(fields, "host").as_slice() {
        [] => !required,
        [host] => is_an_authority(host),
        _ => false,
    };
    named
        && !values(fields, "connection")
            .iter()
            .flat_map(|value| value.split(|byte| *byte == b','))
            .map(<[u8]>::trim_ascii)
            .any(|option| {
                option.eq_ignore_ascii_case(b"host")
                    || option.eq_ignore_ascii_case(b"content-length")
            })
}

/// Whether `host` is written as a host and its port are, and as nothing more.
fn is_an_authority(host: &[u8]) -> bool {
    !host.is_empty()
        && host.iter().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        })
}

/// Every value `fields` give `name`.
fn values<'a>(fields: &[httparse::Header<'a>], name: &str) -> Vec<&'a [u8]> {
    fields
        .iter()
        .filter(|field| field.name.eq_ignore_ascii_case(name))
        .map(|field| field.value.trim_ascii())
        .collect()
}

#[cfg(test)]
mod tests;
