//! The certificate the internal TLS port presents: the one the core writes, read again at
//! each handshake, so a new one is presented from the next connection on.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use p12_keystore::{KeyStore, Pkcs12ImportPolicy};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, NoServerSessionStorage, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

use crate::line::reaching::{sha256, Unset};
use crate::line::Saying;

/// The password the core writes the PKCS#12 with.
const PASSWORD: &str = "";

/// The most bytes read of the file.
const LONGEST: u64 = 64 * 1024;

/// The certificate in a file, and the last one that could be presented.
struct Presented {
    /// The file.
    file: PathBuf,
    /// The last certificate that read.
    held: Mutex<Held>,
    /// What says a line in the log.
    saying: Saying,
}

/// A certificate with its key.
struct Held {
    /// The SHA-256 of what the file held when last looked at, whether it read or not.
    seen: Option<String>,
    /// The last certificate that read.
    certified: Arc<CertifiedKey>,
}

impl std::fmt::Debug for Presented {
    fn fmt(&self, into: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        into.debug_struct("Presented")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl Presented {
    /// The certificate as it stands, or the last one that read while the file holds none
    /// that does, which is said once.
    fn current(&self) -> Arc<CertifiedKey> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = bytes(&self.file).ok();
        let seen = bytes.as_deref().map(sha256);
        if seen != held.seen {
            held.seen = seen;
            if let Some(read) = bytes.as_deref().and_then(certified) {
                held.certified = Arc::new(read);
            } else {
                (self.saying)(&format!(
                    "{} does not read, so the certificate read before is still presented",
                    self.file.display()
                ));
            }
        }
        Arc::clone(&held.certified)
    }
}

impl ResolvesServerCert for Presented {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current())
    }
}

/// What agrees the encryption of a connection to the internal TLS port, presenting the
/// certificate in `file` at every handshake, none being resumed, and saying through `saying`
/// where a later one does not read.
///
/// # Errors
///
/// Where the file holds no certificate with its key.
pub(crate) fn presented(file: &Path, saying: Saying) -> Result<TlsAcceptor, String> {
    let (bytes, certified) = read(file)?;
    let presented = Presented {
        file: file.to_path_buf(),
        held: Mutex::new(Held {
            seen: Some(sha256(&bytes)),
            certified: Arc::new(certified),
        }),
        saying,
    };
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(Unset)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(presented));
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// The SHA-256 of the certificate in `file`.
///
/// # Errors
///
/// Where the file holds no certificate with its key.
pub(crate) fn fingerprint(file: &Path) -> Result<String, String> {
    let (_, certified) = read(file)?;
    Ok(certified
        .cert
        .first()
        .map(|leaf| sha256(leaf))
        .unwrap_or_default())
}

/// What `file` holds, and the certificate and key in it.
fn read(file: &Path) -> Result<(Vec<u8>, CertifiedKey), String> {
    let at = file.display();
    let bytes = bytes(file).map_err(|why| format!("{at} cannot be read: {why}"))?;
    let certified =
        certified(&bytes).ok_or_else(|| format!("{at} holds no certificate with its key"))?;
    Ok((bytes, certified))
}

/// What `file` holds.
fn bytes(file: &Path) -> io::Result<Vec<u8>> {
    let mut held = Vec::new();
    File::open(file)?.take(LONGEST).read_to_end(&mut held)?;
    Ok(held)
}

/// The certificate and key the PKCS#12 `bytes` holds, where they go together.
fn certified(bytes: &[u8]) -> Option<CertifiedKey> {
    let (certificates, key) = chained(bytes)?;
    let signing = rustls::crypto::aws_lc_rs::sign::any_supported_type(&key).ok()?;
    let certified = CertifiedKey::new(certificates, signing);
    certified.keys_match().ok().map(|()| certified)
}

/// The certificates and the key the PKCS#12 `bytes` holds.
fn chained(bytes: &[u8]) -> Option<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let store = KeyStore::from_pkcs12(bytes, PASSWORD, Pkcs12ImportPolicy::Strict).ok()?;
    let (_, chain) = store.private_key_chain()?;
    let certificates = chain
        .certs()
        .iter()
        .map(|certificate| CertificateDer::from(certificate.as_der().to_vec()))
        .collect();
    let key = PrivatePkcs8KeyDer::from(chain.key().as_der().to_vec());
    Some((certificates, PrivateKeyDer::from(key)))
}

/// The certificate in `file`, and its key.
///
/// # Errors
///
/// Where the file holds no certificate with its key.
pub(crate) fn held(
    file: &Path,
) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>), String> {
    let at = file.display();
    let bytes = bytes(file).map_err(|why| format!("{at} cannot be read: {why}"))?;
    chained(&bytes)
        .and_then(|(certificates, key)| Some((certificates.into_iter().next()?, key)))
        .ok_or_else(|| format!("{at} holds no certificate with its key"))
}

#[cfg(test)]
mod tests;
