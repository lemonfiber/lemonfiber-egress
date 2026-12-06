use super::{Hosts, Unreadable};

#[test]
fn the_hosts_handed_over_are_read_in_the_order_given() {
    assert_eq!(
        Hosts::read(Some("api.themoviedb.org,plex.tv")),
        Ok(Hosts(vec![
            "api.themoviedb.org".to_owned(),
            "plex.tv".to_owned()
        ]))
    );
}

#[test]
fn no_hosts_to_carry_to_is_refused() {
    assert_eq!(Hosts::read(None), Err(Unreadable::Unset));
    assert_eq!(Hosts::read(Some("")), Err(Unreadable::Empty));
    assert_eq!(Hosts::read(Some(",,")), Err(Unreadable::Empty));
}

#[test]
fn anything_but_a_lowercase_host_name_of_two_labels_is_refused_by_name() {
    let longest_label = "a".repeat(63);
    assert!(Hosts::read(Some(&format!("{longest_label}.tv"))).is_ok());
    let too_long = format!("{}.tv", "a.".repeat(126));
    for named in [
        "localhost",
        "Plex.tv",
        "plex.tv:443",
        "*.plex.tv",
        "-plex.tv",
        "plex-.tv",
        "plex..tv",
        ".plex.tv",
        "10.0.0.1.",
        "10.0.0.1",
        "plex tv.org",
        &format!("{longest_label}a.tv"),
        &too_long,
    ] {
        assert_eq!(
            Hosts::read(Some(&format!("api.themoviedb.org,{named}"))),
            Err(Unreadable::NotAHost(named.to_owned())),
            "{named}"
        );
    }
}

#[test]
fn a_tunnel_is_carried_only_to_a_listed_host_at_port_443() {
    let hosts = Hosts(vec!["api.themoviedb.org".to_owned(), "plex.tv".to_owned()]);
    assert_eq!(hosts.carried("plex.tv:443"), Some("plex.tv"));
    assert_eq!(hosts.carried("PLEX.TV:443"), Some("plex.tv"));
    assert_eq!(
        hosts.carried("api.themoviedb.org:443"),
        Some("api.themoviedb.org")
    );
    for authority in [
        "plex.tv:80",
        "plex.tv",
        "plex.tv:0443",
        "discover.provider.plex.tv:443",
        "tv:443",
        "plex.tv:443.example.org:443",
        "example.org:443",
        "[::1]:443",
    ] {
        assert_eq!(hosts.carried(authority), None, "{authority}");
    }
}

#[test]
fn why_the_hosts_cannot_be_read_names_the_variable_and_the_value() {
    assert_eq!(
        Unreadable::Unset.to_string(),
        "EGRESS_HOSTS is not set, so there is nowhere to carry"
    );
    assert_eq!(
        Unreadable::Empty.to_string(),
        "EGRESS_HOSTS names no host, so there is nowhere to carry"
    );
    assert_eq!(
        Unreadable::NotAHost("Plex.tv".to_owned()).to_string(),
        "EGRESS_HOSTS names \"Plex.tv\", which is not a lowercase host name of two labels or more"
    );
}
