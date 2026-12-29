use std::sync::Arc;

use rustls::pki_types::CertificateDer;
use rustls::ClientConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use super::{fingerprint, presented, Held, Presented};
use crate::line::fixtures::{
    listening, locked_otherwise, pkcs12, vouching, Kept, Server, Tested, Written,
};
use crate::line::reaching::{presents, sha256};

#[tokio::test]
async fn the_tls_port_presents_the_certificate_it_was_given_and_picks_up_a_replaced_one() -> Tested
{
    let written = Written::new()?;
    let said = Kept::default();
    let accepting = presented(&written.file, said.saying())?;
    let listener = listening().await?;
    let at = listener.local_addr()?;
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let _ = accepting.accept(stream).await;
        }
    });

    let first = fingerprint(&written.file)?;
    presents(at, first.clone()).await?;

    written.replaced(&pkcs12()?)?;
    let second = fingerprint(&written.file)?;
    assert_ne!(first, second);
    presents(at, second.clone()).await?;
    assert!(presents(at, first).await.is_err());
    assert!(said.all().is_empty());

    written.replaced(b"half a certificate")?;
    presents(at, second.clone()).await?;
    presents(at, second.clone()).await?;
    assert_eq!(said.all().len(), 1);
    std::fs::remove_file(&written.file)?;
    presents(at, second).await?;
    assert_eq!(said.all().len(), 2);

    written.replaced(&pkcs12()?)?;
    presents(at, fingerprint(&written.file)?).await?;
    Ok(())
}

#[test]
fn a_file_that_is_missing_or_holds_no_certificate_with_its_key_is_refused_by_name() -> Tested {
    let written = Written::new()?;
    let name = written.file.display().to_string();
    let refused = || {
        let said = Kept::default().saying();
        presented(&written.file, said).err().unwrap_or_default()
    };
    assert!(refused().is_empty());
    for bytes in [b"".to_vec(), locked_otherwise()?, empty()?] {
        written.replaced(&bytes)?;
        assert!(refused().contains(&name));
        assert!(fingerprint(&written.file).is_err());
    }
    std::fs::remove_file(&written.file)?;
    assert!(refused().contains("cannot be read"));
    Ok(())
}

/// A PKCS#12 holding nothing.
fn empty() -> Result<Vec<u8>, p12_keystore::error::Error> {
    p12_keystore::KeyStore::new().writer("").write()
}

#[test]
fn what_is_held_shows_its_file_and_never_its_key() -> Tested {
    let written = Written::new()?;
    let (bytes, certified) = super::read(&written.file)?;
    let presented = Presented {
        file: written.file.clone(),
        held: std::sync::Mutex::new(Held {
            seen: Some(sha256(&bytes)),
            certified: Arc::new(certified),
        }),
        saying: Kept::default().saying(),
    };
    let shown = format!("{presented:?}");
    assert!(shown.contains("internal.p12"));
    assert!(!shown.contains("held"));
    Ok(())
}

/// A client that keeps what it learnt of a session, and trusts `certificate` alone.
fn keeping(certificate: &CertificateDer<'_>) -> Result<TlsConnector, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(vouching(certificate)?)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

#[tokio::test]
async fn whoever_connects_again_is_presented_a_replaced_certificate_and_not_the_one_before(
) -> Tested {
    let written = Written::new()?;
    let (_, before) = super::read(&written.file)?;
    let client = keeping(before.cert.first().ok_or("no certificate")?)?;
    let accepting = presented(&written.file, Kept::default().saying())?;
    let server = Server::presenting(Some(accepting), "HTTP/1.1 204 No Content\r\n\r\n").await?;
    for replaced in [false, true] {
        if replaced {
            written.replaced(&pkcs12()?)?;
        }
        let stream = TcpStream::connect(server.at).await?;
        let connected = client.connect("media".try_into()?, stream).await;
        assert_eq!(connected.is_err(), replaced);
        if let Ok(mut stream) = connected {
            stream.write_all(b"GET / HTTP/1.1\r\n\r\n").await?;
            stream.read_to_end(&mut Vec::new()).await?;
        }
    }
    Ok(())
}
