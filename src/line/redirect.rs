//! Where a redirect leads. It is read as a browser reads it, stays on the server it came
//! from, and is passed on as a path without that server's host or base URL.

use hyper::header::{HeaderMap, HeaderValue, LOCATION};
use url::{Position, Url};

use crate::line::address::Address;

/// A host no redirect can name, telling one that names a host from one that does not.
const NOWHERE: &str = "nowhere.invalid";

/// Have the redirect in `fields` name a path on the server at `address`, which whoever
/// asked calls `host`; whether it stays there. Fields holding no redirect stay as they are.
pub(crate) fn stays(fields: &mut HeaderMap, address: &Address, host: &str) -> bool {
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

/// `location` as a path on the server at `address`, which whoever asked calls `host`, or
/// nothing where it leads anywhere else.
fn on_the_server(location: &str, address: &Address, host: &str) -> Option<String> {
    let at = |host: &str| Url::parse(&format!("{}://{host}/", address.scheme())).ok();
    let (asked, own, nowhere) = (at(host)?, at(&address.authority())?, at(NOWHERE)?);
    let to = asked.join(location).ok()?;
    if to.origin() != asked.origin() && to.origin() != own.origin() {
        return None;
    }
    let names_a_host = nowhere.join(location).ok()?.origin() != nowhere.origin();
    let path = if names_a_host {
        &to[Position::BeforePath..]
    } else {
        location
    };
    let path = address.without_base(path);
    (asked.join(&path).ok()?.origin() == asked.origin()).then_some(path)
}

#[cfg(test)]
mod tests;
