//! The egress: it carries one service of the stack to the hosts it was handed, and holds
//! nothing.
//!
//! Run with no arguments, it reads the hosts from `EGRESS_HOSTS` and the engine's host's
//! own addresses from `EGRESS_HOST_ADDRESSES`, and carries tunnels to the hosts' port 443
//! until it cannot, refusing to start where either cannot be read. Run as
//! `egress health`, it asks the egress in its own container whether it answers. Run as
//! `egress version`, it prints its name and version.
//!
//! Run as `egress line`, it is the line instead: it stands in the stack in place of a
//! media server lemonfiber does not run, and carries requests to that server's one address
//! and nowhere else until it is told to stop. `egress line health` asks the line in its own
//! container whether it answers. `egress line ask <path>` asks that one address for one path
//! once, before the line is put there, and writes what answered.
//!
//! Run as `egress far`, it is the stack's end of the connection a program beside a media
//! server on another machine calls with: it takes that program's calls, and carries over them
//! what the line asks. `egress far health` asks that end in its own container whether it
//! answers. Run as `egress join <code>`, it is that program: it listens on nothing, calls the
//! stack the code names, and carries requests to the one server the code names.

mod far;
mod health;
mod hosts;
mod join;
mod line;
mod machine;
mod tunnel;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::Arc;

use lemonfiber_far::meeting::{presenting::Presenting, Meeting};
use line::{
    carrying, certificate, kernel,
    places::Places,
    reaching,
    settings::{Settings, ADDRESS},
    Saying,
};
use tokio::net::TcpListener;
use tokio::signal::unix::{signal, SignalKind};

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
        Some("line") => match std::env::args().nth(2).as_deref() {
            None => said(line().await),
            Some("health") => said(line_health().await),
            Some("ask") => line_ask(std::env::args().nth(3).as_deref()).await,
            Some(other) => said(Err(format!("{other:?} is not something it does"))),
        },
        Some("far") => match std::env::args().nth(2).as_deref() {
            None => said_by("far", far().await),
            Some("health") => said_by("far", far_health().await),
            Some(other) => said_by("far", Err(format!("{other:?} is not something it does"))),
        },
        Some("join") => said_by("join", join().await),
        Some(other) => {
            eprintln!("egress: {other:?} is not something it does");
            ExitCode::FAILURE
        }
    }
}

/// Carry tunnels to the hosts `EGRESS_HOSTS` names, refusing the addresses
/// `EGRESS_HOST_ADDRESSES` names, until a connection cannot be taken; a failure, since it
/// serves for as long as it runs.
async fn carry() -> ExitCode {
    let handed = std::env::var(hosts::VARIABLE).ok();
    let hosts = match hosts::Hosts::read(handed.as_deref()) {
        Ok(hosts) => hosts,
        Err(why) => {
            eprintln!("egress: {why}");
            return ExitCode::FAILURE;
        }
    };
    let held = std::env::var(machine::VARIABLE).ok();
    let machine = match machine::Machine::read(held.as_deref()) {
        Ok(machine) => machine,
        Err(why) => {
            eprintln!("egress: {why}");
            return ExitCode::FAILURE;
        }
    };
    let carrying = tunnel::Carrying {
        hosts: Arc::new(hosts),
        machine: Arc::new(machine),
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

/// How the line ended, said where it is a failure.
fn said(ended: Result<(), String>) -> ExitCode {
    said_by("line", ended)
}

/// How what runs as `who` ended, said where it is a failure.
fn said_by(who: &str, ended: Result<(), String>) -> ExitCode {
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{who}: {why}");
            ExitCode::FAILURE
        }
    }
}

/// What the environment hands over under `name`.
fn handed(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Carry requests to the one address from both ports until told to stop.
async fn line() -> Result<(), String> {
    let settings = Settings::read(handed)?;
    kernel::bounded(&kernel::setting)?;
    let saying: Saying = Arc::new(|said| eprintln!("line: {said}"));
    let presented = certificate::presented(&settings.certificate, Arc::clone(&saying))?;
    let reaching = reaching::Reaching::to(
        settings.address,
        settings.this_machine,
        settings.pin,
        Arc::new(lemonfiber_outward::resolve::Lookup),
    )?
    .through(settings.through.as_ref())?
    .listening_on(&[settings.port, settings.tls_port]);
    if reaching.leads_back().await {
        return Err(format!("{ADDRESS} stands for the line itself"));
    }
    let carried =
        Arc::new(carrying::Line::new(reaching, Arc::clone(&saying)).behind(settings.guard));
    let places = Places::default();
    let plain = listening(settings.port).await?;
    let encrypted = listening(settings.tls_port).await?;
    let mut stopping = stopped()?;
    saying(&format!(
        "listening on port {} and, encrypted, on port {}",
        settings.port, settings.tls_port
    ));
    tokio::select! {
        () = carrying::serve(plain, Arc::clone(&carried), None, places.clone()) => {}
        () = carrying::serve(encrypted, carried, Some(presented), places) => {}
        _ = stopping.recv() => {}
    }
    Ok(())
}

/// Write what answers `path` at the one address, or why nothing does.
async fn line_ask(path: Option<&str>) -> ExitCode {
    let found = match line::ask::Asking::read(handed, path) {
        Ok(asking) => {
            asking
                .found(Arc::new(lemonfiber_outward::resolve::Lookup))
                .await
        }
        Err(why) => Err(why),
    };
    match found {
        Ok(found) => {
            println!("{}", found.written());
            ExitCode::SUCCESS
        }
        Err(why) => {
            println!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// Whether the line in this container answers on both its ports.
async fn line_health() -> Result<(), String> {
    let settings = Settings::read(handed)?;
    let pin = certificate::fingerprint(&settings.certificate)?;
    let here = |port| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    line::health::up(here(settings.port), here(settings.tls_port), pin).await
}

/// A listener on `port` inside the container.
async fn listening(port: u16) -> Result<TcpListener, String> {
    let at = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
    TcpListener::bind(at)
        .await
        .map_err(|why| format!("nothing is carried on {at}: {why}"))
}

/// Take the calls of the program beside the media server, and carry over them what the line
/// asks, until told to stop.
async fn far() -> Result<(), String> {
    let settings = far::Settings::read(handed)?;
    let (certificate, key) = certificate::held(&settings.certificate)?;
    let saying: Saying = Arc::new(|said| eprintln!("far: {said}"));
    let meeting = Meeting::new(
        (settings.offered, settings.met),
        Presenting::with(certificate, key)?,
        (Arc::new(far::now), Arc::new(lemonfiber_random::Os)),
        Arc::clone(&saying),
    )
    .map_err(|why| format!("what it met before cannot be read: {why}"))?;
    let called = listening(settings.port).await?;
    let asked = TcpListener::bind(settings.asked)
        .await
        .map_err(|why| format!("nothing is carried on {}: {why}", settings.asked))?;
    let mut stopping = stopped()?;
    saying(&format!(
        "called on port {}, and asked by the line on {}",
        settings.port, settings.asked
    ));
    tokio::select! {
        () = Arc::clone(&meeting).called(called) => {}
        () = meeting.asked(asked, settings.line) => {}
        _ = stopping.recv() => {}
    }
    Ok(())
}

/// Whether the stack's end in this container answers on both its ports.
async fn far_health() -> Result<(), String> {
    let settings = far::Settings::read(handed)?;
    let pin = certificate::fingerprint(&settings.certificate)?;
    let called = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), settings.port);
    far::up(called, settings.asked, pin).await
}

/// Call the stack the code names until it no longer wants this program, and then do nothing
/// until told to stop.
async fn join() -> Result<(), String> {
    let handed: Vec<String> = std::env::args().skip(2).collect();
    let joining = join::Joining::read(&handed)?;
    let mut stopping = stopped()?;
    let called = joining.called(
        std::path::Path::new(join::KEPT),
        Arc::new(|said| eprintln!("join: {said}")),
    )?;
    tokio::select! {
        () = async {
            called.call().await;
            std::future::pending::<()>().await;
        } => {}
        _ = stopping.recv() => {}
    }
    Ok(())
}

/// What says that it is to stop.
fn stopped() -> Result<tokio::signal::unix::Signal, String> {
    signal(SignalKind::terminate()).map_err(|why| format!("it cannot be stopped: {why}"))
}
