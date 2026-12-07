//! Per-draw counters for the mesh-cost question (`perf4`,
//! the mesh-cost notes): what serializes the translated
//! draws on the card. CPU only, said at INFO once per counter window (every
//! 5 s, with `perf1`'s lines) as one `perf4 draws:` line of `name=value`
//! pairs, per frame, gated by `LARP_PERF1_COUNTERS` (on by default).
//!
//! - **Barriers** (relaxed atomics, a few hundred a frame): the title's
//!   `Barrier` calls (`crate::barriers::title_groups`), what they recorded
//!   (global and texture entries), the title's full waits
//!   (`crate::barriers::sync_wait`), its legacy `ResourceBarrier` calls, and
//!   the layer's own waits (`crate::barriers::wait`).
//! - **Render passes a barrier ends** (as far as larp sees them): each host
//!   list keeps a mark of its last recorded command of the title's
//!   ([`Mark`], `HostList::pass_mark`). vkd3d-proton ends the current render
//!   pass at every `Barrier`/`ResourceBarrier` call; one is active only after
//!   a draw. So a barrier call whose list's last command was a draw *ends a
//!   pass*, and when the next command of that list is a draw again the pass
//!   is *broken between draws* (`vkCmdEndRendering` + barrier +
//!   `vkCmdBeginRendering`). Several calls in a row count once. What larp
//!   does not see: copies, clears, resolves, queries and the layer's own
//!   passes in between (they end the pass themselves, so "ended" is an upper
//!   bound), a change of render targets between the two draws (which would
//!   start a new pass anyway), the layer's own `ResourceBarrier`s outside
//!   [`crate::barriers::wait`], and whether vkd3d-proton actually had a pass
//!   open (a draw it dropped).
//! - **Draws, pipelines and root arguments** (each draw state counts in plain
//!   fields of its own, behind its list's lock, and adds them to the totals
//!   every [`TOGETHER`] counts and at its reset, as `crate::perf2` does):
//!   direct draws by kind, direct mesh dispatches with their groups (sum and a
//!   histogram), indirect executions by kind (mesh with/without a count
//!   buffer and the sum of their record maxima), pipeline and root-signature
//!   switches, root arguments sent (tables, views, constant blocks).

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};

use crate::host::HostList;

/// Barrier counts (atomics).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum B {
    /// The title's barrier-group calls (count > 0), those that recorded a
    /// host `Barrier` call, their global and texture entries, those with an
    /// entry whose SyncBefore covers compute, and those with one that orders
    /// execute-indirect after it.
    TitleCalls,
    TitleRecorded,
    TitleGlobals,
    TitleTextures,
    TitleAfterCompute,
    TitleBeforeIndirect,
    /// The title's full waits (pipeline sync 0x420 and friends).
    FullWaits,
    /// The title's legacy `ResourceBarrier` calls that recorded one.
    LegacyCalls,
    /// The layer's own waits.
    OwnWaits,
    /// Render passes ended by a barrier call (title's / layer's), and of
    /// them those broken between two draws.
    EndedTitle,
    EndedOwn,
    BrokenTitle,
    BrokenOwn,
}

const BARRIERS: usize = B::BrokenOwn as usize + 1;

static BARRIER: [AtomicU64; BARRIERS] = [const { AtomicU64::new(0) }; BARRIERS];

/// Counts `by` of `b` (nothing with the counters off).
#[inline]
pub(crate) fn barrier(b: B, by: u64) {
    if by != 0 && crate::perf1::counters() {
        BARRIER[b as usize].fetch_add(by, Relaxed);
    }
}

/// A host list's last recorded command, for the render passes a barrier
/// ends (`HostList::pass_mark`).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mark {
    /// Nothing, or something that is not a draw (a dispatch, the list's
    /// start).
    None = 0,
    /// A draw: a render pass is open in vkd3d-proton.
    Drew = 1,
    /// A barrier call of the title's ended the open pass.
    EndedTitle = 2,
    /// A barrier call of the layer's ended it.
    EndedOwn = 3,
}

impl Mark {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Drew,
            2 => Self::EndedTitle,
            3 => Self::EndedOwn,
            _ => Self::None,
        }
    }
}

/// The step of [`Mark`]s at a barrier call (`own`: the layer's): the new mark
/// and what to count.
fn at_barrier(mark: Mark, own: bool) -> (Mark, Option<B>) {
    match mark {
        Mark::Drew if own => (Mark::EndedOwn, Some(B::EndedOwn)),
        Mark::Drew => (Mark::EndedTitle, Some(B::EndedTitle)),
        // Already ended (or none open): a second call ends nothing.
        m => (m, None),
    }
}

/// The step of [`Mark`]s at a command (`draw`: a draw, else a dispatch):
/// the new mark and what to count.
fn at_command(mark: Mark, draw: bool) -> (Mark, Option<B>) {
    let counted = match (mark, draw) {
        (Mark::EndedTitle, true) => Some(B::BrokenTitle),
        (Mark::EndedOwn, true) => Some(B::BrokenOwn),
        _ => None,
    };
    (if draw { Mark::Drew } else { Mark::None }, counted)
}

/// A barrier call was recorded into `list` (`own`: one of the layer's).
#[inline]
pub(crate) fn barrier_recorded(list: &HostList, own: bool) {
    if crate::perf1::counters() {
        step(&list.pass_mark, |m| at_barrier(m, own));
    }
}

/// A draw (`draw`) or dispatch was recorded into `list`.
#[inline]
pub(crate) fn command_recorded(list: &HostList, draw: bool) {
    if crate::perf1::counters() {
        step(&list.pass_mark, |m| at_command(m, draw));
    }
}

/// One step of a list's mark: a plain load and store (a list is recorded by
/// one thread at a time), a store only when it changes.
#[inline]
fn step(mark: &AtomicU8, f: impl FnOnce(Mark) -> (Mark, Option<B>)) {
    let old = Mark::from_u8(mark.load(Relaxed));
    let (new, counted) = f(old);
    if new != old {
        mark.store(new as u8, Relaxed);
    }
    if let Some(b) = counted {
        BARRIER[b as usize].fetch_add(1, Relaxed);
    }
}

/// What a draw state counts.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum C {
    /// Direct draws: plain and indexed.
    Draws,
    IndexedDraws,
    /// Direct mesh dispatches, their groups, and the dispatches by groups:
    /// 1, 2-4, 5-16, 17-64, more than 64.
    Mesh,
    MeshGroups,
    MeshG1,
    MeshG4,
    MeshG16,
    MeshG64,
    MeshGMore,
    /// Indirect executions: draws (plain and indexed), mesh, mesh with a
    /// count buffer, the sum of the mesh executions' record maxima,
    /// dispatches.
    IndirectDraws,
    IndirectMesh,
    IndirectMeshCounted,
    IndirectMeshMax,
    IndirectDispatches,
    /// Direct dispatches.
    Dispatches,
    /// `SetPipelineState` and `Set*RootSignature` calls at a bind, graphics
    /// and compute.
    PipelinesGraphics,
    PipelinesCompute,
    RootsGraphics,
    RootsCompute,
    /// Root arguments sent at a bind: tables, views, blocks of constants.
    RootTables,
    RootViews,
    RootConstants,
}

const COUNTS: usize = C::RootConstants as usize + 1;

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

    /// A direct mesh dispatch of `x` groups.
    #[inline]
    pub(crate) fn mesh(&mut self, x: u32) {
        if !crate::perf1::counters() {
            return;
        }
        self.n[C::MeshGroups as usize] += u64::from(x);
        self.n[mesh_bucket(x) as usize] += 1;
        self.add(C::Mesh, 1);
    }

    /// The root arguments `sent` (tables, views, constant blocks) since the
    /// last call, taken.
    #[inline]
    pub(crate) fn sent(&mut self, sent: &mut [u64; 3]) {
        if sent == &[0; 3] {
            return;
        }
        let [t, v, c] = std::mem::take(sent);
        if !crate::perf1::counters() {
            return;
        }
        self.n[C::RootTables as usize] += t;
        self.n[C::RootViews as usize] += v;
        self.add(C::RootConstants, c);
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

/// The histogram bucket of a mesh dispatch of `x` groups.
fn mesh_bucket(x: u32) -> C {
    match x {
        0..=1 => C::MeshG1,
        2..=4 => C::MeshG4,
        5..=16 => C::MeshG16,
        17..=64 => C::MeshG64,
        _ => C::MeshGMore,
    }
}

/// The window's line, `frames` being its frames (from `crate::perf1::line`).
pub(crate) fn line(frames: f64) {
    let v: [u64; COUNTS] = std::array::from_fn(|i| TOTAL[i].swap(0, Relaxed));
    let b: [u64; BARRIERS] = std::array::from_fn(|i| BARRIER[i].swap(0, Relaxed));
    tracing::info!("{}", text(frames, &v, &b, crate::pipeline::rootsig_cache_text()));
}

/// The line's text (without the timestamp).
fn text(frames: f64, v: &[u64; COUNTS], b: &[u64; BARRIERS], cache: String) -> String {
    let n = |c: C| v[c as usize] as f64 / frames;
    let k = |c: B| b[c as usize] as f64 / frames;
    let per = |sum: u64, of: u64| if of == 0 { 0.0 } else { sum as f64 / of as f64 };
    let mesh = v[C::Mesh as usize];
    let indirect_mesh = v[C::IndirectMesh as usize];
    format!(
        "perf4 draws: per frame: barriers: title_calls={:.1} recorded={:.1} global_entries={:.1} texture_entries={:.1} \
         after_compute={:.1} before_indirect={:.1} full_waits={:.1} legacy_calls={:.1} own_waits={:.1}; render passes \
         ended by a barrier (upper bound): pass_ends_title={:.1} pass_ends_own={:.1}, broken between two draws: \
         pass_breaks_title={:.1} pass_breaks_own={:.1}; draws: plain={:.1} indexed={:.1} mesh_direct={:.1} \
         mesh_groups={:.1} groups_per_mesh={:.2} mesh_g1={:.1} mesh_g2_4={:.1} mesh_g5_16={:.1} mesh_g17_64={:.1} \
         mesh_g65_up={:.1}; indirect: draw_exec={:.1} mesh_exec={:.1} mesh_exec_counted={:.1} mesh_max_records={:.1} \
         max_records_per_exec={:.2} dispatch_exec={:.1}; dispatches={:.1}; switches: pipelines_gfx={:.1} \
         pipelines_cs={:.1} rootsigs_gfx={:.1} rootsigs_cs={:.1}; root arguments sent: tables={:.1} views={:.1} \
         constant_blocks={:.1}; {cache} (states add their counts every {TOGETHER} counts and at their reset)",
        k(B::TitleCalls),
        k(B::TitleRecorded),
        k(B::TitleGlobals),
        k(B::TitleTextures),
        k(B::TitleAfterCompute),
        k(B::TitleBeforeIndirect),
        k(B::FullWaits),
        k(B::LegacyCalls),
        k(B::OwnWaits),
        k(B::EndedTitle),
        k(B::EndedOwn),
        k(B::BrokenTitle),
        k(B::BrokenOwn),
        n(C::Draws),
        n(C::IndexedDraws),
        n(C::Mesh),
        n(C::MeshGroups),
        per(v[C::MeshGroups as usize], mesh),
        n(C::MeshG1),
        n(C::MeshG4),
        n(C::MeshG16),
        n(C::MeshG64),
        n(C::MeshGMore),
        n(C::IndirectDraws),
        n(C::IndirectMesh),
        n(C::IndirectMeshCounted),
        n(C::IndirectMeshMax),
        per(v[C::IndirectMeshMax as usize], indirect_mesh),
        n(C::IndirectDispatches),
        n(C::Dispatches),
        n(C::PipelinesGraphics),
        n(C::PipelinesCompute),
        n(C::RootsGraphics),
        n(C::RootsCompute),
        n(C::RootTables),
        n(C::RootViews),
        n(C::RootConstants),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_count_one_end_and_one_break_per_run_of_barriers() {
        // draw, barrier, barrier, draw: one pass ended, one broken.
        let mut m = Mark::None;
        let mut counted = Vec::new();
        let mut go = |(next, c): (Mark, Option<B>)| {
            m = next;
            counted.extend(c.map(|c| c as usize));
            m
        };
        let m1 = go(at_command(Mark::None, true));
        let m2 = go(at_barrier(m1, false));
        let m3 = go(at_barrier(m2, true));
        go(at_command(m3, true));
        assert_eq!(counted, [B::EndedTitle as usize, B::BrokenTitle as usize]);
        assert_eq!(m, Mark::Drew);
    }

    #[test]
    fn marks_end_without_a_break_before_a_dispatch() {
        // draw, own wait, dispatch, title barrier, draw: one pass ended by the
        // layer, none broken, none ended by the title (no pass was open).
        // (a barrier call?, then: the layer's? / else: a draw?)
        let steps = [(false, true), (true, true), (false, false), (true, false), (false, true)];
        let mut m = Mark::None;
        let mut counted = Vec::new();
        for (is_barrier, flag) in steps {
            let (next, c) = if is_barrier { at_barrier(m, flag) } else { at_command(m, flag) };
            m = next;
            counted.extend(c.map(|c| c as usize));
        }
        assert_eq!(counted, [B::EndedOwn as usize]);
    }

    #[test]
    fn marks_from_u8_round_trip() {
        for m in [Mark::None, Mark::Drew, Mark::EndedTitle, Mark::EndedOwn] {
            assert_eq!(Mark::from_u8(m as u8), m);
        }
        assert_eq!(Mark::from_u8(200), Mark::None);
    }

    #[test]
    fn mesh_buckets() {
        let b = |x| mesh_bucket(x) as usize;
        assert_eq!(b(0), C::MeshG1 as usize);
        assert_eq!(b(1), C::MeshG1 as usize);
        assert_eq!(b(2), C::MeshG4 as usize);
        assert_eq!(b(4), C::MeshG4 as usize);
        assert_eq!(b(5), C::MeshG16 as usize);
        assert_eq!(b(16), C::MeshG16 as usize);
        assert_eq!(b(17), C::MeshG64 as usize);
        assert_eq!(b(64), C::MeshG64 as usize);
        assert_eq!(b(65), C::MeshGMore as usize);
        assert_eq!(b(65_535), C::MeshGMore as usize);
    }

    #[test]
    fn local_counts_reach_the_totals() {
        // (The counters are on unless LARP_PERF1_COUNTERS says otherwise.)
        if !crate::perf1::counters() {
            return;
        }
        let before = TOTAL[C::MeshGroups as usize].load(Relaxed);
        let before_g16 = TOTAL[C::MeshG16 as usize].load(Relaxed);
        let mut l = Local::default();
        l.mesh(10);
        l.mesh(12);
        let mut sent = [3, 2, 1];
        l.sent(&mut sent);
        assert_eq!(sent, [0; 3]);
        l.flush();
        assert!(TOTAL[C::MeshGroups as usize].load(Relaxed) - before >= 22);
        assert!(TOTAL[C::MeshG16 as usize].load(Relaxed) - before_g16 >= 2);
        assert_eq!(l.n, [0; COUNTS]);
    }

    #[test]
    fn the_line_has_every_name_once_and_means() {
        let mut v = [0u64; COUNTS];
        let mut b = [0u64; BARRIERS];
        v[C::Mesh as usize] = 20;
        v[C::MeshGroups as usize] = 200;
        v[C::IndirectMesh as usize] = 10;
        v[C::IndirectMeshMax as usize] = 40;
        b[B::TitleCalls as usize] = 1400;
        b[B::BrokenTitle as usize] = 600;
        let t = text(2.0, &v, &b, "rootsig_cache=off".to_owned());
        assert!(t.starts_with("perf4 draws: per frame: "), "{t}");
        assert!(t.contains("title_calls=700.0 "), "{t}");
        assert!(t.contains("pass_breaks_title=300.0 "), "{t}");
        assert!(t.contains("mesh_direct=10.0 "), "{t}");
        assert!(t.contains("groups_per_mesh=10.00 "), "{t}");
        assert!(t.contains("max_records_per_exec=4.00 "), "{t}");
        assert!(t.contains("rootsig_cache=off"), "{t}");
        // Every name=value name once.
        let mut names: Vec<&str> =
            t.split_whitespace().filter_map(|w| w.split_once('=').map(|(k, _)| k)).collect();
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all, "{t}");
    }
}
