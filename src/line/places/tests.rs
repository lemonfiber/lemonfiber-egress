use std::net::IpAddr;

use super::{Places, AT_ONCE, EACH};
use crate::line::fixtures::Tested;

#[test]
fn one_client_holds_half_the_places_and_another_still_finds_one() -> Tested {
    let places = Places::default();
    let (one, another): (IpAddr, IpAddr) = ("10.0.0.1".parse()?, "10.0.0.2".parse()?);
    let mut held: Vec<_> = (0..EACH).filter_map(|_| places.taken(one, true)).collect();
    assert!(held.len() == EACH && held.iter().all(|place| place.carried));
    assert!(places.taken(one, true).is_some_and(|place| !place.carried));
    assert!(places
        .taken(another, true)
        .is_some_and(|place| place.carried));
    assert_eq!(places.left(), AT_ONCE - EACH);
    held.pop();
    assert!(places.taken(one, true).is_some_and(|place| place.carried));
    drop(held);
    assert_eq!(places.left(), AT_ONCE);
    assert!(places.shares.held().is_empty());
    Ok(())
}

#[test]
fn the_places_kept_for_checking_are_for_nobody_else() -> Tested {
    let places = Places::of(1, 1, 1);
    let (other, own): (IpAddr, IpAddr) = ("10.0.0.1".parse()?, "127.0.0.1".parse()?);
    let held = [places.taken(other, true), places.taken(other, true)];
    let carried = held.iter().flatten().map(|place| place.carried);
    assert_eq!(carried.collect::<Vec<_>>(), [true, false]);
    assert!(places.taken(other, true).is_none());
    assert!(places.taken(own, true).is_some_and(|place| !place.carried));
    drop(held);
    Ok(())
}
