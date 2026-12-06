//! The vehicles' two-layer GPU buffer pool ("standard_vehicle_2lyr_compute",
//! `larp_game::hooks::VehFreeList`): its list walks capped, opt-in.
//!
//! Runs play-20261205-154606 and play-20261206-183355 froze for good: a
//! title job thread walked the pool's free list in `sub_142626830` (first
//! fit) at full CPU for 22 s with the same registers, holding the title
//! lock at title+0x76B8E70, until the title's 30 s watchdog ended the
//! process. The walk's only ways out are "found" and the sentinel, so the
//! free list held a loop that missed the sentinel. Its twin
//! `sub_142626930` (last fit, backward) and the backward walk of the
//! address list in the free path `sub_140AD5100` have the same shape.
//!
//! - `LARP_VEH_FREELIST_GUARD=1`: the three functions are detoured. Before
//!   the title's own walk, the same walk is made here, at most once over
//!   each node (the pool's node count, `dword_14908F01C`). If it ends as the
//!   title's would, the title's function runs as it was. If it comes back
//!   to a node, or would read a node past the table, the title's function
//!   is not run: the allocs return 0, the title's own "no room" (their
//!   callers `sub_140BC0530` / `sub_140BC0670` try once more and leave the
//!   vehicle's record without that buffer, `+12` / `+14` zero, which
//!   `sub_140BC0750` and `sub_14082C970` take as "nothing to draw with"),
//!   and the free returns without freeing (its callers ignore its result;
//!   the block stays taken). A warning says so with the loop's nodes, the
//!   first time and then at 2, 4, 8, ... times; the node table and the
//!   pool's globals go to `stalls.log` in `LARP_DATA_DIR` (the run's
//!   `larp-stalls.log`), once a run. The guard also says when an alloc is
//!   asked for an owner node that is still linked (see below; once, then
//!   at powers of two, with a dump of its own the first time).
//! - `LARP_VEH_REALLOC_FREE=1` (implies the guard): an alloc for an owner
//!   node that is still linked frees it first (through the guarded free),
//!   and returns "no room" if that free is refused.
//!
//! Why the second switch: `sub_140BC0380` grows a record's block in three
//! steps, each under the lock on its own: an unlocked size check, the free
//! (`sub_140BC04D0`, which does nothing when the record's size word is
//! already 0), then the alloc (`sub_140BC0530`, which zeroes that word and
//! links the owner node in again without asking whether it is still
//! linked). Two job threads on the same record can run them as A free,
//! B free (nothing), A alloc, B alloc: the owner node is then linked twice
//! in the address list. A model of the title's alloc and free (this
//! module's tests) never corrupts the lists without such a double alloc,
//! and with them it reaches free-list loops and endless free walks; with
//! the free-first rule it stays sound. That race is not seen in a run yet:
//! the guard's "still linked" line is what would show it.
//!
//! Every writer of the lists holds the title lock (title+0x76B8E70) and so
//! do the callers of all three functions, so the walk made here reads the
//! lists as the title's own will. With neither switch on nothing is placed.

use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// Bytes of one node.
const NODE: usize = 20;
/// A link that names no node.
const NONE: u16 = 0xFFFF;
/// Nodes the log line names, at most.
const NAMED: usize = 16;

/// One node of the table: `{u16 addr_next, u16 addr_prev, u16 free_next,
/// u16 free_prev, u32 offset, u32 size, u16, u16}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Node {
    addr_next: u16,
    addr_prev: u16,
    free_next: u16,
    free_prev: u16,
    offset: u32,
    size: u32,
    tail: u32,
}

impl Node {
    fn read(bytes: &[u8]) -> Self {
        let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        Self {
            addr_next: u16_at(0),
            addr_prev: u16_at(2),
            free_next: u16_at(4),
            free_prev: u16_at(6),
            offset: u32_at(8),
            size: u32_at(12),
            tail: u32_at(16),
        }
    }

    /// Not in either list: what `sub_140AD5100` returns early on (size 0,
    /// every link none), and what an unused node is.
    fn unlinked(&self) -> bool {
        self.size == 0 && [self.addr_next, self.addr_prev, self.free_next, self.free_prev] == [NONE; 4]
    }

    fn text(&self, index: u16) -> String {
        format!(
            "{index}: offset={} size={} addr={}<>{} free={}<>{}",
            self.offset,
            self.size,
            link(self.addr_prev),
            link(self.addr_next),
            link(self.free_prev),
            link(self.free_next)
        )
    }
}

fn link(at: u16) -> String {
    if at == NONE { "-".to_owned() } else { at.to_string() }
}

/// The pool as the title's globals give it, read under its lock.
#[derive(Debug, Clone, Copy)]
struct Pool<'a> {
    nodes: &'a [u8],
    first_free: u16,
    head: u16,
    sentinel: u16,
}

impl Pool<'_> {
    fn count(&self) -> usize {
        self.nodes.len() / NODE
    }

    fn node(&self, at: u16) -> Option<Node> {
        let at = usize::from(at);
        (at < self.count()).then(|| Node::read(&self.nodes[at * NODE..(at + 1) * NODE]))
    }

    /// A free-block node (`sub_140AD52D0`).
    fn is_free(&self, at: u16) -> bool {
        at >= self.first_free && at != self.head && at != self.sentinel
    }
}

/// What a walk does at a node.
enum Step {
    /// The title's walk ends here.
    Stop,
    /// It goes on to this node.
    Next(u16),
}

/// How a walk the title is about to make would go.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Walk {
    /// It ends (or is not made).
    Ends,
    /// It comes back to a node: `path` from its start, the loop from
    /// `path[from]` on.
    Loops { path: Vec<u16>, from: usize },
    /// It would read node `index` (past the table, or not one a walk may
    /// end on) after `after` (`None`: the first read).
    Off { index: u16, after: Option<u16> },
}

/// The walk from `start`, as `step` goes at each node, made at most once
/// over each node (no allocation unless it does not end).
fn walk(pool: &Pool, start: u16, step: impl Fn(&Node) -> Step) -> Walk {
    let mut at = start;
    let mut prev = None;
    for _ in 0..=pool.count() {
        let Some(node) = pool.node(at) else {
            return Walk::Off { index: at, after: prev };
        };
        match step(&node) {
            Step::Stop => return Walk::Ends,
            Step::Next(next) => {
                prev = Some(at);
                at = next;
            }
        }
    }
    // More steps than nodes: it came back to one. Again, keeping the path.
    let mut seen = vec![usize::MAX; pool.count()];
    let mut path = Vec::new();
    let mut at = start;
    loop {
        let i = usize::from(at);
        if seen[i] != usize::MAX {
            return Walk::Loops { from: seen[i], path };
        }
        seen[i] = path.len();
        path.push(at);
        match pool.node(at).map(|n| step(&n)) {
            Some(Step::Next(next)) if usize::from(next) < pool.count() => at = next,
            // Not reached: the first walk did not end.
            _ => return Walk::Ends,
        }
    }
}

/// `sub_142626830(owner, size)`'s walk: from the head's `free_next`, the
/// first block of `size` or more, or the sentinel. The loop compares the
/// sign-extended link with the zero-extended sentinel; the first test is
/// of 16 bits.
fn first_fit(pool: &Pool, size: u32) -> Walk {
    let Some(head) = pool.node(pool.head) else {
        return Walk::Off { index: pool.head, after: None };
    };
    if head.free_next == pool.sentinel {
        return Walk::Ends;
    }
    let sentinel = u32::from(pool.sentinel);
    walk(pool, head.free_next, |n| {
        if n.size >= size || n.free_next as i16 as i32 as u32 == sentinel {
            Step::Stop
        } else {
            Step::Next(n.free_next)
        }
    })
}

/// `sub_142626930(owner, size)`'s walk: from the sentinel's `free_prev`
/// back to the head, the last block of `size` or more.
fn last_fit(pool: &Pool, size: u32) -> Walk {
    let Some(sentinel) = pool.node(pool.sentinel) else {
        return Walk::Off { index: pool.sentinel, after: None };
    };
    if sentinel.free_prev == pool.head {
        return Walk::Ends;
    }
    let head = u32::from(pool.head);
    walk(pool, sentinel.free_prev, |n| {
        if n.size >= size || n.free_prev as i16 as i32 as u32 == head {
            Step::Stop
        } else {
            Step::Next(n.free_prev)
        }
    })
}

/// `sub_140AD5100(owner)`'s walk: none if the node is not linked or an
/// address neighbour is a free block (it merges instead); else from its
/// `addr_prev` back past owner nodes to the free block or the head the
/// new block is linked in after. The walk in the title reads the lists
/// after the new block took the owner's place; it goes the same way
/// except that it stops at the new block where this one would go on
/// through the owner, so this one ending means the title's does.
fn free_walk(pool: &Pool, owner: u16) -> Walk {
    let Some(node) = pool.node(owner) else {
        return Walk::Off { index: owner, after: None };
    };
    if node.unlinked() {
        return Walk::Ends;
    }
    for neighbour in [node.addr_prev, node.addr_next] {
        if pool.node(neighbour).is_none() {
            return Walk::Off { index: neighbour, after: Some(owner) };
        }
    }
    if pool.is_free(node.addr_prev) || pool.is_free(node.addr_next) {
        return Walk::Ends;
    }
    // The node the walk ends on, and the one before it.
    let mut end = (node.addr_prev, owner);
    if node.addr_prev < pool.first_free {
        let first_free = pool.first_free;
        let found = walk(pool, node.addr_prev, |n| {
            if n.addr_prev >= first_free { Step::Stop } else { Step::Next(n.addr_prev) }
        });
        if found != Walk::Ends {
            return found;
        }
        // Again to its end: it ended, so in at most a node count of steps.
        let mut at = node.addr_prev;
        while at < first_free {
            let prev = pool.node(at).map_or(NONE, |n| n.addr_prev);
            end = (prev, at);
            at = prev;
        }
    }
    // It ends on a free block or the head, whose free_next is a node.
    let (at, after) = end;
    match pool.node(at) {
        Some(n) if at != pool.sentinel && pool.node(n.free_next).is_some() => Walk::Ends,
        _ => Walk::Off { index: at, after: Some(after) },
    }
}

/// Nodes two or more others name as their next in a list: `(node, by)`,
/// at most [`NAMED`]. In a sound pool there are none.
fn named_twice(pool: &Pool, next: impl Fn(&Node) -> u16) -> Vec<(u16, Vec<u16>)> {
    let mut by: Vec<Vec<u16>> = vec![Vec::new(); pool.count()];
    for i in 0..pool.count() {
        let n = pool.node(i as u16).unwrap();
        let to = next(&n);
        if !n.unlinked() && usize::from(to) < pool.count() {
            by[usize::from(to)].push(i as u16);
        }
    }
    by.into_iter()
        .enumerate()
        .filter(|(_, by)| by.len() > 1)
        .map(|(i, by)| (i as u16, by))
        .take(NAMED)
        .collect()
}

/// The log line's account of a walk that does not end.
fn describe(pool: &Pool, found: &Walk) -> String {
    match found {
        Walk::Ends => "it ends".to_owned(),
        Walk::Loops { path, from } => {
            let cycle = &path[*from..];
            let named: Vec<String> = cycle.iter().take(NAMED).map(|&i| pool.node(i).unwrap().text(i)).collect();
            format!(
                "it comes back to node {} after {} steps: a loop of {} nodes{} [{}]",
                cycle[0],
                path.len(),
                cycle.len(),
                if cycle.len() > NAMED { format!(", the first {NAMED}") } else { String::new() },
                named.join("; ")
            )
        }
        Walk::Off { index, after } => match after {
            Some(a) => format!(
                "it would read node {} (of {}) after node {}",
                link(*index),
                pool.count(),
                pool.node(*a).map_or_else(|| a.to_string(), |n| n.text(*a))
            ),
            None => format!("it would start at node {} (of {})", link(*index), pool.count()),
        },
    }
}

/// The node table and the pool's globals, as text for `stalls.log`.
/// Unused nodes are counted, not listed.
fn dump_text(why: &str, header_rva: usize, header: &[u8], pool: &Pool) -> String {
    let mut text = format!(
        "veh pool dump (LARP_VEH_FREELIST_GUARD): {why}\n  globals at title+{header_rva:#x}: {}\n  \
         nodes={} first_free={} head={} sentinel={}\n",
        header.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        pool.count(),
        pool.first_free,
        pool.head,
        pool.sentinel
    );
    for (what, list) in [("addr_next", named_twice(pool, |n| n.addr_next)), ("free_next", named_twice(pool, |n| n.free_next))] {
        for (node, by) in list {
            let _ = writeln!(text, "  node {node} is the {what} of {by:?}");
        }
    }
    let _ = writeln!(text, "  node addr_next addr_prev free_next free_prev offset size tail");
    let mut unused = 0;
    for i in 0..pool.count() {
        let n = pool.node(i as u16).unwrap();
        if n.unlinked() && n.offset == 0 && n.tail == 0 {
            unused += 1;
            continue;
        }
        let _ = writeln!(
            text,
            "  {i} {} {} {} {} {} {} {:#x}",
            link(n.addr_next),
            link(n.addr_prev),
            link(n.free_next),
            link(n.free_prev),
            n.offset,
            n.size,
            n.tail
        );
    }
    let _ = writeln!(text, "  ({unused} unused nodes not listed: size 0, every link none, offset 0)");
    text
}

/// Whether a switch is on: `1`.
fn on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether to say a count's line: the first, then at powers of two.
fn say(count: u64) -> bool {
    count.is_power_of_two()
}

/// Where the pool's globals are in the image, and the switches.
struct Places {
    base: usize,
    count: usize,
    table: usize,
    first_free: usize,
    head: usize,
    sentinel: usize,
    header: usize,
    header_len: usize,
    realloc_free: bool,
}

static PLACES: OnceLock<Places> = OnceLock::new();
/// The three functions as they were.
static FIRST_FIT: AtomicUsize = AtomicUsize::new(0);
static LAST_FIT: AtomicUsize = AtomicUsize::new(0);
static FREE: AtomicUsize = AtomicUsize::new(0);
/// Walks refused, allocs for a linked owner, and the dumps written.
static REFUSED: AtomicU64 = AtomicU64::new(0);
static LINKED: AtomicU64 = AtomicU64::new(0);
static DUMPED_LOOP: AtomicBool = AtomicBool::new(false);
static DUMPED_LINKED: AtomicBool = AtomicBool::new(false);

/// Runs `f` with the pool as the title's globals give it now; `None` before
/// the title made it.
///
/// # Safety
/// Called under the pool's lock (title+0x76B8E70), by a caller of one of
/// the three functions.
unsafe fn with_pool<T>(p: &Places, f: impl FnOnce(&Pool, &[u8]) -> T) -> Option<T> {
    // SAFETY: the title's globals in its mapped image; the lock is held, so
    // nothing writes them meanwhile.
    unsafe {
        let count = ((p.base + p.count) as *const u32).read() as usize;
        let table = ((p.base + p.table) as *const usize).read();
        if table == 0 || count == 0 || count > usize::from(u16::MAX) {
            return None;
        }
        let pool = Pool {
            nodes: std::slice::from_raw_parts(table as *const u8, count * NODE),
            first_free: ((p.base + p.first_free) as *const u16).read(),
            head: ((p.base + p.head) as *const u16).read(),
            sentinel: ((p.base + p.sentinel) as *const u16).read(),
        };
        let header = std::slice::from_raw_parts((p.base + p.header) as *const u8, p.header_len);
        Some(f(&pool, header))
    }
}

/// Appends `text` to `stalls.log` in `LARP_DATA_DIR` (the runner copies it
/// into the run as `larp-stalls.log`), as larp-gpu's stall reports do.
fn to_stalls_log(text: &str) {
    use std::io::Write;
    let Some(dir) = std::env::var_os("LARP_DATA_DIR") else {
        tracing::warn!("veh pool: no LARP_DATA_DIR, so no dump");
        return;
    };
    let path = std::path::Path::new(&dir).join("stalls.log");
    match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(mut file) => {
            let _ = file.write_all(text.as_bytes());
            tracing::warn!("veh pool: the node table and the pool's globals are in {} (larp-stalls.log in the run)", path.display());
        }
        Err(e) => tracing::warn!("veh pool: no dump: {}: {e}", path.display()),
    }
}

/// A walk that would not end: said, dumped once, counted.
fn refused(what: &str, pool: &Pool, header: &[u8], p: &Places, found: &Walk) {
    let count = REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
    let account = describe(pool, found);
    if say(count) {
        tracing::warn!(
            "veh pool: {what}: {account}; not run, the title gets its own \"no room\" (or the block stays taken) \
             (LARP_VEH_FREELIST_GUARD; {count} walks refused this run)"
        );
    }
    if !DUMPED_LOOP.swap(true, Ordering::Relaxed) {
        to_stalls_log(&dump_text(&format!("{what}: {account}"), p.header, header, pool));
    }
}

/// The guarded free: `Ok` when the title's free ran (or had nothing to do),
/// `Err` when its walk would not have ended and it did not run.
///
/// # Safety
/// As [`with_pool`].
unsafe fn free_checked(p: &Places, owner: u64) -> Result<u64, ()> {
    // SAFETY: by contract.
    let refuse = unsafe {
        with_pool(p, |pool, header| {
            let found = free_walk(pool, owner as u16);
            let refuse = found != Walk::Ends;
            if refuse {
                refused(&format!("the free of owner node {} (sub_140AD5100)", owner as u16), pool, header, p, &found);
            }
            refuse
        })
    };
    if refuse == Some(true) {
        return Err(());
    }
    // SAFETY: the function as it was, with its own argument.
    let original: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(FREE.load(Ordering::Acquire)) };
    Ok(original(owner))
}

/// In place of `sub_140AD5100(owner)`.
extern "system" fn freed(owner: u64) -> u64 {
    let p = PLACES.get().expect("placed after the places");
    // SAFETY: the title's callers hold the lock.
    unsafe { free_checked(p, owner) }.unwrap_or(0)
}

/// An alloc (first or last fit): the owner's state looked at, then the
/// walk; the title's function runs if it would end.
fn alloc(original: &AtomicUsize, which: &str, owner: u64, size: u64, walk_of: fn(&Pool, u32) -> Walk) -> u64 {
    let p = PLACES.get().expect("placed after the places");
    let index = owner as u16;
    // SAFETY: the title's callers hold the lock.
    let linked = unsafe { with_pool(p, |pool, header| pool.node(index).filter(|n| !n.unlinked()).map(|n| (n, header.to_vec()))) }.flatten();
    if let Some((node, header)) = linked {
        let count = LINKED.fetch_add(1, Ordering::Relaxed) + 1;
        let what = format!(
            "an alloc ({which}) of {size} for owner node {} that is still linked, never freed ({count} this run)",
            node.text(index)
        );
        if say(count) {
            tracing::warn!(
                "veh pool: {what}: {} (LARP_VEH_FREELIST_GUARD)",
                if p.realloc_free {
                    "it is freed first (LARP_VEH_REALLOC_FREE)"
                } else {
                    "linking it again breaks the pool's lists (LARP_VEH_REALLOC_FREE=1 frees it first)"
                }
            );
        }
        if !DUMPED_LINKED.swap(true, Ordering::Relaxed) {
            // SAFETY: as above.
            unsafe { with_pool(p, |pool, _| to_stalls_log(&dump_text(&what, p.header, &header, pool))) };
        }
        if p.realloc_free {
            // SAFETY: as above.
            if unsafe { free_checked(p, owner) }.is_err() {
                return 0;
            }
        }
    }
    // SAFETY: as above.
    let refuse = unsafe {
        with_pool(p, |pool, header| {
            let found = walk_of(pool, size as u32);
            let refuse = found != Walk::Ends;
            if refuse {
                refused(&format!("the alloc ({which}) of {} for owner node {index}", size as u32), pool, header, p, &found);
            }
            refuse
        })
    };
    if refuse == Some(true) {
        return 0;
    }
    // SAFETY: the function as it was, with its own arguments.
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    original(owner, size)
}

/// In place of `sub_142626830(owner, size) -> found`.
extern "system" fn first_fit_alloc(owner: u64, size: u64) -> u64 {
    alloc(&FIRST_FIT, "first fit, sub_142626830", owner, size, first_fit)
}

/// In place of `sub_142626930(owner, size) -> found`.
extern "system" fn last_fit_alloc(owner: u64, size: u64) -> u64 {
    alloc(&LAST_FIT, "last fit, sub_142626930", owner, size, last_fit)
}

/// Detours the pool's two allocs and its free in the image at `base`, if a
/// switch is on and it is a build we have them for. Call before the title
/// runs.
pub fn install(blake3_hex: &str, base: usize) {
    let guard = on(std::env::var("LARP_VEH_FREELIST_GUARD").ok().as_deref());
    let realloc_free = on(std::env::var("LARP_VEH_REALLOC_FREE").ok().as_deref());
    if !guard && !realloc_free {
        return;
    }
    if realloc_free && !guard {
        tracing::info!("veh pool: LARP_VEH_REALLOC_FREE frees through the guarded free: LARP_VEH_FREELIST_GUARD is on too");
    }
    let Some(v) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.veh_free_list) else {
        tracing::warn!("hook: none for this build (vehicle buffer pool): no LARP_VEH_FREELIST_GUARD");
        return;
    };
    let _ = PLACES.set(Places {
        base,
        count: v.count,
        table: v.table,
        first_free: v.first_free,
        head: v.head,
        sentinel: v.sentinel,
        header: v.header,
        header_len: v.header_len,
        realloc_free,
    });
    // The free first: the allocs call it.
    let placed = [
        (&v.free, freed as *const () as usize, &FREE, "free sub_140AD5100"),
        (&v.first_fit, first_fit_alloc as *const () as usize, &FIRST_FIT, "first fit sub_142626830"),
        (&v.last_fit, last_fit_alloc as *const () as usize, &LAST_FIT, "last fit sub_142626930"),
    ]
    .into_iter()
    .filter(|&(f, hook, original, name)| {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`; the entry is
        // compared by the call; the hook has the function's signature; no title code runs yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("hook: vehicle buffer pool {name} at title+{:#x} not placed: {e}", f.rva);
                false
            }
        }
    })
    .count();
    if FREE.load(Ordering::Acquire) == 0 {
        // The allocs' free-first calls the function itself.
        FREE.store(base + v.free.rva, Ordering::Release);
    }
    tracing::info!(
        "veh pool: walks of the vehicle buffer pool's lists are capped at its node count; a walk that would not end \
         is not run and the title gets \"no room\" (LARP_VEH_FREELIST_GUARD; {placed} of 3 functions detoured; \
         allocs for a still-linked owner node {})",
        if realloc_free { "free it first (LARP_VEH_REALLOC_FREE)" } else { "are said, not changed" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pool's lists as the title keeps them, in memory: a model of
    /// `sub_145BA9270` (init), `sub_142626830` (alloc), `sub_140AD5100`
    /// with `sub_140AD52F0` (free, merge), from their disassembly.
    struct Model {
        nodes: Vec<Node>,
        first_free: u16,
        head: u16,
        sentinel: u16,
        /// What a write past the table lands on (the title's would land
        /// on whatever lies there).
        outside: Node,
    }

    const UNUSED: Node =
        Node { addr_next: NONE, addr_prev: NONE, free_next: NONE, free_prev: NONE, offset: 0, size: 0, tail: 0 };

    impl Model {
        fn new(records: u16, arena: u32) -> Self {
            let count = 4 * records + 3;
            let mut m = Self {
                nodes: vec![UNUSED; usize::from(count)],
                first_free: 2 * records,
                head: count - 2,
                sentinel: count - 1,
                outside: UNUSED,
            };
            let (h, s, b) = (m.head, m.sentinel, m.first_free);
            m.n(h).free_next = b;
            m.n(h).addr_next = b;
            m.n(s).free_prev = b;
            m.n(s).addr_prev = b;
            *m.n(b) = Node { addr_next: s, addr_prev: h, free_next: s, free_prev: h, offset: 0, size: arena, tail: 0 };
            m
        }

        fn n(&mut self, at: u16) -> &mut Node {
            match self.nodes.get_mut(usize::from(at)) {
                Some(n) => n,
                None => &mut self.outside,
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut b = Vec::new();
            for n in &self.nodes {
                for v in [n.addr_next, n.addr_prev, n.free_next, n.free_prev] {
                    b.extend(v.to_le_bytes());
                }
                b.extend(n.offset.to_le_bytes());
                b.extend(n.size.to_le_bytes());
                b.extend(n.tail.to_le_bytes());
            }
            b
        }

        fn check<T>(&self, f: impl FnOnce(&Pool) -> T) -> T {
            let bytes = self.bytes();
            f(&Pool { nodes: &bytes, first_free: self.first_free, head: self.head, sentinel: self.sentinel })
        }

        fn unlink_free(&mut self, v: u16) {
            let (p, nx) = (self.n(v).free_prev, self.n(v).free_next);
            self.n(p).free_next = nx;
            self.n(nx).free_prev = p;
            let n = self.n(v);
            (n.addr_next, n.addr_prev, n.free_next, n.free_prev) = (NONE, NONE, NONE, NONE);
        }

        /// `sub_142626830`; `None` where the title would not come back.
        fn alloc(&mut self, a: u16, size: u32) -> Option<bool> {
            if self.check(|p| first_fit(p, size)) != Walk::Ends {
                return None;
            }
            let mut v = self.n(self.head).free_next;
            if v == self.sentinel {
                return Some(false);
            }
            while self.n(v).size < size {
                v = self.n(v).free_next;
                if v == self.sentinel {
                    return Some(false);
                }
            }
            let exact = self.n(v).size == size;
            self.n(a).size = size;
            self.n(v).size -= size;
            self.n(a).offset = self.n(v).offset;
            self.n(v).offset += size;
            let vp = self.n(v).addr_prev;
            self.n(a).addr_prev = vp;
            self.n(vp).addr_next = a;
            if exact {
                let vn = self.n(v).addr_next;
                self.n(a).addr_next = vn;
                self.n(vn).addr_prev = a;
                self.unlink_free(v);
            } else {
                self.n(a).addr_next = v;
                self.n(v).addr_prev = a;
            }
            Some(true)
        }

        fn is_free(&self, x: u16) -> bool {
            x >= self.first_free && x != self.head && x != self.sentinel
        }

        fn merge(&mut self, a1: u16, a2: u16) {
            let gone = if a1 < self.first_free {
                self.n(a2).size += self.n(a1).size;
                self.n(a2).offset = self.n(a1).offset;
                self.n(a1).size = 0;
                let p = self.n(a1).addr_prev;
                self.n(a2).addr_prev = p;
                self.n(p).addr_next = a2;
                a1
            } else {
                self.n(a1).size += self.n(a2).size;
                self.n(a2).size = 0;
                let nx = self.n(a2).addr_next;
                self.n(a1).addr_next = nx;
                self.n(nx).addr_prev = a1;
                if a2 >= self.first_free {
                    let f = self.n(a2).free_next;
                    self.n(a1).free_next = f;
                    self.n(f).free_prev = a1;
                }
                a2
            };
            let n = self.n(gone);
            (n.addr_next, n.addr_prev, n.free_next, n.free_prev) = (NONE, NONE, NONE, NONE);
        }

        /// `sub_140AD5100`; `None` where the title would not come back or
        /// would write past the table.
        fn free(&mut self, a: u16) -> Option<()> {
            if self.check(|p| free_walk(p, a)) != Walk::Ends {
                return None;
            }
            let n = *self.n(a);
            if n.unlinked() {
                return Some(());
            }
            let (prev, next) = (n.addr_prev, n.addr_next);
            if self.is_free(prev) {
                self.merge(prev, a);
                if self.is_free(next) {
                    self.merge(prev, next);
                }
                return Some(());
            }
            if self.is_free(next) {
                self.merge(a, next);
                return Some(());
            }
            let r = (self.first_free..self.sentinel).find(|&r| self.nodes[usize::from(r)].size == 0)?;
            if r == self.head {
                return None;
            }
            self.n(r).size = n.size;
            self.n(r).offset = n.offset;
            self.n(a).size = 0;
            self.n(r).addr_next = next;
            self.n(r).addr_prev = prev;
            self.n(a).addr_next = NONE;
            self.n(a).addr_prev = NONE;
            self.n(prev).addr_next = r;
            self.n(next).addr_prev = r;
            let mut i = prev;
            while i < self.first_free {
                i = self.n(i).addr_prev;
            }
            let f = self.n(i).free_next;
            self.n(r).free_prev = i;
            self.n(r).free_next = f;
            self.n(i).free_next = r;
            self.n(f).free_prev = r;
            Some(())
        }

        /// Every free block reachable from the head, the sentinel at the end.
        fn sound(&self) -> bool {
            self.check(|p| {
                let mut at = p.node(p.head).unwrap().free_next;
                for _ in 0..p.count() {
                    if at == p.sentinel {
                        return true;
                    }
                    match p.node(at) {
                        Some(n) => at = n.free_next,
                        None => return false,
                    }
                }
                false
            })
        }
    }

    /// A small deterministic generator (xorshift).
    struct Rand(u64);
    impl Rand {
        fn next(&mut self, below: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % below
        }
    }

    /// How a model run ended.
    #[derive(Debug)]
    enum End {
        /// Sound after every step.
        Sound,
        /// The lists broke (a free-list loop, a link past the table) and no
        /// walk was refused yet.
        Broken,
        /// The guard refused a walk: alloc (true) or free (false), and how.
        Refused(bool, Walk),
    }

    /// 400 random allocs and frees over 16 owner nodes; with `double`,
    /// sometimes an alloc for a node still linked (the race), and with
    /// `free_first`, the alloc frees such a node first. With `on_broken`
    /// it goes on after the lists broke, until a walk is refused.
    fn run(seed: u64, double: bool, free_first: bool, on_broken: bool) -> End {
        let mut m = Model::new(8, 2000);
        let mut r = Rand(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut broken = false;
        for _ in 0..400 {
            let o = r.next(16) as u16;
            let size = 1 + r.next(199) as u32;
            let linked = !m.nodes[usize::from(o)].unlinked();
            let mut free = linked;
            if linked && double && r.next(50) == 0 {
                if free_first && m.free(o).is_none() {
                    return End::Refused(false, m.check(|p| free_walk(p, o)));
                }
                free = false;
            }
            let came_back = if free { m.free(o) } else { m.alloc(o, size).map(|_| ()) };
            if came_back.is_none() {
                return End::Refused(!free, m.check(|p| if free { free_walk(p, o) } else { first_fit(p, size) }));
            }
            if !m.sound() {
                broken = true;
                if !on_broken {
                    return End::Broken;
                }
            }
        }
        if broken { End::Broken } else { End::Sound }
    }

    #[test]
    fn the_model_stays_sound_without_a_double_alloc() {
        for seed in 0..200 {
            let end = run(seed, false, false, false);
            assert!(matches!(end, End::Sound), "seed {seed}: {end:?}");
        }
    }

    #[test]
    fn a_double_alloc_breaks_the_lists_and_freeing_first_does_not() {
        let broken = (0..200).filter(|&seed| !matches!(run(seed, true, false, false), End::Sound)).count();
        assert!(broken > 100, "{broken} of 200 runs broke");
        for seed in 0..200 {
            let end = run(seed, true, true, false);
            assert!(matches!(end, End::Sound), "seed {seed}: {end:?}");
        }
    }

    #[test]
    fn the_guard_refuses_the_loops_a_double_alloc_makes() {
        let ends: Vec<End> = (0..200).map(|seed| run(seed, true, false, true)).collect();
        let alloc_loops = ends.iter().filter(|e| matches!(e, End::Refused(true, Walk::Loops { .. }))).count();
        let free_refused = ends.iter().filter(|e| matches!(e, End::Refused(false, _))).count();
        assert!(alloc_loops > 0, "no alloc walk loop in 200 runs: {ends:?}");
        assert!(free_refused > 0, "no free walk refused in 200 runs");
        // The loop named is one: its first node is where it came back to.
        for end in &ends {
            if let End::Refused(_, Walk::Loops { path, from }) = end {
                let last = *path.last().unwrap();
                assert!(path[*from..].contains(&last));
            }
        }
        // The forward and backward walks of a sound pool end, found or not.
        let mut sound = Model::new(4, 1000);
        sound.alloc(0, 100).unwrap();
        sound.alloc(1, 100).unwrap();
        assert_eq!(sound.check(|p| first_fit(p, 10)), Walk::Ends);
        assert_eq!(sound.check(|p| first_fit(p, 5000)), Walk::Ends);
        assert_eq!(sound.check(|p| last_fit(p, 5000)), Walk::Ends);
    }

    /// A table of free blocks linked 2 -> 3 -> 4 -> 2 (forward) and the
    /// same backward, head 5, sentinel 6, the head's links into the loop.
    fn looped() -> Model {
        let mut m = Model::new(1, 0);
        m.nodes = vec![UNUSED; 7];
        (m.first_free, m.head, m.sentinel) = (2, 5, 6);
        for (i, next, prev) in [(2u16, 3u16, 4u16), (3, 4, 2), (4, 2, 3)] {
            *m.n(i) = Node { addr_next: next, addr_prev: prev, free_next: next, free_prev: prev, offset: 0, size: 10, tail: 0 };
        }
        m.n(5).free_next = 2;
        m.n(6).free_prev = 4;
        m
    }

    #[test]
    fn both_fits_refuse_a_loop_and_name_its_nodes() {
        let m = looped();
        assert_eq!(m.check(|p| first_fit(p, 11)), Walk::Loops { path: vec![2, 3, 4], from: 0 });
        assert_eq!(m.check(|p| last_fit(p, 11)), Walk::Loops { path: vec![4, 3, 2], from: 0 });
        // Room in the loop: the title's walk stops at the first block.
        assert_eq!(m.check(|p| first_fit(p, 10)), Walk::Ends);
        let text = m.check(|p| describe(p, &first_fit(p, 11)));
        assert!(text.contains("a loop of 3 nodes"), "{text}");
        assert!(text.contains("2: offset=0 size=10 addr=4<>3 free=4<>3"), "{text}");
    }

    #[test]
    fn a_link_past_the_table_is_refused() {
        let mut m = looped();
        m.n(3).free_next = 40;
        assert_eq!(m.check(|p| first_fit(p, 11)), Walk::Off { index: 40, after: Some(3) });
        m.n(5).free_next = NONE;
        assert_eq!(m.check(|p| first_fit(p, 11)), Walk::Off { index: NONE, after: None });
    }

    #[test]
    fn the_free_walk_ends_at_a_free_block_or_the_head() {
        // Owners 0..7 (four records), arena 1000: 0, 1, 2 allocated in
        // address order, the rest free.
        let mut m = Model::new(4, 1000);
        for o in 0..3 {
            m.alloc(o, 100).unwrap();
        }
        // Owner 1: neighbours 0 and 2 are owners, so it walks to the head.
        assert_eq!(m.check(|p| free_walk(p, 1)), Walk::Ends);
        // Owner 2: next is the free block, so it merges and does not walk.
        assert_eq!(m.check(|p| free_walk(p, 2)), Walk::Ends);
        // Not linked: nothing to do.
        assert_eq!(m.check(|p| free_walk(p, 5)), Walk::Ends);
        m.free(1).unwrap();
        assert!(m.sound());
    }

    #[test]
    fn the_free_walk_refuses_a_loop_of_owners_and_an_end_on_the_sentinel() {
        let mut m = Model::new(4, 1000);
        for o in 0..3 {
            m.alloc(o, 100).unwrap();
        }
        // 1's walk goes 0 -> ...; make 0's addr_prev 1 (a loop of owners).
        m.n(0).addr_prev = 1;
        assert_eq!(m.check(|p| free_walk(p, 1)), Walk::Loops { path: vec![0, 1], from: 0 });
        m.n(0).addr_prev = m.sentinel;
        let sentinel = m.sentinel;
        assert_eq!(m.check(|p| free_walk(p, 1)), Walk::Off { index: sentinel, after: Some(0) });
        m.n(0).addr_prev = 70;
        assert_eq!(m.check(|p| free_walk(p, 1)), Walk::Off { index: 70, after: Some(0) });
        // A neighbour past the table.
        m.n(1).addr_next = 90;
        assert_eq!(m.check(|p| free_walk(p, 1)), Walk::Off { index: 90, after: Some(1) });
    }

    #[test]
    fn the_dump_lists_used_nodes_and_double_names() {
        let mut m = Model::new(4, 1000);
        m.alloc(0, 100).unwrap();
        m.alloc(1, 100).unwrap();
        m.alloc(0, 50).unwrap();
        let text = m.check(|p| dump_text("test", 0x908_F018, &[0xAB, 0x01], p));
        assert!(text.starts_with("veh pool dump (LARP_VEH_FREELIST_GUARD): test\n  globals at title+0x908f018: ab01\n"), "{text}");
        assert!(text.contains("nodes=19 first_free=8 head=17 sentinel=18"), "{text}");
        assert!(text.contains("is the addr_next of"), "{text}");
        assert!(text.contains("unused nodes not listed"), "{text}");
        assert!(text.contains("\n  0 "), "{text}");
        // A sound pool names no node twice.
        let mut sound = Model::new(4, 1000);
        sound.alloc(0, 100).unwrap();
        assert!(sound.check(|p| named_twice(p, |n| n.addr_next)).is_empty());
        assert!(sound.check(|p| named_twice(p, |n| n.free_next)).is_empty());
    }

    #[test]
    fn switches_and_counts() {
        assert!(on(Some("1")));
        assert!(on(Some(" 1 ")));
        assert!(!on(None));
        assert!(!on(Some("0")));
        assert!(!on(Some("yes")));
        assert!(say(1) && say(2) && say(4) && say(1024));
        assert!(!say(3) && !say(5) && !say(0));
    }
}
