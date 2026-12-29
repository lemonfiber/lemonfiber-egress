//! How much the kernel may hold of one connection, which it is told on the container.

use std::io;

use crate::line::limits::GROWN;

/// What the kernel holds of what a connection received.
const RECEIVED: &str = "net.ipv4.tcp_rmem";

/// What the kernel holds of what is sent on a connection.
const SENT: &str = "net.ipv4.tcp_wmem";

/// Where the kernel's setting `name` is read.
pub(crate) fn setting(name: &str) -> io::Result<String> {
    std::fs::read_to_string(format!("/proc/sys/{}", name.replace('.', "/")))
}

/// That the kernel grows no connection beyond [`GROWN`] bytes in either direction and lets
/// one grow that far, `read` answering each of its settings.
///
/// # Errors
///
/// What to set on the container, where it is set otherwise or cannot be read.
pub(crate) fn bounded(read: impl Fn(&str) -> io::Result<String>) -> Result<(), String> {
    for (name, usual) in [(RECEIVED, "4096 131072"), (SENT, "4096 16384")] {
        let set = read(name).map_err(|why| format!("{name} cannot be read: {why}"));
        let most = set.map(|set| {
            set.split_whitespace()
                .nth(2)
                .unwrap_or("nothing")
                .to_owned()
        });
        let why = match most {
            Ok(most) if most == GROWN.to_string() => continue,
            Ok(most) => format!("{name} lets one connection hold {most} bytes, not {GROWN}"),
            Err(why) => why,
        };
        return Err(format!(
            "{why}. Set it on this container: --sysctl \"{name}={usual} {GROWN}\""
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
