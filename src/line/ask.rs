//! What answers at one address, asked once before the line is ever put there: which address
//! the connection was opened to, which certificate was presented and whether it may be
//! trusted, and what one path was answered with.
//!
//! It is the one thing here that opens a connection without encryption to an address that is
//! not this machine's: which machine it is on is what is being asked, and what is sent is one
//! request carrying nothing but the path. A certificate no public authority vouches for, and
//! that is not the one agreed to, ends the handshake, so nothing is sent to whoever presents
//! it; what it was is said.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt as _, Empty, Limited};
use hyper::header::{ACCEPT, HOST, LOCATION};
use hyper::Request;
use hyper_util::rt::TokioIo;
use lemonfiber_ports::resolve::Resolver;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde_json::json;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use url::Host;

use crate::line::address::Address;
use crate::line::head::climbs;
use crate::line::reaching::{presents, server_name, sha256, stands_somewhere, Duplex, Pinned};
use crate::line::settings::{is_pin, Through, ADDRESS, PIN};
use crate::machine::Machine;

/// How long the whole of it may take.
const WITHIN: Duration = Duration::from_secs(10);

/// The most of a body that is read, in bytes.
const MOST: usize = 64 * 1024;

/// What is asked.
pub(crate) struct Asking {
    address: Address,
    pin: Option<String>,
    through: Option<Through>,
    path: String,
}

/// What answered.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// The address the connection was opened to.
    address: IpAddr,
    /// The SHA-256 of the certificate presented, where one was.
    certificate: Option<String>,
    /// The answer; none where the certificate presented may not be trusted.
    answered: Option<Answered>,
}

/// What the path was answered with.
#[derive(Debug, PartialEq, Eq)]
struct Answered {
    status: u16,
    location: Option<String>,
    body: String,
}

impl Asking {
    /// What to ask, `path` of the address `handed` holds.
    ///
    /// # Errors
    ///
    /// Which of them cannot be read, never the value handed over.
    pub(crate) fn read(
        handed: impl Fn(&str) -> Option<String> + Copy,
        path: Option<&str>,
    ) -> Result<Self, String> {
        let address = handed(ADDRESS).ok_or_else(|| format!("{ADDRESS} is not set"))?;
        let address = Address::read(&address).map_err(|why| format!("{ADDRESS} {why}"))?;
        let pin = handed(PIN).filter(|pin| !pin.is_empty());
        if pin.as_deref().is_some_and(|pin| !is_pin(pin)) {
            return Err(format!("{PIN} is not a SHA-256 in lower-case hexadecimal"));
        }
        let through = Through::read(handed, &address)?;
        let path = path
            .filter(|path| path.starts_with('/') && !climbs(path))
            .filter(|path| path.bytes().all(|byte| byte.is_ascii_graphic()))
            .ok_or("the path to ask for is not written plainly")?;
        Ok(Self {
            address,
            pin,
            through,
            path: path.to_owned(),
        })
    }

    /// What answers there, where `resolver` says it stands.
    ///
    /// # Errors
    ///
    /// Why nothing did.
    pub(crate) async fn found(self, resolver: Arc<dyn Resolver>) -> Result<Found, String> {
        let roots = webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect();
        self.found_trusting(resolver, (roots, Machine::default()), WITHIN)
            .await
    }

    /// What [`Asking::found`] answers, trusting `roots`, reaching the addresses of `besides`
    /// too and waiting `within`.
    async fn found_trusting(
        self,
        resolver: Arc<dyn Resolver>,
        (roots, besides): (RootCertStore, Machine),
        within: Duration,
    ) -> Result<Found, String> {
        tokio::time::timeout(within, self.reached(resolver, (roots, besides)))
            .await
            .map_err(|_| "it did not answer in time".to_owned())?
    }

    /// The connection opened, and the path asked for over it.
    async fn reached(
        self,
        resolver: Arc<dyn Resolver>,
        (roots, besides): (RootCertStore, Machine),
    ) -> Result<Found, String> {
        if let Some(Through { at, pin }) = self.through.clone() {
            let stream = presents(at, pin).await.map_err(why)?;
            return Ok(Found {
                address: at.ip(),
                certificate: None,
                answered: Some(self.answered(Box::new(stream)).await?),
            });
        }
        let port = self.address.port();
        let standing: Vec<IpAddr> = match self.address.host() {
            Host::Domain(name) => resolver.addresses(name, port).await?,
            Host::Ipv4(ip) => vec![IpAddr::V4(*ip)],
            Host::Ipv6(ip) => vec![IpAddr::V6(*ip)],
        };
        let places: Vec<SocketAddr> = standing
            .into_iter()
            .filter(|ip| stands_somewhere(ip.to_canonical()) || besides.holds(*ip))
            .map(|ip| SocketAddr::new(ip, port))
            .collect();
        if places.is_empty() {
            return Err("it stands at no address a server can be reached at".to_owned());
        }
        let stream = TcpStream::connect(places.as_slice()).await.map_err(why)?;
        let address = stream.peer_addr().map_err(why)?.ip().to_canonical();
        if !self.address.encrypted() {
            let answered = self.answered(Box::new(stream)).await?;
            return Ok(Found {
                address,
                certificate: None,
                answered: Some(answered),
            });
        }
        let judge = Arc::new(Judge::of(self.pin.clone(), roots)?);
        let name = server_name(self.address.host())
            .ok_or("the address's host is not one a certificate can name")?;
        let connector = TlsConnector::from(Arc::new(config(Arc::clone(&judge))?));
        match connector.connect(name, stream).await {
            Ok(stream) => Ok(Found {
                address,
                certificate: judge.presented().map(|(sha256, _)| sha256),
                answered: Some(self.answered(Box::new(stream)).await?),
            }),
            Err(failure) => match judge.presented() {
                Some((sha256, false)) => Ok(Found {
                    address,
                    certificate: Some(sha256),
                    answered: None,
                }),
                _ => Err(why(failure)),
            },
        }
    }

    /// What the path is answered with over `stream`.
    async fn answered(&self, stream: Box<dyn Duplex>) -> Result<Answered, String> {
        let (mut sending, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(why)?;
        let request = Request::get(self.address.beneath(&self.path))
            .header(HOST, self.address.authority())
            .header(ACCEPT, "application/json")
            .body(Empty::<Bytes>::new())
            .map_err(why)?;
        let asking = async {
            let answer = sending.send_request(request).await.map_err(why)?;
            let status = answer.status().as_u16();
            let location = answer
                .headers()
                .get(LOCATION)
                .map(|location| String::from_utf8_lossy(location.as_bytes()).into_owned());
            let body = Limited::new(answer.into_body(), MOST)
                .collect()
                .await
                .map_err(|why| format!("its answer could not be read: {why}"))?
                .to_bytes();
            Ok(Answered {
                status,
                location,
                body: String::from_utf8_lossy(&body).into_owned(),
            })
        };
        tokio::pin!(connection);
        tokio::pin!(asking);
        tokio::select! {
            answered = &mut asking => answered,
            ended = &mut connection => {
                ended.map_err(why)?;
                asking.await
            }
        }
    }
}

impl Found {
    /// It, as one line of JSON.
    pub(crate) fn written(&self) -> String {
        let answered = self.answered.as_ref();
        json!({
            "address": self.address.to_string(),
            "certificate_sha256": self.certificate,
            "trusted": answered.is_some(),
            "status": answered.map(|one| one.status),
            "location": answered.and_then(|one| one.location.as_deref()),
            "body": answered.map(|one| one.body.as_str()),
        })
        .to_string()
    }
}

/// `failure` in words.
fn why(failure: impl std::fmt::Display) -> String {
    failure.to_string()
}

/// How the connection is encrypted, `judge` judging the certificate.
fn config(judge: Arc<Judge>) -> Result<ClientConfig, String> {
    let mut config = ClientConfig::builder_with_provider(Arc::clone(&judge.provider))
        .with_safe_default_protocol_versions()
        .map_err(why)?
        .dangerous()
        .with_custom_certificate_verifier(judge)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// A verifier that accepts what another accepts, and keeps what was presented and whether it
/// was.
#[derive(Debug)]
struct Judge {
    /// What accepts it.
    accepting: Arc<dyn ServerCertVerifier>,
    /// The SHA-256 of the certificate presented, and whether it was accepted.
    presented: Mutex<Option<(String, bool)>>,
    /// Whose algorithms check the handshake's signatures.
    provider: Arc<CryptoProvider>,
}

impl Judge {
    /// One accepting the certificate `pin` is the SHA-256 of, or without a pin those `roots`
    /// vouch for.
    fn of(pin: Option<String>, roots: RootCertStore) -> Result<Self, String> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let accepting: Arc<dyn ServerCertVerifier> = match pin {
            Some(pin) => Arc::new(Pinned {
                pin,
                provider: Arc::clone(&provider),
            }),
            None => {
                WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
                    .build()
                    .map_err(why)?
            }
        };
        Ok(Self {
            accepting,
            presented: Mutex::default(),
            provider,
        })
    }

    /// What was presented, and whether it was accepted.
    fn presented(&self) -> Option<(String, bool)> {
        self.presented
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl ServerCertVerifier for Judge {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let judged = self.accepting.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        );
        *self
            .presented
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some((sha256(end_entity), judged.is_ok()));
        judged
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.accepting.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.accepting.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.accepting.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests;
