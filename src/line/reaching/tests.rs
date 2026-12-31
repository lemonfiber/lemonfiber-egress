use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use lemonfiber_ports::resolve::Resolver;

use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, SupportedProtocolVersion};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::TlsAcceptor;

use super::{sha256, Reaching};
use crate::line::address::Address;
use crate::line::fixtures::{loopback, made, vouching, Names, Server, Tested};
use crate::line::settings::Through;
use crate::machine::Machine;

const ANSWER: &str = "HTTP/1.1 204 No Content\r\n\r\n";

/// Whether a request sent over `reaching` is answered.
async fn answered(reaching: &Reaching) -> std::io::Result<bool> {
    let mut stream = reaching.connected().await?.stream;
    stream.write_all(b"GET / HTTP/1.1\r\n\r\n").await?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await?;
    Ok(answer == ANSWER)
}

/// What reaches `host` at `server`'s port without encryption, `this` being this machine
/// and the host standing for each of `answers` in turn.
fn plainly(
    host: &str,
    server: &Server,
    this: &[&str],
    answers: &[&[&str]],
) -> Result<Reaching, Box<dyn std::error::Error>> {
    let address = Address::read(&format!("http://{host}:{}", server.at.port()))?;
    let names = Names::standing_for(answers);
    Ok(Reaching::to(address, Machine::of(this)?, None, names)?.through(None)?)
}

#[tokio::test]
async fn without_encryption_only_an_address_of_this_machine_is_connected_to() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let here: &[&str] = &["127.0.0.1"];
    let elsewhere: &[&str] = &["192.0.2.1"];
    for host in ["127.0.0.1", "media", "[::ffff:127.0.0.1]"] {
        let reaching = plainly(host, &server, elsewhere, &[here])?;
        assert!(answered(&reaching).await.is_err(), "{host}");
    }
    for answers in [&[][..], &[&[][..]][..], &[elsewhere][..]] {
        let reaching = plainly("media", &server, here, answers)?;
        assert!(answered(&reaching).await.is_err(), "{answers:?}");
    }
    assert_eq!(server.opened(), 0);

    assert!(answered(&plainly("127.0.0.1", &server, here, &[])?).await?);
    assert!(
        answered(&plainly(
            "media",
            &server,
            here,
            &[&["192.0.2.1", "127.0.0.1"]]
        )?)
        .await?
    );
    assert_eq!(server.opened(), 2);
    Ok(())
}

#[tokio::test]
async fn a_name_that_changes_its_answer_is_judged_each_time_and_asked_once() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let (here, elsewhere): (&[&str], &[&str]) = (&["127.0.0.1"], &["192.0.2.1"]);
    let reaching = plainly("media", &server, here, &[here, elsewhere, here, elsewhere])?;
    assert!(answered(&reaching).await?);
    assert!(answered(&reaching).await.is_err());
    assert!(answered(&reaching).await?);
    assert!(answered(&reaching).await.is_err());
    assert_eq!(server.opened(), 2);
    Ok(())
}

/// What presents `made` over the TLS `versions`.
pub(crate) fn encrypting(
    made: &rcgen::CertifiedKey<rcgen::KeyPair>,
    versions: &[&'static SupportedProtocolVersion],
) -> Result<TlsAcceptor, rustls::Error> {
    let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)?
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

#[tokio::test]
async fn with_a_pin_only_the_certificate_agreed_to_is_accepted_and_no_byte_sent_to_another(
) -> Tested {
    let made = made()?;
    let pin = sha256(made.cert.der());
    for versions in [rustls::ALL_VERSIONS, &[&rustls::version::TLS12]] {
        let server = Server::presenting(Some(encrypting(&made, versions)?), ANSWER).await?;
        let address = Address::read(&format!("https://{}", server.at))?;
        let nowhere = || Names::standing_for(&[]);
        let agreed = Reaching::to(address.clone(), loopback()?, Some(pin.clone()), nowhere())?;
        assert!(answered(&agreed).await?);
        assert_eq!(server.heads.all().len(), 1);

        let another = Reaching::to(address, loopback()?, Some("0".repeat(64)), nowhere())?;
        let why = answered(&another).await.err().ok_or("it was accepted")?;
        assert!(why.to_string().contains(&pin), "{why}");
        assert_eq!(server.opened(), 2);
        assert_eq!(server.heads.all().len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn without_a_pin_only_a_certificate_vouched_for_and_made_out_to_the_name_is_accepted(
) -> Tested {
    let made = made()?;
    let encrypting = encrypting(&made, rustls::ALL_VERSIONS)?;
    let server = Server::presenting(Some(encrypting), ANSWER).await?;
    let names = || Names::standing_for(&[&["127.0.0.1"]]);
    let to = |host: &str| Address::read(&format!("https://{host}:{}", server.at.port()));
    for (host, vouched) in [
        ("media", true),
        ("other", false),
        ("[::ffff:127.0.0.1]", false),
    ] {
        let roots = vouching(made.cert.der())?;
        let reaching = Reaching::trusting(to(host)?, loopback()?, None, names(), roots)?;
        assert_eq!(
            answered(&reaching).await.unwrap_or_default(),
            vouched,
            "{host}"
        );
    }
    let public = Reaching::to(to("media")?, loopback()?, None, names())?;
    assert!(answered(&public).await.is_err());
    assert_eq!(server.heads.all().len(), 1);
    Ok(())
}

#[test]
fn a_host_no_certificate_can_name_is_refused() -> Tested {
    let address = Address::read("https://a_-.example_-")?;
    let refused = Reaching::to(address, loopback()?, None, Names::standing_for(&[]));
    assert!(refused.is_err());
    Ok(())
}

#[test]
fn why_encryption_could_not_be_set_up_is_said() {
    let said = String::from(super::Unset(rustls::Error::General(
        "no versions".to_owned(),
    )));
    assert!(said.starts_with("no encryption") && said.contains("no versions"));
}

#[tokio::test]
async fn an_encrypted_server_stands_at_home_or_out_there_and_nowhere_else() -> Tested {
    for (ip, stands) in [
        ("192.168.1.20", true),
        ("fd00::1", true),
        ("203.0.113.7", true),
        ("169.254.169.254", false),
        ("::ffff:169.254.169.254", false),
        ("fe80::1", false),
        ("224.0.0.1", false),
        ("127.0.0.1", false),
        ("::ffff:127.0.0.1", false),
        ("::1", false),
        ("ff02::1", false),
        ("255.255.255.255", false),
        ("0.0.0.0", false),
        ("::", false),
    ] {
        let names = Names::standing_for(&[&[ip]]);
        let address = Address::read("https://media")?;
        let reaching = Reaching::to(address, Machine::of(&[])?, None, names)?;
        assert_eq!(reaching.standing_at().await.is_ok(), stands, "{ip}");
    }
    Ok(())
}

#[tokio::test]
async fn the_line_never_connects_to_itself() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let port = server.at.port();
    let here: &[&str] = &["127.0.0.1", "0.0.0.0", "192.0.2.1"];
    for (host, itself) in [
        ("127.0.0.1", true),
        ("0.0.0.0", true),
        ("media", true),
        ("192.0.2.1", false),
        ("unknown", false),
    ] {
        let answers: &[&[&str]] = if host == "media" {
            &[&["192.0.2.1", "127.0.0.1"]]
        } else {
            &[]
        };
        let reaching = plainly(host, &server, here, answers)?;
        assert!(!reaching.leads_back().await, "{host}");
        let reaching = reaching.listening_on(&[port]);
        assert_eq!(reaching.leads_back().await, itself, "{host}");
    }
    let reaching = plainly("127.0.0.1", &server, here, &[])?.listening_on(&[port]);
    assert!(answered(&reaching).await.is_err());
    assert_eq!(server.opened(), 0);
    let beside = plainly("127.0.0.1", &server, here, &[])?.listening_on(&[1]);
    assert!(answered(&beside).await?);
    Ok(())
}

/// A resolver that never answers, and how often it was asked.
#[derive(Default)]
struct Mute(AtomicUsize);

#[async_trait]
impl Resolver for Mute {
    async fn addresses(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_name_server_that_never_answers_is_asked_by_no_more_than_a_few() -> Tested {
    let mute = Arc::new(Mute::default());
    let address = Address::read("http://media")?;
    let names: Arc<dyn Resolver> = Arc::clone(&mute) as Arc<dyn Resolver>;
    let reaching = Arc::new(Reaching::to(address, loopback()?, None, names)?);
    for asked in 1..=super::LOOKUPS + 2 {
        let mut asking = tokio::task::JoinSet::new();
        for _ in 0..50 {
            let reaching = Arc::clone(&reaching);
            asking.spawn(async move { reaching.connected().await.is_err() });
        }
        assert!(asking.join_all().await.into_iter().all(|failed| failed));
        assert_eq!(mute.0.load(Ordering::SeqCst), asked.min(super::LOOKUPS));
    }
    Ok(())
}

/// A resolver that takes a while to answer each time it is asked.
struct Slow(std::time::Duration, AtomicUsize);

#[async_trait]
impl Resolver for Slow {
    async fn addresses(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
        self.1.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.0).await;
        Err("nobody knows it".to_owned())
    }
}

/// Everybody who asks while a name is looked up waits for that lookup, and whoever asks once
/// it ended for a new one.
#[tokio::test(start_paused = true)]
async fn a_slow_name_server_answers_a_whole_page_of_requests_in_time() -> Tested {
    let slow = Arc::new(Slow(
        std::time::Duration::from_millis(250),
        AtomicUsize::new(0),
    ));
    let names: Arc<dyn Resolver> = Arc::clone(&slow) as Arc<dyn Resolver>;
    let reaching = Reaching::to(Address::read("http://media")?, loopback()?, None, names)?;
    let reaching = Arc::new(reaching);
    for asked in 1..=2 {
        let mut asking = tokio::task::JoinSet::new();
        for _ in 0..128 {
            let reaching = Arc::clone(&reaching);
            asking.spawn(async move { reaching.connected().await.err().map(|why| why.kind()) });
        }
        let answers = asking.join_all().await;
        assert!(answers
            .iter()
            .all(|why| *why == Some(std::io::ErrorKind::Other)));
        assert_eq!(slow.1.load(Ordering::SeqCst), asked);
    }
    Ok(())
}

#[tokio::test]
async fn the_kernel_holds_little_of_a_connection_once_told() -> Tested {
    let server = Server::answering(ANSWER).await?;
    let connected = plainly("127.0.0.1", &server, &["127.0.0.1"], &[])?
        .connected()
        .await?;
    connected
        .socket
        .set_recv_buffer_size(4 * super::SMALL_RECEIVED)?;
    connected
        .socket
        .set_send_buffer_size(4 * super::SMALL_SENT)?;
    super::small(&connected.socket);
    let received = connected.socket.recv_buffer_size()?;
    let sent = connected.socket.send_buffer_size()?;
    assert!(received <= 2 * super::SMALL_RECEIVED, "{received}");
    assert!(sent <= 2 * super::SMALL_SENT, "{sent}");
    drop(connected);
    Ok(())
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_connection_made_small_receives_as_much_at_once_as_the_kernel_started_it_with() -> Tested
{
    let started = std::fs::read_to_string("/proc/sys/net/ipv4/tcp_rmem")?;
    let started: usize = started.split_whitespace().nth(1).ok_or("none")?.parse()?;
    let server = Server::answering(ANSWER).await?;
    let connected = plainly("127.0.0.1", &server, &["127.0.0.1"], &[])?
        .connected()
        .await?;
    super::small(&connected.socket);
    assert!(connected.socket.recv_buffer_size()? >= started);
    Ok(())
}

/// Whoever asks is held to little from the first byte, though the kernel would let them grow.
#[tokio::test]
async fn the_kernel_holds_little_of_whoever_asks_from_the_start() -> Tested {
    let listener = crate::line::fixtures::listening().await?;
    super::beside(&listener);
    let _asking = tokio::net::TcpStream::connect(listener.local_addr()?).await?;
    let (taken, _) = listener.accept().await?;
    let taken = socket2::SockRef::from(&taken);
    let (received, sent) = (taken.recv_buffer_size()?, taken.send_buffer_size()?);
    assert!(received <= 2 * super::BESIDE_RECEIVED, "{received}");
    assert!(sent <= 2 * super::SMALL_SENT, "{sent}");
    Ok(())
}

/// What reaches the server on another machine through `server`, which presents the certificate
/// whose SHA-256 is `pin`.
fn through(server: &Server, pin: &str) -> Result<Reaching, Box<dyn std::error::Error>> {
    let address = Address::read("http://media.home:8096/films")?;
    let through = Through {
        at: server.at,
        pin: pin.to_owned(),
    };
    let nobody = Names::standing_for(&[]);
    Ok(Reaching::to(address, Machine::of(&[])?, None, nobody)?.through(Some(&through))?)
}

#[tokio::test]
async fn a_place_to_go_through_is_the_only_one_connected_to_and_the_address_is_never_asked(
) -> Tested {
    let made = made()?;
    let pin = sha256(made.cert.der());
    let encrypting = encrypting(&made, rustls::ALL_VERSIONS)?;
    let server = Server::presenting(Some(encrypting), ANSWER).await?;
    let reaching = through(&server, &pin)?;
    assert!(!reaching.leads_back().await);
    assert!(answered(&reaching).await?);
    assert_eq!(reaching.address().authority(), "media.home:8096");
    assert_eq!(server.heads.all().len(), 1);

    let another = through(&server, &"0".repeat(64))?;
    assert!(answered(&another).await.is_err());
    assert_eq!(server.heads.all().len(), 1);

    let itself = through(&server, &pin)?.listening_on(&[server.at.port()]);
    assert!(itself.leads_back().await);
    Ok(())
}
