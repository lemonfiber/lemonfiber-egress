use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::answered;
use crate::hosts::Hosts;
use crate::machine::Machine;
use crate::tunnel::{serve, Carrying, Direct};

#[tokio::test]
async fn an_egress_answering_its_refusal_is_up() {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
        return;
    };
    let Ok(at) = listener.local_addr() else {
        return;
    };
    let Ok(hosts) = Hosts::read(Some("plex.tv")) else {
        return;
    };
    let Ok(machine) = Machine::read(Some("192.0.2.1")) else {
        return;
    };
    let carrying = Carrying {
        hosts: Arc::new(hosts),
        machine: Arc::new(machine),
        resolver: Arc::new(lemonfiber_outward::resolve::Lookup),
        connecting: Arc::new(Direct),
    };
    tokio::spawn(async move { serve(&listener, carrying, Box::pin(std::future::pending())).await });

    assert!(answered(at).await);
}

#[tokio::test]
async fn nothing_listening_is_not_up() {
    let Some(nobody) = std::net::TcpListener::bind("127.0.0.1:0")
        .ok()
        .and_then(|listener| listener.local_addr().ok())
    else {
        return;
    };

    assert!(!answered(nobody).await);
}

#[tokio::test]
async fn something_answering_otherwise_is_not_up() {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
        return;
    };
    let Ok(at) = listener.local_addr() else {
        return;
    };
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut asked = [0_u8; 64];
            let _ = stream.read(&mut asked).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });

    assert!(!answered(at).await);
}

#[tokio::test]
async fn something_that_takes_the_connection_and_never_answers_is_not_up() {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
        return;
    };
    let Ok(at) = listener.local_addr() else {
        return;
    };
    tokio::spawn(async move {
        let held = listener.accept().await;
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        drop(held);
    });

    assert!(!answered(at).await);
}
