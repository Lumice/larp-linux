//! One log line per long frame (`LARP_HITCH_LOG_MS`, 100 by default; 0
//! turns it off): a frame whose time from the title's present before to
//! its present (each taken where the present call returned) is at least
//! that long is said with where the layer's time of that frame went, the
//! title's threads added up:
//!
//! - waits of draws and dispatches for pipelines being made (and makings
//!   on the waiting thread), `pipeline::make::ready`;
//! - the title's `ExecuteCommandLists` calls (their submission preparation
//!   included) and its queues' signals and waits;
//! - waits to take the host's submission lock, with the part of them that
//!   began while the holder was settling flights for the 5 s sweep
//!   (`crate::host`, `LARP_SWEEP_SETTLE_MS`) or for another reason;
//! - the sweep's settles themselves (on whichever thread made them);
//! - waits to take the queues' release lock (`crate::queue::release_held`);
//! - the present call;
//! - CPU read-backs of loaded texture levels (`Host::read_now`);
//! - the title's waits for frame events (its own pacing).
//!
//! The 5 s lines say the frames' spread ("times between presents"); this
//! says the long ones one by one. The run logs had freezes of 100-999 ms
//! that no line explained: the stall report starts at a second without a
//! frame.
//!
//! What it adds per call is one or two relaxed atomic adds, and a clock
//! read where a wait or call is timed; nothing is allocated unless a line
//! is said.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What a frame's time is summed by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Part {
    /// Draws and dispatches waiting for their pipeline.
    PipelineWait = 0,
    /// The title's `ExecuteCommandLists`.
    Execute,
    /// The title's queue `Signal` and `Wait` calls.
    QueueCalls,
    /// Waits to take the submission lock (all of them).
    LockWait,
    /// Of [`Part::LockWait`], the waits that began while the holder
    /// settled flights for the sweep.
    LockWaitSweep,
    /// Of [`Part::LockWait`], the waits that began while the holder
    /// settled flights for another reason.
    LockWaitSettle,
    /// The sweep's settles of every flight (`crate::host`).
    SweepSettle,
    /// Waits to take the queues' release lock (`crate::queue`).
    ReleaseWait,
    /// The title's present call.
    Present,
    /// CPU read-backs of texture levels.
    Readback,
    /// The title's waits for frame events (its pacing).
    FrameEvent,
}

const PARTS: usize = 11;

/// Since the last present: per [`Part`], microseconds and how many.
static SUMS: [[AtomicU64; 2]; PARTS] = [const { [const { AtomicU64::new(0) }; 2] }; PARTS];

/// What the submission lock's holder does now ([`Holder`]).
static HOLDER: AtomicU8 = AtomicU8::new(0);

/// What the thread that holds the submission lock is doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Holder {
    /// Preparing a submission (or nothing noted).
    Preparing = 0,
    /// Settling every flight for the sweep.
    Sweep = 1,
    /// Settling flights for another reason.
    Settle = 2,
}

/// The threshold in microseconds (`LARP_HITCH_LOG_MS`; 0: off).
fn threshold_us() -> u64 {
    static US: OnceLock<u64> = OnceLock::new();
    *US.get_or_init(|| {
        let ms = parse_ms(std::env::var("LARP_HITCH_LOG_MS").ok().as_deref());
        if ms > 0 {
            tracing::info!(
                ms,
                "hitches: each frame this long or longer between presents is said with where the layer's time went \
                 (LARP_HITCH_LOG_MS; 0 turns it off)"
            );
        }
        ms * 1000
    })
}

/// `LARP_HITCH_LOG_MS`'s value: unset, empty or not a number, 100.
fn parse_ms(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(100).min(60_000)
}

/// Whether the lines are on.
#[inline]
pub(crate) fn on() -> bool {
    threshold_us() != 0
}

/// Adds `us` to `part`.
#[inline]
pub(crate) fn add_us(part: Part, us: u64) {
    if !on() {
        return;
    }
    let sum = &SUMS[part as usize];
    sum[0].fetch_add(us, Relaxed);
    sum[1].fetch_add(1, Relaxed);
}

/// Adds the time since `since` to `part`.
#[inline]
pub(crate) fn add_since(part: Part, since: Instant) {
    if on() {
        add_us(part, since.elapsed().as_micros() as u64);
    }
}

/// A clock reading if the lines are on: what [`add_since`] takes.
#[inline]
pub(crate) fn clock() -> Option<Instant> {
    on().then(Instant::now)
}

/// The submission lock's holder now does `what`; what it did before.
#[inline]
pub(crate) fn hold(what: Holder) -> Holder {
    match HOLDER.swap(what as u8, Relaxed) {
        1 => Holder::Sweep,
        2 => Holder::Settle,
        _ => Holder::Preparing,
    }
}

/// What the submission lock's holder does now.
#[inline]
pub(crate) fn holder() -> Holder {
    match HOLDER.load(Relaxed) {
        1 => Holder::Sweep,
        2 => Holder::Settle,
        _ => Holder::Preparing,
    }
}

/// A wait to take the submission lock took `waited`; when it began the
/// holder was doing `holder`.
pub(crate) fn lock_waited(holder: Holder, waited: Duration) {
    if !on() {
        return;
    }
    let us = waited.as_micros() as u64;
    add_us(Part::LockWait, us);
    match holder {
        Holder::Sweep => add_us(Part::LockWaitSweep, us),
        Holder::Settle => add_us(Part::LockWaitSettle, us),
        Holder::Preparing => {}
    }
}

/// When the title's last present call returned, in nanoseconds since the
/// first reading here (0: none yet), and the presents so far.
static LAST: AtomicU64 = AtomicU64::new(0);
static PRESENTS: AtomicU64 = AtomicU64::new(0);

fn now_ns() -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    // Never 0: 0 is "none yet".
    FIRST.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

/// The title's present call returned after `call_us`: the frame since the
/// one before is said if it was long. The sums start again for the next.
pub(crate) fn presented(call_us: u64) {
    if !on() {
        return;
    }
    add_us(Part::Present, call_us);
    let now = now_ns();
    let before = LAST.swap(now, Relaxed);
    let present = PRESENTS.fetch_add(1, Relaxed) + 1;
    let mut sums = [[0u64; 2]; PARTS];
    for (to, from) in sums.iter_mut().zip(&SUMS) {
        *to = [from[0].swap(0, Relaxed), from[1].swap(0, Relaxed)];
    }
    crate::perf1::hitch_frame(&sums);
    if before == 0 {
        return;
    }
    let total_us = now.saturating_sub(before) / 1000;
    if total_us < threshold_us() {
        return;
    }
    tracing::info!("{}", text(crate::frame::current(), present, total_us, &sums));
}

fn ms(us: u64) -> f64 {
    us as f64 / 1000.0
}

/// The line of a long frame: `frame` (the frame count), `present` (the
/// title's presents so far), its time between presents in microseconds,
/// and the sums ([`SUMS`]' order).
fn text(frame: u64, present: u64, total_us: u64, sums: &[[u64; 2]; PARTS]) -> String {
    let at = |p: Part| sums[p as usize];
    let part = |p: Part| {
        let [us, n] = at(p);
        format!("{:.1} ms ({n})", ms(us))
    };
    format!(
        "hitch: frame={frame} present={present} total_ms={:.1} (LARP_HITCH_LOG_MS; title threads added up): \
         pipeline_wait={}, execute={}, queue_calls={}, lock_wait={} [behind the sweep's settle {:.1} ms, behind other \
         settles {:.1} ms], sweep_settle={}, release_wait={}, present={}, readback={}, frame_event_wait={}",
        ms(total_us),
        part(Part::PipelineWait),
        part(Part::Execute),
        part(Part::QueueCalls),
        part(Part::LockWait),
        ms(at(Part::LockWaitSweep)[0]),
        ms(at(Part::LockWaitSettle)[0]),
        part(Part::SweepSettle),
        part(Part::ReleaseWait),
        part(Part::Present),
        part(Part::Readback),
        part(Part::FrameEvent),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_defaults_to_100_ms_and_0_turns_it_off() {
        assert_eq!(parse_ms(None), 100);
        assert_eq!(parse_ms(Some("")), 100);
        assert_eq!(parse_ms(Some("x")), 100);
        assert_eq!(parse_ms(Some(" 250 ")), 250);
        assert_eq!(parse_ms(Some("0")), 0);
        assert_eq!(parse_ms(Some("999999")), 60_000);
    }

    #[test]
    fn hitch_line_names_every_part() {
        let mut sums = [[0u64; 2]; PARTS];
        sums[Part::PipelineWait as usize] = [12_345, 3];
        sums[Part::Execute as usize] = [40_000, 7];
        sums[Part::LockWait as usize] = [30_000, 2];
        sums[Part::LockWaitSweep as usize] = [25_000, 1];
        sums[Part::SweepSettle as usize] = [24_900, 1];
        sums[Part::Present as usize] = [1_500, 1];
        sums[Part::Readback as usize] = [16_000, 1];
        let line = text(4242, 4100, 183_400, &sums);
        assert!(line.starts_with("hitch: frame=4242 present=4100 total_ms=183.4 "), "{line}");
        for part in [
            "pipeline_wait=12.3 ms (3)",
            "execute=40.0 ms (7)",
            "queue_calls=0.0 ms (0)",
            "lock_wait=30.0 ms (2) [behind the sweep's settle 25.0 ms, behind other settles 0.0 ms]",
            "sweep_settle=24.9 ms (1)",
            "release_wait=0.0 ms (0)",
            "present=1.5 ms (1)",
            "readback=16.0 ms (1)",
            "frame_event_wait=0.0 ms (0)",
        ] {
            assert!(line.contains(part), "{part} not in {line}");
        }
    }

    #[test]
    fn holder_is_swapped_and_read_back() {
        let before = hold(Holder::Sweep);
        assert_eq!(holder(), Holder::Sweep);
        assert_eq!(hold(Holder::Settle), Holder::Sweep);
        assert_eq!(hold(before), Holder::Settle);
    }
}
