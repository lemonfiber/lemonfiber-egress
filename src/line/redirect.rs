//! Where a redirect leads. It is read as a browser reads it, stays on the server it came
//! from, and is passed on as a path without that server's host or base URL.

use hyper::header::{HeaderMap, HeaderValue, LOCATION, REFRESH};
use url::{Position, Url};

use crate::line::address::Address;

/// A host no redirect can name, telling one that names a host from one that does not.
const NOWHERE: &str = "nowhere.invalid";

/// Have an answer's `fields` lead nowhere but to a path on the server at `address`, which
/// whoever asked calls `host`; whether they do. In one that is a redirect, being `followed`,
/// what leads elsewhere stays and is told so. In any other, such as one saying where something
/// was made, it is taken out, as what was asked for has been done.
pub(crate) fn led(fields: &mut HeaderMap, address: &Address, host: &str, followed: bool) -> bool {
    let within = stays(fields, address, host);
    if within || followed {
        return within;
    }
    if fields.get_all(REFRESH).iter().any(names_an_address) {
        fields.remove(REFRESH);
    }
    if !stays(fields, address, host) {
        fields.remove(LOCATION);
    }
    true
}

/// Have the redirect in `fields` name a path on the server at `address`, which whoever
/// asked calls `host`; whether it stays there. Fields holding no redirect stay as they are,
/// and one written in `Refresh` never stays.
fn stays(fields: &mut HeaderMap, address: &Address, host: &str) -> bool {
    if fields.get_all(REFRESH).iter().any(names_an_address) {
        return false;
    }
    let mut locations = fields.get_all(LOCATION).iter();
    let (Some(location), None) = (locations.next(), locations.next()) else {
        return !fields.contains_key(LOCATION);
    };
    let path = location
        .to_str()
        .ok()
        .and_then(|location| on_the_server(location, address, host))
        .and_then(|path| HeaderValue::from_str(&path).ok());
    let stays = path.is_some();
    if let Some(path) = path {
        fields.insert(LOCATION, path);
    }
    stays
}

/// Whether `refresh` holds more than after how long to ask again.
fn names_an_address(refresh: &HeaderValue) -> bool {
    let waits = |byte: &u8| byte.is_ascii_digit() || matches!(byte, b' ' | b'\t' | b'.');
    !refresh.as_bytes().iter().all(waits)
}

/// `location` as a path on the server at `address`, which whoever asked calls `host`, or
/// nothing where it leads anywhere else, whichever scheme it is read under.
fn on_the_server(location: &str, address: &Address, host: &str) -> Option<String> {
    let at = |scheme: &str, host: &str| Url::parse(&format!("{scheme}://{host}/")).ok();
    let asked = at(address.scheme(), host)?;
    let own = at(address.scheme(), &address.authority())?;
    let nowhere = at(address.scheme(), NOWHERE)?;
    let to = asked.join(location).ok()?;
    let stays = to.scheme() == address.scheme()
        && (to.origin() == asked.origin() || to.origin() == own.origin());
    let whole =
        Url::parse(location).is_ok() || nowhere.join(location).ok()?.origin() != nowhere.origin();
    let path = address.without_base(if whole {
        &to[Position::BeforePath..]
    } else {
        location
    });
    let everywhere = ["http", "https"].iter().all(|scheme| {
        at(scheme, host).is_some_and(|asked| {
            asked
                .join(&path)
                .is_ok_and(|to| to.origin() == asked.origin())
        })
    });
    (stays && everywhere).then_some(path)
}

#[cfg(test)]
mod tests;
