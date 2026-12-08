//! The third frame-rate work on v1.2.0 (`perf3`): fewer host submissions
//! and less blocking around the present, each behind its own switch (off
//! unless set), and counters said at INFO with `perf1`'s lines.
//!
//! Switches:
//! - `LARP_PERF3_MERGE` (`1`/`on`, or `all`): a held part a queue releases
//!   (`crate::queue`'s `drain_held`) takes along the parts behind it whose
//!   waits for memory values are met in memory at that moment, as one host
//!   submission instead of one each. With `1` a part is not merged into one
//!   that ends at a bottom-of-pipe write a value wait has named (that
//!   write's value would land in memory only when the merged flight has
//!   run, later than before); `all` merges across those too.
//! - `LARP_PERF3_BUFFERS3`: the swap chain has three back buffers, not two
//!   (`crate::host`'s `buffers`; Streamline's own count still wins).
//!
//! Counters (with `LARP_PERF1_COUNTERS`, on by default): plain atomics,
//! added under the queues' release lock or once per present.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What `LARP_PERF3_MERGE` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Merge {
    Off,
    /// Not into a part that ends at a write a value wait has named.
    NotAtWrites,
    All,
}

/// `LARP_PERF3_MERGE`'s value: `all` merges across writes; anything
/// `crate::perf1::parse_switch` reads as on merges short of them.
pub(crate) fn parse_merge(value: Option<&str>) -> Merge {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if v == "all" => Merge::All,
        v => {
            if crate::perf1::parse_switch(v.as_deref(), false) {
                Merge::NotAtWrites
            } else {
                Merge::Off
            }
        }
    }
}

/// `LARP_PERF3_MERGE` (off).
pub(crate) fn merge() -> Merge {
    static ON: OnceLock<Merge> = OnceLock::new();
    *ON.get_or_init(|| {
        let m = parse_merge(std::env::var("LARP_PERF3_MERGE").ok().as_deref());
        tracing::info!(
            "perf3: held parts whose waits are met go to the card with the part before them as one host submission \
             (LARP_PERF3_MERGE={})",
            merge_name(m)
        );
        m
    })
}

fn merge_name(m: Merge) -> &'static str {
    match m {
        Merge::Off => "off",
        Merge::NotAtWrites => "on, not across waited writes",
        Merge::All => "all",
    }
}

/// `LARP_PERF3_BUFFERS3` (off).
/// `LARP_PERF3_BUFFERS3` as set (`None`: unset or not a switch value).
pub(crate) fn buffers3_asked() -> Option<bool> {
    static ASKED: OnceLock<Option<bool>> = OnceLock::new();
    *ASKED.get_or_init(|| crate::perf1::asked_switch(std::env::var("LARP_PERF3_BUFFERS3").ok().as_deref()))
}

pub(crate) fn buffers3() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::perf1::parse_switch(std::env::var("LARP_PERF3_BUFFERS3").ok().as_deref(), false);
        tracing::info!(
            "perf3: the swap chain's back buffers: {} (LARP_PERF3_BUFFERS3={})",
            if on { 3 } else { 2 },
            if on { "on" } else { "off" }
        );
        on
    })
}

/// What a held entry is, for [`together`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// A wait for a memory value, and whether memory meets it now.
    Value(bool),
    /// A submission (a part).
    Run,
    /// Anything else: a fence wait, a signal.
    Other,
}

/// Of the entries behind a part just taken off a queue's front: if one or
/// more value waits all met now are followed by a part, how many entries
/// that is (the waits and the part); else none. Only value waits may stand
/// between: a fence wait or a signal ends it (a signal must stay behind the
/// part before it and ahead of the part after it, which a merge would not
/// keep).
pub(crate) fn together(next: impl IntoIterator<Item = Next>) -> Option<usize> {
    let mut n = 0;
    for entry in next {
        n += 1;
        match entry {
            Next::Value(true) => {}
            Next::Run => return (n > 1).then_some(n),
            Next::Value(false) | Next::Other => return None,
        }
    }
    None
}

/// A part: its host lists, the order they run in (places in the lists),
/// and per host queue the flight fence value it goes behind.
pub(crate) type Part<T> = (Vec<T>, Vec<usize>, [u64; 2]);

/// Part `b` after part `a`, as one: `a`'s lists, then `b`'s, each in its
/// own order, behind the later of the two `after` values on each queue
/// (`b`'s may be no earlier than it was; `a`'s may wait longer, never less).
pub(crate) fn join<T>(a: Part<T>, b: Part<T>) -> Part<T> {
    let (mut lists, mut order, mut after) = a;
    let base = lists.len();
    order.extend(b.1.iter().map(|&i| i + base));
    lists.extend(b.0);
    for (x, y) in after.iter_mut().zip(b.2) {
        *x = (*x).max(y);
    }
    (lists, order, after)
}

/// What [`fold`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Folded {
    /// Parts that could have gone with the one before (their waits met).
    pub seen: u32,
    /// Parts merged into the one before.
    pub merged: u32,
    /// A merge not made because the part so far ends at a waited write.
    pub at_write: bool,
}

/// The parts behind `run` on a queue's line `held` (its front, `run` just
/// taken off it) whose waits are met now ([`together`], by `classify`),
/// joined to `run` ([`join`]) one after another while `merge` allows it;
/// their waits and they come off `held`. `ends_at_write` says whether a
/// part so far ends at a write a value wait has named (with
/// [`Merge::NotAtWrites`] no part goes into one that does); `part` gives a
/// held part's contents (none: not a part, which [`together`] does not
/// let through). With [`Merge::Off`] nothing moves and one possible merge
/// is counted.
pub(crate) fn fold<H, T>(
    held: &mut Vec<H>,
    run: &mut Part<T>,
    merge: Merge,
    classify: impl Fn(&H) -> Next,
    ends_at_write: impl Fn(&Part<T>) -> bool,
    part: impl Fn(H) -> Option<Part<T>>,
) -> Folded {
    let mut done = Folded::default();
    while let Some(n) = together(held.iter().map(&classify)) {
        done.seen += 1;
        if merge == Merge::Off {
            break;
        }
        if merge == Merge::NotAtWrites && ends_at_write(run) {
            done.at_write = true;
            break;
        }
        let mut taken = held.drain(..n);
        // The waits, met: dropped as a release drops a met wait.
        let last = taken.next_back();
        drop(taken);
        let Some(next) = last.and_then(&part) else {
            // (Not reached: `together` ends at a part.)
            break;
        };
        let current = std::mem::take(run);
        *run = join(current, next);
        done.merged += 1;
    }
    done
}

/// What is counted.
#[derive(Clone, Copy)]
#[repr(usize)]
enum C {
    /// Parts sent by a release pass (each a host submission), of them by
    /// the present's passes, and of those by its forced pass.
    Sent,
    ByPresent,
    Forced,
    /// Value waits the forced pass passed unmet.
    PassedUnmet,
    /// Parts that could have gone with the part before, parts merged,
    /// merges not made at a waited write.
    Seen,
    Merged,
    AtWrite,
    /// The present's release passes (with something held) and their time
    /// (µs, the wait for the release lock included).
    PresentPasses,
    PresentUs,
    /// Copies the copy queue was sent, by class (from `crate::host`'s copy
    /// line): pieces, buffer objects, taken buffers, the fed heap.
    CopyPieces,
    CopyObjects,
    CopyTaken,
    CopyHeap,
}

const COUNTS: usize = C::CopyHeap as usize + 1;

static TOTAL: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// The most parts in one host submission, and the longest present pass
/// (µs), since the last line.
static MOST_PARTS: AtomicU64 = AtomicU64::new(0);
static LONGEST_PRESENT_US: AtomicU64 = AtomicU64::new(0);

fn add(c: C, by: u64) {
    if by != 0 && crate::perf1::counters() {
        TOTAL[c as usize].fetch_add(by, Relaxed);
    }
}

/// A release pass sent a part as one host submission, `folded` saying what
/// was merged into it; `present` if the present's pass sent it, `forced`
/// if its forced pass did.
pub(crate) fn part_sent(folded: Folded, present: bool, forced: bool) {
    if !crate::perf1::counters() {
        return;
    }
    add(C::Sent, 1);
    add(C::ByPresent, u64::from(present));
    add(C::Forced, u64::from(forced));
    add(C::Seen, u64::from(folded.seen));
    add(C::Merged, u64::from(folded.merged));
    add(C::AtWrite, u64::from(folded.at_write));
    MOST_PARTS.fetch_max(u64::from(folded.merged) + 1, Relaxed);
}

/// The forced pass passed a value wait that was not met.
pub(crate) fn passed_unmet() {
    add(C::PassedUnmet, 1);
}

/// The present's release passes took `us` (with something held).
pub(crate) fn present_pass(us: u64) {
    if !crate::perf1::counters() {
        return;
    }
    add(C::PresentPasses, 1);
    add(C::PresentUs, us);
    LONGEST_PRESENT_US.fetch_max(us, Relaxed);
}

/// The copy queue's copies of the window by class (`crate::host::copy_line`).
pub(crate) fn copy_classes(pieces: u64, objects: u64, taken: u64, heap: u64) {
    add(C::CopyPieces, pieces);
    add(C::CopyObjects, objects);
    add(C::CopyTaken, taken);
    add(C::CopyHeap, heap);
}

/// The window's line, `frames` being its frames (from `crate::perf1::line`).
pub(crate) fn line(frames: f64) {
    let v: [u64; COUNTS] = std::array::from_fn(|i| TOTAL[i].swap(0, Relaxed));
    let most = MOST_PARTS.swap(0, Relaxed);
    let longest = LONGEST_PRESENT_US.swap(0, Relaxed);
    let n = |c: C| v[c as usize] as f64 / frames;
    tracing::info!(
        "perf3 queues: per frame: held parts sent {:.1} (by the present's passes {:.1}, of them by its forced pass {:.1}; \
         value waits passed unmet {:.2}); parts that could go with the part before (waits met) {:.1}, merged {:.1}, not \
         merged at a waited write {:.1}, most parts in one submission {most}; the present's release passes {:.2} ms \
         ({:.1} with something held, longest {:.2} ms); the copy queue's copies: pieces {:.1}, buffer objects {:.1}, \
         taken buffers {:.1}, the fed heap {:.1}; switches: merge {}, buffers3 {}",
        n(C::Sent),
        n(C::ByPresent),
        n(C::Forced),
        n(C::PassedUnmet),
        n(C::Seen),
        n(C::Merged),
        n(C::AtWrite),
        n(C::PresentUs) / 1e3,
        n(C::PresentPasses),
        longest as f64 / 1e3,
        n(C::CopyPieces),
        n(C::CopyObjects),
        n(C::CopyTaken),
        n(C::CopyHeap),
        merge_name(merge()),
        if buffers3() { "on (3 buffers)" } else { "off (2 buffers)" },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A held entry of a test line: a value wait (met or not), a part of
    /// labelled lists in an order, or something else (a signal).
    #[derive(Clone, Debug, PartialEq)]
    enum H {
        V(bool),
        R(Vec<&'static str>, Vec<usize>, [u64; 2]),
        S(u32),
    }

    fn classify(h: &H) -> Next {
        match h {
            H::V(met) => Next::Value(*met),
            H::R(..) => Next::Run,
            H::S(_) => Next::Other,
        }
    }

    /// A part's lists and whether its last list ends at a waited write
    /// (the test keeps that in a list named with a `!`).
    fn part(h: H) -> Option<Part<&'static str>> {
        match h {
            H::R(l, o, a) => Some((l, o, a)),
            _ => None,
        }
    }

    fn ends_at_write(p: &Part<&'static str>) -> bool {
        p.1.iter().any(|&i| p.0[i].ends_with('!'))
    }

    /// The lists in the order the card runs them.
    fn runs(p: &Part<&'static str>) -> Vec<&'static str> {
        p.1.iter().map(|&i| p.0[i]).collect()
    }

    fn r(lists: &[&'static str], order: &[usize], after: [u64; 2]) -> H {
        H::R(lists.to_vec(), order.to_vec(), after)
    }

    #[test]
    fn met_waits_then_a_part_go_together() {
        use Next::*;
        assert_eq!(together([Value(true), Run]), Some(2));
        assert_eq!(together([Value(true), Value(true), Value(true), Run, Value(false)]), Some(4));
        // No wait between: not this case (two submissions given back to back).
        assert_eq!(together([Run]), None);
        assert_eq!(together([Value(true), Value(false), Run]), None);
        assert_eq!(together([Value(true), Other, Run]), None);
        assert_eq!(together([Other]), None);
        assert_eq!(together([Value(true)]), None);
        assert_eq!(together(std::iter::empty()), None);
    }

    #[test]
    fn join_keeps_each_parts_order_and_the_later_after() {
        let a: Part<&str> = (vec!["a0", "a1", "a2"], vec![2, 0, 1, 0], [5, 0]);
        let b: Part<&str> = (vec!["b0", "b1"], vec![1, 0], [3, 7]);
        let j = join(a.clone(), b.clone());
        let mut expected = runs(&a);
        expected.extend(runs(&b));
        assert_eq!(runs(&j), expected);
        assert_eq!(j.2, [5, 7]);
        assert_eq!(j.0.len(), 5);
        // Empty parts.
        let e: Part<&str> = (Vec::new(), Vec::new(), [0, 0]);
        assert_eq!(runs(&join(e.clone(), b.clone())), runs(&b));
        assert_eq!(runs(&join(a.clone(), e)), runs(&a));
    }

    #[test]
    fn fold_merges_only_parts_behind_met_waits_and_keeps_the_rest_in_order() {
        let mut held = vec![
            H::V(true),
            r(&["b0", "b1"], &[0, 1], [0, 0]),
            H::V(true),
            H::V(true),
            r(&["c0"], &[0], [0, 0]),
            H::V(false),
            r(&["d0"], &[0], [0, 0]),
            H::S(9),
        ];
        let mut run: Part<&str> = (vec!["a0"], vec![0], [2, 0]);
        let done = fold(&mut held, &mut run, Merge::NotAtWrites, classify, ends_at_write, part);
        assert_eq!(done, Folded { seen: 2, merged: 2, at_write: false });
        assert_eq!(runs(&run), ["a0", "b0", "b1", "c0"]);
        assert_eq!(run.2, [2, 0]);
        // The unmet wait, what is behind it and the signal stay, in order.
        assert_eq!(held, vec![H::V(false), r(&["d0"], &[0], [0, 0]), H::S(9)]);
    }

    #[test]
    fn fold_off_moves_nothing_and_counts_one() {
        let line = vec![H::V(true), r(&["b0"], &[0], [0, 0]), H::V(true), r(&["c0"], &[0], [0, 0])];
        let mut held = line.clone();
        let mut run: Part<&str> = (vec!["a0"], vec![0], [0, 0]);
        let done = fold(&mut held, &mut run, Merge::Off, classify, ends_at_write, part);
        assert_eq!(done, Folded { seen: 1, merged: 0, at_write: false });
        assert_eq!(held, line);
        assert_eq!(runs(&run), ["a0"]);
    }

    #[test]
    fn fold_stops_at_a_signal_or_a_fence_wait() {
        let line = vec![H::S(1), H::V(true), r(&["b0"], &[0], [0, 0])];
        let mut held = line.clone();
        let mut run: Part<&str> = (vec!["a0"], vec![0], [0, 0]);
        let done = fold(&mut held, &mut run, Merge::All, classify, ends_at_write, part);
        assert_eq!(done, Folded::default());
        assert_eq!(held, line);
        let line = vec![H::V(true), H::S(1), r(&["b0"], &[0], [0, 0])];
        let mut held = line.clone();
        assert_eq!(fold(&mut held, &mut run, Merge::All, classify, ends_at_write, part), Folded::default());
        assert_eq!(held, line);
    }

    #[test]
    fn not_at_writes_stops_where_the_part_so_far_ends_at_a_waited_write() {
        // The part taken ends at a waited write: nothing goes into it.
        let line = vec![H::V(true), r(&["b0"], &[0], [0, 0])];
        let mut held = line.clone();
        let mut run: Part<&str> = (vec!["a0!"], vec![0], [0, 0]);
        let done = fold(&mut held, &mut run, Merge::NotAtWrites, classify, ends_at_write, part);
        assert_eq!(done, Folded { seen: 1, merged: 0, at_write: true });
        assert_eq!(held, line);
        // A part merged in may end at one: it is the last merged.
        let mut held = vec![H::V(true), r(&["b0!"], &[0], [0, 0]), H::V(true), r(&["c0"], &[0], [0, 0])];
        let mut run: Part<&str> = (vec!["a0"], vec![0], [0, 0]);
        let done = fold(&mut held, &mut run, Merge::NotAtWrites, classify, ends_at_write, part);
        assert_eq!(done, Folded { seen: 2, merged: 1, at_write: true });
        assert_eq!(runs(&run), ["a0", "b0!"]);
        assert_eq!(held, vec![H::V(true), r(&["c0"], &[0], [0, 0])]);
        // `all` goes across.
        let mut held = vec![H::V(true), r(&["b0!"], &[0], [0, 0]), H::V(true), r(&["c0"], &[0], [0, 0])];
        let mut run: Part<&str> = (vec!["a0"], vec![0], [0, 0]);
        let done = fold(&mut held, &mut run, Merge::All, classify, ends_at_write, part);
        assert_eq!(done, Folded { seen: 2, merged: 2, at_write: false });
        assert_eq!(runs(&run), ["a0", "b0!", "c0"]);
        assert!(held.is_empty());
    }

    /// Random lines: the lists the card runs, merged or not, are the same
    /// lists in the same order as when every part is sent on its own, as
    /// far as the parts sent; and what stays held is the line's tail.
    #[test]
    fn fold_runs_the_same_lists_in_the_same_order_as_one_by_one() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        const NAMES: [&str; 8] = ["l0", "l1", "l2", "l3", "l4!", "l5", "l6", "l7!"];
        for case in 0..5_000 {
            let mut line = Vec::new();
            for _ in 0..(next() % 12) {
                match next() % 6 {
                    0 | 1 => line.push(H::V(true)),
                    2 => line.push(H::V(next() % 4 != 0)),
                    3 => line.push(H::S((next() % 100) as u32)),
                    _ => {
                        let k = (next() % 3 + 1) as usize;
                        let lists: Vec<&str> = (0..k).map(|_| NAMES[(next() % 8) as usize]).collect();
                        let mut order: Vec<usize> = (0..k).collect();
                        if next() % 2 == 0 {
                            order.reverse();
                        }
                        line.push(H::R(lists, order, [next() % 3, next() % 3]));
                    }
                }
            }
            let first: Part<&str> = (vec!["x"], vec![0], [1, 1]);
            for merge in [Merge::Off, Merge::NotAtWrites, Merge::All] {
                let mut held = line.clone();
                let mut run = first.clone();
                let done = fold(&mut held, &mut run, merge, classify, ends_at_write, part);
                // One by one: the parts the fold took, each behind its met
                // waits, in line order.
                let took = line.len() - held.len();
                assert_eq!(&line[took..], &held[..], "case {case} {merge:?}: the rest stays as it was");
                let mut expected = runs(&first);
                let mut after = first.2;
                let mut parts = 0;
                for h in &line[..took] {
                    match h {
                        H::V(met) => assert!(*met, "case {case}: a merge passed an unmet wait"),
                        H::R(l, o, a) => {
                            if merge == Merge::NotAtWrites {
                                assert!(!expected.iter().any(|n| n.ends_with('!')), "case {case}: merged into a part at a write");
                            }
                            expected.extend(o.iter().map(|&i| l[i]));
                            after = [after[0].max(a[0]), after[1].max(a[1])];
                            parts += 1;
                        }
                        H::S(_) => panic!("case {case}: a merge passed a signal"),
                    }
                }
                assert_eq!(runs(&run), expected, "case {case} {merge:?}");
                assert_eq!(run.2, after, "case {case} {merge:?}");
                assert_eq!(done.merged, parts, "case {case} {merge:?}");
                if merge == Merge::Off {
                    assert_eq!(took, 0);
                }
            }
        }
    }

    #[test]
    fn merge_values() {
        assert_eq!(parse_merge(None), Merge::Off);
        assert_eq!(parse_merge(Some("0")), Merge::Off);
        assert_eq!(parse_merge(Some("junk")), Merge::Off);
        assert_eq!(parse_merge(Some("1")), Merge::NotAtWrites);
        assert_eq!(parse_merge(Some(" On ")), Merge::NotAtWrites);
        assert_eq!(parse_merge(Some("ALL")), Merge::All);
    }
}
