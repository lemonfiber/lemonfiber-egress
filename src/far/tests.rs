use std::path::PathBuf;

use super::{now, up, Settings};
use crate::line::certificate::{fingerprint, held, presented};
use crate::line::fixtures::{listening, Kept, Tested, Written};

/// What is read where `over` holds that, and every other name what it needs.
fn read(over: (&str, Option<&str>)) -> Result<Settings, String> {
    Settings::read(|name| {
        let usual = match name {
            "FAR_PORT" => "8921",
            "FAR_ASKED" => "10.80.96.50:8922",
            "FAR_LINE" => "10.80.96.51",
            "FAR_CERTIFICATE" => "/far/certificate.p12",
            "FAR_OFFERED" => "/far/offered.json",
            "FAR_MET" => "/far/met.json",
            _ => "",
        };
        let given = if over.0 == name { over.1 } else { Some(usual) };
        given.map(str::to_owned)
    })
}

#[test]
fn what_is_handed_over_is_read() -> Tested {
    let settings = read(("", None))?;
    assert_eq!(settings.port, 8921);
    assert_eq!(settings.asked, "10.80.96.50:8922".parse()?);
    assert_eq!(settings.line, "10.80.96.51".parse::<std::net::IpAddr>()?);
    assert_eq!(settings.certificate, PathBuf::from("/far/certificate.p12"));
    assert_eq!(settings.offered, PathBuf::from("/far/offered.json"));
    assert_eq!(settings.met, PathBuf::from("/far/met.json"));
    Ok(())
}

#[test]
fn it_refuses_to_start_naming_what_is_missing_or_does_not_read() {
    for name in [
        "FAR_PORT",
        "FAR_ASKED",
        "FAR_LINE",
        "FAR_CERTIFICATE",
        "FAR_OFFERED",
        "FAR_MET",
    ] {
        for missing in [None, Some("")] {
            let why = read((name, missing)).err();
            assert_eq!(why, Some(format!("{name} is not set")));
        }
    }
    for (name, handed, named) in [
        ("FAR_PORT", "0", "is not a port"),
        ("FAR_PORT", "handed", "is not a port"),
        ("FAR_ASKED", "10.80.96.50", "is not one address and a port"),
        ("FAR_ASKED", "0.0.0.0:8922", "is not one address and a port"),
        ("FAR_LINE", "handed", "is not one address"),
    ] {
        let why = read((name, Some(handed))).err();
        assert_eq!(why, Some(format!("{name} {named}")));
    }
}

#[test]
fn the_time_is_told_in_seconds() {
    assert!(now() > 1_700_000_000);
}

#[tokio::test]
async fn it_is_up_where_both_ports_answer_and_the_certificate_is_its_own() -> Tested {
    let written = Written::new()?;
    let pin = fingerprint(&written.file)?;
    let (certificate, _) = held(&written.file)?;
    assert_eq!(crate::line::reaching::sha256(&certificate), pin);
    let encrypting = presented(&written.file, Kept::default().saying())?;
    let (calls, asks) = (listening().await?, listening().await?);
    let (called, asked) = (calls.local_addr()?, asks.local_addr()?);
    tokio::spawn(async move {
        while let Ok((stream, _)) = calls.accept().await {
            let _ = encrypting.accept(stream).await;
        }
    });

    assert_eq!(up(called, asked, pin.clone()).await, Ok(()));
    let other = up(called, asked, "0".repeat(64)).await.err();
    assert!(other.is_some_and(|why| why.contains("no certificate is presented")));
    drop(asks);
    let gone = up(called, asked, pin).await.err();
    assert!(gone.is_some_and(|why| why.contains("nothing answers")));

    let silent = listening().await?.local_addr()?;
    assert!(up(silent, asked, "0".repeat(64)).await.is_err());
    assert!(held(&written.file.join("missing")).is_err());
    std::fs::write(&written.file, b"nothing")?;
    let refused = held(&written.file).err().unwrap_or_default();
    assert!(refused.contains("holds no certificate"));
    Ok(())
}

#[tokio::test]
async fn a_port_that_says_nothing_is_not_up() -> Tested {
    let silent = listening().await?;
    let at = silent.local_addr()?;
    let waited = up(at, at, "0".repeat(64)).await.err();
    assert!(waited.is_some_and(|why| why.contains("in time")));
    Ok(())
}
