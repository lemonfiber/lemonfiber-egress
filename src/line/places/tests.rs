use std::net::IpAddr;
use std::time::Duration;

use tokio::time::Instant;

use super::{Places, Share, AT_ONCE, EACH, EACH_ROOMY, EACH_WAITING, ROOMY, TURN, WAITING};
use crate::line::fixtures::Tested;

/// The most connections one client holds.
const MOST: usize = EACH + EACH_WAITING;

#[test]
fn one_client_holds_half_the_places_and_another_still_finds_one() -> Tested {
    let places = Places::default();
    let (one, another): (IpAddr, IpAddr) = ("10.0.0.1".parse()?, "10.0.0.2".parse()?);
    assert_eq!(MOST * 2, AT_ONCE + WAITING);
    let mut held: Vec<_> = (0..MOST).filter_map(|_| places.taken(one, true)).collect();
    assert!(held.len() == MOST && held.iter().all(|place| place.carried));
    assert!(places.taken(one, true).is_some_and(|place| !place.carried));
    assert!(places
        .taken(another, true)
        .is_some_and(|place| place.carried));
    assert_eq!(places.left(), MOST);
    held.pop();
    assert!(places.taken(one, true).is_some_and(|place| place.carried));
    drop(held);
    assert_eq!(places.left(), AT_ONCE + WAITING);
    assert!(places.shares.held().is_empty());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn one_client_waits_its_turn_past_half_and_another_does_not() -> Tested {
    let places = Places::default();
    let (one, another): (IpAddr, IpAddr) = ("10.0.0.1".parse()?, "10.0.0.2".parse()?);
    let turns = |client| places.shares().share(client).as_ref().map(Share::turns);
    let _known = places.shares().share(one);
    let from = Instant::now();
    let mut held = Vec::new();
    for _ in 0..EACH {
        held.push(places.turn(turns(one)).await);
    }
    assert!(held.iter().all(Option::is_some));
    assert!(places.turn(turns(another)).await.is_some());
    assert_eq!(from.elapsed(), Duration::ZERO);
    assert!(places.turn(turns(one)).await.is_none());
    assert!(from.elapsed() >= TURN);
    let waiting = places.turn(turns(one));
    let ending = async {
        tokio::time::sleep(TURN / 2).await;
        held.pop();
    };
    assert!(tokio::join!(waiting, ending).0.is_some());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn one_client_waits_in_no_more_than_half_the_waiting_places() -> Tested {
    let places = Places::default();
    let (one, another): (IpAddr, IpAddr) = ("10.0.0.1".parse()?, "10.0.0.2".parse()?);
    let mut carried = Vec::new();
    let mut waiting = Vec::new();
    while let Some(share) = places.shares().share(one) {
        if carried.len() < EACH {
            carried.push((places.turn(Some(share.turns())).await, share));
        } else {
            waiting.push(share);
        }
    }
    assert!(carried.iter().all(|(turn, _)| turn.is_some()));
    assert_eq!(waiting.len(), EACH_WAITING);
    assert_eq!(EACH_WAITING * 2, WAITING);
    let turns = waiting.first().map(Share::turns);
    assert!(places.turn(turns).await.is_none());
    let share = places.shares().share(another);
    assert!(places
        .turn(share.as_ref().map(Share::turns))
        .await
        .is_some());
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

/// One machine has every address of its IPv6 network to itself, so all of them are one client.
#[test]
fn the_addresses_of_one_ipv6_network_are_one_client() -> Tested {
    let places = Places::sized((4, 1), (0, 0), 1, 0);
    let from = |ip: &str| -> Result<_, std::net::AddrParseError> {
        Ok(places.shares().share(ip.parse()?))
    };
    let one = from("2001:db8:0:1::1")?;
    assert!(one.is_some());
    assert!(from("2001:db8:0:1:ffff:ffff:ffff:ffff")?.is_none());
    assert!(from("2001:db8:0:2::1")?.is_some());
    assert!(from("10.0.0.1")?.is_some());
    drop(one);
    assert!(from("2001:db8:0:1::2")?.is_some());
    Ok(())
}

/// The paused films of one client leave places for a film of another.
#[test]
fn one_client_holds_no_more_than_its_part_of_the_large_places() -> Tested {
    let places = Places::default();
    let part = |ip: &str| -> Result<_, Box<dyn std::error::Error>> {
        let share = places.shares().share(ip.parse()?).ok_or("no share")?;
        let held: Vec<_> = std::iter::from_fn(|| places.roomy(Some(&share))).collect();
        Ok((held, share))
    };
    let (one, other) = (part("10.0.0.1")?, part("10.0.0.2")?);
    assert_eq!(
        (one.0.len(), other.0.len()),
        (EACH_ROOMY, ROOMY - EACH_ROOMY)
    );
    assert!(EACH_ROOMY < ROOMY && places.roomy(None).is_none());
    drop(other);
    assert_eq!(part("10.0.0.3")?.0.len(), ROOMY - EACH_ROOMY);
    drop(one);
    assert_eq!(part("10.0.0.1")?.0.len(), EACH_ROOMY);
    Ok(())
}
