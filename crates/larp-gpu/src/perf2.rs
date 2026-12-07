//! The second frame-rate work on v1.2.0 (`perf2`): smaller per-draw costs on
//! the recording threads, each behind its own switch (off unless `1`), and
//! counters of the table walk said at INFO with `perf1`'s lines.
//!
//! Switches:
//! - `LARP_PERF2_RECORD`: a table entry a list's build finds anew has its
//!   32-byte record read once, through the stripe protocol, and that one
//!   read is what the build compares, what `bytes_word` and what
//!   `State::list_entry` use (`crate::draw`); before, three reads.
//! - `LARP_PERF2_NODIV`: `crate::descriptor::Heap::index` by a shift (every
//!   kind's step is a power of two) in place of a 64-bit division.
//! - `LARP_PERF2_INPUTS`: the vertex buffers' recording visits only the
//!   slots the pipeline reads (their bits), not all 32.
//!
//! Counters (with `LARP_PERF1_COUNTERS`, on by default): each draw state
//! counts in plain fields of its own (it is behind its list's lock, so no
//! atomics and no thread-local storage on the draw path) and adds them to
//! the totals every [`TOGETHER`] counts and at its reset.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

fn switch(cell: &OnceLock<bool>, var: &str, what: &str) -> bool {
    *cell.get_or_init(|| {
        let on = crate::perf1::parse_switch(std::env::var(var).ok().as_deref(), false);
        tracing::info!("perf2: {what} ({var}={})", if on { "on" } else { "off" });
        on
    })
}

/// `LARP_PERF2_RECORD` (off).
#[inline]
pub(crate) fn record() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    switch(&ON, "LARP_PERF2_RECORD", "a table entry's record read once per build")
}

/// `LARP_PERF2_NODIV` (off).
#[inline]
pub(crate) fn nodiv() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    switch(&ON, "LARP_PERF2_NODIV", "a view heap's descriptor index by a shift, not a division")
}

/// `LARP_PERF2_INPUTS` (off).
#[inline]
pub(crate) fn inputs() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    switch(&ON, "LARP_PERF2_INPUTS", "the vertex buffers' recording visits only the slots the pipeline reads")
}

/// What is counted.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum C {
    /// Binds of a table's list (`State::stand`), and of them those with
    /// nothing owed by any entry (no entry read).
    Binds,
    NothingOwed,
    /// Lists built (not standing), of them built from the list of the fill
    /// before, and of those the ones no word of which changed.
    Built,
    FromBefore,
    InPlace,
    /// Entries a build found anew (`list_entry` or `bytes_word`), entries
    /// carried from the list before, entries taken again (a staged slot
    /// may have moved), owed entries worked at a bind of a standing list.
    FoundAnew,
    Carried,
    Retaken,
    Worked,
    /// Reads of a record the build no longer made (`LARP_PERF2_RECORD`).
    ReadsSaved,
    /// Times a draw state's made-readable bits of buffer views were emptied
    /// because the list's refreshes were (a title copy or a step that may
    /// write title memory: the measure of the review's item 4).
    BufferBitsEmptied,
    /// Vertex buffers recorded (not standing), standing, and recorded with
    /// a slot the pipeline reads that had no host copy (the next draw
    /// records again).
    VertexRecorded,
    VertexStands,
    VertexNotWhole,
}

const COUNTS: usize = C::VertexNotWhole as usize + 1;

static TOTAL: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// A state's counts added to the totals after this many counts.
pub(crate) const TOGETHER: u32 = 256;

/// A draw state's counts not yet in the totals.
#[derive(Default)]
pub(crate) struct Local {
    n: [u64; COUNTS],
    adds: u32,
}

impl Local {
    /// Counts `by` of `c` (nothing with the counters off).
    #[inline]
    pub(crate) fn add(&mut self, c: C, by: u64) {
        if !crate::perf1::counters() {
            return;
        }
        self.n[c as usize] += by;
        self.adds += 1;
        if self.adds >= TOGETHER {
            self.flush();
        }
    }

    /// The counts go to the totals.
    pub(crate) fn flush(&mut self) {
        self.adds = 0;
        for (total, mine) in TOTAL.iter().zip(&mut self.n) {
            if *mine != 0 {
                total.fetch_add(std::mem::take(mine), Relaxed);
            }
        }
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The window's line, `frames` being its frames (from `crate::perf1::line`).
pub(crate) fn line(frames: f64) {
    let v: [u64; COUNTS] = std::array::from_fn(|i| TOTAL[i].swap(0, Relaxed));
    let n = |c: C| v[c as usize] as f64 / frames;
    tracing::info!(
        "perf2 draws: per frame: table binds {:.0} ({:.0} with nothing owed); lists built {:.0}, from the fill before {:.0} \
         ({:.0} of them in place); entries found anew {:.0}, carried {:.0}, taken again {:.0}, owed entries worked {:.0}; \
         buffer-view bits emptied by the list's refreshes {:.1}; record reads saved {:.0}; vertex buffers recorded {:.0}, \
         standing {:.0}, recorded with a slot left out {:.1}; switches: record {}, nodiv {}, inputs {} (states add their \
         counts every {TOGETHER} counts and at their reset)",
        n(C::Binds),
        n(C::NothingOwed),
        n(C::Built),
        n(C::FromBefore),
        n(C::InPlace),
        n(C::FoundAnew),
        n(C::Carried),
        n(C::Retaken),
        n(C::Worked),
        n(C::BufferBitsEmptied),
        n(C::ReadsSaved),
        n(C::VertexRecorded),
        n(C::VertexStands),
        n(C::VertexNotWhole),
        on_off(record()),
        on_off(nodiv()),
        on_off(inputs()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_counts_reach_the_totals() {
        // (The counters are on unless LARP_PERF1_COUNTERS says otherwise.)
        if !crate::perf1::counters() {
            return;
        }
        let before = TOTAL[C::Retaken as usize].load(Relaxed);
        let mut l = Local::default();
        for _ in 0..TOGETHER - 1 {
            l.add(C::Retaken, 2);
        }
        // Not yet: under TOGETHER counts.
        assert!(TOTAL[C::Retaken as usize].load(Relaxed) - before < u64::from(TOGETHER - 1) * 2);
        l.add(C::Retaken, 2);
        assert!(TOTAL[C::Retaken as usize].load(Relaxed) - before >= u64::from(TOGETHER) * 2);
        l.add(C::Retaken, 5);
        l.flush();
        assert!(TOTAL[C::Retaken as usize].load(Relaxed) - before >= u64::from(TOGETHER) * 2 + 5);
        assert_eq!(l.n, [0; COUNTS]);
    }
}
