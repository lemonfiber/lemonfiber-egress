use std::net::IpAddr;
use std::time::Duration;

use rustls::RootCertStore;
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;

use super::{Answered, Asking, Found, MOST};
use crate::line::fixtures::{loopback as here, made, vouching, Names, Server, Tested};
use crate::line::reaching::sha256;
use crate::line::reaching::tests::encrypting;
use crate::line::settings::{Through, ADDRESS, PIN};

const ABOUT: &str = r#"{"Id":"4815"}"#;

fn answer() -> String {
    format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{ABOUT}",
        ABOUT.len()
    )
}

/// `/about` asked of `address`, held to `pin`.
fn asking(address: &str, pin: Option<&str>) -> Result<Asking, String> {
    Asking::read(
        |name| match name {
            ADDRESS => Some(address.to_owned()),
            PIN => pin.map(str::to_owned),
            _ => None,
        },
        Some("/about"),
    )
}

/// What answers at `address`, every name standing on loopback and `roots` vouching.
async fn found(address: &str, pin: Option<&str>, roots: RootCertStore) -> Result<Found, String> {
    let names = Names::standing_for(&[&["127.0.0.1"]]);
    asking(address, pin)?
        .found_trusting(names, (roots, here()?), Duration::from_secs(5))
        .await
}

fn loopback() -> IpAddr {
    IpAddr::from([127, 0, 0, 1])
}

fn told(certificate: Option<String>) -> Found {
    Found {
        address: loopback(),
        certificate,
        answered: Some(Answered {
            status: 200,
            location: None,
            body: ABOUT.to_owned(),
        }),
    }
}

#[tokio::test]
async fn the_path_is_asked_for_beneath_the_address_and_nothing_else_is_sent() -> Tested {
    let server = Server::answering(&answer()).await?;
    let port = server.at.port();

    let found = found(
        &format!("http://media:{port}/films"),
        None,
        RootCertStore::empty(),
    )
    .await?;

    assert_eq!(found, told(None));
    let head = server.last().to_lowercase();
    let mut lines: Vec<&str> = head.lines().filter(|line| !line.is_empty()).collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            "accept: application/json".to_owned(),
            "get /films/about http/1.1".to_owned(),
            format!("host: media:{port}"),
        ]
    );
    let written: serde_json::Value = serde_json::from_str(&found.written())?;
    assert_eq!(
        written,
        serde_json::json!({
            "address": "127.0.0.1", "certificate_sha256": null, "trusted": true,
            "status": 200, "location": null, "body": ABOUT,
        })
    );
    Ok(())
}

#[tokio::test]
async fn a_redirect_is_said_and_not_followed() -> Tested {
    let server = Server::answering(
        "HTTP/1.1 302 Found\r\nlocation: https://elsewhere.example/\r\ncontent-length: 0\r\n\r\n",
    )
    .await?;

    let found = found(
        &format!("http://{}", server.at),
        None,
        RootCertStore::empty(),
    )
    .await?;

    assert_eq!(
        found.answered,
        Some(Answered {
            status: 302,
            location: Some("https://elsewhere.example/".to_owned()),
            body: String::new(),
        })
    );
    assert_eq!(server.opened(), 1);
    Ok(())
}

#[tokio::test]
async fn a_certificate_is_trusted_where_an_authority_vouches_or_it_was_agreed_to() -> Tested {
    let made = made()?;
    let pin = sha256(made.cert.der());
    for versions in [rustls::ALL_VERSIONS, &[&rustls::version::TLS12]] {
        let server = Server::presenting(Some(encrypting(&made, versions)?), &answer()).await?;
        let address = format!("https://media:{}", server.at.port());

        let vouched = found(&address, None, vouching(made.cert.der())?).await?;
        assert_eq!(vouched, told(Some(pin.clone())));
        let agreed = found(&address, Some(&pin), RootCertStore::empty()).await?;
        assert_eq!(agreed, told(Some(pin.clone())));
    }
    Ok(())
}

#[tokio::test]
async fn a_certificate_nobody_vouches_for_is_said_and_sent_nothing() -> Tested {
    let made = made()?;
    let pin = sha256(made.cert.der());
    let another = rcgen::generate_simple_self_signed(vec!["media".to_owned()])?;
    let server =
        Server::presenting(Some(encrypting(&made, rustls::ALL_VERSIONS)?), &answer()).await?;
    let address = format!("https://media:{}", server.at.port());

    for held in [None, Some("0".repeat(64))] {
        let found = found(&address, held.as_deref(), vouching(another.cert.der())?).await?;
        assert_eq!(
            found,
            Found {
                address: loopback(),
                certificate: Some(pin.clone()),
                answered: None,
            }
        );
        assert!(found.written().contains(r#""trusted":false"#));
    }
    assert!(server.heads.all().is_empty(), "nothing was sent");
    Ok(())
}

#[tokio::test]
async fn what_does_not_answer_or_answers_too_much_is_a_failure() -> Tested {
    let much = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{}",
        MOST + 1,
        "a".repeat(MOST + 1)
    );
    for answer in [much.as_str(), "not http\r\n\r\n", ""] {
        let server = Server::answering(answer).await?;
        let found = found(
            &format!("http://{}", server.at),
            None,
            RootCertStore::empty(),
        )
        .await;
        assert!(found.is_err(), "{found:?}");
    }

    let unknown = asking("http://media:8096", None)?
        .found(Names::standing_for(&[]))
        .await;
    assert!(unknown.is_err());
    Ok(())
}

#[tokio::test]
async fn one_that_does_not_encrypt_is_a_failure_and_no_certificate() -> Tested {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("https://media:{}", listener.local_addr()?.port());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await
    });
    let failed = found(&address, None, vouching(made()?.cert.der())?).await;
    let why = failed.err().unwrap_or_default();
    assert!(why.contains("corrupt message"), "{why}");
    Ok(())
}

#[tokio::test]
async fn one_that_takes_the_connection_and_says_nothing_is_not_waited_for() -> Tested {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}", listener.local_addr()?);
    let asked = asking(&address, None)?
        .found_trusting(
            Names::standing_for(&[]),
            (RootCertStore::empty(), here()?),
            Duration::from_millis(100),
        )
        .await;
    assert_eq!(asked, Err("it did not answer in time".to_owned()));
    Ok(())
}

#[test]
fn what_is_handed_over_is_read_and_what_is_wrong_is_named() {
    let refused = |address: Option<&str>, pin: Option<&str>, path: Option<&str>| {
        Asking::read(
            |name| match name {
                ADDRESS => address.map(str::to_owned),
                PIN => pin.map(str::to_owned),
                _ => None,
            },
            path,
        )
        .err()
        .unwrap_or_default()
    };
    let there = Some("https://media");

    assert_eq!(refused(there, None, Some("/about")), "");
    assert_eq!(refused(there, Some(""), Some("/about")), "");
    assert!(refused(None, None, Some("/about")).starts_with(ADDRESS));
    assert!(refused(Some("ftp://media"), None, Some("/about")).starts_with(ADDRESS));
    assert!(refused(there, Some("no pin"), Some("/about")).starts_with(PIN));
    for path in [None, Some("about"), Some("/a b"), Some("/../about")] {
        assert!(refused(there, None, path).contains("path"), "{path:?}");
    }
}

#[tokio::test]
async fn no_address_of_the_container_or_of_a_link_alone_is_connected_to() -> Tested {
    let server = Server::answering(&answer()).await?;
    let port = server.at.port();
    for host in [
        "127.0.0.1",
        "[::1]",
        "[::ffff:127.0.0.1]",
        "169.254.169.254",
        "0.0.0.0",
    ] {
        for scheme in ["http", "https"] {
            let asked = asking(&format!("{scheme}://{host}:{port}"), None)?
                .found(Names::standing_for(&[]))
                .await;
            assert_eq!(
                asked,
                Err("it stands at no address a server can be reached at".to_owned()),
                "{scheme} {host}"
            );
        }
    }
    let named = asking(&format!("http://media:{port}"), None)?
        .found(Names::standing_for(&[&["127.0.0.1", "169.254.169.254"]]))
        .await;
    assert!(named.is_err());
    assert_eq!(server.opened(), 0);
    Ok(())
}

#[tokio::test]
async fn a_server_on_another_machine_is_asked_through_the_place_that_reaches_it() -> Tested {
    let made = made()?;
    let pin = sha256(made.cert.der());
    let encrypting = encrypting(&made, rustls::ALL_VERSIONS)?;
    let server = Server::presenting(Some(encrypting), &answer()).await?;
    let through = |pin: String| {
        asking("http://media.home:8096/films", None).map(|asking| Asking {
            through: Some(Through { at: server.at, pin }),
            ..asking
        })
    };
    let nobody = || Names::standing_for(&[]);

    assert_eq!(through(pin)?.found(nobody()).await?, told(None));
    let head = server.last().to_lowercase();
    assert!(head.starts_with("get /films/about http/1.1"), "{head}");
    assert!(head.contains("host: media.home:8096"), "{head}");

    let another = through("0".repeat(64))?.found(nobody()).await;
    assert!(another.is_err_and(|why| why.contains("another certificate")));
    assert_eq!(server.heads.all().len(), 1);
    Ok(())
}
