use hyper::header::{HeaderMap, HeaderValue, LOCATION, REFRESH};

use super::{led as leads, stays};
use crate::line::address::Address;
use crate::line::fixtures::Tested;

/// Where a redirect to `location` leads whoever asked `address` as `host`, if it stays.
fn led(address: &str, host: &str, location: &[u8]) -> Result<Option<String>, &'static str> {
    let address = Address::read(address)?;
    let mut fields = HeaderMap::new();
    let location = HeaderValue::from_bytes(location).map_err(|_| "not a value")?;
    fields.insert(LOCATION, location);
    let stays = stays(&mut fields, &address, host);
    let to = fields.get(LOCATION).and_then(|to| to.to_str().ok());
    Ok(to.filter(|_| stays).map(str::to_owned))
}

#[test]
fn a_redirect_within_the_server_becomes_a_path_without_its_host_or_base_url() -> Tested {
    for (location, to) in [
        ("/films/web/", "/web/"),
        ("/films", "/"),
        ("/films/films/a", "/films/a"),
        ("/web/?a=http://other/", "/web/?a=http://other/"),
        ("web/index.html", "web/index.html"),
        ("?a=1", "?a=1"),
        ("http://192.168.1.20:8096/films/web/#x", "/web/#x"),
        ("http://192.168.1.20:8096/other", "/other"),
        ("http://media:8920/films/web/", "/web/"),
        ("//media:8920/films/web/", "/web/"),
        ("HTTP://MEDIA:8920", "/"),
        ("http:other/x", "/other/x"),
        ("http:/other/x", "/other/x"),
    ] {
        let led = led(
            "http://192.168.1.20:8096/films",
            "media:8920",
            location.as_bytes(),
        )?;
        assert_eq!(led.as_deref(), Some(to), "{location}");
    }
    let own = "http://host.docker.internal:8096/films";
    let named = b"http://host.docker.internal:8096/films/web/";
    let web = led(own, "host.docker.internal:8096", named)?;
    assert_eq!(web.as_deref(), Some("/web/"));
    let led = led(
        "https://films.example.org",
        "films.example.org",
        b"https://films.example.org:443/a",
    )?;
    assert_eq!(led.as_deref(), Some("/a"));
    Ok(())
}

#[test]
fn a_redirect_to_another_host_port_or_scheme_does_not_stay() -> Tested {
    for location in [
        "http://other/",
        "//other/films/",
        "/\\other/",
        "\\\\other/",
        "/\t/other/",
        " //other/",
        "http://192.168.1.20/films/",
        "http://192.168.1.20:8097/films/",
        "https://192.168.1.20:8096/films/",
        "http://192.168.1.20:8096@other/",
        "/films//other/",
        "/films/\\other/",
        "http://192.168.1.20:8096//other/",
        "http://192.168.1.20:8096/films//other/",
        "javascript:alert(1)",
        "https:other/x",
        "https:/other/x",
        "https:///other/x",
        "http:///other/x",
        "blob:http://media:8096/x",
        "http:/films//other/",
        "http://",
        "f\u{ef}lms",
    ] {
        let led = led(
            "http://192.168.1.20:8096/films",
            "media:8096",
            location.as_bytes(),
        )?;
        assert_eq!(led, None, "{location}");
    }
    Ok(())
}

#[test]
fn an_answer_that_leads_nowhere_stays_and_one_leading_two_ways_does_not() -> Tested {
    let address = Address::read("http://192.168.1.20:8096")?;
    let mut fields = HeaderMap::new();
    assert!(stays(&mut fields, &address, "media"));
    assert!(fields.is_empty());
    fields.append(LOCATION, HeaderValue::from_static("/a"));
    fields.append(LOCATION, HeaderValue::from_static("/b"));
    assert!(!stays(&mut fields, &address, "media"));
    Ok(())
}

#[test]
fn an_encrypted_servers_redirect_is_read_under_both_schemes_too() -> Tested {
    let to = |location: &str| {
        led(
            "https://films.example.org/films",
            "media",
            location.as_bytes(),
        )
    };
    assert_eq!(to("https:other/x")?.as_deref(), Some("/other/x"));
    assert_eq!(
        to("https://films.example.org/films/x")?.as_deref(),
        Some("/x")
    );
    for elsewhere in [
        "http:other/x",
        "http://media/x",
        "//other/x",
        "https://other/x",
    ] {
        assert_eq!(to(elsewhere)?, None, "{elsewhere}");
    }
    Ok(())
}

#[test]
fn asking_again_after_a_while_stays_and_asking_elsewhere_does_not() -> Tested {
    let address = Address::read("http://192.168.1.20:8096")?;
    for (refresh, expected) in [
        ("5", true),
        (" 0.5 ", true),
        ("0; url=http://other/", false),
        ("0;http://other/", false),
        ("0, /web", false),
    ] {
        let mut fields = HeaderMap::new();
        fields.append(REFRESH, HeaderValue::from_static("1"));
        fields.append(REFRESH, HeaderValue::from_str(refresh)?);
        assert_eq!(stays(&mut fields, &address, "media"), expected, "{refresh}");
    }
    Ok(())
}

/// A `Refresh` naming an address goes and one naming none stays: a redirect holding the first
/// is refused whole, and any other answer is passed on without it.
#[test]
fn a_refresh_naming_an_address_goes_and_one_naming_none_stays_whatever_the_answer() -> Tested {
    let address = Address::read("http://192.168.1.20:8096")?;
    for (refresh, followed, passed, kept) in [
        ("5", true, true, true),
        ("5", false, true, true),
        ("0; url=http://other/", true, false, true),
        ("0; url=http://other/", false, true, false),
        ("0; url=/web", false, true, false),
    ] {
        let mut fields = HeaderMap::new();
        fields.insert(REFRESH, HeaderValue::from_str(refresh)?);
        if followed {
            fields.insert(LOCATION, HeaderValue::from_static("/a"));
        }
        let led = leads(&mut fields, &address, "media", followed);
        assert_eq!(led, passed, "{refresh} {followed}");
        assert_eq!(fields.contains_key(REFRESH), kept, "{refresh} {followed}");
    }
    Ok(())
}

#[test]
fn an_answer_that_is_no_redirect_loses_what_leads_elsewhere_and_nothing_else() -> Tested {
    let address = Address::read("http://192.168.1.20:8096/films")?;
    for (location, refresh, kept) in [
        ("http://other/x", "5", None),
        ("/films/films/x", "5", Some("/films/x")),
        ("/films/films/x", "0; url=http://other/", Some("/films/x")),
        ("http://other/x", "0; url=http://other/", None),
    ] {
        let mut fields = HeaderMap::new();
        fields.insert(LOCATION, HeaderValue::from_str(location)?);
        fields.insert(REFRESH, HeaderValue::from_str(refresh)?);
        assert!(leads(&mut fields, &address, "media", false));
        let to = fields.get(LOCATION).and_then(|to| to.to_str().ok());
        assert_eq!(to, kept, "{location} {refresh}");
        assert_eq!(fields.contains_key(REFRESH), refresh == "5", "{location}");
    }
    let mut fields = HeaderMap::new();
    fields.insert(LOCATION, HeaderValue::from_static("http://other/x"));
    assert!(!leads(&mut fields, &address, "media", true));
    Ok(())
}
