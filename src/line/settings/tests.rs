use std::path::PathBuf;

use super::Settings;
use crate::line::fixtures::Tested;

const PIN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// What is read where each name of `over` holds that, and every other what it needs.
fn read(over: &[(&str, Option<&str>)]) -> Result<Settings, String> {
    let handed = |name: &str| {
        let usual = match name {
            "LINE_ADDRESS" => Some("http://192.168.1.20:8096/films"),
            "LINE_THIS_MACHINE" => Some("192.168.1.20,,172.17.0.1"),
            "LINE_PORT" => Some("8096"),
            "LINE_TLS_PORT" => Some("8920"),
            "LINE_CERTIFICATE" => Some("/config/internal.p12"),
            _ => None,
        };
        over.iter()
            .find(|(over, _)| *over == name)
            .map_or(usual, |(_, value)| *value)
            .map(str::to_owned)
    };
    Settings::read(handed)
}

#[test]
fn what_is_handed_over_is_read() -> Tested {
    let settings = read(&[])?;
    assert_eq!(settings.address.authority(), "192.168.1.20:8096");
    assert!(settings.this_machine.holds("172.17.0.1".parse()?));
    assert!(!settings.this_machine.holds("172.17.0.2".parse()?));
    assert_eq!((settings.port, settings.tls_port), (8096, 8920));
    assert_eq!(settings.certificate, PathBuf::from("/config/internal.p12"));
    assert_eq!((settings.pin, settings.guard), (None, None));
    let guarded = read(&[("LINE_GUARD", Some("10.80.96.18"))])?;
    assert_eq!(guarded.guard, Some("10.80.96.18".parse()?));
    assert_eq!(read(&[("LINE_GUARD", Some(""))])?.guard, None);
    Ok(())
}

#[test]
fn an_encrypted_address_needs_no_address_of_this_machine_and_takes_a_pin() -> Tested {
    let settings = read(&[
        ("LINE_ADDRESS", Some("https://films.example.org")),
        ("LINE_THIS_MACHINE", Some("")),
        ("LINE_CERTIFICATE_SHA256", Some(PIN)),
    ])?;
    assert_eq!(settings.pin.as_deref(), Some(PIN));
    assert!(settings.this_machine.is_empty());
    let settings = read(&[("LINE_CERTIFICATE_SHA256", Some(""))])?;
    assert_eq!(settings.pin, None);
    Ok(())
}

/// Where the line goes through in these tests.
const THROUGH: (&str, Option<&str>) = ("LINE_THROUGH", Some("10.80.96.50:8922"));

#[test]
fn a_place_to_go_through_is_read_with_its_certificate_and_no_address_of_this_machine() -> Tested {
    let settings = read(&[
        ("LINE_THIS_MACHINE", Some("")),
        THROUGH,
        ("LINE_THROUGH_CERTIFICATE_SHA256", Some(PIN)),
    ])?;
    assert_eq!(settings.address.authority(), "192.168.1.20:8096");
    let through = settings.through.map(|through| (through.at, through.pin));
    assert_eq!(through, Some(("10.80.96.50:8922".parse()?, PIN.to_owned())));
    let empty = read(&[
        ("LINE_THROUGH", Some("")),
        ("LINE_THROUGH_CERTIFICATE_SHA256", Some("")),
    ])?;
    assert_eq!(empty.through, None);
    Ok(())
}

#[test]
fn half_a_place_to_go_through_or_one_beside_another_road_is_refused() {
    let machine = ("LINE_THIS_MACHINE", Some(""));
    let pin = ("LINE_THROUGH_CERTIFICATE_SHA256", Some(PIN));
    for (over, named) in [
        (vec![machine, THROUGH], "LINE_THROUGH_CERTIFICATE_SHA256 is"),
        (vec![machine, pin], "LINE_THROUGH is not set"),
        (vec![THROUGH, pin], "LINE_THIS_MACHINE names an address"),
        (
            vec![
                machine,
                THROUGH,
                pin,
                ("LINE_ADDRESS", Some("https://films.example.org")),
            ],
            "for an address that is https",
        ),
        (
            vec![
                machine,
                THROUGH,
                ("LINE_THROUGH_CERTIFICATE_SHA256", Some("handed")),
            ],
            "LINE_THROUGH_CERTIFICATE_SHA256 is not a SHA-256",
        ),
        (
            vec![machine, pin, ("LINE_THROUGH", Some("handed:8922"))],
            "LINE_THROUGH is not an address and a port",
        ),
        (
            vec![machine, pin, ("LINE_THROUGH", Some("127.0.0.1:8922"))],
            "LINE_THROUGH is not an address and a port",
        ),
        (
            vec![machine, pin, ("LINE_THROUGH", Some("10.80.96.50:0"))],
            "LINE_THROUGH is not an address and a port",
        ),
    ] {
        let why = read(&over).err().unwrap_or_default();
        assert!(why.contains(named), "{over:?}: {why}");
        assert!(!why.contains("handed"), "{why}");
    }
}

#[test]
fn it_refuses_to_start_naming_what_is_missing_or_does_not_read() {
    let https = ("LINE_ADDRESS", Some("https://films.example.org"));
    let upper = PIN.to_uppercase();
    for (over, named) in [
        (vec![("LINE_ADDRESS", None)], "LINE_ADDRESS is not set"),
        (vec![("LINE_ADDRESS", Some("films"))], "LINE_ADDRESS is not"),
        (
            vec![("LINE_THIS_MACHINE", None)],
            "LINE_THIS_MACHINE is not",
        ),
        (
            vec![("LINE_THIS_MACHINE", Some(""))],
            "LINE_THIS_MACHINE names no",
        ),
        (
            vec![("LINE_THIS_MACHINE", Some("10.0.0.1,handed"))],
            "LINE_THIS_MACHINE names something that is not an address",
        ),
        (
            vec![("LINE_ADDRESS", Some("ftp://handed"))],
            "LINE_ADDRESS is neither",
        ),
        (
            vec![("LINE_PORT", Some("handed"))],
            "LINE_PORT is not a port",
        ),
        (
            vec![("LINE_GUARD", Some("handed"))],
            "LINE_GUARD is not one",
        ),
        (
            vec![("LINE_GUARD", Some("10.80.96.18,10.80.96.19"))],
            "LINE_GUARD is not one",
        ),
        (
            vec![("LINE_GUARD", Some("10.80.96.0/28"))],
            "LINE_GUARD is not one",
        ),
        (vec![("LINE_PORT", None)], "LINE_PORT is not set"),
        (vec![("LINE_PORT", Some("0"))], "LINE_PORT is not a port"),
        (
            vec![("LINE_TLS_PORT", Some("65536"))],
            "LINE_TLS_PORT is not",
        ),
        (vec![("LINE_TLS_PORT", Some("8096"))], "are the same port"),
        (
            vec![("LINE_CERTIFICATE", Some(""))],
            "LINE_CERTIFICATE is not",
        ),
        (
            vec![("LINE_CERTIFICATE_SHA256", Some(PIN))],
            "LINE_CERTIFICATE_SHA256 is set for an address that is not https",
        ),
        (
            vec![https, ("LINE_CERTIFICATE_SHA256", Some(upper.as_str()))],
            "LINE_CERTIFICATE_SHA256 is not a SHA-256",
        ),
        (
            vec![https, ("LINE_CERTIFICATE_SHA256", Some("0123"))],
            "LINE_CERTIFICATE_SHA256 is not a SHA-256",
        ),
    ] {
        let why = read(&over).err().unwrap_or_default();
        assert!(why.contains(named), "{over:?}: {why}");
        assert!(!why.contains("handed"), "{why}");
    }
}
