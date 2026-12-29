//! Opening a connection to the one address, encrypted where the address is, and to
//! nothing else.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::Resumption;
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use url::Host;

use lemonfiber_ports::resolve::Resolver;

use crate::line::address::Address;
use crate::machine::Machine;

/// How long connecting may take, the name looked up and the encryption agreed included.
pub(crate) const CONNECTING: Duration = Duration::from_secs(5);

/// How long a connection may be silent before the other end is asked whether it is there.
const SILENT: Duration = Duration::from_mins(1);

/// How long after one such question the next is asked.
const AGAIN: Duration = Duration::from_secs(15);

/// A connection both ways, encrypted or not.
pub(crate) trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}

impl<S: AsyncRead + AsyncWrite + Send + Unpin> Duplex for S {}

/// What opens a connection to the one address.
pub(crate) struct Reaching {
    /// The address.
    address: Address,
    /// The addresses it may stand for where it is not encrypted.
    this_machine: Machine,
    /// What says which addresses its host stands for.
    resolver: Arc<dyn Resolver>,
    /// What agrees the encryption and with whom, where the address is encrypted.
    encrypting: Option<(TlsConnector, ServerName<'static>)>,
}

impl Reaching {
    /// What reaches `address` where `resolver` says it is. Without encryption that is only
    /// at an address of `this_machine`; with it, only where the certificate presented is the
    /// one `pin` is the SHA-256 of, or, without a pin, one a public authority made out to
    /// its host.
    ///
    /// # Errors
    ///
    /// Where the address is encrypted and its encryption cannot be set up.
    pub(crate) fn to(
        address: Address,
        this_machine: Machine,
        pin: Option<String>,
        resolver: Arc<dyn Resolver>,
    ) -> Result<Self, String> {
        let roots = webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect();
        Self::trusting(address, this_machine, pin, resolver, roots)
    }

    /// What [`Reaching::to`] makes, trusting `roots` where there is no `pin`.
    pub(crate) fn trusting(
        address: Address,
        this_machine: Machine,
        pin: Option<String>,
        resolver: Arc<dyn Resolver>,
        roots: RootCertStore,
    ) -> Result<Self, String> {
        let encrypting = if address.encrypted() {
            let connector = trust(pin, roots)
                .map(|config| TlsConnector::from(Arc::new(config)))
                .map_err(Unset)?;
            let name = server_name(address.host())
                .ok_or("the address's host is not one a certificate can name")?;
            Some((connector, name))
        } else {
            None
        };
        Ok(Self {
            address,
            this_machine,
            resolver,
            encrypting,
        })
    }

    /// The address.
    pub(crate) const fn address(&self) -> &Address {
        &self.address
    }

    /// A new connection to the address.
    ///
    /// # Errors
    ///
    /// Why there is none, [`CONNECTING`] having passed among the reasons.
    pub(crate) async fn connected(&self) -> io::Result<Box<dyn Duplex>> {
        tokio::time::timeout(CONNECTING, self.opened())
            .await
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
    }

    /// A new connection to the address, however long it takes.
    async fn opened(&self) -> io::Result<Box<dyn Duplex>> {
        let stream = TcpStream::connect(self.standing_at().await?.as_slice()).await?;
        kept(&stream);
        Ok(match &self.encrypting {
            None => Box::new(stream),
            Some((connector, name)) => Box::new(connector.connect(name.clone(), stream).await?),
        })
    }

    /// Where the address stands now: each place a connection may be opened to.
    async fn standing_at(&self) -> io::Result<Vec<SocketAddr>> {
        let port = self.address.port();
        let found: Vec<IpAddr> = match self.address.host() {
            Host::Domain(name) => self
                .resolver
                .addresses(name, port)
                .await
                .map_err(io::Error::other)?,
            Host::Ipv4(ip) => vec![IpAddr::V4(*ip)],
            Host::Ipv6(ip) => vec![IpAddr::V6(*ip)],
        };
        let standing: Vec<SocketAddr> = found
            .into_iter()
            .filter(|ip| self.address.encrypted() || self.this_machine.holds(*ip))
            .map(|ip| SocketAddr::new(ip, port))
            .collect();
        if standing.is_empty() {
            return Err(io::Error::other(
                "it stands at no address it may be reached at",
            ));
        }
        Ok(standing)
    }
}

/// Agree an encrypted connection with `at`, which presents the certificate whose SHA-256 is
/// `pin`.
///
/// # Errors
///
/// Where nothing is there, or it presents another.
pub(crate) async fn presents(at: SocketAddr, pin: String) -> io::Result<()> {
    let config = trust(Some(pin), RootCertStore::empty()).map_err(io::Error::other)?;
    let stream = TcpStream::connect(at).await?;
    let name = ServerName::from(at.ip());
    let connecting = TlsConnector::from(Arc::new(config)).connect(name, stream);
    connecting.await.map(drop)
}

/// Have `stream` send at once what it is given, and notice an end that is no longer there.
pub(crate) fn kept(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let asking = TcpKeepalive::new().with_time(SILENT).with_interval(AGAIN);
    let _ = SockRef::from(stream).set_tcp_keepalive(&asking);
}

/// `host` as a certificate names it.
fn server_name(host: &Host) -> Option<ServerName<'static>> {
    match host {
        Host::Domain(name) => ServerName::try_from(name.clone()).ok(),
        Host::Ipv4(ip) => Some(ServerName::from(IpAddr::V4(*ip))),
        Host::Ipv6(ip) => Some(ServerName::from(IpAddr::V6(*ip))),
    }
}

/// How a connection is encrypted, the certificate being judged at every handshake: with the
/// one certificate `pin` is the SHA-256 of, or with one that `roots` vouch for.
fn trust(pin: Option<String>, roots: RootCertStore) -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()?;
    let mut config = match pin {
        None => config.with_root_certificates(roots),
        Some(pin) => config
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned { pin, provider })),
    }
    .with_no_client_auth();
    config.resumption = Resumption::disabled();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// Why encryption cannot be set up.
#[derive(Debug)]
pub(crate) struct Unset(pub(crate) rustls::Error);

impl From<Unset> for String {
    fn from(Unset(why): Unset) -> Self {
        format!("no encryption could be set up: {why}")
    }
}

/// The SHA-256 of `der`, a certificate's DER encoding, in lower-case hexadecimal.
pub(crate) fn sha256(der: &[u8]) -> String {
    use std::fmt::Write as _;
    ring::digest::digest(&ring::digest::SHA256, der)
        .as_ref()
        .iter()
        .fold(String::new(), |mut written, byte| {
            let _ = write!(written, "{byte:02x}");
            written
        })
}

/// A verifier accepting one certificate only, and checking every signature the handshake
/// makes with it.
#[derive(Debug)]
struct Pinned {
    /// The certificate's SHA-256.
    pin: String,
    /// Whose algorithms check the handshake's signatures.
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let presented = sha256(end_entity);
        if presented == self.pin {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(format!(
                "it presents another certificate than the one agreed to, with SHA-256 {presented}"
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
pub(crate) mod tests;
