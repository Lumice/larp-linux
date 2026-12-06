//! An opt-in log of the host pipelines a title thread makes after the
//! start-up hold (`LARP_PIPELINE_LOG=1`, at INFO), to tell what the hitches
//! of play are: a draw or dispatch whose pipeline is not made waits for it
//! however long that takes (`super::make::waits_for_all`), and a graphics
//! pipeline the start-up made only for its blob is made again by the first
//! draw with it, on the title's thread (`super::make::claim`).
//!
//! One line per such making ([`made`]): the pipeline's key, kind, whether it
//! is a quad mask variant, where it came from (its blob loaded from disk or
//! from the writer's queue, or compiled, and why: no blob, a damaged one, one
//! the host refused), the milliseconds of the blob's read, of the host's
//! creation with the blob and without it, of shader translation on this
//! thread and of waiting for another thread's, and how many other threads
//! waited for it. A worker's making that a title thread waited for is said
//! the same way. And next to the frame line every 5 s, the makings of those
//! seconds ([`line`]).
//!
//! With the opt-in wait limit (`LARP_PIPELINE_WAIT_MS`, upstream 15cdc7f),
//! title threads do not make graphics pipelines and skip a draw whose
//! pipeline is not made within the frame's limit. Then a second 5 s line
//! counts those skipped draws, in all and per pipeline key, and the
//! limited waits (how many got their pipeline in time, how long they
//! waited, how many found the frame's limit already spent), so one run
//! shows whether the stalls turned into skips; and the line of a pipeline
//! made after start-up says how many draws were skipped for it.
//!
//! What the limit must not skip (`super::safewait`) waits as without it:
//! each such pipeline is said once, with why (a one-time pass by name or
//! hash, a pixel shader that writes UAVs, a burst, the frames after the
//! world's start or a load) and the shader that said so ([`never_skipped`]),
//! and the skip line counts the draws kept so, by reason.
//!
//! Off, what it adds is a thread-local read where a pipeline is made from a
//! blob or compiled and where a shader is translated, and a cached flag's
//! read where a title thread or a worker makes one: nothing per draw.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// Whether the log is on (`LARP_PIPELINE_LOG`: set, and not `0`, `false`
/// or `off`).
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = env_on(std::env::var("LARP_PIPELINE_LOG").ok().as_deref());
        if on {
            tracing::info!(
                "pipelines: each one a title thread makes after the start-up hold is logged, and those a title \
                 thread waited for a worker to make (LARP_PIPELINE_LOG)"
            );
        }
        on
    })
}

fn env_on(value: Option<&str>) -> bool {
    match value.map(str::trim) {
        None | Some("") | Some("0") => false,
        Some(v) => !v.eq_ignore_ascii_case("false") && !v.eq_ignore_ascii_case("off"),
    }
}

/// Why a pipeline was compiled rather than loaded from its blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    NoBlob,
    Damaged,
    /// The host refused the blob, with this code.
    Refused(i32),
}

/// Where a host pipeline came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Source {
    /// No host creation was reached (a shader did not translate, a stage is
    /// not translated, or it was made already).
    #[default]
    None,
    /// Created from its blob: one read from disk, or one still queued for
    /// the writer.
    Loaded { from_memory: bool },
    Compiled(Why),
    /// The host refused to create it at all.
    Failed,
    /// Not made: its blob is on disk and nothing asked for it.
    PassedOver,
}

/// What one making did, on the thread that made it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Probe {
    pub(super) source: Source,
    /// Host creations asked for (with and without a blob).
    pub(super) creations: u32,
    pub(super) blob_bytes: u64,
    pub(super) read_us: u64,
    /// The host's creation with the blob (refused or not).
    pub(super) load_us: u64,
    /// The host's creation without a blob.
    pub(super) compile_us: u64,
    /// Shader translations made on this thread, and waits for another
    /// thread's.
    pub(super) translate_us: u64,
    pub(super) translate_wait_us: u64,
}

larp_core::fast_local! {
    static PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
}

/// From here this thread's making is noted ([`note`]).
pub(super) fn begin() {
    PROBE.set(Some(Probe::default()));
}

/// What this thread's making noted since [`begin`].
pub(super) fn end() -> Probe {
    PROBE.take().unwrap_or_default()
}

/// Notes something of this thread's making, if it is being noted.
pub(super) fn note(f: impl FnOnce(&mut Probe)) {
    PROBE.with(|cell| {
        if let Some(mut probe) = cell.get() {
            f(&mut probe);
            cell.set(Some(probe));
        }
    });
}

/// A shader translation took `ns` on this thread, made here or waited for.
pub(crate) fn translation(made_here: bool, ns: u64) {
    note(|p| {
        let us = ns / 1000;
        if made_here {
            p.translate_us += us;
        } else {
            p.translate_wait_us += us;
        }
    });
}

impl Source {
    fn text(self) -> String {
        match self {
            Source::None => "no host creation".into(),
            Source::Loaded { from_memory: false } => "blob loaded".into(),
            Source::Loaded { from_memory: true } => "blob loaded (from the writer's queue)".into(),
            Source::Compiled(Why::NoBlob) => "compiled (no blob)".into(),
            Source::Compiled(Why::Damaged) => "compiled (blob damaged)".into(),
            Source::Compiled(Why::Refused(code)) => format!("compiled (blob refused, {:#010x})", code as u32),
            Source::Failed => "refused by the host".into(),
            Source::PassedOver => "not made (blob on disk)".into(),
        }
    }

    /// The window's column: loaded, compiled, other.
    fn column(self) -> usize {
        match self {
            Source::Loaded { .. } => 0,
            Source::Compiled(_) => 1,
            _ => 2,
        }
    }
}

/// Who made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Maker {
    /// A title thread, in the wait named (`wait_for`: however long;
    /// `budget`: the frame's budget; `lasting`: past it).
    Title(&'static str),
    /// A worker, while a title thread waited.
    Worker,
}

/// What [`made`] says of one pipeline besides the probe.
pub(super) struct Made<'a> {
    pub(super) maker: Maker,
    pub(super) key: &'a str,
    pub(super) kind: &'static str,
    pub(super) quad_variant: bool,
    pub(super) took: Duration,
    pub(super) probe: Probe,
    /// Waits other threads began for it.
    pub(super) waits: u64,
    /// Draws skipped for it by the wait limit before it was made.
    pub(super) skipped: u64,
    pub(super) title_threads_waiting: u64,
    pub(super) shaders: &'a dyn std::fmt::Debug,
}

/// The makings since the last [`line`]: by title threads (count, µs,
/// longest µs, loaded, compiled, other), and by workers while a title
/// thread waited (count, µs).
struct Window([AtomicU64; 8]);

impl Window {
    const fn new() -> Window {
        Window([const { AtomicU64::new(0) }; 8])
    }

    fn add(&self, maker: Maker, took: Duration, source: Source) {
        let us = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
        match maker {
            Maker::Title(_) => {
                self.0[0].fetch_add(1, Relaxed);
                self.0[1].fetch_add(us, Relaxed);
                self.0[2].fetch_max(us, Relaxed);
                self.0[3 + source.column()].fetch_add(1, Relaxed);
            }
            Maker::Worker => {
                self.0[6].fetch_add(1, Relaxed);
                self.0[7].fetch_add(us, Relaxed);
            }
        }
    }

    fn take(&self) -> [u64; 8] {
        std::array::from_fn(|i| self.0[i].swap(0, Relaxed))
    }
}

static WINDOW: Window = Window::new();

fn ms(us: u64) -> String {
    format!("{:.1}", us as f64 / 1e3)
}

/// Whether the host driver had the pipeline's code in its own cache when
/// it was created from its blob: `yes`, `no` (it compiled), or `-` (not
/// created from a blob). Inferred from the load's time, as the run logs
/// showed it: cache hits took 0.02-0.04 ms per KB of blob (0.1-0.2 ms
/// under 32 KB), driver compiles about 0.75 ms per KB; a load over 0.1 ms
/// per KB (1 ms at least) counts as a compile.
fn cache_hit(p: &Probe) -> &'static str {
    match p.source {
        Source::Loaded { .. } => {
            let limit_us = (p.blob_bytes / 1024 * 100).max(1000);
            if p.load_us <= limit_us { "yes" } else { "no" }
        }
        _ => "-",
    }
}

/// Says one making, and counts it in the window.
pub(super) fn made(m: Made<'_>) {
    WINDOW.add(m.maker, m.took, m.probe.source);
    let p = m.probe;
    let took_us = u64::try_from(m.took.as_micros()).unwrap_or(u64::MAX);
    let other_us = took_us
        .saturating_sub(p.read_us + p.load_us + p.compile_us + p.translate_us + p.translate_wait_us);
    let (maker, how) = match m.maker {
        Maker::Title(how) => ("title thread", how),
        Maker::Worker => ("worker", "a title thread waited"),
    };
    tracing::info!(
        frame = crate::frame::current(),
        maker,
        how,
        key = m.key,
        kind = m.kind,
        quad_variant = m.quad_variant,
        source = %p.source.text(),
        total_ms = %ms(took_us),
        read_ms = %ms(p.read_us),
        load_ms = %ms(p.load_us),
        compile_ms = %ms(p.compile_us),
        translate_ms = %ms(p.translate_us),
        translate_wait_ms = %ms(p.translate_wait_us),
        other_ms = %ms(other_us),
        blob_kb = p.blob_bytes / 1024,
        cache_hit = cache_hit(&p),
        creations = p.creations,
        other_threads_waited = m.waits,
        draws_skipped = m.skipped,
        title_threads_waiting_now = m.title_threads_waiting,
        shaders = ?m.shaders,
        "pipeline made after start-up (LARP_PIPELINE_LOG)"
    );
}

/// The window's line, next to the frame line (every 5 s), if the log is on;
/// and with the wait limit on, the line of draws it skipped.
pub(crate) fn line() {
    if !on() {
        return;
    }
    tracing::info!("{}", window_text(WINDOW.take()));
    if let Some(limit) = super::make::wait_limit() {
        let kept: [u64; KEEPS] = std::array::from_fn(|i| KEPT[i].swap(0, Relaxed));
        tracing::info!("{}; {}", SKIPS.take().text(limit, SKIPPED_TOTAL.load(Relaxed)), kept_text(kept));
    }
}

/// Draws the never-skip rules kept from the wait limit since the last
/// line, by [`super::safewait::Keep::index`].
/// The reasons a draw is kept from the limit (`super::safewait::Keep::ALL`).
const KEEPS: usize = super::safewait::Keep::ALL.len();
static KEPT: [AtomicU64; KEEPS] = [const { AtomicU64::new(0) }; KEEPS];
/// Pipelines said by [`never_skipped`].
static KEPT_KEYS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// A draw with pipeline `key` was not skipped by the wait limit, for `why`
/// (`detail`: the shader that said so, if one did): counted, and said the
/// first time for that pipeline. If the log is on.
pub(super) fn never_skipped(key: &str, kind: &'static str, why: super::safewait::Keep, detail: Option<&str>) {
    if !on() {
        return;
    }
    KEPT[why.index()].fetch_add(1, Relaxed);
    let first = {
        let mut keys = KEPT_KEYS.lock().unwrap_or_else(|e| e.into_inner());
        let keys = keys.get_or_insert_with(HashSet::new);
        !keys.contains(key) && keys.insert(key.to_owned())
    };
    if first {
        tracing::info!(
            frame = crate::frame::current(),
            key,
            kind,
            reason = why.text(),
            shader = detail.unwrap_or("-"),
            "pipeline never skipped by the wait limit (LARP_PIPELINE_WAIT_MS; said once per pipeline)"
        );
    }
}

/// The skip line's count of draws kept from the limit, by reason.
fn kept_text(kept: [u64; KEEPS]) -> String {
    use super::safewait::Keep;
    let parts: Vec<String> = Keep::ALL.iter().map(|k| format!("{} {}", kept[k.index()], k.text())).collect();
    format!("kept from the limit: {} draws ({})", kept.iter().sum::<u64>(), parts.join(", "))
}

/// Draws skipped by the wait limit, and its waits, since the last line.
struct Skips {
    /// Per pipeline key: draws skipped, and its kind.
    by_key: Mutex<BTreeMap<String, (u64, &'static str)>>,
    /// Limited waits: begun, ended with the pipeline made, µs waited, and
    /// those that found the frame's limit already spent (no wait).
    waits: [AtomicU64; 4],
}

/// What [`Skips::take`] took.
struct SkipWindow {
    /// Most skipped first.
    by_key: Vec<(String, u64, &'static str)>,
    waits: [u64; 4],
}

impl Skips {
    const fn new() -> Skips {
        Skips { by_key: Mutex::new(BTreeMap::new()), waits: [const { AtomicU64::new(0) }; 4] }
    }

    fn skip(&self, key: &str, kind: &'static str) {
        let mut by_key = self.by_key.lock().unwrap_or_else(|e| e.into_inner());
        match by_key.get_mut(key) {
            Some(e) => e.0 += 1,
            None => {
                by_key.insert(key.to_owned(), (1, kind));
            }
        }
    }

    fn wait(&self, waited: bool, made: bool, took: Duration) {
        if waited {
            self.waits[0].fetch_add(1, Relaxed);
            self.waits[1].fetch_add(u64::from(made), Relaxed);
            self.waits[2].fetch_add(u64::try_from(took.as_micros()).unwrap_or(u64::MAX), Relaxed);
        } else {
            self.waits[3].fetch_add(1, Relaxed);
        }
    }

    fn take(&self) -> SkipWindow {
        let by_key = std::mem::take(&mut *self.by_key.lock().unwrap_or_else(|e| e.into_inner()));
        let mut by_key: Vec<_> = by_key.into_iter().map(|(k, (n, kind))| (k, n, kind)).collect();
        by_key.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        SkipWindow { by_key, waits: std::array::from_fn(|i| self.waits[i].swap(0, Relaxed)) }
    }
}

impl SkipWindow {
    /// Keys named in the line, most skipped first.
    const NAMED: usize = 8;

    fn text(&self, limit: Duration, total: u64) -> String {
        let draws: u64 = self.by_key.iter().map(|e| e.1).sum();
        let named: Vec<String> =
            self.by_key.iter().take(Self::NAMED).map(|(k, n, kind)| format!("{k} {kind} x{n}")).collect();
        let more = self.by_key.len().saturating_sub(Self::NAMED);
        format!(
            "draws skipped for the wait limit since the last line (LARP_PIPELINE_WAIT_MS={} ms): {} draws of {} \
             pipelines [{}{}]; limited waits: {} ({} got their pipeline in time, {} ms waited), {} found the frame's \
             limit spent; skipped since start: {}",
            limit.as_millis(),
            draws,
            self.by_key.len(),
            named.join(", "),
            if more > 0 { format!(", {more} more") } else { String::new() },
            self.waits[0],
            self.waits[1],
            ms(self.waits[2]),
            self.waits[3],
            total,
        )
    }
}

static SKIPS: Skips = Skips::new();
static SKIPPED_TOTAL: AtomicU64 = AtomicU64::new(0);

/// A draw with pipeline `key` was skipped: the wait limit ran out before it
/// was made. Counted if the log is on.
pub(super) fn skipped(key: &str, kind: &'static str) {
    if !on() {
        return;
    }
    SKIPPED_TOTAL.fetch_add(1, Relaxed);
    SKIPS.skip(key, kind);
}

/// A limited wait ended (`waited`: false if the frame's limit was spent
/// already), with its pipeline `made` or not, after `took`. Counted if the
/// log is on.
pub(super) fn budget_wait(waited: bool, made: bool, took: Duration) {
    if !on() {
        return;
    }
    SKIPS.wait(waited, made, took);
}

fn window_text(w: [u64; 8]) -> String {
    format!(
        "pipelines made on title threads since the last line (LARP_PIPELINE_LOG): {} in {} ms, longest {} ms ({} \
         loaded from blobs, {} compiled, {} other); made by workers while a title thread waited: {} in {} ms",
        w[0],
        ms(w[1]),
        ms(w[2]),
        w[3],
        w[4],
        w[5],
        w[6],
        ms(w[7]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_values() {
        assert!(!env_on(None));
        assert!(!env_on(Some("")));
        assert!(!env_on(Some("0")));
        assert!(!env_on(Some(" off ")));
        assert!(!env_on(Some("FALSE")));
        assert!(env_on(Some("1")));
        assert!(env_on(Some("yes")));
    }

    #[test]
    fn cache_hit_is_inferred_from_load_time_per_kb() {
        let loaded = |kb: u64, load_ms: f64| Probe {
            source: Source::Loaded { from_memory: false },
            blob_bytes: kb * 1024,
            load_us: (load_ms * 1000.0) as u64,
            ..Probe::default()
        };
        // Hits seen in the run logs: 0.02-0.04 ms per KB, 0.1-0.2 ms small.
        assert_eq!(cache_hit(&loaded(16, 0.2)), "yes");
        assert_eq!(cache_hit(&loaded(600, 24.0)), "yes");
        // Compiles: about 0.75 ms per KB (207 KB in 157 ms, 404 KB in 855).
        assert_eq!(cache_hit(&loaded(207, 157.0)), "no");
        assert_eq!(cache_hit(&loaded(404, 855.0)), "no");
        // A small blob is a hit up to 1 ms.
        assert_eq!(cache_hit(&loaded(4, 0.9)), "yes");
        assert_eq!(cache_hit(&loaded(4, 1.5)), "no");
        // Not created from a blob.
        let compiled = Probe { source: Source::Compiled(Why::NoBlob), compile_us: 90_000, ..Probe::default() };
        assert_eq!(cache_hit(&compiled), "-");
        assert_eq!(cache_hit(&Probe::default()), "-");
    }

    #[test]
    fn probe_notes_only_between_begin_and_end() {
        note(|p| p.read_us = 5);
        translation(true, 9_000);
        assert_eq!(end(), Probe::default());
        begin();
        note(|p| {
            p.read_us += 120;
            p.source = Source::Loaded { from_memory: false };
        });
        translation(true, 2_000_000);
        translation(false, 1_000_000);
        let p = end();
        assert_eq!(p.read_us, 120);
        assert_eq!(p.translate_us, 2_000);
        assert_eq!(p.translate_wait_us, 1_000);
        assert_eq!(p.source, Source::Loaded { from_memory: false });
        note(|p| p.read_us = 5);
        assert_eq!(end(), Probe::default());
    }

    #[test]
    fn window_counts_and_resets() {
        let w = Window::new();
        w.add(Maker::Title("wait_for"), Duration::from_millis(1101), Source::Loaded { from_memory: false });
        w.add(Maker::Title("budget"), Duration::from_millis(20), Source::Compiled(Why::NoBlob));
        w.add(Maker::Title("budget"), Duration::from_millis(3), Source::None);
        w.add(Maker::Worker, Duration::from_millis(40), Source::Compiled(Why::Damaged));
        let taken = w.take();
        assert_eq!(taken, [3, 1_124_000, 1_101_000, 1, 1, 1, 1, 40_000]);
        assert_eq!(w.take(), [0; 8]);
        let text = window_text(taken);
        assert!(text.contains(": 3 in 1124.0 ms, longest 1101.0 ms (1 loaded from blobs, 1 compiled, 1 other)"), "{text}");
        assert!(text.ends_with("waited: 1 in 40.0 ms"), "{text}");
    }

    #[test]
    fn skips_count_per_key_and_reset() {
        let s = Skips::new();
        for _ in 0..3 {
            s.skip("aaaa", "graphics");
        }
        s.skip("bbbb", "mesh");
        s.wait(true, true, Duration::from_micros(1500));
        s.wait(true, false, Duration::from_millis(4));
        s.wait(false, false, Duration::ZERO);
        let w = s.take();
        assert_eq!(w.by_key, vec![("aaaa".to_owned(), 3, "graphics"), ("bbbb".to_owned(), 1, "mesh")]);
        assert_eq!(w.waits, [2, 1, 5_500, 1]);
        let text = w.text(Duration::from_millis(8), 11);
        assert!(text.contains("(LARP_PIPELINE_WAIT_MS=8 ms): 4 draws of 2 pipelines [aaaa graphics x3, bbbb mesh x1]"), "{text}");
        assert!(text.contains("limited waits: 2 (1 got their pipeline in time, 5.5 ms waited), 1 found"), "{text}");
        assert!(text.ends_with("skipped since start: 11"), "{text}");
        let empty = s.take();
        assert!(empty.by_key.is_empty());
        assert_eq!(empty.waits, [0; 4]);
        assert!(empty.text(Duration::from_millis(4), 11).contains(": 0 draws of 0 pipelines []"));
    }

    #[test]
    fn skip_line_names_the_most_skipped() {
        let s = Skips::new();
        for i in 0..10u64 {
            for _ in 0..=i {
                s.skip(&format!("k{i:02}"), "graphics");
            }
        }
        let text = s.take().text(Duration::from_millis(4), 55);
        assert!(text.contains("[k09 graphics x10, k08 graphics x9,"), "{text}");
        assert!(text.contains("k02 graphics x3, 2 more]"), "{text}");
    }

    #[test]
    fn kept_line_counts_by_reason() {
        let text = kept_text([1, 0, 2, 30, 4, 5, 6, 7]);
        assert_eq!(
            text,
            "kept from the limit: 55 draws (1 named one-time pass, 0 listed shader hash, 2 pixel shader writes a UAV, \
             30 burst of pipelines not made, 4 after the world's start, 5 after a load, 6 after frames with few \
             pipelines, 7 skipped once already)"
        );
    }

    #[test]
    fn source_texts() {
        assert_eq!(Source::Compiled(Why::Refused(0x887A0006_u32 as i32)).text(), "compiled (blob refused, 0x887a0006)");
        assert_eq!(Source::Loaded { from_memory: true }.text(), "blob loaded (from the writer's queue)");
        assert_eq!(Source::Compiled(Why::Damaged).column(), 1);
        assert_eq!(Source::Failed.column(), 2);
    }
}
