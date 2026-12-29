use std::sync::Arc;

use super::{fingerprint, presented, Held, Presented};
use crate::line::fixtures::{listening, pkcs12, Kept, Tested, Written};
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

    written.replaced(&pkcs12("")?)?;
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

    written.replaced(&pkcs12("")?)?;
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
    for bytes in [b"".to_vec(), pkcs12("a password")?, empty()?] {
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
