use super::Address;
use crate::line::fixtures::Tested;

#[test]
fn the_base_url_is_put_in_front_exactly_once_also_an_empty_one_and_one_with_a_slash_at_its_end(
) -> Tested {
    for (address, put) in [
        ("http://192.168.1.20:8096", "/Items?a=/b"),
        ("http://192.168.1.20:8096/", "/Items?a=/b"),
        ("http://192.168.1.20:8096/films", "/films/Items?a=/b"),
        ("http://192.168.1.20:8096/films/", "/films/Items?a=/b"),
        ("http://192.168.1.20:8096/a/films//", "/a/films/Items?a=/b"),
    ] {
        assert_eq!(
            Address::read(address)?.beneath("/Items?a=/b"),
            put,
            "{address}"
        );
    }
    let films = Address::read("http://192.168.1.20/films")?;
    assert_eq!(films.beneath("/films/x"), "/films/films/x");
    assert_eq!(films.beneath("//x"), "/films//x");
    Ok(())
}

#[test]
fn the_base_url_is_taken_off_once_and_only_where_the_path_begins_with_it() -> Tested {
    let films = Address::read("http://192.168.1.20/films/")?;
    for (path, without) in [
        ("/films/web/", "/web/"),
        ("/films/films/web", "/films/web"),
        ("/films", "/"),
        ("/films?a=1", "/?a=1"),
        ("/films#top", "/#top"),
        ("/filmsandmore", "/filmsandmore"),
        ("/web/films/", "/web/films/"),
        ("web/", "web/"),
    ] {
        assert_eq!(films.without_base(path), without, "{path}");
    }
    let bare = Address::read("http://192.168.1.20")?;
    for path in ["/web/", "/", "web", "?a", "#a", ""] {
        assert_eq!(bare.without_base(path), path);
    }
    Ok(())
}

#[test]
fn it_is_named_with_its_port_only_where_that_is_not_the_schemes_own() -> Tested {
    for (address, authority, scheme, named) in [
        ("http://192.168.1.20", "192.168.1.20", "http", false),
        ("http://192.168.1.20:443", "192.168.1.20:443", "http", false),
        (
            "https://Films.example.org",
            "films.example.org",
            "https",
            true,
        ),
        (
            "https://films.example.org:80",
            "films.example.org:80",
            "https",
            true,
        ),
        ("http://[fd00::1]:8096", "[fd00::1]:8096", "http", false),
        ("http://[FD00:0::1]", "[fd00::1]", "http", false),
        ("HTTP://192.168.1.20:80/", "192.168.1.20", "http", false),
    ] {
        let read = Address::read(address)?;
        assert_eq!(read.authority(), authority);
        assert_eq!(read.scheme(), scheme);
        assert_eq!(read.encrypted(), scheme == "https");
        assert_eq!(read.named(), named);
    }
    Ok(())
}

#[test]
fn anything_but_one_plain_address_is_refused_without_repeating_it() {
    let long = format!("http://media/{}", "a".repeat(1100));
    for wrong in [
        "",
        "media:8096",
        "ftp://media",
        "http://",
        "http://someone@media",
        "http://:secret@media",
        "http://media/?token=secret",
        "http://media/#secret",
        "http://media/films/../secret",
        "http://media/%2e%2e/secret",
        "http://media/./secret",
        "http://media/ secret",
        "http://med\tia/secret",
        "http://media:99999/",
        "http://192.168.1:8096",
        "http://010.0.0.1",
        "http://3232235777",
        "http://0x7f.0.0.1",
        "http:media:8096",
        "http:/media",
        "http:///media",
        "http://media:",
        "http://media:08096",
        "http://[fd00::1",
        "http://media/{films}",
        long.as_str(),
    ] {
        let why = Address::read(wrong).err().unwrap_or_default();
        assert!(!why.is_empty(), "{wrong}");
        assert!(!why.contains("secret"), "{wrong}");
    }
}
