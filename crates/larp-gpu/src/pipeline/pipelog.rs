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
//! Off, what it adds is a thread-local read where a pipeline is made from a
//! blob or compiled and where a shader is translated, and a cached flag's
//! read where a title thread or a worker makes one: nothing per draw.

use std::cell::Cell;
use std::sync::OnceLock;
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

thread_local! {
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
        creations = p.creations,
        other_threads_waited = m.waits,
        title_threads_waiting_now = m.title_threads_waiting,
        shaders = ?m.shaders,
        "pipeline made after start-up (LARP_PIPELINE_LOG)"
    );
}

/// The window's line, next to the frame line (every 5 s), if the log is on.
pub(crate) fn line() {
    if !on() {
        return;
    }
    tracing::info!("{}", window_text(WINDOW.take()));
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
    fn source_texts() {
        assert_eq!(Source::Compiled(Why::Refused(0x887A0006_u32 as i32)).text(), "compiled (blob refused, 0x887a0006)");
        assert_eq!(Source::Loaded { from_memory: true }.text(), "blob loaded (from the writer's queue)");
        assert_eq!(Source::Compiled(Why::Damaged).column(), 1);
        assert_eq!(Source::Failed.column(), 2);
    }
}
