//! What a loaded chunk tells the light field: which of its cells may have
//! changed what they do to light.

use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

/// The cells of a chunk whose emission or dampening changed since the log
/// started, oldest first.
///
/// The log is bounded: past [`Self::MAX_CELLS`] it starts over under a new
/// id, which tells its reader to light the chunk again instead of following
/// single writes. The same happens when a whole section is replaced. A log is
/// off until [`Self::start`], so generating and loading chunks record nothing,
/// and a clone of a chunk starts with its log off.
#[derive(Debug, Default)]
pub(crate) struct LightLog {
    /// Unique to one chunk between two starts; `None` while the log is off.
    id: Option<NonZeroU64>,
    cells: Vec<u32>,
}

/// How far a reader has read one log; the default is a place in none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LogMark {
    id: Option<NonZeroU64>,
    read: usize,
}

impl Clone for LightLog {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl LightLog {
    /// As many cells as a sub-chunk has: following more writes one by one
    /// costs more than lighting the sub-chunks again.
    pub const MAX_CELLS: usize = 4096;

    /// Record from now on, under a new id.
    pub fn start(&mut self) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        self.id = NonZeroU64::new(NEXT_ID.fetch_add(1, Ordering::Relaxed));
        self.cells.clear();
    }

    /// Cells were replaced wholesale: start over if the log is on.
    pub fn restart(&mut self) {
        if self.is_on() {
            self.start();
        }
    }

    #[inline]
    pub fn is_on(&self) -> bool {
        self.id.is_some()
    }

    /// The cell at local `x`, `z` and `height` above the bottom of the world
    /// changed what it does to light.
    pub fn record(&mut self, x: u8, height: u32, z: u8) {
        if self.cells.len() == Self::MAX_CELLS {
            self.restart();
        } else if self.is_on() {
            self.cells
                .push(height << 8 | u32::from(z) << 4 | u32::from(x));
        }
    }

    /// The end of the log as it is now.
    pub fn mark(&self) -> LogMark {
        LogMark {
            id: self.id,
            read: self.cells.len(),
        }
    }

    /// Whether `mark` was taken from this log since it last started.
    pub fn continues(&self, mark: LogMark) -> bool {
        self.id == mark.id
    }

    /// The cells recorded after `mark` (`height << 8 | z << 4 | x`); `None`
    /// when the log cannot say: it started over, it belongs to another chunk
    /// or it is off.
    pub fn since(&self, mark: LogMark) -> Option<&[u32]> {
        if self.is_on() && self.continues(mark) {
            self.cells.get(mark.read..)
        } else {
            None
        }
    }
}
