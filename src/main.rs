//! The egress: it carries one service of the stack to the hosts it was handed, and holds
//! nothing.
//!
//! Run with no arguments, it reads the hosts from `EGRESS_HOSTS` and carries tunnels to
//! their port 443 until it cannot, refusing to start where they cannot be read. Run as
//! `egress health`, it asks the egress in its own container whether it answers. Run as
//! `egress version`, it prints its name and version.

mod health;
mod hosts;
mod tunnel;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::Arc;

/// Where it listens inside its container.
const LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), tunnel::PORT);

/// Where its health check asks it, inside its own container.
const ASKED: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), tunnel::PORT);

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        None => carry().await,
        Some("health") => {
            if health::answered(ASKED).await {
                ExitCode::SUCCESS
            } else {
                eprintln!("egress: nothing answers on {ASKED}");
                ExitCode::FAILURE
            }
        }
        Some("version") => {
            println!("egress {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("egress: {other:?} is not something it does");
            ExitCode::FAILURE
        }
    }
}

/// Carry tunnels to the hosts `EGRESS_HOSTS` names until a connection cannot be taken;
/// a failure, since it serves for as long as it runs.
async fn carry() -> ExitCode {
    let handed = std::env::var(hosts::VARIABLE).ok();
    let hosts = match hosts::Hosts::read(handed.as_deref()) {
        Ok(hosts) => hosts,
        Err(why) => {
            eprintln!("egress: {why}");
            return ExitCode::FAILURE;
        }
    };
    let carrying = tunnel::Carrying {
        hosts: Arc::new(hosts),
        resolver: Arc::new(lemonfiber_outward::resolve::Lookup),
        connecting: Arc::new(tunnel::Direct),
    };
    if let Some(stopped) =
        tunnel::serve_at(LISTEN, carrying, Box::pin(std::future::pending())).await
    {
        eprintln!("egress: nothing is carried on {LISTEN}: {stopped}");
    }
    ExitCode::FAILURE
}
