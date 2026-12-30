//! The header fields meant for one connection alone, which RFC 9110 section 7.6.1 has an
//! intermediary take out, and the one upgrade it asks for again on the next.

use std::net::IpAddr;

use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};

/// The fields meant for one connection, whether `Connection` names them or not.
const ONE_CONNECTION: [HeaderName; 6] = [
    header::CONNECTION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    header::TE,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];

/// Who a request came from, as a proxy names them.
const FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

/// What else of a request a proxy names: how it came and what host it was sent to.
const FORWARDED: [HeaderName; 2] = [
    HeaderName::from_static("x-forwarded-proto"),
    HeaderName::from_static("x-forwarded-host"),
];

/// The fields anybody could name themselves with, which nobody in the stack writes.
const NAMING_ITSELF: [HeaderName; 2] = [header::FORWARDED, HeaderName::from_static("x-real-ip")];

/// The one protocol a connection is upgraded to.
const WEBSOCKET: &str = "websocket";

/// How a body whose length is not known beforehand is sent.
const CHUNKED: &str = "chunked";

/// What `Connection` says where a connection is upgraded.
const UPGRADE: &str = "upgrade";

/// Take every field meant for one connection alone out of `fields`.
pub(crate) fn passed_on(fields: &mut HeaderMap) {
    let named: Vec<HeaderName> = options(fields)
        .filter_map(|option| option.parse().ok())
        .collect();
    for name in ONE_CONNECTION.iter().chain(&named) {
        fields.remove(name);
    }
}

/// Whoever the proxy that sent `fields` says it asks for, where it names one: the last it
/// names, which is the one it added itself.
pub(crate) fn asked_for(fields: &HeaderMap) -> Option<IpAddr> {
    let last = fields.get_all(FORWARDED_FOR).iter().next_back()?;
    let last = last.to_str().ok()?.rsplit(',').next()?.trim();
    last.parse().ok().map(|ip: IpAddr| ip.to_canonical())
}

/// Have `fields` name who asks. The stack's own proxy is believed; anybody else, being
/// `itself`, is named by the address they connected from and by nothing they sent.
pub(crate) fn naming(fields: &mut HeaderMap, itself: Option<IpAddr>) {
    for name in NAMING_ITSELF {
        fields.remove(name);
    }
    let named = itself.and_then(|ip| HeaderValue::from_str(&ip.to_string()).ok());
    if let Some(named) = named {
        for name in FORWARDED {
            fields.remove(name);
        }
        fields.insert(FORWARDED_FOR, named);
    }
}

/// Whether `fields` say their body is encoded for this connection in any way but in chunks.
pub(crate) fn encoded(fields: &HeaderMap) -> bool {
    let mut encodings = fields.get_all(header::TRANSFER_ENCODING).iter();
    encodings.any(|encoding| !encoding.as_bytes().eq_ignore_ascii_case(CHUNKED.as_bytes()))
}

/// Have `fields` say their body is sent in chunks.
pub(crate) fn in_chunks(fields: &mut HeaderMap) {
    fields.insert(header::TRANSFER_ENCODING, HeaderValue::from_static(CHUNKED));
}

/// Whether `fields` upgrade the connection to a websocket, and to nothing else.
pub(crate) fn websocket(fields: &HeaderMap) -> bool {
    let mut protocols = fields.get_all(header::UPGRADE).iter();
    let asked = protocols.next().is_some_and(|protocol| {
        protocol
            .as_bytes()
            .eq_ignore_ascii_case(WEBSOCKET.as_bytes())
    });
    asked
        && protocols.next().is_none()
        && options(fields).any(|option| option.eq_ignore_ascii_case(UPGRADE))
}

/// Have `fields` upgrade the connection to a websocket.
pub(crate) fn upgrading(fields: &mut HeaderMap) {
    fields.insert(header::CONNECTION, HeaderValue::from_static(UPGRADE));
    fields.insert(header::UPGRADE, HeaderValue::from_static(WEBSOCKET));
}

/// Every option `Connection` names in `fields`.
fn options(fields: &HeaderMap) -> impl Iterator<Item = &str> {
    fields
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
}

#[cfg(test)]
mod tests;
