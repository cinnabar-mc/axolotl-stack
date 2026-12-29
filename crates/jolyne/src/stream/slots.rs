//! Player-count accounting shared by a listener and its connections.
//!
//! A listener has one [`PlayerSlots`] sized by `max_players` (0 =
//! unlimited), its own or one it shares with other listeners. Each connection carries a [`Seat`]: `Uncounted` without a
//! listener, `Pool` once accepted, and `Held` from the end of `finish_handshake`,
//! when the login is proven, until the connection, whatever typestate or [`super::Failed`] holds it,
//! is dropped. Every change wakes the listener to republish its status.

#[cfg(feature = "server")]
use std::sync::Arc;
#[cfg(feature = "server")]
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "server")]
use tokio::sync::watch;

#[cfg(feature = "server")]
struct Inner {
    count: AtomicUsize,
    max: AtomicUsize,
    changed: watch::Sender<()>,
}

/// The player counter of a listener, or of several that make one server
/// (gophertunnel `ListenerGroup`). Clones share the count and the limit.
#[cfg(feature = "server")]
#[derive(Clone)]
pub struct PlayerSlots {
    inner: Arc<Inner>,
}

#[cfg(feature = "server")]
impl PlayerSlots {
    /// `max == 0` means unlimited.
    pub fn new(max: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                count: AtomicUsize::new(0),
                max: AtomicUsize::new(max),
                changed: watch::Sender::new(()),
            }),
        }
    }

    /// Players counted now, from their proven login until their connection drops.
    pub fn count(&self) -> usize {
        self.inner.count.load(Ordering::Acquire)
    }

    /// The limit; 0 means unlimited.
    pub fn max(&self) -> usize {
        self.inner.max.load(Ordering::Acquire)
    }

    /// Changes the limit (0 = unlimited) for joins from now on; players
    /// already counted stay. The listener advertises it at once.
    pub fn set_max(&self, max: usize) {
        self.inner.max.store(max, Ordering::Release);
        self.inner.changed.send_replace(());
    }

    /// Whether [`Self::try_acquire`] gives nothing now.
    pub fn is_full(&self) -> bool {
        let max = self.max();
        max != 0 && self.count() >= max
    }

    /// Takes a slot, or `None` when the server is full.
    pub fn try_acquire(&self) -> Option<PlayerSlot> {
        let max = self.max();
        self.inner
            .count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (max == 0 || count < max).then_some(count + 1)
            })
            .ok()?;
        self.inner.changed.send_replace(());
        Some(PlayerSlot {
            inner: self.inner.clone(),
        })
    }

    /// Notices every player that joins or leaves and every new limit from now on,
    /// also while nobody waits. Each listener that shares the slots has its own.
    pub(crate) fn changes(&self) -> watch::Receiver<()> {
        self.inner.changed.subscribe()
    }
}

/// A held player slot; released on drop.
#[cfg(feature = "server")]
pub struct PlayerSlot {
    inner: Arc<Inner>,
}

#[cfg(feature = "server")]
impl Drop for PlayerSlot {
    fn drop(&mut self) {
        self.inner.count.fetch_sub(1, Ordering::AcqRel);
        self.inner.changed.send_replace(());
    }
}

/// A connection's relationship to the listener's player count.
#[derive(Default)]
pub(crate) enum Seat {
    /// Not counted (connections built without a listener).
    #[default]
    Uncounted,
    /// Admission pending: a slot is taken once the login is proven, so nobody holds one
    /// by connecting alone. A full server answers `Login` before it verifies it.
    #[cfg(feature = "server")]
    Pool(PlayerSlots),
    /// Counted until the connection is dropped (the slot releases on drop).
    #[cfg(feature = "server")]
    Held { _slot: PlayerSlot },
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn slots_cap_and_release() {
        let slots = PlayerSlots::new(2);
        let a = slots.try_acquire().unwrap();
        let _b = slots.try_acquire().unwrap();
        assert!(slots.try_acquire().is_none());
        drop(a);
        assert_eq!(slots.count(), 1);
        assert!(slots.try_acquire().is_some());
        // A new limit holds for the next player, not for those here.
        let slots = PlayerSlots::new(1);
        let _first = slots.try_acquire().unwrap();
        assert!(slots.try_acquire().is_none());
        slots.set_max(2);
        let second = slots.clone().try_acquire().expect("room for one more");
        slots.set_max(1);
        assert_eq!((slots.count(), slots.max()), (2, 1));
        drop(second);
        assert!(slots.try_acquire().is_none());
        // Everybody who shares them hears of it.
        let mut listeners = [slots.changes(), slots.clone().changes()];
        slots.set_max(3);
        for listener in &mut listeners {
            assert!(listener.has_changed().unwrap());
            listener.mark_unchanged();
        }
        let unlimited = PlayerSlots::new(0);
        let held: Vec<_> = (0..100).filter_map(|_| unlimited.try_acquire()).collect();
        assert_eq!(held.len(), 100);
    }
}
