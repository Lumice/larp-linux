//! The memory line's parts that live in this crate (`larp` `memdiag`, one
//! line every 30 s in every build): the host objects and collections the
//! layer keeps, the process's memory as the system counts it, and a walk
//! of the address space that says how much of the process's private memory
//! is the title's own, the heap's, and other allocations of the Windows
//! side, so that the rest (the graphics driver's and Wine's own native
//! allocations, which no Windows call sees) is the difference.
//!
//! Everything here reads counters or takes a lock for a `len()`; nothing
//! walks a table. The walk of the address space runs on the caller's thread
//! (the memory line's own) and is timed.

use std::sync::atomic::Ordering::Relaxed;

/// The layer's own host objects and collections, now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Layer {
    /// Host lists alive; made since the start; preludes made; never reset.
    pub lists: [u64; 4],
    /// Host lists kept idle and the upload bytes they keep; draw states
    /// kept spare.
    pub idle: [u64; 3],
    /// Lists' scratch chunks alive and bytes; of them spare, and bytes;
    /// the lists' other upload buffers alive and bytes.
    pub scratch: [u64; 6],
    /// Host buffers made since the start (count, bytes): upload, shared,
    /// card.
    pub made: [u64; 6],
    /// Host textures alive and their bytes; host copies of textures made
    /// since the start.
    pub textures: [u64; 3],
    /// Host copies of title memory alive and bytes, windows outside buffers
    /// alive and bytes, snapshot buffers kept and bytes.
    pub copies: [u64; 6],
    /// Shader containers kept and bytes, translations kept and bytes.
    pub shaders: [u64; 4],
    /// Host pipelines made and loaded from blobs since the start; title
    /// pipelines kept by key.
    pub pipelines: [u64; 3],
    /// Distinct views kept, of them free, the index's entries, resources
    /// named, placed views' shapes, entries of views without a resource
    /// kept and freed (`descriptor::views_counts`).
    pub views: [u64; 7],
    /// Objects held for a submission, small lists held, copy lists held.
    pub held: [u64; 3],
    /// The card: budget and use of its own memory, then of the PC's memory
    /// shared with it (all 0 before the device is made).
    pub card: [u64; 4],
}

/// The layer's counters now.
pub fn layer() -> Layer {
    let load = |a: &std::sync::atomic::AtomicU64| a.load(Relaxed);
    let alive = &crate::host::ALIVE;
    let lists = &crate::host::LISTS;
    let made = &crate::host::MADE;
    let pipeline = crate::pipeline::kept();
    Layer {
        lists: [load(&alive[0]), load(&lists[0]), load(&lists[1]), load(&lists[3])],
        idle: crate::list::kept_counts(),
        scratch: [
            load(&alive[1]),
            load(&alive[2]),
            load(&alive[3]),
            load(&alive[4]),
            load(&alive[6]),
            load(&alive[7]),
        ],
        made: std::array::from_fn(|i| load(&made[i])),
        textures: [
            load(&crate::resource::HOST_TEXTURES[0]),
            load(&crate::resource::HOST_TEXTURES[1]),
            load(&crate::resource::COPIES_MADE),
        ],
        copies: crate::shadow::memory(),
        shaders: pipeline,
        pipelines: [
            load(&crate::pipeline::blobs::MADE),
            load(&crate::pipeline::blobs::LOADED),
            crate::pipeline::make::shared_count(),
        ],
        views: crate::descriptor::views_counts(),
        held: crate::host::held_counts(),
        card: crate::host::host_if_made().and_then(|h| h.video_memory()).unwrap_or_default(),
    }
}

/// The process's memory as the system counts it, in bytes: working set
/// and private (`PagefileUsage`; under Wine that is the process's
/// anonymous resident memory plus its swap, from `/proc/self/status`, so it
/// holds the native side's allocations too).
pub fn process() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (c.WorkingSetSize as u64, c.PagefileUsage as u64)
}

/// Kinds of committed memory the walk tells apart.
pub const KINDS: [&str; 7] = [
    // Private at console addresses (below 1 TiB): the title's heaps and
    // its other VirtualAlloc memory (and XMemVirtualAlloc's).
    "title",
    // Private, the heap's segments (Wine: 0xFD0000 bytes each): the small
    // blocks of every Windows-side allocator that uses the process heap
    // (the layer's Rust code, vkd3d-proton's malloc, Wine's PE side).
    "heapseg",
    // Private 4 MiB allocations: the layer's windows of title memory and
    // others of that size.
    "win4m",
    // Private and write-combined: buffers shared with the card.
    "wc",
    // Other private allocations of 1 MB and more (the heap's big blocks,
    // vkd3d-proton's and the layer's own big VirtualAllocs).
    "big",
    // Other private allocations under 1 MB.
    "small",
    // Mapped (files, sections) at host addresses: not private.
    "mapped",
];

/// What the walk found: committed bytes by kind ([`KINDS`]), of them in
/// physical memory (one page asked about per [`STEP`]; mapped memory is not
/// asked about), regions seen, and the milliseconds it took.
#[derive(Clone, Copy, Debug, Default)]
pub struct Walk {
    pub committed: [u64; KINDS.len()],
    pub resident: [u64; KINDS.len()],
    pub regions: u64,
    pub ms: u64,
}

impl Walk {
    /// Private bytes in physical memory over all kinds (mapped left out):
    /// what of the process's anonymous memory the Windows side accounts for.
    pub fn private_resident(&self) -> u64 {
        self.resident[..6].iter().sum()
    }
}

/// Console addresses lie below this.
const HOST: usize = 1 << 40;
/// One page asked about stands for this much. Wine reads `/proc/self/pagemap`
/// once per page asked, holding its address-space lock; 256 KiB keeps 20 GB
/// to 80,000 reads in calls of [`BATCH`].
const STEP: usize = 256 << 10;
/// Pages asked about per call.
const BATCH: usize = 1024;

/// The kind of a committed private or mapped region: `alloc` its
/// allocation's base, `size` the allocation's whole size, `ty` and
/// `protect` the region's.
fn kind(alloc: usize, size: usize, ty: u32, protect: u32) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{MEM_IMAGE, MEM_MAPPED, PAGE_WRITECOMBINE};
    Some(if ty == MEM_IMAGE {
        return None;
    } else if ty == MEM_MAPPED {
        if alloc < HOST {
            return None;
        }
        6
    } else if alloc < HOST {
        0
    } else if size == 0xfd_0000 {
        1
    } else if size == 4 << 20 {
        2
    } else if protect & PAGE_WRITECOMBINE != 0 {
        3
    } else if size >= 1 << 20 {
        4
    } else {
        5
    })
}

/// Walks the address space, leaving out the ranges `skip` (start, length;
/// the title's placeholder reservations, where its physical pages are
/// mapped: a query of a view of gigabytes holds Wine's address-space lock
/// for its length). Console-address mapped memory (the title's physical
/// pages) is left out anyway.
pub fn walk(skip: &[(usize, usize)]) -> Walk {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_FREE, MEMORY_BASIC_INFORMATION, VirtualQuery};
    let started = std::time::Instant::now();
    let mut skip = skip.to_vec();
    skip.sort_unstable();
    // Allocation base, region start, bytes, committed, type, protection.
    type Region = (usize, usize, usize, bool, u32, u32);
    let mut regions: Vec<Region> = Vec::with_capacity(16 << 10);
    let mut at = 0usize;
    loop {
        // Out of a skipped range.
        let i = skip.partition_point(|&(s, _)| s <= at);
        if i > 0 {
            let (s, len) = skip[i - 1];
            if at < s.saturating_add(len) {
                at = s.saturating_add(len);
                continue;
            }
        }
        // SAFETY: plain data filled in by the query.
        let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        if unsafe { VirtualQuery(at as *const _, &mut m, size_of_val(&m)) } == 0 {
            break;
        }
        let base = m.BaseAddress as usize;
        let mut len = m.RegionSize;
        // A region that runs into a skipped range ends there.
        if let Some(&(s, _)) = skip.get(i)
            && s > base
            && s < base.saturating_add(len)
        {
            len = s - base;
        }
        if m.State != MEM_FREE {
            regions.push((m.AllocationBase as usize, base, len, m.State == MEM_COMMIT, m.Type, m.Protect));
        }
        let next = base.saturating_add(len);
        if next <= at {
            break;
        }
        at = next;
    }
    let mut whole: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for r in &regions {
        *whole.entry(r.0).or_default() += r.2;
    }
    let mut w = Walk { regions: regions.len() as u64, ..Walk::default() };
    let mut asked: Vec<[usize; 2]> = Vec::with_capacity(BATCH);
    let mut stands: Vec<(usize, u64)> = Vec::with_capacity(BATCH);
    for r in regions.iter().filter(|r| r.3) {
        let Some(k) = kind(r.0, whole.get(&r.0).copied().unwrap_or(0), r.4, r.5) else {
            continue;
        };
        w.committed[k] += r.2 as u64;
        if k == 6 {
            continue;
        }
        let mut offset = 0;
        while offset < r.2 {
            asked.push([r.1 + offset, 0]);
            stands.push((k, STEP.min(r.2 - offset) as u64));
            if asked.len() == BATCH {
                in_memory(&mut asked, &mut stands, &mut w.resident);
            }
            offset += STEP;
        }
    }
    if !asked.is_empty() {
        in_memory(&mut asked, &mut stands, &mut w.resident);
    }
    w.ms = started.elapsed().as_millis() as u64;
    w
}

/// Asks which of the pages in `asked` are in physical memory and adds the
/// bytes each stands for to its kind.
fn in_memory(asked: &mut Vec<[usize; 2]>, stands: &mut Vec<(usize, u64)>, present: &mut [u64; KINDS.len()]) {
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: our own process; `asked` holds that many entries of two words
    // each, as the call fills them in.
    let ok = unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), asked.as_mut_ptr().cast(), (asked.len() * 16) as u32) } != 0;
    if ok {
        for (a, &(kind, bytes)) in asked.iter().zip(stands.iter()) {
            // Bit 0 of the answer: the page is in the process's memory.
            if a[1] & 1 != 0 {
                present[kind] += bytes;
            }
        }
    }
    asked.clear();
    stands.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_place_and_size() {
        use windows_sys::Win32::System::Memory::{MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, PAGE_READWRITE, PAGE_WRITECOMBINE};
        let host = 1usize << 44;
        assert_eq!(kind(0x10_0000_0000, 1 << 30, MEM_PRIVATE, PAGE_READWRITE), Some(0));
        assert_eq!(kind(0x10_0000_0000, 1 << 30, MEM_MAPPED, PAGE_READWRITE), None);
        assert_eq!(kind(host, 0xfd_0000, MEM_PRIVATE, PAGE_READWRITE), Some(1));
        assert_eq!(kind(host, 4 << 20, MEM_PRIVATE, PAGE_READWRITE), Some(2));
        assert_eq!(kind(host, 8 << 20, MEM_PRIVATE, PAGE_READWRITE | PAGE_WRITECOMBINE), Some(3));
        assert_eq!(kind(host, 8 << 20, MEM_PRIVATE, PAGE_READWRITE), Some(4));
        assert_eq!(kind(host, 64 << 10, MEM_PRIVATE, PAGE_READWRITE), Some(5));
        assert_eq!(kind(host, 64 << 10, MEM_MAPPED, PAGE_READWRITE), Some(6));
        assert_eq!(kind(host, 64 << 10, MEM_IMAGE, PAGE_READWRITE), None);
    }

    /// A private allocation of ours, touched, is found committed and in
    /// memory; skipped, it is not found at all.
    #[test]
    fn walk_finds_and_skips() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        const LEN: usize = 24 << 20;
        // SAFETY: a fresh allocation of our own, freed below.
        let at = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        // SAFETY: committed above.
        unsafe { std::ptr::write_bytes(at as *mut u8, 1, LEN) };
        let all = walk(&[]);
        let big = |w: &Walk| if at < HOST { w.committed[0] } else { w.committed[4] };
        let big_resident = |w: &Walk| if at < HOST { w.resident[0] } else { w.resident[4] };
        assert!(big(&all) >= LEN as u64, "{all:?}");
        assert!(big_resident(&all) >= LEN as u64, "{all:?}");
        let skipped = walk(&[(at, LEN)]);
        assert!(big(&all) - big(&skipped) >= LEN as u64, "{all:?} {skipped:?}");
        eprintln!("walk of the test process: {} regions in {} ms", all.regions, all.ms);
        // SAFETY: ours, made above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    #[test]
    fn layer_counts_before_any_device() {
        let l = layer();
        assert_eq!(l.card, [0; 4]);
        let (working, private) = process();
        assert!(working > 0 && private > 0);
    }
}
