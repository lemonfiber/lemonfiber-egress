//! The places for what is carried at once and for what waits its turn, those kept beside
//! them, and how many of them one client may hold.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::line::limits::{AT_ONCE, EACH, EACH_ROOMY, EACH_WAITING, ROOMY, TURN, WAITING};

/// The most connections past those that are told so at once; one more is closed.
const TOLD: usize = 64;

/// The places kept for the line's own health check, which asks from inside its container
/// and has to be answered however many others are carried or told.
const CHECKING: usize = 2;

/// The places both ports share.
#[derive(Clone)]
pub(crate) struct Places {
    /// Those for connections, carried or waiting their turn.
    open: Arc<Semaphore>,
    /// Those for requests that are carried.
    carried: Arc<Semaphore>,
    /// Those for connections told that there is no such place.
    told: Arc<Semaphore>,
    /// Those for the line's own health check, where there is neither of the others.
    checking: Arc<Semaphore>,
    /// How many each client holds.
    shares: Arc<Shares>,
    /// How long one waits its turn.
    pub(crate) patience: Duration,
    /// Those for an answer carried in large buffers.
    roomy: Arc<Semaphore>,
}

/// A place, and whether it is one to be carried in.
pub(crate) struct Place {
    /// Whether what holds it is carried in its turn, rather than told that it cannot be.
    pub(crate) carried: bool,
    /// What its client holds, given back with this, where the client is known.
    pub(crate) share: Option<Share>,
    /// The place, given back with this.
    _held: OwnedSemaphorePermit,
}

/// The place of one answer carried in large buffers, given back with this.
pub(crate) struct Roomy {
    /// The one among those of its client.
    _own: OwnedSemaphorePermit,
    /// The one among those of everybody.
    _all: OwnedSemaphorePermit,
}

/// The turn of one request to be carried, over with this.
pub(crate) struct Turn {
    /// The one among those of its client.
    _own: OwnedSemaphorePermit,
    /// The one among those of everybody.
    _all: OwnedSemaphorePermit,
}

impl Default for Places {
    fn default() -> Self {
        Self::sized((AT_ONCE, EACH), (WAITING, EACH_WAITING), TOLD, CHECKING)
    }
}

impl Places {
    /// Places for `carried` requests, for `told` connections told there are no more, and for
    /// `checking` ones of the line's own health check. None waits, and any client holds all
    /// it asks for.
    #[cfg(test)]
    pub(crate) fn of(carried: usize, told: usize, checking: usize) -> Self {
        Self::sized((carried, carried), (0, 0), told, checking)
    }

    /// The same where `waiting` more wait their turn, one client being carried `each` times at
    /// once and holding `each_waiting` places to wait in besides.
    pub(crate) fn sized(
        (carried, each): (usize, usize),
        (waiting, each_waiting): (usize, usize),
        told: usize,
        checking: usize,
    ) -> Self {
        Self {
            open: Arc::new(Semaphore::new(carried + waiting)),
            carried: Arc::new(Semaphore::new(carried)),
            told: Arc::new(Semaphore::new(told)),
            checking: Arc::new(Semaphore::new(checking)),
            shares: Arc::new(Shares::of(each + each_waiting, each)),
            patience: TURN,
            roomy: Arc::new(Semaphore::new(ROOMY)),
        }
    }

    /// The turn of a request whose client has the turns `own`, once there is one, and none where
    /// there is not in time.
    pub(crate) async fn turn(&self, own: Option<Arc<Semaphore>>) -> Option<Turn> {
        let turn = async {
            Some(Turn {
                _own: own?.acquire_owned().await.ok()?,
                _all: Arc::clone(&self.carried).acquire_owned().await.ok()?,
            })
        };
        tokio::time::timeout(self.patience, turn)
            .await
            .ok()
            .flatten()
    }

    /// A place for an answer carried in large buffers to the client that holds `share`, where
    /// there is one and it may hold one more.
    pub(crate) fn roomy(&self, share: Option<&Share>) -> Option<Roomy> {
        Some(Roomy {
            _own: Arc::clone(&share?.roomy).try_acquire_owned().ok()?,
            _all: Arc::clone(&self.roomy).try_acquire_owned().ok()?,
        })
    }

    /// What each client holds.
    pub(crate) const fn shares(&self) -> &Arc<Shares> {
        &self.shares
    }

    /// A place for a connection from `peer`, which is a client itself where `itself` says
    /// so; one to be told in where it cannot be carried, and none where there is not even
    /// that.
    pub(crate) fn taken(&self, peer: IpAddr, itself: bool) -> Option<Place> {
        let share = itself.then(|| self.shares.share(peer));
        let full = matches!(share, Some(None));
        let share = share.flatten();
        let open = (!full)
            .then(|| Arc::clone(&self.open).try_acquire_owned().ok())
            .flatten();
        if let Some(held) = open {
            return Some(Place {
                carried: true,
                share,
                _held: held,
            });
        }
        let checking = || {
            let own = peer.is_loopback().then_some(&self.checking);
            own.and_then(|own| Arc::clone(own).try_acquire_owned().ok())
        };
        let told = Arc::clone(&self.told).try_acquire_owned().ok();
        told.or_else(checking).map(|held| Place {
            carried: false,
            share: None,
            _held: held,
        })
    }

    /// How many connections there is still a place for.
    #[cfg(test)]
    pub(crate) fn left(&self) -> usize {
        self.open.available_permits()
    }
}

/// What one client holds.
struct Held {
    /// How many places.
    count: usize,
    /// Its turns to be carried.
    turns: Arc<Semaphore>,
    /// Its places for an answer carried in large buffers.
    roomy: Arc<Semaphore>,
}

/// `client` as its places are counted: an IPv6 address by its first 64 bits, all of which one
/// machine has the rest of to itself.
fn counted(client: IpAddr) -> IpAddr {
    const NETWORK: u128 = u128::MAX << 64;
    match client {
        IpAddr::V4(_) => client,
        IpAddr::V6(ip) => IpAddr::V6(Ipv6Addr::from(u128::from(ip) & NETWORK)),
    }
}

/// How many places each client holds.
pub(crate) struct Shares {
    /// The most one holds.
    most: usize,
    /// The most of them carried at once.
    carried: usize,
    /// What each holds that holds any.
    held: Mutex<HashMap<IpAddr, Held>>,
}

impl Shares {
    /// None held, and `most` at most by one client, `carried` of them at once.
    fn of(most: usize, carried: usize) -> Self {
        Self {
            most,
            carried,
            held: Mutex::default(),
        }
    }

    /// One more place for `client`, where it holds fewer than one may.
    pub(crate) fn share(self: &Arc<Self>, client: IpAddr) -> Option<Share> {
        let client = counted(client);
        let mut held = self.held();
        let of = held.entry(client).or_insert_with(|| Held {
            count: 0,
            turns: Arc::new(Semaphore::new(self.carried)),
            roomy: Arc::new(Semaphore::new(EACH_ROOMY)),
        });
        (of.count < self.most).then(|| {
            of.count += 1;
            Share {
                shares: Arc::clone(self),
                client,
                turns: Arc::clone(&of.turns),
                roomy: Arc::clone(&of.roomy),
            }
        })
    }

    fn held(&self) -> MutexGuard<'_, HashMap<IpAddr, Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One place a client holds, given back when this goes.
pub(crate) struct Share {
    /// Where it is counted.
    shares: Arc<Shares>,
    /// Who holds it.
    client: IpAddr,
    /// The turns its client has to be carried.
    turns: Arc<Semaphore>,
    /// The places its client has for an answer carried in large buffers.
    roomy: Arc<Semaphore>,
}

impl Share {
    /// The turns its client has to be carried.
    pub(crate) fn turns(&self) -> Arc<Semaphore> {
        Arc::clone(&self.turns)
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut held = self.shares.held();
        let left = held.get_mut(&self.client).map_or(0, |of| {
            of.count = of.count.saturating_sub(1);
            of.count
        });
        if left == 0 {
            held.remove(&self.client);
        }
    }
}

#[cfg(test)]
mod tests;
