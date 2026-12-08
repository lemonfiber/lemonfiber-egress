use std::net::IpAddr;

use super::{Machine, Unreadable};

fn address(written: &str) -> IpAddr {
    written.parse().unwrap_or_else(|_| unreachable!())
}

#[test]
fn the_hosts_addresses_handed_over_are_read_each_as_an_address() {
    let machine = Machine::read(Some("203.0.113.7,2001:db8::7,::ffff:198.51.100.9"));

    assert_eq!(
        machine,
        Ok(Machine(vec![
            address("203.0.113.7"),
            address("2001:db8::7"),
            address("198.51.100.9"),
        ]))
    );
}

#[test]
fn an_address_of_the_host_is_held_however_it_is_written() {
    let Ok(machine) = Machine::read(Some("203.0.113.7,2001:db8::7")) else {
        unreachable!()
    };

    for held in ["203.0.113.7", "::ffff:203.0.113.7", "2001:db8::7"] {
        assert!(machine.holds(address(held)), "{held}");
    }
    for other in ["203.0.113.8", "1.1.1.1", "2001:db8::8"] {
        assert!(!machine.holds(address(other)), "{other}");
    }
}

#[test]
fn no_addresses_or_anything_but_an_address_is_refused_saying_which() {
    assert_eq!(Machine::read(None), Err(Unreadable::Unset));
    assert_eq!(Machine::read(Some("")), Err(Unreadable::Empty));
    assert_eq!(Machine::read(Some(",")), Err(Unreadable::Empty));
    assert_eq!(
        Machine::read(Some("203.0.113.7,host.example")),
        Err(Unreadable::NotAnAddress("host.example".to_owned()))
    );
    assert_eq!(
        Machine::read(Some("203.0.113.7/24")),
        Err(Unreadable::NotAnAddress("203.0.113.7/24".to_owned()))
    );
    for (unreadable, said) in [
        (
            Unreadable::Unset,
            "EGRESS_HOST_ADDRESSES is not set, so the host's own addresses cannot be refused",
        ),
        (
            Unreadable::Empty,
            "EGRESS_HOST_ADDRESSES names no address, so the host's own addresses cannot be refused",
        ),
        (
            Unreadable::NotAnAddress("x".to_owned()),
            "EGRESS_HOST_ADDRESSES names \"x\", which is not an address",
        ),
    ] {
        assert_eq!(unreadable.to_string(), said);
    }
}
