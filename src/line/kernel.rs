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

/// That the kernel starts each connection with as many bytes as the line reckons with, and
/// grows none beyond [`GROWN`] in either direction and lets one grow that far, `read` answering
/// each of its settings.
///
/// # Errors
///
/// What to set on the container, where it is set otherwise or cannot be read.
pub(crate) fn bounded(read: &dyn Fn(&str) -> io::Result<String>) -> Result<(), String> {
    for (name, usual) in [(RECEIVED, "4096 131072"), (SENT, "4096 16384")] {
        let wanted = format!("{usual} {GROWN}");
        let why = match read(name) {
            Ok(set) if set.split_whitespace().eq(wanted.split_whitespace()) => continue,
            Ok(set) => {
                let set: Vec<&str> = set.split_whitespace().collect();
                format!("{name} is \"{}\", not \"{wanted}\"", set.join(" "))
            }
            Err(why) => format!("{name} cannot be read: {why}"),
        };
        return Err(format!(
            "{why}. Set it on this container: --sysctl \"{name}={wanted}\""
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
