//! The first frame-rate work on v1.2.0 (`perf1`): counters said at INFO in
//! every build, every 5 s with the frame line, and the switches of its
//! fixes, each off by default so that one session can compare.
//!
//! Counters (`LARP_PERF1_COUNTERS`, on unless `0`):
//!
//! - the title's calls into the layer, per frame: `ExecuteCommandLists`
//!   (total, calls, longest), its waits for frame events (and how long
//!   they slept), its queue `Signal`/`Wait` calls and its present
//!   (`crate::framewaits` times them);
//! - the long-frame sums of `crate::hitch` (submission-lock waits, sweep
//!   settles, release waits, read-backs, pipeline waits), added up per
//!   window;
//! - the wall time of the submit path by stage (`crate::submitzones`'s
//!   places), on whichever threads ran it;
//! - the card's clock of `crate::host` (idle, behind us, the submitter
//!   standing, a host queue held behind the other), the copy queue's runs
//!   and waits, and the presents in flight;
//! - CPU time per thread group from the system's thread times: threads that
//!   submit, threads that record lists, the pipeline workers, and the
//!   process.
//!
//! Each counter is a relaxed atomic add, or a clock read where a call is
//! timed; threads are found by their id in a fixed table (no thread-local
//! storage, which on windows-gnu takes std's process-wide guard).
//!
//! Switches (off unless `1`):
//! - `LARP_PERF1_FEED_GRAPHICS`: the fed heap's and buffer objects' copies
//!   ahead of a graphics-queue submission go on the graphics queue itself,
//!   in one small list, in place of the copy queue and the cross-queue wait
//!   for it (`crate::host`, `small_and_heap_send`). Up to
//!   `LARP_PERF1_FEED_GRAPHICS_MAX_KB` (8192) of copies a submission; more
//!   go to the copy queue as before.
//! - `LARP_PERF1_SUBMIT`: the set of buffer objects sent once a submission
//!   in `Host::submit` uses the fast hasher, not std's. (Its hashed grouping
//!   of the declared and closed ranges was dropped with upstream v1.2.3:
//!   #1447 groups the declared ranges by a fast map itself, once a
//!   submission.)

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// A switch's value: `on`/`1`/`true`/`yes` turn it on, `off`/`0`/`false`/
/// `no` off (trimmed, any case); unset or anything else leaves `default`.
pub(crate) fn parse_switch(value: Option<&str>, default: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if matches!(v.as_str(), "1" | "on" | "true" | "yes") => true,
        Some(v) if matches!(v.as_str(), "0" | "off" | "false" | "no") => false,
        _ => default,
    }
}

fn switch(cell: &OnceLock<bool>, var: &str, default: bool, what: &str) -> bool {
    *cell.get_or_init(|| {
        let on = parse_switch(std::env::var(var).ok().as_deref(), default);
        tracing::info!("perf1: {what} ({var}={})", if on { "on" } else { "off" });
        on
    })
}

/// Whether the counters are kept and said (`LARP_PERF1_COUNTERS`, on).
#[inline]
pub(crate) fn counters() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    switch(&ON, "LARP_PERF1_COUNTERS", true, "counters every 5 s at INFO")
}

/// `LARP_PERF1_FEED_GRAPHICS` (off).
#[inline]
pub(crate) fn feed_graphics() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    switch(
        &ON,
        "LARP_PERF1_FEED_GRAPHICS",
        false,
        "the fed heap's and objects' copies on the graphics queue, not the copy queue",
    )
}

/// `LARP_PERF1_FEED_GRAPHICS` as set (`None`: unset or not a switch value);
/// a unified memory host feeds the graphics queue by default when unset.
pub(crate) fn feed_graphics_asked() -> Option<bool> {
    static ASKED: OnceLock<Option<bool>> = OnceLock::new();
    *ASKED.get_or_init(|| asked_switch(std::env::var("LARP_PERF1_FEED_GRAPHICS").ok().as_deref()))
}

/// A switch's value as set: `Some(on)` for `1`/`on`/`true`/`yes` or
/// `0`/`off`/`false`/`no`, else `None`.
pub(crate) fn asked_switch(value: Option<&str>) -> Option<bool> {
    let v = value?;
    let on = parse_switch(Some(v), true);
    (on == parse_switch(Some(v), false)).then_some(on)
}

/// The most bytes of copies a submission puts on the graphics queue
/// (`LARP_PERF1_FEED_GRAPHICS_MAX_KB`, 8192).
pub(crate) fn feed_graphics_max() -> u64 {
    static KB: OnceLock<u64> = OnceLock::new();
    *KB.get_or_init(|| {
        std::env::var("LARP_PERF1_FEED_GRAPHICS_MAX_KB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(8192)
    }) << 10
}

/// `LARP_PERF1_SUBMIT` (off).
#[inline]
pub(crate) fn submit() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    switch(&ON, "LARP_PERF1_SUBMIT", false, "the sent-objects set of Host::submit with the fast hasher")
}

// ---- the clock ----

fn now_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

// ---- the threads ----

/// Thread groups (bits).
pub(crate) const SUBMITS: u8 = 1;
pub(crate) const RECORDS: u8 = 2;
pub(crate) const PIPELINES: u8 = 4;

const SLOTS: usize = 128;

/// Thread ids by slot (0: free). Slots are taken in order and never given
/// back, so a thread's slot lies before the first free one.
static TIDS: [AtomicU32; SLOTS] = [const { AtomicU32::new(0) }; SLOTS];

/// What a slot's thread does now, on a cache line of its own.
#[repr(align(64))]
struct Slot {
    groups: AtomicU8,
    /// The submit path's place it is in (`crate::submitzones::Place` as a
    /// number; [`NONE`]: none), and since when ([`now_ns`]).
    place: AtomicU8,
    since: AtomicU64,
    /// Its handle (0: none), and its CPU time at the last line (100 ns).
    handle: AtomicUsize,
    last: AtomicU64,
}

static STATE: [Slot; SLOTS] = [const {
    Slot {
        groups: AtomicU8::new(0),
        place: AtomicU8::new(NONE),
        since: AtomicU64::new(0),
        handle: AtomicUsize::new(0),
        last: AtomicU64::new(0),
    }
}; SLOTS];

/// No place.
pub(crate) const NONE: u8 = u8::MAX;

/// Threads that found the table full.
static FULL: AtomicU64 = AtomicU64::new(0);

fn current_tid() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// The slot of thread `tid`, taken if it has none.
fn slot_of(tid: u32) -> Option<&'static Slot> {
    for (i, at) in TIDS.iter().enumerate() {
        match at.load(Relaxed) {
            t if t == tid => return Some(&STATE[i]),
            0 => match at.compare_exchange(0, tid, Relaxed, Relaxed) {
                Ok(_) => return Some(&STATE[i]),
                Err(t) if t == tid => return Some(&STATE[i]),
                Err(_) => continue,
            },
            _ => continue,
        }
    }
    FULL.fetch_add(1, Relaxed);
    None
}

/// This thread does what `group` names: its CPU time counts there.
#[inline]
pub(crate) fn thread_is(group: u8) {
    if !counters() {
        return;
    }
    let Some(slot) = slot_of(current_tid()) else { return };
    if slot.groups.load(Relaxed) & group != 0 {
        return;
    }
    slot.groups.fetch_or(group, Relaxed);
    if slot.handle.load(Relaxed) == 0 {
        use windows_sys::Win32::System::Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
        // SAFETY: our own thread's id.
        let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, current_tid()) } as usize;
        if handle != 0 && slot.handle.compare_exchange(0, handle, Relaxed, Relaxed).is_err() {
            // SAFETY: the handle just opened.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle as _) };
        }
    }
}

// ---- the submit path's stages ----

/// Places of `crate::submitzones` at most.
pub(crate) const PLACES: usize = 32;

/// Nanoseconds in each place since the last line, threads added up.
static IN_PLACE: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];

fn charge(slot: &Slot, now: u64) {
    let place = slot.place.load(Relaxed);
    if (place as usize) < PLACES {
        IN_PLACE[place as usize].fetch_add(now.saturating_sub(slot.since.load(Relaxed)), Relaxed);
    }
}

/// This thread goes on to `place` (the stage before ends).
#[inline]
pub(crate) fn stage_to(place: u8) {
    if !counters() {
        return;
    }
    let Some(slot) = slot_of(current_tid()) else { return };
    let now = now_ns();
    charge(slot, now);
    slot.place.store(place, Relaxed);
    slot.since.store(now, Relaxed);
}

/// This thread enters `place` inside what it was in: the place it was in,
/// for [`stage_out`].
#[inline]
pub(crate) fn stage_in(place: u8) -> u8 {
    if !counters() {
        return NONE;
    }
    let Some(slot) = slot_of(current_tid()) else { return NONE };
    let now = now_ns();
    charge(slot, now);
    let outer = slot.place.swap(place, Relaxed);
    slot.since.store(now, Relaxed);
    outer
}

/// This thread leaves the place [`stage_in`] entered, back to `outer`.
#[inline]
pub(crate) fn stage_out(outer: u8) {
    if !counters() {
        return;
    }
    let Some(slot) = slot_of(current_tid()) else { return };
    let now = now_ns();
    charge(slot, now);
    slot.place.store(outer, Relaxed);
    slot.since.store(now, Relaxed);
}

// ---- sums of the window ----

/// The title's calls: per call of `crate::framewaits::Call`, the calls, the
/// microseconds, the longest.
const CALLS: usize = 6;
static CALL: [[AtomicU64; 3]; CALLS] = [const { [const { AtomicU64::new(0) }; 3] }; CALLS];
/// Waits for a frame event that slept, and their microseconds.
static SLEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A call of the title's (`what`, `crate::framewaits::Call` as a number)
/// took `us`.
#[inline]
pub(crate) fn call(what: usize, us: u64) {
    if what >= CALLS || !counters() {
        return;
    }
    let sum = &CALL[what];
    sum[0].fetch_add(1, Relaxed);
    sum[1].fetch_add(us, Relaxed);
    sum[2].fetch_max(us, Relaxed);
}

/// A wait for a frame event slept `us`.
#[inline]
pub(crate) fn slept(us: u64) {
    if us > 0 && counters() {
        SLEPT[0].fetch_add(1, Relaxed);
        SLEPT[1].fetch_add(us, Relaxed);
    }
}

/// `crate::hitch`'s parts (microseconds, counts) summed over the window.
pub(crate) const HITCH_PARTS: usize = 11;
static HITCH: [[AtomicU64; 2]; HITCH_PARTS] = [const { [const { AtomicU64::new(0) }; 2] }; HITCH_PARTS];

/// A frame's `crate::hitch` sums.
pub(crate) fn hitch_frame(sums: &[[u64; 2]; HITCH_PARTS]) {
    if !counters() {
        return;
    }
    for (to, from) in HITCH.iter().zip(sums) {
        if from[1] > 0 {
            to[0].fetch_add(from[0], Relaxed);
            to[1].fetch_add(from[1], Relaxed);
        }
    }
}

/// Submissions' preparing and waiting for the card (microseconds).
static SUBMISSION: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub(crate) fn submission(preparing_us: u64, card_us: u64) {
    SUBMISSION[0].fetch_add(preparing_us, Relaxed);
    SUBMISSION[1].fetch_add(card_us, Relaxed);
}

/// The card's clock (`crate::host`'s `CARD_CLOCK_US`), microseconds.
static CARD_CLOCK: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static CARD_CLOCK_SEEN: AtomicU64 = AtomicU64::new(0);

pub(crate) fn card_clock(us: &[u64; 6], watched: bool) {
    if !watched {
        return;
    }
    CARD_CLOCK_SEEN.fetch_add(1, Relaxed);
    for (to, &v) in CARD_CLOCK.iter().zip(us) {
        to.fetch_add(v, Relaxed);
    }
}

/// The copy queue: copies of every class and their bytes, of the fed heap
/// and their bytes, lists, signals, submissions put behind it, and of them
/// those with a wait on the card.
static COPY_QUEUE: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

pub(crate) fn copy_queue(all: [u64; 2], heap: [u64; 2], lists: u64, signals: u64, waits: [u64; 2]) {
    for (i, v) in [all[0], all[1], heap[0], heap[1], lists, signals, waits[0], waits[1]].into_iter().enumerate() {
        COPY_QUEUE[i].fetch_add(v, Relaxed);
    }
}

/// Copies put on the graphics queue in place of the copy queue
/// (`LARP_PERF1_FEED_GRAPHICS`): copies, bytes, lists; and submissions
/// that fell back to the copy queue (over the size, no enhanced barriers).
static ON_GRAPHICS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(crate) fn on_graphics(copies: u64, bytes: u64) {
    ON_GRAPHICS[0].fetch_add(copies, Relaxed);
    ON_GRAPHICS[1].fetch_add(bytes, Relaxed);
    ON_GRAPHICS[2].fetch_add(1, Relaxed);
}

pub(crate) fn graphics_fell_back() {
    ON_GRAPHICS[3].fetch_add(1, Relaxed);
}

/// Presents in flight: presents, earlier ones in the air summed and the
/// most, the present call's microseconds summed and the longest, landings,
/// their microseconds summed and the longest.
static PRESENTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

pub(crate) fn presents(n: u64, air: (u64, u64), call: (u64, u64), land: (u64, u64, u64)) {
    let p = &PRESENTS;
    p[0].fetch_add(n, Relaxed);
    p[1].fetch_add(air.0, Relaxed);
    p[2].fetch_max(air.1, Relaxed);
    p[3].fetch_add(call.0, Relaxed);
    p[4].fetch_max(call.1, Relaxed);
    p[5].fetch_add(land.0, Relaxed);
    p[6].fetch_add(land.1, Relaxed);
    p[7].fetch_max(land.2, Relaxed);
}

// ---- the lines ----

/// The process's and each slot thread's CPU time, in 100 ns, at the last
/// line.
static PROCESS_LAST: AtomicU64 = AtomicU64::new(0);
static LINE_AT: AtomicU64 = AtomicU64::new(0);

fn filetime(f: &windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
}

/// Kernel plus user time of a thread or the process (100 ns); `None` if the
/// system says nothing.
fn cpu_of(handle: usize, process: bool) -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut c, mut e, mut k, mut u) = (zero, zero, zero, zero);
    // SAFETY: a handle of ours (or the process's pseudo-handle) and four
    // FILETIMEs.
    let ok = unsafe {
        if process {
            windows_sys::Win32::System::Threading::GetProcessTimes(handle as _, &mut c, &mut e, &mut k, &mut u)
        } else {
            windows_sys::Win32::System::Threading::GetThreadTimes(handle as _, &mut c, &mut e, &mut k, &mut u)
        }
    };
    (ok != 0).then(|| filetime(&k) + filetime(&u))
}

/// Per group (submitting, recording only, pipeline workers): threads that
/// ran, their CPU time and the busiest one's, in 100 ns.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Group {
    pub(crate) threads: u32,
    pub(crate) cpu: u64,
    pub(crate) busiest: u64,
}

/// The group a thread's CPU time counts in: submitting first, then
/// recording, then pipeline workers.
pub(crate) fn group_of(groups: u8) -> Option<usize> {
    if groups & SUBMITS != 0 {
        Some(0)
    } else if groups & RECORDS != 0 {
        Some(1)
    } else if groups & PIPELINES != 0 {
        Some(2)
    } else {
        None
    }
}

/// Adds a thread's `delta` of CPU time to its group in `out`.
pub(crate) fn add_to(out: &mut [Group; 3], groups: u8, delta: u64) {
    if let Some(g) = group_of(groups)
        && delta > 0
    {
        let g = &mut out[g];
        g.threads += 1;
        g.cpu += delta;
        g.busiest = g.busiest.max(delta);
    }
}

fn thread_times() -> ([Group; 3], u64) {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetExitCodeThread};
    let mut out = [Group::default(); 3];
    for (i, tid) in TIDS.iter().enumerate() {
        if tid.load(Relaxed) == 0 {
            break;
        }
        let slot = &STATE[i];
        let handle = slot.handle.load(Relaxed);
        if handle == 0 {
            continue;
        }
        if let Some(now) = cpu_of(handle, false) {
            let delta = now.saturating_sub(slot.last.swap(now, Relaxed));
            add_to(&mut out, slot.groups.load(Relaxed), delta);
        }
        let mut code = 0u32;
        // SAFETY: our handle; a plain query.
        if unsafe { GetExitCodeThread(handle as _, &mut code) } != 0 && code != 259 {
            // The thread has ended: its id may come back for another.
            if slot.handle.compare_exchange(handle, 0, Relaxed, Relaxed).is_ok() {
                // SAFETY: the handle taken out of the slot.
                unsafe { windows_sys::Win32::Foundation::CloseHandle(handle as _) };
            }
            slot.groups.store(0, Relaxed);
            slot.last.store(0, Relaxed);
        }
    }
    // SAFETY: the pseudo-handle of this process.
    let process = cpu_of(unsafe { GetCurrentProcess() } as usize, true).unwrap_or(0);
    (out, process.saturating_sub(PROCESS_LAST.swap(process, Relaxed)))
}

fn take<const N: usize>(a: &[AtomicU64; N]) -> [u64; N] {
    std::array::from_fn(|i| a[i].swap(0, Relaxed))
}

/// The window's lines, `frames` being its frames. Called every 5 s with the
/// frame line.
pub(crate) fn line(frames: f64) {
    if !counters() || frames <= 0.0 {
        return;
    }
    let now = now_ns();
    let last = LINE_AT.swap(now, Relaxed);
    let secs = if last == 0 { 0.0 } else { (now - last) as f64 / 1e9 };
    let ms = |us: u64| us as f64 / 1e3 / frames;
    let n = |v: u64| v as f64 / frames;

    // The title's calls.
    let calls: [[u64; 3]; CALLS] = std::array::from_fn(|i| take(&CALL[i]));
    let slept = take(&SLEPT);
    let hitch: [[u64; 2]; HITCH_PARTS] = std::array::from_fn(|i| take(&HITCH[i]));
    let [prep, card] = take(&SUBMISSION);
    let h = |i: usize| ms(hitch[i][0]);
    // (crate::framewaits::Call: Execute, Signal, Wait, Present, EventPoll, EventWait;
    // crate::hitch::Part: PipelineWait, Execute, QueueCalls, LockWait, LockWaitSweep,
    // LockWaitSettle, SweepSettle, ReleaseWait, Present, Readback, FrameEvent.)
    tracing::info!(
        "perf1 title: {frames:.0} frames in {secs:.1} s, per frame: ExecuteCommandLists {:.2} ms in {:.1} calls (longest \
         {:.1} ms), of it preparing {:.2} ms and waiting for the card {:.2} ms; submission-lock waits {:.2} ms (behind the \
         sweep {:.2}, behind settles {:.2}); sweep settles {:.2} ms; release waits {:.2} ms; read-backs {:.2} ms; queue \
         Signal/Wait {:.2} ms in {:.1} calls; present {:.2} ms (longest {:.1}); frame events {:.2} ms in {:.1} polls and \
         {:.1} blocking waits ({:.2} ms asleep in {:.1}); draws waiting for pipelines {:.2} ms",
        ms(calls[0][1]),
        n(calls[0][0]),
        calls[0][2] as f64 / 1e3,
        ms(prep),
        ms(card),
        h(3),
        h(4),
        h(5),
        h(6),
        h(7),
        h(9),
        ms(calls[1][1] + calls[2][1]),
        n(calls[1][0] + calls[2][0]),
        ms(calls[3][1]),
        calls[3][2] as f64 / 1e3,
        ms(calls[4][1] + calls[5][1]),
        n(calls[4][0]),
        n(calls[5][0]),
        ms(slept[1]),
        n(slept[0]),
        h(0),
    );

    // The submit path by stage.
    let places = take(&IN_PLACE);
    let names = &crate::submitzones::NAMES;
    let mut by: Vec<(usize, u64)> = places.iter().copied().enumerate().filter(|&(_, ns)| ns > 0).collect();
    by.sort_by_key(|&(_, ns)| std::cmp::Reverse(ns));
    let all: u64 = by.iter().map(|&(_, ns)| ns).sum();
    let stages: Vec<String> = by
        .iter()
        .map(|&(i, ns)| format!("{} {:.2}", names.get(i).copied().unwrap_or("?"), ns as f64 / 1e6 / frames))
        .collect();
    if !stages.is_empty() {
        tracing::info!(
            "perf1 submit stages: ms per frame by place, threads added up ({:.2} ms in all; wall time, waits included): {}",
            all as f64 / 1e6 / frames,
            stages.join(", ")
        );
    }

    // The card.
    let seen = CARD_CLOCK_SEEN.swap(0, Relaxed);
    let clock = take(&CARD_CLOCK);
    let copies = take(&COPY_QUEUE);
    let graphics = take(&ON_GRAPHICS);
    let p = take(&PRESENTS);
    let busy = if secs > 0.0 && seen > 0 {
        let frame_ms = secs * 1e3 / frames;
        format!("about {:.0}% busy", (100.0 * (1.0 - ms(clock[0]) / frame_ms)).clamp(0.0, 100.0))
    } else {
        "busy share unknown".to_owned()
    };
    let pn = p[0].max(1) as f64;
    tracing::info!(
        "perf1 card: per frame by larp's fences, nothing of ours queued {:.2} ms ({busy}), {:.2} ms of it while the submitter \
         worked; the submitter stood waiting for the card {:.2} ms; both host queues running {:.2} ms; held behind the other \
         host queue: graphics {:.2} ms, compute {:.2} ms; copy queue: {:.1} copies ({:.2} MB), of the fed heap {:.1} ({:.2} \
         MB), {:.1} lists, {:.1} signals, submissions put behind it {:.1}, of them {:.1} with a wait on the card; on the \
         graphics queue in its place (LARP_PERF1_FEED_GRAPHICS): {:.1} copies ({:.2} MB) in {:.1} lists, {:.2} fell back; \
         presents: {} ({:.2} earlier ones in flight at each, at most {}; the Present call {:.2} ms, longest {:.1}; landed \
         {:.1} ms after it on average, longest {:.1})",
        ms(clock[0]),
        ms(clock[1]),
        ms(clock[2]),
        ms(clock[3]),
        ms(clock[4]),
        ms(clock[5]),
        n(copies[0]),
        copies[1] as f64 / 1e6 / frames,
        n(copies[2]),
        copies[3] as f64 / 1e6 / frames,
        n(copies[4]),
        n(copies[5]),
        n(copies[6]),
        n(copies[7]),
        n(graphics[0]),
        graphics[1] as f64 / 1e6 / frames,
        n(graphics[2]),
        n(graphics[3]),
        p[0],
        p[1] as f64 / pn,
        p[2],
        p[3] as f64 / 1e3 / pn,
        p[4] as f64 / 1e3,
        if p[5] == 0 { 0.0 } else { p[6] as f64 / 1e3 / p[5] as f64 },
        p[7] as f64 / 1e3,
    );

    // CPU by thread group.
    let (groups, process) = thread_times();
    if secs > 0.0 {
        let core = |t: u64| t as f64 / (secs * 1e7) * 100.0;
        let per_frame = |t: u64| t as f64 / 1e4 / frames;
        let group = |g: &Group, name: &str| {
            format!(
                "{name} {} threads {:.0}% ({:.2} ms a frame), the busiest {:.0}%",
                g.threads,
                core(g.cpu),
                per_frame(g.cpu),
                core(g.busiest)
            )
        };
        tracing::info!(
            "perf1 cpu: % of one core over {secs:.1} s: the process {:.0}% ({:.1} ms a frame); {}; {}; {}{}",
            core(process),
            per_frame(process),
            group(&groups[0], "threads that submit (and may record)"),
            group(&groups[1], "threads that record only"),
            group(&groups[2], "pipeline workers"),
            match FULL.load(Relaxed) {
                0 => String::new(),
                full => format!("; {full} looks found the thread table full"),
            },
        );
    }

    // The table walk and the vertex buffers (`crate::perf2`).
    crate::perf2::line(frames);
    // The queues' held parts, the present's passes, the copy queue's classes
    // (`crate::perf3`).
    crate::perf3::line(frames);
    // The barriers, draws and binds of the mesh-cost question
    // (`crate::drawcount`).
    crate::drawcount::line(frames);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_parse() {
        assert!(!parse_switch(None, false));
        assert!(parse_switch(None, true));
        for v in ["1", "on", "ON", " true ", "yes\r\n"] {
            assert!(parse_switch(Some(v), false), "{v:?}");
        }
        for v in ["0", "off", "Off", " false", "no"] {
            assert!(!parse_switch(Some(v), true), "{v:?}");
        }
        assert!(parse_switch(Some("maybe"), true));
        assert!(!parse_switch(Some(""), false));
    }

    #[test]
    fn groups_count_submitting_first() {
        assert_eq!(group_of(SUBMITS | RECORDS), Some(0));
        assert_eq!(group_of(RECORDS), Some(1));
        assert_eq!(group_of(RECORDS | PIPELINES), Some(1));
        assert_eq!(group_of(PIPELINES), Some(2));
        assert_eq!(group_of(0), None);
        let mut out = [Group::default(); 3];
        add_to(&mut out, RECORDS, 30);
        add_to(&mut out, RECORDS, 50);
        add_to(&mut out, SUBMITS | RECORDS, 70);
        add_to(&mut out, PIPELINES, 0);
        assert_eq!(out[0], Group { threads: 1, cpu: 70, busiest: 70 });
        assert_eq!(out[1], Group { threads: 2, cpu: 80, busiest: 50 });
        assert_eq!(out[2], Group::default());
    }

    #[test]
    fn a_thread_keeps_its_slot_and_stages_add_up() {
        let tid = current_tid();
        let a = slot_of(tid).unwrap() as *const Slot;
        let b = slot_of(tid).unwrap() as *const Slot;
        assert_eq!(a, b);
        let other = std::thread::spawn(|| slot_of(current_tid()).unwrap() as *const Slot as usize).join().unwrap();
        assert_ne!(a as usize, other);
        // Stages: in 30, then 31 inside it, out again.
        let _ = take(&IN_PLACE);
        stage_to(30);
        std::thread::sleep(std::time::Duration::from_millis(2));
        let outer = stage_in(31);
        assert_eq!(outer, 30);
        std::thread::sleep(std::time::Duration::from_millis(2));
        stage_out(outer);
        stage_to(NONE);
        let spent = take(&IN_PLACE);
        assert!(spent[30] >= 2_000_000, "{spent:?}");
        assert!(spent[31] >= 2_000_000, "{spent:?}");
    }

    /// The counters' cost per call, with 24 other threads in the table
    /// before this one (`--ignored --nocapture`; prints the figures).
    #[test]
    #[ignore = "timing; prints the cost of a stage change and a thread look-up"]
    fn cost() {
        let others: Vec<_> = (0..24).map(|_| std::thread::spawn(|| slot_of(current_tid()).is_some())).collect();
        for t in others {
            assert!(t.join().unwrap());
        }
        const N: u32 = 200_000;
        let began = Instant::now();
        for i in 0..N {
            stage_to((i % 4) as u8 + 20);
        }
        stage_to(NONE);
        let stage = began.elapsed().as_nanos() as f64 / f64::from(N);
        let began = Instant::now();
        for _ in 0..N {
            thread_is(RECORDS);
        }
        let look = began.elapsed().as_nanos() as f64 / f64::from(N);
        let began = Instant::now();
        for i in 0..N {
            call(0, u64::from(i % 50));
        }
        let calls = began.elapsed().as_nanos() as f64 / f64::from(N);
        eprintln!("perf1 cost: a stage change {stage:.1} ns, a thread look-up {look:.1} ns, a call's sums {calls:.1} ns");
        let _ = take(&IN_PLACE);
    }

    #[test]
    fn thread_times_count_a_busy_thread() {
        let _ = thread_times();
        let (busy_done, wait_busy) = std::sync::mpsc::channel::<()>();
        let (go_on, wait_go) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            thread_is(PIPELINES);
            let began = Instant::now();
            let mut x = 0u64;
            while began.elapsed() < std::time::Duration::from_millis(80) {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            }
            std::hint::black_box(x);
            busy_done.send(()).unwrap();
            wait_go.recv().unwrap();
        });
        wait_busy.recv().unwrap();
        // Read while the thread lives (the system's ticks: Wine reads them
        // from /proc).
        let (groups, process) = thread_times();
        go_on.send(()).unwrap();
        worker.join().unwrap();
        assert!(groups[2].threads >= 1, "{groups:?}");
        assert!(groups[2].cpu >= 100_000, "{groups:?}");
        assert!(process >= groups[2].cpu);
    }
}
