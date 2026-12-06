//! The memory line: every 30 s, one log entry that says whose memory grows
//! (`LARP_MEM_LOG`, on when unset; `0` turns it off).
//!
//! Run play-20261205-214832 was stopped by the 22 GiB guard: its anonymous
//! memory grew from 10 GB to 21.8 GB at 0.52 GB a minute from a mission
//! change on, and nothing said whose it was. The entry splits the
//! process's private memory into:
//! - the layer's own Rust heap, counted by [`Counting`] (live bytes and
//!   blocks, by size class), less the title's `XMemAllocDefault` blocks,
//!   which come from the same heap;
//! - what the layer keeps by name: the CPU sampler views' images
//!   (`crate::mips`), host lists, pipelines, views and the other
//!   collections of `larp_gpu::memdiag::layer`;
//! - the Windows side's committed memory by kind, from a walk of the
//!   address space (`larp_gpu::memdiag::walk`): the title's own (console
//!   addresses), the heap's segments, the other private allocations;
//! - the rest: the process's private memory less what the walk found in
//!   memory. Under Wine the private figure (`PagefileUsage`) is RssAnon plus
//!   VmSwap from the process's own `/proc/self/status`, read by ntdll's Unix
//!   side; so the rest is the native side's: the graphics driver's and
//!   Wine's own allocations, which no Windows call sees (and any swapped-out
//!   pages of the Windows side). The file cannot be read from here: Wine
//!   opens files in wineserver, whose `/proc/self` is its own.
//!
//! [`Counting`] stands in front of the system's allocator in every build
//! without `diagnostics` (that feature has its own in `larp-gpu`):
//! three atomic additions per allocation and two per release, on counters
//! spread over sixteen cache lines by thread.

// In diagnostics builds the counting allocator is larp-gpu's.
#![cfg_attr(feature = "diagnostics", allow(dead_code))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// How often the entry is written.
const EVERY: Duration = Duration::from_secs(30);

/// Size classes: class `k` holds blocks of more than `2^(k-1)` and at most
/// `2^k` bytes (the last one everything bigger).
const CLASSES: usize = 40;
/// Counter sets, picked by the thread's stack address.
const SHARDS: usize = 16;

/// One set of counters: live bytes and live blocks per class, then blocks
/// made since the start.
#[repr(C, align(64))]
struct Shard {
    bytes: [AtomicI64; CLASSES],
    blocks: [AtomicI64; CLASSES],
    made: AtomicI64,
}

static SHARD: [Shard; SHARDS] = [const {
    Shard {
        bytes: [const { AtomicI64::new(0) }; CLASSES],
        blocks: [const { AtomicI64::new(0) }; CLASSES],
        made: AtomicI64::new(0),
    }
}; SHARDS];

/// The class of a block of `size` bytes.
fn class(size: usize) -> usize {
    if size <= 1 {
        return 0;
    }
    ((usize::BITS - (size - 1).leading_zeros()) as usize).min(CLASSES - 1)
}

/// This thread's counters: threads' stacks lie apart, so the address of a
/// local spreads them (no thread-local storage, which an allocator may not
/// touch).
#[inline(always)]
fn shard() -> &'static Shard {
    let here = 0u8;
    let at = std::ptr::addr_of!(here) as usize;
    // The top four bits of a multiplicative hash: 0 to 15.
    let i = (at >> 16).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (usize::BITS - SHARDS.trailing_zeros());
    &SHARD[i]
}

// Out of line: inlined, the counting grew the program's code by 1.5 MB
// (every allocation site of every crate).
#[inline(never)]
fn made(size: usize) {
    let s = shard();
    let c = class(size);
    s.bytes[c].fetch_add(size as i64, Relaxed);
    s.blocks[c].fetch_add(1, Relaxed);
    s.made.fetch_add(1, Relaxed);
}

// Out of line: inlined, the counting grew the program's code by 1.5 MB
// (every allocation site of every crate).
#[inline(never)]
fn freed(size: usize) {
    let s = shard();
    let c = class(size);
    s.bytes[c].fetch_sub(size as i64, Relaxed);
    s.blocks[c].fetch_sub(1, Relaxed);
}

/// The system's allocator, every block counted.
pub struct Counting;

// SAFETY: every call goes to the system's allocator unchanged; only
// counters are kept beside it.
unsafe impl GlobalAlloc for Counting {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let at = unsafe { System.alloc(layout) };
        if !at.is_null() {
            made(layout.size());
        }
        at
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let at = unsafe { System.alloc_zeroed(layout) };
        if !at.is_null() {
            made(layout.size());
        }
        at
    }

    #[inline]
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        freed(layout.size());
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(at, layout) };
    }

    #[inline]
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let moved = unsafe { System.realloc(at, layout, size) };
        if !moved.is_null() {
            freed(layout.size());
            made(size);
        }
        moved
    }
}

#[cfg(not(feature = "diagnostics"))]
#[global_allocator]
static HEAP: Counting = Counting;

/// The Rust heap now: live bytes and blocks by class, and blocks made since
/// the start.
#[derive(Clone, Debug)]
pub struct Heap {
    pub bytes: [i64; CLASSES],
    pub blocks: [i64; CLASSES],
    pub made: i64,
}

impl Heap {
    pub fn now() -> Heap {
        let mut h = Heap { bytes: [0; CLASSES], blocks: [0; CLASSES], made: 0 };
        for s in &SHARD {
            for c in 0..CLASSES {
                h.bytes[c] += s.bytes[c].load(Relaxed);
                h.blocks[c] += s.blocks[c].load(Relaxed);
            }
            h.made += s.made.load(Relaxed);
        }
        h
    }

    pub fn live_bytes(&self) -> i64 {
        self.bytes.iter().sum()
    }

    pub fn live_blocks(&self) -> i64 {
        self.blocks.iter().sum()
    }

    /// The `n` classes holding the most bytes: "<=64K 300.0 MB/4.7k".
    pub fn top(&self, n: usize) -> String {
        let mut order: Vec<usize> = (0..CLASSES).filter(|&c| self.bytes[c] > 0).collect();
        order.sort_by_key(|&c| std::cmp::Reverse(self.bytes[c]));
        let text: Vec<String> = order
            .iter()
            .take(n)
            .map(|&c| format!("<={} {}/{}", size_name(c), mb(self.bytes[c] as f64), count(self.blocks[c] as f64)))
            .collect();
        if text.is_empty() { "none".into() } else { text.join(", ") }
    }
}

/// The upper bound of class `c`: "64", "4K", "2M", "1G" (the last class: "big").
fn size_name(c: usize) -> String {
    if c == CLASSES - 1 {
        return "big".into();
    }
    match c {
        0..10 => format!("{}", 1u64 << c),
        10..20 => format!("{}K", 1u64 << (c - 10)),
        20..30 => format!("{}M", 1u64 << (c - 20)),
        _ => format!("{}G", 1u64 << (c - 30)),
    }
}

fn mb(bytes: f64) -> String {
    format!("{:.0} MB", bytes / (1 << 20) as f64)
}

fn count(n: f64) -> String {
    match n.abs() {
        x if x >= 1e6 => format!("{:.2}M", n / 1e6),
        x if x >= 1e4 => format!("{:.1}k", n / 1e3),
        _ => format!("{n:.0}"),
    }
}

/// `value MB (+d/min)`: the change since the last entry, per minute.
fn grows(now: i64, before: Option<i64>, minutes: f64) -> String {
    match before {
        Some(b) if minutes > 0.0 => {
            format!("{} ({:+.0}/min)", mb(now as f64), (now - b) as f64 / (1 << 20) as f64 / minutes)
        }
        _ => mb(now as f64),
    }
}

/// Whether the entry is on: `LARP_MEM_LOG` unset, or anything but `0`.
fn log_on(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// The figures one entry compares with the last: private, native, Rust,
/// the layer's own Rust, the title's resident, heap segments resident,
/// other big private resident, view images.
#[derive(Clone, Copy, Default)]
struct Last {
    at: Option<Instant>,
    v: [i64; 8],
}

/// Writes one entry. `last` holds the previous entry's figures.
fn entry(started: Instant, last: &mut Last, walk_on: bool) -> String {
    let heap = Heap::now();
    let xmem = larp_hle::modules::xmem::memory_counts();
    let mips = crate::mips::kept();
    let layer = larp_hle::memdiag::layer();
    let (working, private) = larp_hle::memdiag::process();
    let walk = walk_on.then(|| larp_hle::memdiag::walk(&larp_hle::modules::xmem::placeholder_reservations()));
    let now = Instant::now();
    let minutes = last.at.map_or(0.0, |t| now.duration_since(t).as_secs_f64() / 60.0);
    let before = |i: usize| last.at.map(|_| last.v[i]);

    let rust = heap.live_bytes();
    let own = rust - xmem[1] as i64;
    let (title_res, seg_res, big_res) = walk.map_or((0, 0, 0), |w| (w.resident[0] as i64, w.resident[1] as i64, w.resident[4] as i64));
    let native = walk.map(|w| private as i64 - w.private_resident() as i64);
    let views = (mips.view_images[1] + mips.view_slots[1]) as i64;
    let v = [private as i64, native.unwrap_or(0), rust, own, title_res, seg_res, big_res, views];

    let mut text = format!(
        "memory (LARP_MEM_LOG) at {} s: private {}, working set {}; native {}; larp rust {}; title {}; view images {}",
        started.elapsed().as_secs(),
        grows(v[0], before(0), minutes),
        mb(working as f64),
        native.map_or("(walk off)".into(), |n| grows(n, before(1), minutes)),
        grows(v[3], before(3), minutes),
        walk.map_or("(walk off)".into(), |_| grows(v[4], before(4), minutes)),
        grows(v[7], before(7), minutes),
    );
    if let Some(w) = walk {
        let kinds: Vec<String> = larp_hle::memdiag::KINDS
            .iter()
            .enumerate()
            .map(|(k, name)| {
                if k == 6 {
                    format!("{name} {}", mb(w.committed[k] as f64))
                } else {
                    format!("{name} {}/{}", mb(w.committed[k] as f64).trim_end_matches(" MB"), mb(w.resident[k] as f64))
                }
            })
            .collect();
        text += &format!(
            "\n  windows side committed/resident ({} regions, walk {} ms): {}; heapseg {}, big {}",
            w.regions,
            w.ms,
            kinds.join(", "),
            grows(v[5], before(5), minutes),
            grows(v[6], before(6), minutes),
        );
    }
    let made_per_s = match (last.at, minutes) {
        (Some(_), m) if m > 0.0 => format!("{:.0}", (heap.made - LAST_MADE.load(Relaxed)) as f64 / (m * 60.0)),
        _ => "-".into(),
    };
    LAST_MADE.store(heap.made, Relaxed);
    text += &format!(
        "\n  rust heap{} {} in {} blocks, {made_per_s} allocations/s; less xmem default {} in {} blocks; top: {}",
        if cfg!(feature = "diagnostics") { " (diagnostics build: counted by larp-gpu, not here)" } else { "" },
        grows(rust, before(2), minutes),
        count(heap.live_blocks() as f64),
        mb(xmem[1] as f64),
        count(xmem[0] as f64),
        heap.top(5),
    );
    text += &format!(
        "\n  mips: view images {} {} ({} fills, {} refills, {} in place; reuse {}), slots {} {}, layouts leaked {} ({} KB), \
         ramp {} {}, rows {} {}",
        mips.view_images[0],
        mb(mips.view_images[1] as f64),
        mips.fills[0],
        mips.fills[1],
        mips.fills[2],
        if mips.reuse { "on" } else { "off" },
        mips.view_slots[0],
        mb(mips.view_slots[1] as f64),
        mips.layouts[0],
        mips.layouts[1] >> 10,
        mips.ramp[0],
        mb(mips.ramp[1] as f64),
        mips.rows[0],
        mb(mips.rows[1] as f64),
    );
    let l = &layer;
    text += &format!(
        "\n  host lists: {} alive, {} made, {} preludes, {} never reset, {} idle {}, {} spare states; scratch {} chunks {} \
         ({} spare {}), other uploads {} {}; held: {} retired, {} small lists, {} copy lists",
        l.lists[0],
        l.lists[1],
        l.lists[2],
        l.lists[3],
        l.idle[0],
        mb(l.idle[1] as f64),
        l.idle[2],
        l.scratch[0],
        mb(l.scratch[1] as f64),
        l.scratch[2],
        mb(l.scratch[3] as f64),
        l.scratch[4],
        mb(l.scratch[5] as f64),
        l.held[0],
        l.held[1],
        l.held[2],
    );
    text += &format!(
        "\n  textures {} {} ({} copies made); title-memory copies {} {}, windows {} {}, snapshots {} {}; made since start: \
         upload {} {}, shared {} {}, card {} {}",
        l.textures[0],
        mb(l.textures[1] as f64),
        l.textures[2],
        l.copies[0],
        mb(l.copies[1] as f64),
        l.copies[2],
        mb(l.copies[3] as f64),
        l.copies[4],
        mb(l.copies[5] as f64),
        l.made[0],
        mb(l.made[1] as f64),
        l.made[2],
        mb(l.made[3] as f64),
        l.made[4],
        mb(l.made[5] as f64),
    );
    text += &format!(
        "\n  pipelines {} made, {} loaded, {} by key; shaders {} {}, translations {} {}; views {} ({} free), index {}, \
         resources {}, shapes {}, ownerless entries {} ({} freed); card {} of {}, shared {} of {}",
        l.pipelines[0],
        l.pipelines[1],
        l.pipelines[2],
        l.shaders[0],
        mb(l.shaders[1] as f64),
        l.shaders[2],
        mb(l.shaders[3] as f64),
        l.views[0],
        l.views[1],
        l.views[2],
        l.views[3],
        l.views[4],
        l.views[5],
        l.views[6],
        mb(l.card[1] as f64),
        mb(l.card[0] as f64),
        mb(l.card[3] as f64),
        mb(l.card[2] as f64),
    );
    text += &format!(
        "\n  xmem since start: {} virtual allocs, {} reserved, {} committed; physical pages {} ({})",
        xmem[2],
        mb(xmem[3] as f64),
        mb(xmem[4] as f64),
        xmem[5],
        mb((xmem[5] << 16) as f64),
    );
    *last = Last { at: Some(now), v };
    text
}

/// Blocks made at the last entry, for the rate.
static LAST_MADE: AtomicI64 = AtomicI64::new(0);

/// Starts the memory line's thread unless `LARP_MEM_LOG=0`. `LARP_MEM_WALK=0`
/// leaves out the walk of the address space (then nothing says the
/// title's or the native side's share).
pub fn install() {
    if !log_on(std::env::var("LARP_MEM_LOG").ok().as_deref()) {
        tracing::info!("memory line off (LARP_MEM_LOG=0)");
        return;
    }
    let walk_on = log_on(std::env::var("LARP_MEM_WALK").ok().as_deref());
    let spawned = std::thread::Builder::new().name("larp memdiag".into()).spawn(move || {
        let started = Instant::now();
        let mut last = Last::default();
        loop {
            std::thread::sleep(EVERY);
            let took = Instant::now();
            let text = entry(started, &mut last, walk_on);
            tracing::info!("{text}\n  (entry took {} ms)", took.elapsed().as_millis());
        }
    });
    match spawned {
        Ok(_) => tracing::info!(walk = walk_on, "memory line every {} s (LARP_MEM_LOG; LARP_MEM_WALK)", EVERY.as_secs()),
        Err(e) => tracing::warn!(error = %e, "memory line: no thread"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_are_powers_of_two() {
        assert_eq!(class(0), 0);
        assert_eq!(class(1), 0);
        assert_eq!(class(2), 1);
        assert_eq!(class(3), 2);
        assert_eq!(class(4), 2);
        assert_eq!(class(5), 3);
        assert_eq!(class(64 << 10), 16);
        assert_eq!(class((64 << 10) + 1), 17);
        assert_eq!(class(usize::MAX), CLASSES - 1);
        assert_eq!(size_name(16), "64K");
        assert_eq!(size_name(6), "64");
        assert_eq!(size_name(CLASSES - 1), "big");
    }

    #[test]
    fn log_is_on_unless_zero() {
        assert!(log_on(None));
        assert!(log_on(Some("1")));
        assert!(!log_on(Some("0")));
        assert!(!log_on(Some(" 0 ")));
    }

    /// A block made and freed on this thread shows in the live counts while
    /// it lives, in its class (other test threads may allocate too, so only
    /// a big block is looked at).
    #[test]
    fn heap_counts_a_block() {
        let before = Heap::now();
        let block = vec![1u8; 48 << 20];
        let during = Heap::now();
        let c = class(48 << 20);
        assert!(during.bytes[c] - before.bytes[c] >= 48 << 20, "{} {}", during.bytes[c], before.bytes[c]);
        drop(block);
        let after = Heap::now();
        assert!(after.bytes[c] < during.bytes[c]);
    }

    /// The counting's cost: alloc and free pairs of 64 bytes, through the
    /// system's allocator and through [`Counting`], on eight threads at
    /// once (printed; the bound is loose, for a noisy machine).
    #[test]
    fn counting_cost() {
        const N: usize = 400_000;
        const THREADS: usize = 8;
        fn run(counted: bool) -> f64 {
            let started = Instant::now();
            std::thread::scope(|s| {
                for _ in 0..THREADS {
                    s.spawn(move || {
                        let layout = Layout::from_size_align(64, 8).expect("a layout");
                        for _ in 0..N {
                            // SAFETY: a non-zero layout; freed with the same.
                            unsafe {
                                let at = if counted { Counting.alloc(layout) } else { System.alloc(layout) };
                                std::hint::black_box(at);
                                if counted { Counting.dealloc(at, layout) } else { System.dealloc(at, layout) }
                            }
                        }
                    });
                }
            });
            started.elapsed().as_nanos() as f64 / (N * THREADS) as f64
        }
        let (mut plain, mut counted) = (f64::MAX, f64::MAX);
        for _ in 0..3 {
            plain = plain.min(run(false));
            counted = counted.min(run(true));
        }
        eprintln!(
            "allocation and release, 8 threads: system {plain:.1} ns, counted {counted:.1} ns a pair (+{:.1} ns)",
            counted - plain
        );
        assert!(counted < plain * 3.0 + 200.0);
    }

    /// Two entries in a process with no title: every part is there, the
    /// second with its changes per minute.
    #[test]
    fn entry_has_every_part() {
        let started = Instant::now();
        let mut last = Last::default();
        let _ = entry(started, &mut last, true);
        let grown = vec![1u8; 64 << 20];
        std::thread::sleep(Duration::from_millis(300));
        let took = Instant::now();
        let text = entry(started, &mut last, true);
        let ms = took.elapsed().as_millis();
        drop(grown);
        eprintln!("{text}\n  (entry took {ms} ms)");
        for part in [
            "memory (LARP_MEM_LOG) at ", "/min)", "native ", "windows side committed/resident",
            "title ", "heapseg ", "rust heap ", "allocations/s", "mips: view images", "host lists:", "pipelines ", "xmem since start",
        ] {
            assert!(text.contains(part), "{part:?} missing from {text}");
        }
        assert!(text.lines().all(|l| l.len() < 260), "{text}");
        // The private figure holds what the walk finds in memory (the 64 MB
        // touched above among it), give or take the walk's sampling.
        let grown = vec![1u8; 64 << 20];
        let (_, private) = larp_hle::memdiag::process();
        let w = larp_hle::memdiag::walk(&[]);
        drop(grown);
        eprintln!("private {} MB, the walk's private resident {} MB", private >> 20, w.private_resident() >> 20);
        assert!(private >= 64 << 20);
        assert!(w.private_resident() <= private + (32 << 20), "{w:?} {private}");
    }

    #[test]
    fn growth_per_minute() {
        assert_eq!(grows(10 << 20, None, 0.0), "10 MB");
        assert_eq!(grows(20 << 20, Some(10 << 20), 0.5), "20 MB (+20/min)");
    }
}
