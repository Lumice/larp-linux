//! What our threads are waiting for when the title stops making frames.
//!
//! Each thread that waits at one of our locks or conditions notes what it
//! waits for in a slot of its own ([`doing`]: a word, an address or number,
//! and since when), and puts back what it noted before when the wait ends.
//! The noting is a few atomic stores, made only where a thread is about to
//! block (a lock found held, a condition waited on), so it costs nothing
//! on the paths that do not wait.
//!
//! A thread of ours ([`start`]) looks at the frame count once a second.
//! When no frame has begun for `LARP_STALL_S` seconds (20 by default; 0
//! turns it off) it says, once per stall, every slot that is not idle: the
//! thread (its id and name), what it waits for, where, and for how long;
//! and the state of the locks it can look at without waiting (the guards'
//! and the journal's: held or free, and the thread that last took each).
//! One run stopped for 4 min 30 s with nothing said; this says who waits for
//! whom.
//!
//! Every thread's stack ([`stacks`], `larp_loader::stacks_text`) is printed
//! at `LARP_STALL_DUMP_S` seconds without a frame (3 by default), at most
//! once per `LARP_STALL_DUMP_GAP_S` (60), and again at
//! `LARP_STALL_DUMP2_S` (25) of the same stall: the title's own watchdog
//! ends a title that made no progress for 30 s, and two dumps of one stall
//! tell a thread that moves from one that is stuck. At most
//! `LARP_STALL_DUMP_MAX` (12) dumps a run; 0 for a time turns that dump
//! off. Nothing of it runs while frames come: the watching thread only
//! compares the frame count, as before.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// What a thread is doing, as noted in its slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub(crate) enum Doing {
    /// Nothing noted (running, or never waited).
    Nothing = 0,
    /// A kept thread with nothing to do (`crate::shadow`'s wide refresh).
    Idle,
    /// Waiting for the guards' lock (`crate::watch`).
    GuardsLock,
    /// Waiting for the write-watch journal's lock.
    JournalLock,
    /// Waiting to read title memory in place while the runtime changes its
    /// mapping (argument: the address).
    ReadingWait,
    /// The runtime waiting to change title memory's mapping until reads in
    /// place end (argument: the address).
    ChangeWait,
    /// Our handler of a write to a guarded block (argument: the address).
    Handler,
    /// Waiting for the card (a fence).
    CardWait,
    /// Waiting for the line of submissions sent ahead to move (a flight
    /// landed, joined, or the relay moved).
    LineWait,
    /// Waiting for the other threads' jobs of a wide refresh.
    WideWait,
    /// Waiting for a pipeline another thread makes.
    PipelineWait,
    /// Making a pipeline on this thread (a draw or dispatch waits for it).
    PipelineMake,
}

impl Doing {
    fn from(n: u32) -> Doing {
        const ALL: [Doing; 12] = [
            Doing::Nothing,
            Doing::Idle,
            Doing::GuardsLock,
            Doing::JournalLock,
            Doing::ReadingWait,
            Doing::ChangeWait,
            Doing::Handler,
            Doing::CardWait,
            Doing::LineWait,
            Doing::WideWait,
            Doing::PipelineWait,
            Doing::PipelineMake,
        ];
        ALL.get(n as usize).copied().unwrap_or(Doing::Nothing)
    }
}

/// Threads with a slot at most; later ones note nothing.
const SLOTS: usize = 256;

/// A cache line of its own: only its thread writes it, and a slot shared
/// a line with two others before (each store of one thread took the line
/// from the others).
#[repr(align(64))]
struct Slot {
    /// The thread's id (0: free).
    thread: AtomicU32,
    what: AtomicU32,
    arg: AtomicU64,
    /// Milliseconds since the process's clock began, as [`COARSE`] had it.
    since: AtomicU64,
    /// Notes made ([`doing`]) and locks taken ([`took`]) by the thread
    /// (diagnostics; only the thread itself counts, with a plain store).
    #[cfg(feature = "diagnostics")]
    counts: [AtomicU64; 2],
}

static SLOT: [Slot; SLOTS] = [const {
    Slot {
        thread: AtomicU32::new(0),
        what: AtomicU32::new(0),
        arg: AtomicU64::new(0),
        since: AtomicU64::new(0),
        #[cfg(feature = "diagnostics")]
        counts: [const { AtomicU64::new(0) }; 2],
    }
}; SLOTS];

/// The process's clock in milliseconds ([`now_ms`]) as the thread that
/// watches for stalls last read it (every 100 ms): what a note stores,
/// with no clock read of its own. One run: 8,346 notes and 26,239 locks
/// taken a frame, each with a read of the clock.
static COARSE: AtomicU64 = AtomicU64::new(0);

/// [`COARSE`], or the clock itself while nothing keeps it (the watching
/// thread not started, or `LARP_STALL_S=0`).
fn coarse() -> u64 {
    match COARSE.load(Relaxed) {
        0 => now_ms(),
        at => at,
    }
}
static TAKEN: AtomicU32 = AtomicU32::new(0);

larp_core::fast_local! {
    /// This thread's slot (`u32::MAX`: none yet; `SLOTS`: none left).
    static MINE: std::cell::Cell<u32> = const { std::cell::Cell::new(u32::MAX) };
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn thread_id() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

fn slot() -> Option<&'static Slot> {
    let i = MINE.try_with(|m| {
        if m.get() == u32::MAX {
            let i = TAKEN.fetch_add(1, Relaxed).min(SLOTS as u32);
            if (i as usize) < SLOTS {
                SLOT[i as usize].thread.store(thread_id(), Relaxed);
            }
            m.set(i);
        }
        m.get()
    });
    i.ok().and_then(|i| SLOT.get(i as usize))
}

/// What [`doing`] returns: puts the slot back as it was when dropped.
pub(crate) struct Noted {
    before: Option<(u32, u64, u64)>,
    /// The profiler's zone of it (`larp_tracy`).
    #[allow(dead_code)]
    zone: larp_tracy::Zone,
}

/// The profiler's zone of `what`.
fn zone(what: Doing) -> larp_tracy::Zone {
    use larp_tracy::location as at;
    if !larp_tracy::connected() {
        return larp_tracy::Zone::off();
    }
    larp_tracy::Zone::at(match what {
        Doing::Nothing => return larp_tracy::Zone::off(),
        Doing::Idle => at!("idle"),
        Doing::GuardsLock => at!("wait: the guards' lock"),
        Doing::JournalLock => at!("wait: the write-watch journal's lock"),
        Doing::ReadingWait => at!("wait: reading in place while the mapping changes"),
        Doing::ChangeWait => at!("wait: a mapping change until reads in place end"),
        Doing::Handler => at!("guard fault: a write to a guarded block"),
        Doing::CardWait => at!("wait: the card (a fence)"),
        Doing::LineWait => at!("wait: the line of flights"),
        Doing::WideWait => at!("wait: the other threads' refresh jobs"),
        Doing::PipelineWait => at!("pipeline: wait for another thread's"),
        Doing::PipelineMake => at!("pipeline: make here"),
    })
}

impl Drop for Noted {
    fn drop(&mut self) {
        if let (Some((what, arg, since)), Some(s)) = (self.before, slot()) {
            s.what.store(what, Relaxed);
            s.arg.store(arg, Relaxed);
            s.since.store(since, Relaxed);
        }
    }
}

/// Notes in this thread's slot that it is doing `what` (at `arg`) until
/// what this returns is dropped: plain stores into the thread's own cache
/// line, the time from [`COARSE`].
pub(crate) fn doing(what: Doing, arg: u64) -> Noted {
    let zone = zone(what);
    let Some(s) = slot() else {
        return Noted { before: None, zone };
    };
    #[cfg(feature = "diagnostics")]
    s.counts[0].store(s.counts[0].load(Relaxed) + 1, Relaxed);
    let before = (s.what.load(Relaxed), s.arg.load(Relaxed), s.since.load(Relaxed));
    s.arg.store(arg, Relaxed);
    s.since.store(coarse(), Relaxed);
    s.what.store(what as u32, Relaxed);
    Noted { before: Some(before), zone }
}

/// Diagnostics: notes made ([`doing`]) and locks taken ([`took`]) since
/// the last call, all threads: summed from the slots.
#[cfg(feature = "diagnostics")]
pub(crate) fn notes() -> [u64; 2] {
    static LAST: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let taken = (TAKEN.load(Relaxed) as usize).min(SLOTS);
    std::array::from_fn(|i| {
        let all: u64 = SLOT[..taken].iter().map(|s| s.counts[i].load(Relaxed)).sum();
        all.saturating_sub(LAST[i].swap(all, Relaxed))
    })
}

/// The thread that last took a lock of [`crate::watch`] (0 the guards', 1
/// the journal's), and when ([`COARSE`]).
pub(crate) static TAKER: [[AtomicU64; 2]; 2] = [const { [const { AtomicU64::new(0) }; 2] }; 2];

/// This thread took lock `which` of [`TAKER`]. Stored only where it
/// changes: a thread that takes the lock again and again within the same
/// tenth of a second reads the line and leaves it shared.
pub(crate) fn took(which: usize) {
    #[cfg(feature = "diagnostics")]
    if let Some(s) = slot() {
        s.counts[1].store(s.counts[1].load(Relaxed) + 1, Relaxed);
    }
    let (thread, at) = (u64::from(thread_id()), coarse());
    if TAKER[which][0].load(Relaxed) != thread {
        TAKER[which][0].store(thread, Relaxed);
    }
    if TAKER[which][1].load(Relaxed) != at {
        TAKER[which][1].store(at, Relaxed);
    }
}

/// The seconds without a new frame after which the stall is said
/// (`LARP_STALL_S`, 20 by default; 0: never).
fn after_s() -> u64 {
    static S: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *S.get_or_init(|| parse_stall_s(std::env::var("LARP_STALL_S").ok().as_deref()))
}

/// `LARP_STALL_S`'s value in seconds, 20 when unset or not a number.
/// Trimmed like the other env numbers: `set LARP_STALL_S=0 && ...` in
/// cmd keeps the space, and a padded `0` must still turn the watcher off.
fn parse_stall_s(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse().ok()).unwrap_or(20)
}

#[cfg(test)]
mod parse_tests {
    use super::parse_stall_s;

    #[test]
    fn parse_stall_s_reads_a_padded_number_and_defaults_to_20() {
        assert_eq!(parse_stall_s(None), 20);
        assert_eq!(parse_stall_s(Some("30")), 30);
        assert_eq!(parse_stall_s(Some(" 30 ")), 30);
        assert_eq!(parse_stall_s(Some("0 ")), 0); // padded 0 still disables: start() checks == 0
        assert_eq!(parse_stall_s(Some("soon")), 20);
        assert_eq!(parse_stall_s(Some("-1")), 20);
    }
}

/// Starts the thread that watches for stalls, once.
pub(crate) fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if after_s() == 0 {
        return;
    }
    ONCE.call_once(|| {
        COARSE.store(now_ms(), Relaxed);
        let _ = std::thread::Builder::new().name("larp-stall".into()).spawn(|| {
            let mut frame = crate::frame::current();
            let mut since = std::time::Instant::now();
            let began = std::time::Instant::now();
            // Said at the time, and once more at three times it (what
            // moved between the two tells a slow wait from a stuck one).
            let mut said = 0;
            let plan = DumpPlan::from_env();
            let mut dumps = Dumps::default();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                COARSE.store(now_ms(), Relaxed);
                crate::host::tick();
                let now = crate::frame::current();
                if now != frame {
                    (frame, since, said) = (now, std::time::Instant::now(), 0);
                    dumps.new_stall();
                    continue;
                }
                let stalled = since.elapsed();
                let s = stalled.as_secs();
                if (said == 0 && s >= after_s()) || (said == 1 && s >= 3 * after_s()) {
                    said += 1;
                    say(&format!("no frame begun for {s} s (frame {frame})"));
                }
                match dumps.due(&plan, stalled.as_secs_f64(), began.elapsed().as_secs_f64()) {
                    Due::No => {}
                    Due::Skipped(ago) => tracing::warn!(
                        "stall: no frame begun for {s} s (frame {frame}); stacks not printed: the last were {ago:.0} s \
                         ago (LARP_STALL_DUMP_GAP_S={})",
                        plan.gap
                    ),
                    Due::Dump(n) => {
                        let which = if n.second { "second dump of this stall" } else { "first dump of this stall" };
                        stacks(&format!("no frame begun for {s} s (frame {frame}); {which}, {} of at most {} a run", n.made, plan.max));
                    }
                }
            }
        });
    });
}

/// What writes every thread's stack (`larp_loader::stacks_text`,
/// [`stacks_with`]).
static STACKS: std::sync::OnceLock<fn() -> String> = std::sync::OnceLock::new();

/// Keeps `dump` for [`stacks`].
pub(crate) fn stacks_with(dump: fn() -> String) {
    let _ = STACKS.set(dump);
}

/// When the stacks are printed during a stall (seconds; 0: never).
#[derive(Clone, Copy, PartialEq, Debug)]
struct DumpPlan {
    /// Without a frame for this long: the first dump of a stall.
    first: f64,
    /// And this long: the second.
    second: f64,
    /// First dumps at least this far apart (a second dump is not held).
    gap: f64,
    /// Dumps a run at most.
    max: u32,
}

impl DumpPlan {
    const DEFAULT: DumpPlan = DumpPlan { first: 3.0, second: 25.0, gap: 60.0, max: 12 };

    fn parse(first: Option<&str>, second: Option<&str>, gap: Option<&str>, max: Option<&str>) -> DumpPlan {
        let secs = |v: Option<&str>, or: f64| {
            v.and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(or)
        };
        let d = DumpPlan::DEFAULT;
        DumpPlan {
            first: secs(first, d.first),
            second: secs(second, d.second),
            gap: secs(gap, d.gap),
            max: max.and_then(|v| v.trim().parse().ok()).unwrap_or(d.max),
        }
    }

    fn from_env() -> DumpPlan {
        let var = |name| std::env::var(name).ok();
        let plan = DumpPlan::parse(
            var("LARP_STALL_DUMP_S").as_deref(),
            var("LARP_STALL_DUMP2_S").as_deref(),
            var("LARP_STALL_DUMP_GAP_S").as_deref(),
            var("LARP_STALL_DUMP_MAX").as_deref(),
        );
        tracing::info!(
            "stall: every thread's stack at {} s and {} s without a frame, first dumps {} s apart at least, {} a run \
             at most (LARP_STALL_DUMP_S, LARP_STALL_DUMP2_S, LARP_STALL_DUMP_GAP_S, LARP_STALL_DUMP_MAX; 0 s: never)",
            plan.first,
            plan.second,
            plan.gap,
            plan.max
        );
        plan
    }
}

/// What [`Dumps::due`] says.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Due {
    No,
    /// The first dump of this stall is not made: the last first dump was
    /// this many seconds ago (said once per stall).
    Skipped(f64),
    Dump(Made),
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Made {
    second: bool,
    /// Dumps this run, this one counted.
    made: u32,
}

/// The dumps of a run so far.
#[derive(Default, Debug)]
struct Dumps {
    /// The first and the second time of the current stall are past
    /// (made, skipped, or over the run's limit).
    first_past: bool,
    second_past: bool,
    /// When the last first dump was made (seconds into the run).
    last_first: Option<f64>,
    made: u32,
}

impl Dumps {
    /// A frame began: the next stall is a new one.
    fn new_stall(&mut self) {
        (self.first_past, self.second_past) = (false, false);
    }

    /// Which dump is due `stalled` seconds into a stall, `now` seconds
    /// into the run. One at a time: past both times at once, the first
    /// now and the second at the next look.
    fn due(&mut self, plan: &DumpPlan, stalled: f64, now: f64) -> Due {
        if !self.first_past && plan.first > 0.0 && stalled >= plan.first {
            self.first_past = true;
            if self.made >= plan.max {
                return Due::No;
            }
            if let Some(last) = self.last_first
                && now - last < plan.gap
            {
                return Due::Skipped(now - last);
            }
            self.last_first = Some(now);
            self.made += 1;
            return Due::Dump(Made { second: false, made: self.made });
        }
        if !self.second_past && plan.second > 0.0 && stalled >= plan.second {
            (self.first_past, self.second_past) = (true, true);
            if self.made >= plan.max {
                return Due::No;
            }
            self.made += 1;
            return Due::Dump(Made { second: true, made: self.made });
        }
        Due::No
    }
}

/// Every thread's stack: where each thread waits during a stall (at a
/// lock of ours, the title's, or in the system), whether it runs, and
/// what the title's own locks and watchdog say (`larp_loader::stacks_text`):
/// a title that has stopped for good says nothing else, and no debugger
/// attaches from outside under Proton. To stderr and to `stalls.log`.
/// `LARP_STACKS` (diagnostics builds) prints them at set times instead.
fn stacks(why: &str) {
    let Some(dump) = STACKS.get() else { return };
    tracing::warn!("stall: {why}; every thread's stack follows");
    let text = dump();
    eprint!("{text}");
    to_stalls_log(&format!("stall: {why}; every thread's stack follows\n{text}"));
}

/// Appends `text` to `stalls.log` in `LARP_DATA_DIR`, if set.
fn to_stalls_log(text: &str) {
    if let Some(dir) = std::env::var_os("LARP_DATA_DIR") {
        use std::io::Write;
        if let Ok(mut file) =
            std::fs::OpenOptions::new().create(true).append(true).open(std::path::Path::new(&dir).join("stalls.log"))
        {
            let _ = file.write_all(text.as_bytes());
        }
    }
}

/// The name a thread was given (`SetThreadDescription`), if any.
fn name_of(thread: u32) -> String {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    // SAFETY: a handle opened and closed here; the description is the
    // system's string, freed with `LocalFree`.
    unsafe {
        let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, thread);
        if handle.is_null() {
            return String::new();
        }
        let mut text: *mut u16 = std::ptr::null_mut();
        let ok = GetThreadDescription(handle, &mut text) >= 0 && !text.is_null();
        let mut name = String::new();
        if ok {
            let mut n = 0;
            while *text.add(n) != 0 && n < 256 {
                n += 1;
            }
            name = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            windows_sys::Win32::Foundation::LocalFree(text.cast());
        }
        CloseHandle(handle);
        name
    }
}

/// Says what every thread with a slot is waiting for, and the locks'
/// state, under `why`.
pub(crate) fn say(why: &str) {
    let now = now_ms();
    let taken = (TAKEN.load(Relaxed) as usize).min(SLOTS);
    let mut lines = Vec::new();
    let mut idle = 0;
    for s in &SLOT[..taken] {
        let what = Doing::from(s.what.load(Relaxed));
        match what {
            Doing::Nothing => continue,
            Doing::Idle => {
                idle += 1;
                continue;
            }
            _ => {}
        }
        let thread = s.thread.load(Relaxed);
        let arg = s.arg.load(Relaxed);
        let at = format!("at {arg:#x}");
        lines.push(format!(
            "thread {thread} \"{}\": {what:?} {at} for {} ms",
            name_of(thread),
            now.saturating_sub(s.since.load(Relaxed))
        ));
    }
    // What waiting queues hold: a title thread may wait for a fence whose
    // signal a queue holds behind a wait (`crate::queue::held_report`).
    let queues = crate::queue::held_report();
    let locks = crate::watch::locks_state();
    let taker = |w: usize| {
        let (t, at) = (TAKER[w][0].load(Relaxed), TAKER[w][1].load(Relaxed));
        format!("last taken by thread {t} \"{}\" {} ms ago", name_of(t as u32), now.saturating_sub(at))
    };
    let head = format!(
        "stall: {why}; {}; {} threads of ours noted a wait ({idle} more idle); guards' lock {} ({}), journal's {} ({}); {}",
        crate::host::submitting_now(),
        lines.len(),
        if locks.0 { "held" } else { "free" },
        taker(0),
        if locks.1 { "held" } else { "free" },
        taker(1),
        locks.2
    );
    // Into a file of its own first (`stalls.log` in `LARP_DATA_DIR`):
    // if what stopped the title is the log itself (a writer that no
    // longer reads the output), the lines below never come out.
    let mut text = format!("{head}\n");
    for line in lines.iter().chain(&queues) {
        text.push_str(&format!("  {line}\n"));
    }
    to_stalls_log(&text);
    tracing::warn!("{head}");
    for line in lines.iter().chain(&queues) {
        tracing::warn!("  stall: {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: DumpPlan = DumpPlan::DEFAULT;

    #[test]
    fn plan_parse() {
        assert_eq!(DumpPlan::parse(None, None, None, None), PLAN);
        assert_eq!(
            DumpPlan::parse(Some(" 5"), Some("0"), Some("x"), Some("3")),
            DumpPlan { first: 5.0, second: 0.0, gap: 60.0, max: 3 }
        );
        // A bad value keeps its default.
        assert_eq!(DumpPlan::parse(Some("-1"), Some("inf"), None, Some("-2")), PLAN);
    }

    /// Every stall that reaches 3 s is dumped, and again at 25 s.
    #[test]
    fn first_and_second_dump_of_a_stall() {
        let mut d = Dumps::default();
        assert_eq!(d.due(&PLAN, 2.9, 100.0), Due::No);
        assert_eq!(d.due(&PLAN, 3.0, 100.1), Due::Dump(Made { second: false, made: 1 }));
        assert_eq!(d.due(&PLAN, 3.1, 100.2), Due::No);
        assert_eq!(d.due(&PLAN, 24.9, 122.0), Due::No);
        assert_eq!(d.due(&PLAN, 25.0, 122.1), Due::Dump(Made { second: true, made: 2 }));
        assert_eq!(d.due(&PLAN, 29.0, 126.0), Due::No);
    }

    /// First dumps at most once per gap; the second of a stall regardless.
    #[test]
    fn gap_holds_first_dumps_only() {
        let mut d = Dumps::default();
        assert!(matches!(d.due(&PLAN, 3.0, 100.0), Due::Dump(_)));
        d.new_stall();
        // 30 s later, another stall: its first dump is skipped (said once).
        assert_eq!(d.due(&PLAN, 3.0, 130.0), Due::Skipped(30.0));
        assert_eq!(d.due(&PLAN, 4.0, 131.0), Due::No);
        // But it reaches 25 s: dumped.
        assert_eq!(d.due(&PLAN, 25.0, 152.0), Due::Dump(Made { second: true, made: 2 }));
        d.new_stall();
        // 60 s after the last first dump: dumped again.
        assert_eq!(d.due(&PLAN, 3.0, 160.0), Due::Dump(Made { second: false, made: 3 }));
    }

    /// Past both times at once (the watching thread held up): the first
    /// now, the second at the next look.
    #[test]
    fn both_times_past_at_once() {
        let mut d = Dumps::default();
        assert_eq!(d.due(&PLAN, 26.0, 10.0), Due::Dump(Made { second: false, made: 1 }));
        assert_eq!(d.due(&PLAN, 26.1, 10.1), Due::Dump(Made { second: true, made: 2 }));
    }

    #[test]
    fn run_limit_and_off() {
        let plan = DumpPlan { max: 1, ..PLAN };
        let mut d = Dumps::default();
        assert!(matches!(d.due(&plan, 3.0, 0.0), Due::Dump(_)));
        assert_eq!(d.due(&plan, 25.0, 22.0), Due::No);
        let off = DumpPlan { first: 0.0, second: 0.0, ..PLAN };
        let mut d = Dumps::default();
        assert_eq!(d.due(&off, 100.0, 100.0), Due::No);
        // Only the second.
        let late = DumpPlan { first: 0.0, ..PLAN };
        let mut d = Dumps::default();
        assert_eq!(d.due(&late, 3.0, 3.0), Due::No);
        assert_eq!(d.due(&late, 25.0, 25.0), Due::Dump(Made { second: true, made: 1 }));
    }
}
