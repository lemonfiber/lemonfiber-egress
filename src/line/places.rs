//! The places for what is carried at once, those kept beside them, and how many of them
//! one client may hold.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// The most requests carried at once from both ports, each over one connection to the server.
const AT_ONCE: usize = 256;

/// The most of them one client holds, so that no single one keeps everybody else out.
const EACH: usize = AT_ONCE / 2;

/// The most connections past those that are told so at once; one more is closed.
const TOLD: usize = 64;

/// The places kept for the line's own health check, which asks from inside its container
/// and has to be answered however many others are carried or told.
const CHECKING: usize = 2;

/// The places both ports share.
#[derive(Clone)]
pub(crate) struct Places {
    /// Those for requests that are carried.
    carried: Arc<Semaphore>,
    /// Those for connections told that there is no such place.
    told: Arc<Semaphore>,
    /// Those for the line's own health check, where there is neither of the others.
    checking: Arc<Semaphore>,
    /// How many each client holds of those that are carried.
    shares: Arc<Shares>,
}

/// A place, and whether it is one to be carried in.
pub(crate) struct Place {
    /// Whether what holds it is carried, rather than told that it cannot be.
    pub(crate) carried: bool,
    /// The place, given back with this.
    _held: OwnedSemaphorePermit,
    /// What its client holds, given back with this.
    _share: Option<Share>,
}

impl Default for Places {
    fn default() -> Self {
        Self::of(AT_ONCE, TOLD, CHECKING).each(EACH)
    }
}

impl Places {
    /// Places for `carried` requests, for `told` connections told there are no more, and for
    /// `checking` ones of the line's own health check, any client holding all it asks for.
    pub(crate) fn of(carried: usize, told: usize, checking: usize) -> Self {
        Self {
            carried: Arc::new(Semaphore::new(carried)),
            told: Arc::new(Semaphore::new(told)),
            checking: Arc::new(Semaphore::new(checking)),
            shares: Arc::new(Shares::of(carried)),
        }
    }

    /// The same, each client holding no more than `most` of those that are carried.
    pub(crate) fn each(mut self, most: usize) -> Self {
        self.shares = Arc::new(Shares::of(most));
        self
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
        let carried = (!full)
            .then(|| Arc::clone(&self.carried).try_acquire_owned().ok())
            .flatten();
        if let Some(held) = carried {
            return Some(Place {
                carried: true,
                _held: held,
                _share: share,
            });
        }
        let checking = || {
            let own = peer.is_loopback().then_some(&self.checking);
            own.and_then(|own| Arc::clone(own).try_acquire_owned().ok())
        };
        let told = Arc::clone(&self.told).try_acquire_owned().ok();
        told.or_else(checking).map(|held| Place {
            carried: false,
            _held: held,
            _share: None,
        })
    }

    /// How many requests can still be carried.
    #[cfg(test)]
    pub(crate) fn left(&self) -> usize {
        self.carried.available_permits()
    }
}

/// How many places each client holds.
pub(crate) struct Shares {
    /// The most one holds.
    most: usize,
    /// How many each holds that holds any.
    held: Mutex<HashMap<IpAddr, usize>>,
}

impl Shares {
    /// None held, and `most` at most by one client.
    fn of(most: usize) -> Self {
        Self {
            most,
            held: Mutex::default(),
        }
    }

    /// One more place for `client`, where it holds fewer than one may.
    pub(crate) fn share(self: &Arc<Self>, client: IpAddr) -> Option<Share> {
        let mut held = self.held();
        let count = held.get(&client).copied().unwrap_or_default();
        (count < self.most).then(|| {
            held.insert(client, count + 1);
            Share {
                shares: Arc::clone(self),
                client,
            }
        })
    }

    fn held(&self) -> MutexGuard<'_, HashMap<IpAddr, usize>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One place a client holds, given back when this goes.
pub(crate) struct Share {
    /// Where it is counted.
    shares: Arc<Shares>,
    /// Who holds it.
    client: IpAddr,
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut held = self.shares.held();
        let left = held.remove(&self.client).unwrap_or_default();
        if left > 1 {
            held.insert(self.client, left - 1);
        }
    }
}

#[cfg(test)]
mod tests;
