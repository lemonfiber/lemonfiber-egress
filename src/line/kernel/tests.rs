use std::io;

use super::bounded;

#[test]
fn it_starts_only_where_the_kernel_lets_a_connection_grow_exactly_as_far_as_it_reckons_with() {
    let right = "4096\t131072\t2097152\n";
    assert_eq!(bounded(&|_| Ok(right.to_owned())), Ok(()));
    for (wrong, said) in [
        ("4096\t131072\t33554432\n", "33554432 bytes, not 2097152"),
        ("4096\t131072\t212992\n", "212992 bytes, not 2097152"),
        ("4096\n", "nothing bytes, not 2097152"),
    ] {
        for (name, set) in [
            ("net.ipv4.tcp_rmem", "net.ipv4.tcp_rmem=4096 131072 2097152"),
            ("net.ipv4.tcp_wmem", "net.ipv4.tcp_wmem=4096 16384 2097152"),
        ] {
            let read = |asked: &str| Ok(if asked == name { wrong } else { right }.to_owned());
            let why = bounded(&read).err().unwrap_or_default();
            assert!(why.starts_with(name) && why.contains(said), "{why}");
            assert!(why.contains(&format!("--sysctl \"{set}\"")), "{why}");
        }
    }
}

#[test]
fn it_does_not_start_where_the_kernel_does_not_say() {
    let why = bounded(&|_| Err(io::ErrorKind::NotFound.into()));
    assert!(why.is_err_and(|why| {
        why.starts_with("net.ipv4.tcp_rmem cannot be read") && why.contains("--sysctl")
    }));
    assert!(super::setting("net.ipv4.no_such_setting").is_err());
}
