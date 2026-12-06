//! Where every thread is: `LARP_STACKS=<seconds>[,<seconds>...]` prints
//! each thread's unwound stack as `module+rva` that many seconds after
//! [`dump_stacks_on_schedule`], to find what a title waits on. The stall
//! observer (`larp_gpu::stall`) has the same text ([`stacks_text`]) when
//! the title stops making frames.
//!
//! Beside each stack: the thread's processor time (in all, over a short
//! window just before the stacks are taken, and since the previous dump),
//! which tells a thread that spins (a list walked in a circle, a lock
//! spun on) from one that sleeps; system frames named by the nearest
//! export (`NtWaitForSingleObject+0x14`), which tells what kind of wait;
//! and, for a title thread of a known build ([`stacks_know_title`]): its
//! number in the title's own thread numbering (what the title's locks
//! store as their owner), the GPU sections it has open, and the registers
//! of its innermost title frame (a lock or event the title waits on is
//! often in one). A header says the title's watchdog heartbeat and the
//! state of one of its locks.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationThread, ThreadBasicInformation, ThreadQuerySetWin32StartAddress,
};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HMODULE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, ReadProcessMemory,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleHandleExW,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetThreadDescription,
    GetThreadTimes, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
    THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
};

use crate::crash::{Aligned16, MAX_FRAMES, locate, unwind_copy_keeping};

/// The most of a stack copied for a walk ([`Thread::unwind`]), and the zeros
/// after (upstream 95910ec, ported from VIctory-NVIDIA 43e89ba1).
const COPY_BYTES: usize = 512 << 10;
const COPY_SLACK: usize = 64 << 10;

larp_core::fast_local! {
    /// A walking thread's copy of the stack it walks, made before any suspend.
    static COPY: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0; COPY_BYTES + COPY_SLACK]);
}
use crate::hooks::StallSpots;

/// Reads `LARP_STACKS` and, if set, starts a thread that prints every
/// thread's stack at each listed time (seconds from now).
pub fn dump_stacks_on_schedule() {
    let Ok(list) = std::env::var("LARP_STACKS") else {
        return;
    };
    let mut times: Vec<f64> = list
        .split(',')
        .filter_map(|t| t.trim().parse().ok())
        .collect();
    times.sort_by(f64::total_cmp);
    let start = std::time::Instant::now();
    std::thread::spawn(move || {
        for t in times {
            let at = std::time::Duration::from_secs_f64(t.max(0.0));
            std::thread::sleep(at.saturating_sub(start.elapsed()));
            dump_stacks();
        }
    });
}

/// The title image, for the dump: its range (which frames are the title's)
/// and, for a known build, what to read of it.
struct Title {
    base: usize,
    end: usize,
    spots: Option<StallSpots>,
}

static TITLE: OnceLock<Title> = OnceLock::new();

/// The title is `image`, whose original BLAKE3 is `hash`: the dumps mark
/// its frames, and for a known build read its thread numbers, GPU
/// sections, watchdog heartbeat and one of its locks.
pub fn stacks_know_title(image: &crate::LoadedImage, hash: &blake3::Hash) {
    let base = image.base();
    let _ = TITLE.set(Title {
        base,
        end: base + image.info().size_of_image as usize,
        spots: crate::hooks::stall_spots(hash),
    });
}

/// How long the processor time of every thread is watched before the
/// stacks are taken: a thread that used (nearly) all of it was running,
/// not waiting.
const WINDOW: Duration = Duration::from_millis(250);

/// Prints every other thread's stack to stderr ([`stacks_text`]).
pub fn dump_stacks() {
    eprint!("{}", stacks_text());
}

/// Every other thread's stack, with what is said above. Each thread is
/// suspended only while its context is read and unwound into buffers
/// allocated beforehand (it may hold the heap lock); everything else
/// (the processor times, the reads of title memory, the names) is done
/// with the thread running. Takes [`WINDOW`] longer than the stacks
/// themselves.
pub fn stacks_text() -> String {
    let mut out = String::new();
    let ids = other_threads();
    let mut threads: Vec<Thread> = ids
        .into_iter()
        .filter_map(|id| {
            // SAFETY: opens a thread of our own process.
            let handle = unsafe {
                OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, id)
            };
            (!handle.is_null()).then(|| Thread::new(id, handle))
        })
        .collect();
    let title = TITLE.get();
    let range = title.map_or((0, 0), |t| (t.base, t.end));
    let before: Vec<Option<u64>> = threads.iter().map(|t| cpu_100ns(t.handle)).collect();
    let window_began = Instant::now();
    std::thread::sleep(WINDOW);
    for (t, before) in threads.iter_mut().zip(&before) {
        let window = window_began.elapsed();
        t.cpu = cpu_100ns(t.handle);
        t.recent = match (*before, t.cpu) {
            (Some(a), Some(b)) => Some((b.saturating_sub(a), window)),
            _ => None,
        };
        t.unwind(range);
    }
    let now = Instant::now();
    // Processor time since the previous dump, by thread.
    static PREVIOUS: Mutex<Option<(Instant, HashMap<u32, u64>)>> = Mutex::new(None);
    let mut previous = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner());
    let since = previous.as_ref().map(|(at, _)| now.duration_since(*at));

    // The title's thread numbers, to name a lock's owner.
    let spots = title.and_then(|t| t.spots.map(|s| (t.base, s)));
    if let Some((_, spots)) = spots {
        for t in &mut threads {
            t.read_title(&spots);
        }
    }
    let _ = writeln!(
        out,
        "larp: stacks of {} threads (cpu: in all, over the last {} ms before the stacks, and since the previous dump{})",
        threads.len(),
        WINDOW.as_millis(),
        since.map(|s| format!(" {:.1} s ago", s.as_secs_f64())).unwrap_or_default()
    );
    if let Some((base, spots)) = spots {
        title_header(&mut out, base, &spots, &threads);
    }
    let mut exports = Exports::default();
    let busy = threads
        .iter()
        .filter(|t| t.recent.is_some_and(|(used, window)| busy(used, window)))
        .map(|t| t.id.to_string())
        .collect::<Vec<_>>();
    let _ = writeln!(out, "  running through the window (cpu >= 80 %): {} [{}]", busy.len(), busy.join(", "));
    for t in &threads {
        let _ = write!(
            out,
            "  thread {} \"{}\" start {} priority {} (base {})",
            t.id,
            name_of(t.handle),
            locate(start_of(t.handle)),
            t.priority.0,
            t.priority.1
        );
        if let Some(cpu) = t.cpu {
            let _ = write!(out, "; cpu {:.1} s", cpu as f64 / 1e7);
            if let Some((used, window)) = t.recent {
                let _ = write!(out, ", {} of {} ms", used / 10_000, window.as_millis());
            }
            if let Some(before) = previous.as_ref().and_then(|(_, p)| p.get(&t.id)) {
                let _ = write!(out, ", +{} ms since the previous", cpu.saturating_sub(*before) / 10_000);
            }
        }
        if let Some(n) = t.title_number {
            let _ = write!(out, "; title thread #{n}");
        }
        if let Some((open, oldest)) = t.gpu_open {
            let _ = write!(out, "; GPU sections open {open} (oldest opened at {oldest:#x}{})", age(oldest));
        }
        out.push('\n');
        for (i, &pc) in t.frames.iter().enumerate() {
            let _ = write!(out, "    #{i:<2} {}", locate(pc as usize));
            let in_title = range.0 <= pc as usize && (pc as usize) < range.1;
            if !in_title && let Some(name) = exports.near(pc as usize) {
                let _ = write!(out, " ({name})");
            }
            out.push('\n');
        }
        if let Some(kept) = &t.kept {
            let _ = writeln!(out, "    title frame {}: {}", locate(kept.0.Rip as usize), registers(&kept.0, range));
        }
    }
    *previous = Some((now, threads.iter().filter_map(|t| Some((t.id, t.cpu?))).collect()));
    for t in &threads {
        // SAFETY: we opened it.
        unsafe { CloseHandle(t.handle) };
    }
    out
}

/// A thread that used at least four fifths of `window`: running, not
/// waiting (a spin, a long walk, or work that never ends).
fn busy(used_100ns: u64, window: Duration) -> bool {
    let window = window.as_nanos() as u64 / 100;
    window > 0 && used_100ns * 5 >= window * 4
}

/// The title's watchdog heartbeat, its open GPU sections and one of its
/// locks, read in place.
fn title_header(out: &mut String, base: usize, spots: &StallSpots, threads: &[Thread]) {
    static LAST_BEAT: Mutex<Option<u64>> = Mutex::new(None);
    let beat = read::<u64>(base + spots.heartbeat);
    let mut last = LAST_BEAT.lock().unwrap_or_else(|e| e.into_inner());
    let changed = match (*last, beat) {
        (Some(a), Some(b)) => if a == b { "no" } else { "yes" },
        _ => "first dump",
    };
    *last = beat;
    let sections = read::<u32>(base + spots.gpu_sections);
    let lock = read::<[u64; 3]>(base + spots.lock);
    let _ = writeln!(
        out,
        "  title: watchdog heartbeat {}{} (changed since the previous dump: {changed}); GPU sections open {}; lock +{:#x}: {}",
        beat.map_or("unreadable".into(), |b| format!("{b:#x}")),
        beat.map(age).unwrap_or_default(),
        sections.map_or("unreadable".into(), |n| n.to_string()),
        spots.lock,
        lock.map_or("unreadable".into(), |l| lock_state(l[0], l[2] as u32, threads)),
    );
}

/// One of the title's locks: its first qword and the owner's recursion
/// (+16).
fn lock_state(word: u64, recursion: u32, threads: &[Thread]) -> String {
    match decode_lock(word) {
        None => format!("free ({word:#x})"),
        Some((owner, count)) => {
            let who = threads
                .iter()
                .find(|t| t.title_number == Some(owner))
                .map(|t| format!("thread {}", t.id))
                .unwrap_or_else(|| "no thread found with that number".into());
            format!("held ({word:#x}) by title thread #{owner} ({who}), count {count}, recursion {recursion}")
        }
    }
}

/// The owner (title thread number) and count of a title lock's word;
/// `None` when free.
fn decode_lock(word: u64) -> Option<(u32, u32)> {
    if word == 0xffff_ffff_0000_0000 {
        return None;
    }
    Some(((word >> 32) as u32, word as u32))
}

/// " (N s ago)" for a time of `QueryPerformanceCounter`, the clock the
/// title reads for its heartbeat and sections (by their use: the
/// watchdog scales differences of them to seconds); empty if it is not
/// in the past.
fn age(at: u64) -> String {
    let (mut now, mut hz) = (0i64, 0i64);
    // SAFETY: plain queries.
    unsafe {
        QueryPerformanceCounter(&mut now);
        QueryPerformanceFrequency(&mut hz);
    }
    let (now, hz) = (now as u64, hz as u64);
    if hz == 0 || at == 0 || at > now {
        return String::new();
    }
    format!(" ({:.1} s ago)", (now - at) as f64 / hz as f64)
}

/// The registers a title frame keeps (and the arguments' registers, which
/// at a call may still hold what was passed), each that points into the
/// title image also as `title+rva`.
fn registers(c: &CONTEXT, range: (usize, usize)) -> String {
    let regs = [
        ("rcx", c.Rcx),
        ("rdx", c.Rdx),
        ("r8", c.R8),
        ("r9", c.R9),
        ("rbx", c.Rbx),
        ("rsi", c.Rsi),
        ("rdi", c.Rdi),
        ("rbp", c.Rbp),
        ("r12", c.R12),
        ("r13", c.R13),
        ("r14", c.R14),
        ("r15", c.R15),
        ("rsp", c.Rsp),
    ];
    let mut s = String::new();
    for (name, v) in regs {
        if !s.is_empty() {
            s.push(' ');
        }
        let _ = write!(s, "{name}={v:#x}");
        let v = v as usize;
        if range.0 <= v && v < range.1 {
            let _ = write!(s, "=title+{:#x}", v - range.0);
        }
    }
    s
}

/// A thread being dumped.
struct Thread {
    id: u32,
    handle: HANDLE,
    teb: usize,
    priority: (i32, i32),
    low: usize,
    high: usize,
    frames: Vec<u64>,
    kept: Option<Aligned16>,
    /// Processor time in all (100 ns units).
    cpu: Option<u64>,
    /// Processor time over the window, and the window.
    recent: Option<(u64, Duration)>,
    title_number: Option<u32>,
    gpu_open: Option<(u32, u64)>,
}

impl Thread {
    fn new(id: u32, handle: HANDLE) -> Thread {
        let mut t = Thread {
            id,
            handle,
            teb: 0,
            priority: (0, 0),
            low: 0,
            high: 0,
            frames: Vec::with_capacity(MAX_FRAMES),
            kept: None,
            cpu: None,
            recent: None,
            title_number: None,
            gpu_open: None,
        };
        let mut info = BasicInfo {
            exit_status: 0,
            teb: std::ptr::null(),
            client_id: [0; 2],
            affinity: 0,
            priority: 0,
            base_priority: 0,
        };
        // SAFETY: writes `info`, whose layout and size are the system's.
        let status = unsafe {
            NtQueryInformationThread(
                handle,
                ThreadBasicInformation,
                (&raw mut info).cast(),
                size_of::<BasicInfo>() as u32,
                std::ptr::null_mut(),
            )
        };
        if status == 0 && !info.teb.is_null() {
            t.teb = info.teb as usize;
            t.priority = (info.priority, info.base_priority);
            // The TEB's NT_TIB holds the stack base at +8 and the limit at +0x10.
            if let (Some(high), Some(low)) = (read::<usize>(t.teb + 8), read::<usize>(t.teb + 0x10)) {
                (t.high, t.low) = (high, low);
            }
        }
        t
    }

    /// Takes the thread's stack, keeping the registers of its innermost
    /// frame in `range` (the title).
    fn unwind(&mut self, range: (usize, usize)) {
        if self.teb == 0 || self.high == 0 {
            return;
        }
        // SAFETY: zeroed is a valid CONTEXT.
        let mut context = Aligned16(unsafe { std::mem::zeroed() });
        context.0.ContextFlags = CONTEXT_FULL_AMD64;
        // The stack is copied while the thread is suspended and unwound after
        // the resume, in the copy (`unwind_copy_keeping`, upstream 95910ec):
        // unwinding the live stack can read pages the thread never committed
        // and fault. The read goes through the kernel, which fails where
        // memory is missing instead of faulting; the buffer was made before
        // the suspend.
        let (low, high) = (self.low, self.high);
        COPY.with(|copy| {
            let mut copy = copy.borrow_mut();
            let mut got = None;
            // SAFETY: suspends, reads and resumes a thread that is not this
            // one; nothing between suspend and resume allocates or takes a
            // lock the thread could hold.
            unsafe {
                if SuspendThread(self.handle) == u32::MAX {
                    return;
                }
                if GetThreadContext(self.handle, &mut context.0) != 0 {
                    let rsp = context.0.Rsp as usize;
                    let want = high.saturating_sub(rsp).min(COPY_BYTES);
                    let mut read = 0usize;
                    let ok = rsp >= low
                        && want > 0
                        && ReadProcessMemory(
                            GetCurrentProcess(),
                            rsp as *const c_void,
                            copy.as_mut_ptr().cast(),
                            want,
                            &mut read,
                        ) != 0;
                    got = Some(if ok { want } else { read });
                }
                ResumeThread(self.handle);
            }
            if let Some(len) = got {
                copy[len..].fill(0);
                unwind_copy_keeping(context.0, &copy, len, &mut self.frames, range, &mut self.kept);
            }
        });
    }

    /// The thread's title thread number and open GPU sections, from the
    /// title's static TLS block (read in place, the thread running).
    fn read_title(&mut self, spots: &StallSpots) {
        let Some(index) = crate::title_tls_index() else { return };
        if self.teb == 0 {
            return;
        }
        // TEB+0x58: the thread's TLS array.
        let Some(array) = read::<usize>(self.teb + 0x58).filter(|&a| a != 0) else { return };
        let Some(block) = read::<usize>(array + 8 * index as usize).filter(|&b| b != 0) else { return };
        self.title_number = read::<u32>(block + spots.tls_thread_number).filter(|&n| n != u32::MAX);
        if let Some(slot) = read::<usize>(block + spots.tls_gpu_slot).filter(|&s| s != 0)
            && let Some(open) = read::<u32>(slot + 4).filter(|&n| n != 0)
        {
            self.gpu_open = read::<u64>(slot + 8).map(|oldest| (open, oldest));
        }
    }
}

/// The ids of this process's threads but this one.
fn other_threads() -> Vec<u32> {
    // SAFETY: plain queries and a snapshot of this process's threads.
    let (me, process, snapshot) =
        unsafe { (GetCurrentThreadId(), GetCurrentProcessId(), CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) };
    let mut ids = Vec::new();
    if snapshot == INVALID_HANDLE_VALUE {
        return ids;
    }
    // SAFETY: zeroed is a valid THREADENTRY32; its size is set before use.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: `snapshot` is open; `entry` is sized.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == process && entry.th32ThreadID != me {
            ids.push(entry.th32ThreadID);
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: we opened it.
    unsafe { CloseHandle(snapshot) };
    ids
}

/// The thread's processor time, user and kernel (100 ns units).
fn cpu_100ns(thread: HANDLE) -> Option<u64> {
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: writes four FILETIMEs.
    let ok = unsafe { GetThreadTimes(thread, &mut created, &mut ended, &mut kernel, &mut user) } != 0;
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    ok.then(|| t(kernel) + t(user))
}

/// Reads a `T` at `at` of this process, or `None` where nothing readable
/// is (a title pointer may be anything during a stall).
fn read<T: Copy>(at: usize) -> Option<T> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut done = 0;
    // SAFETY: the system copies at most `size_of::<T>()` bytes into
    // `value` and fails where `at` is not readable; `T` is plain data.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            at as *const c_void,
            value.as_mut_ptr().cast(),
            size_of::<T>(),
            &mut done,
        )
    } != 0;
    // SAFETY: fully written when it succeeded.
    (ok && done == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

/// System frames named by the nearest export at or below them, per module.
#[derive(Default)]
struct Exports {
    /// Each module's exported functions: (rva, name), sorted by rva.
    modules: HashMap<usize, Vec<(u32, String)>>,
}

impl Exports {
    /// `Name+0xoff` for `pc`, if its module exports a function at or below
    /// it within 64 KiB (beyond, the nearest export says nothing).
    fn near(&mut self, pc: usize) -> Option<String> {
        let base = module_base(pc)?;
        let list = self.modules.entry(base).or_insert_with(|| exports_of(base));
        nearest(list, (pc - base) as u32)
    }
}

/// [`Exports::near`] in one module's sorted list.
fn nearest(list: &[(u32, String)], rva: u32) -> Option<String> {
    let i = list.partition_point(|(at, _)| *at <= rva);
    let (at, name) = list.get(i.checked_sub(1)?)?;
    let off = rva - at;
    (off < 0x10000).then(|| format!("{name}+{off:#x}"))
}

fn module_base(address: usize) -> Option<usize> {
    let mut module: HMODULE = std::ptr::null_mut();
    // SAFETY: looks up the module containing `address`; no reference taken.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        )
    };
    (found != 0).then_some(module as usize)
}

/// The functions a mapped module exports by name, sorted by rva
/// (forwarders, which point into the export directory, left out). Read
/// with [`read`]: the headers are the module's, mapped while it is loaded.
fn exports_of(base: usize) -> Vec<(u32, String)> {
    let mut list = Vec::new();
    let Some(nt) = read::<u32>(base + 0x3c).map(|o| base + o as usize) else { return list };
    if read::<u32>(nt) != Some(0x4550) || read::<u16>(nt + 0x18) != Some(0x20b) {
        return list; // not PE32+
    }
    // The optional header's first data directory: exports.
    let (Some(dir), Some(dir_len)) = (read::<u32>(nt + 0x88), read::<u32>(nt + 0x8c)) else { return list };
    if dir == 0 {
        return list;
    }
    let at = |rva: u32| base + rva as usize;
    let (Some(names), Some(functions), Some(name_rvas), Some(ordinals)) = (
        read::<u32>(at(dir) + 0x18),
        read::<u32>(at(dir) + 0x1c),
        read::<u32>(at(dir) + 0x20),
        read::<u32>(at(dir) + 0x24),
    ) else {
        return list;
    };
    for i in 0..names.min(0x10000) as usize {
        let (Some(name), Some(ordinal)) =
            (read::<u32>(at(name_rvas) + 4 * i), read::<u16>(at(ordinals) + 2 * i))
        else {
            continue;
        };
        let Some(rva) = read::<u32>(at(functions) + 4 * ordinal as usize) else { continue };
        if rva == 0 || (dir <= rva && rva < dir + dir_len) {
            continue;
        }
        let mut text = Vec::new();
        while text.len() < 128 {
            match read::<u8>(at(name) + text.len()) {
                Some(0) | None => break,
                Some(b) => text.push(b),
            }
        }
        list.push((rva, String::from_utf8_lossy(&text).into_owned()));
    }
    list.sort();
    list
}

/// `THREAD_BASIC_INFORMATION` (ntddk).
#[repr(C)]
struct BasicInfo {
    exit_status: i32,
    teb: *const usize,
    client_id: [usize; 2],
    affinity: usize,
    priority: i32,
    base_priority: i32,
}

fn start_of(thread: HANDLE) -> usize {
    let mut start = 0usize;
    // SAFETY: writes one pointer-sized start address.
    unsafe {
        NtQueryInformationThread(
            thread,
            ThreadQuerySetWin32StartAddress,
            (&raw mut start).cast(),
            size_of::<usize>() as u32,
            std::ptr::null_mut(),
        )
    };
    start
}

fn name_of(thread: HANDLE) -> String {
    let mut name = std::ptr::null_mut();
    // SAFETY: the system allocates the string; we free it with LocalFree.
    unsafe {
        if GetThreadDescription(thread, &mut name) < 0 || name.is_null() {
            return String::new();
        }
        let len = (0..).take_while(|&i| *name.add(i) != 0).count();
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        LocalFree(name.cast::<c_void>());
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_lock_words() {
        assert_eq!(decode_lock(0xffff_ffff_0000_0000), None);
        assert_eq!(decode_lock(0x0000_0007_0000_0001), Some((7, 1)));
        assert_eq!(decode_lock(0x0000_0007_0000_0005), Some((7, 5)));
        let s = lock_state(0x0000_0003_0000_0001, 2, &[]);
        assert!(s.contains("title thread #3") && s.contains("recursion 2"), "{s}");
        assert!(lock_state(0xffff_ffff_0000_0000, 0, &[]).starts_with("free"));
    }

    #[test]
    fn busy_is_four_fifths_of_the_window() {
        let w = Duration::from_millis(250);
        assert!(busy(2_500_000, w));
        assert!(busy(2_000_000, w));
        assert!(!busy(1_999_999, w));
        assert!(!busy(0, w));
        assert!(!busy(10, Duration::ZERO));
    }

    #[test]
    fn nearest_export() {
        let list = vec![(0x100, "A".to_string()), (0x200, "B".to_string())];
        assert_eq!(nearest(&list, 0x50), None);
        assert_eq!(nearest(&list, 0x100).as_deref(), Some("A+0x0"));
        assert_eq!(nearest(&list, 0x1ff).as_deref(), Some("A+0xff"));
        assert_eq!(nearest(&list, 0x234).as_deref(), Some("B+0x34"));
        assert_eq!(nearest(&list, 0x200 + 0x10000), None);
    }

    /// kernel32's own export table names one of its functions.
    #[test]
    fn exports_name_a_system_function() {
        let f = GetCurrentThreadId as *const () as usize;
        // The import may be a thunk in our image; take the function the
        // system resolves instead.
        let mut exports = Exports::default();
        let named = exports.near(f);
        // Through our import thunk the module is ours (no exports): accept
        // either, but a system module must name the function.
        if module_base(f).is_some_and(|b| !exports_of(b).is_empty()) {
            let name = named.expect("a name");
            assert!(name.contains("GetCurrentThreadId"), "{name}");
        }
    }

    #[test]
    fn reads_fail_where_nothing_is() {
        assert_eq!(read::<u64>(8), None);
        let x = 0x1234_5678_9abc_def0u64;
        assert_eq!(read::<u64>(&raw const x as usize), Some(x));
    }

    /// With a title known (here: the test program's own image), a thread's
    /// innermost title frame gets its registers, and pointers into the
    /// title are named.
    #[test]
    fn title_frames_keep_their_registers() {
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        static STOP: AtomicBool = AtomicBool::new(false);
        static ID: AtomicU32 = AtomicU32::new(0);
        let base = module_base(title_frames_keep_their_registers as *const () as usize).expect("our image");
        let size = read::<u32>(base + 0x3c)
            .and_then(|nt| read::<u32>(base + nt as usize + 0x50))
            .expect("SizeOfImage");
        let _ = TITLE.set(Title { base, end: base + size as usize, spots: None });
        let waiter = std::thread::spawn(|| {
            // SAFETY: plain query.
            ID.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
            while !STOP.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        while ID.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        let text = stacks_text();
        STOP.store(true, Ordering::Relaxed);
        waiter.join().unwrap();
        let head = format!("  thread {} ", ID.load(Ordering::SeqCst));
        let at = text.find(&head).expect("the waiter's stack");
        let block = text[at..].split("\n  thread ").next().unwrap();
        let regs = block.lines().find(|l| l.contains("title frame ")).unwrap_or_else(|| panic!("{block}"));
        assert!(regs.contains(" rsp=0x") && regs.contains("rbx=0x"), "{regs}");
        // Frames in the "title" are not named by export.
        assert!(
            block.lines().filter(|l| l.trim_start().starts_with('#') && l.contains("larp_loader")).all(|l| !l.contains('(')),
            "{block}"
        );
    }

    /// A thread that spins shows as running; one that sleeps does not; and
    /// a sleeping thread's stack names the wait.
    #[test]
    fn dump_tells_spinning_from_sleeping() {
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        static STOP: AtomicBool = AtomicBool::new(false);
        static IDS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
        // SAFETY: plain query.
        let id = || unsafe { GetCurrentThreadId() };
        let spin = std::thread::spawn(move || {
            IDS[0].store(id(), Ordering::SeqCst);
            while !STOP.load(Ordering::Relaxed) {
                std::hint::spin_loop();
            }
        });
        let sleep = std::thread::spawn(move || {
            IDS[1].store(id(), Ordering::SeqCst);
            while !STOP.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        while IDS.iter().any(|i| i.load(Ordering::SeqCst) == 0) {
            std::thread::yield_now();
        }
        let text = stacks_text();
        STOP.store(true, Ordering::Relaxed);
        // Shown with `--nocapture`: what a dump looks like here.
        println!("{text}");
        spin.join().unwrap();
        sleep.join().unwrap();
        let running = text.lines().find(|l| l.contains("running through the window")).expect("busy line");
        let (spinner, sleeper) = (IDS[0].load(Ordering::SeqCst), IDS[1].load(Ordering::SeqCst));
        let listed: Vec<u32> = running
            .rsplit_once('[')
            .and_then(|(_, l)| l.strip_suffix(']'))
            .map(|l| l.split(", ").filter_map(|n| n.parse().ok()).collect())
            .unwrap_or_default();
        assert!(listed.contains(&spinner), "{running}");
        assert!(!listed.contains(&sleeper), "{running}");
        let head = format!("  thread {sleeper} ");
        let at = text.find(&head).expect("the sleeper's stack");
        let block: String = text[at..].lines().take(6).collect::<Vec<_>>().join("\n");
        assert!(block.contains("cpu "), "{block}");
        // Its innermost frames are in the system, named by export.
        assert!(block.contains("ntdll.dll+") && block.contains('('), "{block}");
        // A second dump says the time since the first.
        assert!(stacks_text().contains("since the previous dump "));
    }
}
