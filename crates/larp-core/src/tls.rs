//! Thread-local values without std's cost on every access in a
//! windows-gnu build.
//!
//! On `x86_64-pc-windows-gnu` std has no native thread locals
//! (`target_thread_local` is off), so `thread_local!` keeps each value
//! under an OS TLS key, and every access of one goes through
//! `LazyKey::force`, which calls `guard::enable` because the key has a
//! destructor. `enable` registers the thread's exit hook again each time:
//! an atomic add and a sequentially consistent fence on one process-wide
//! counter, `FlsSetValue`, and an atomic subtract (std 1.98,
//! `sys/thread_local/guard/windows.rs`). The title's recording threads
//! each make many such accesses per draw, so they fight over that
//! counter's cache line: a 60 s profile of the open world (run
//! play-20261205-180150) had 8 % of the process's samples there, about a
//! third of the layer's time on those threads. (An MSVC build has native
//! thread locals and none of this.)
//!
//! [`Local`] (made by [`fast_local!`], which takes `thread_local!`'s
//! syntax) keeps the value under a TLS key of its own and reads it with
//! `TlsGetValue`. The thread's exit is hooked once per value and thread,
//! when the value is made: it is added to a list that a std thread local
//! holds and drops at the thread's exit, destroying the values in the
//! reverse order of their making. A value used during or after that
//! destruction behaves as std's does (`with` panics, `try_with` fails).
//!
//! A slot is only ever written by its value's thread, so a value is made
//! once per thread and key. If the slot reads empty while the thread
//! already made a value under that key (other code cleared it: a stray
//! `TlsSetValue`, or a `TlsFree` of the index, which empties it on every
//! thread), the listed value is put back instead of a new one made: a new
//! one on every access would never be freed while the thread runs (run
//! play-20261205-183131 grew 0.8 GB a minute until the OOM killer ended
//! it). [`counts`] says how often that and the rest happened; the run logs
//! the counts as they grow (values made at 4096, 8192, ...; every
//! put-back at 1, 2, 4, ...).
//!
//! The layer's own keys are used only with `LARP_FAST_TLS=1` (or `on`;
//! linux-perf1 on v1.2.0, off by default for an A/B); otherwise every value
//! is in std's `thread_local!` (the behaviour before), decided once per
//! process at the first access. Off Windows there is only std's.

use std::cell::{Cell, RefCell};
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering::Relaxed;
use std::thread::LocalKey;

/// Makes [`Local`]s, with the syntax of `thread_local!`:
///
/// ```
/// larp_core::fast_local! {
///     /// Docs and attributes go with the static.
///     static COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
///     pub(crate) static NAMES: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
/// }
/// COUNT.set(COUNT.get() + 1);
/// NAMES.with_borrow_mut(|n| n.push("a".to_owned()));
/// ```
#[macro_export]
macro_rules! fast_local {
    () => {};
    ($(#[$attr:meta])* $vis:vis static $name:ident: $t:ty = const $init:block; $($rest:tt)*) => {
        $crate::fast_local!(@one $(#[$attr])* $vis $name, $t, $init);
        $crate::fast_local!($($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $t:ty = const $init:block) => {
        $crate::fast_local!(@one $(#[$attr])* $vis $name, $t, $init);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $t:ty = $init:expr; $($rest:tt)*) => {
        $crate::fast_local!(@one $(#[$attr])* $vis $name, $t, $init);
        $crate::fast_local!($($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $t:ty = $init:expr) => {
        $crate::fast_local!(@one $(#[$attr])* $vis $name, $t, $init);
    };
    (@one $(#[$attr:meta])* $vis:vis $name:ident, $t:ty, $init:expr) => {
        $(#[$attr])*
        $vis static $name: $crate::tls::Local<$t> = {
            #[inline]
            fn __larp_tls_init() -> $t {
                $init
            }
            ::std::thread_local! {
                static __LARP_TLS_STD: $t = __larp_tls_init();
            }
            $crate::tls::Local::__new(__larp_tls_init, __LARP_TLS_STD)
        };
    };
}

/// A value per thread, made on the thread's first access; see the module.
pub struct Local<T: 'static> {
    /// The same value in std's thread local (`LARP_FAST_TLS` not `1`, or
    /// off Windows).
    std: LocalKey<T>,
    #[cfg_attr(not(windows), allow(dead_code))]
    init: fn() -> T,
    /// The TLS key plus one (0: none taken yet).
    #[cfg(windows)]
    key: std::sync::atomic::AtomicU32,
}

/// What [`Local::try_with`] gives when the thread's value was destroyed
/// (the thread is ending).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessError;

impl std::fmt::Display for AccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("already destroyed")
    }
}

impl std::error::Error for AccessError {}

/// 0 not decided, 1 the layer's own keys, 2 std's thread locals.
static MODE: AtomicU8 = AtomicU8::new(0);

/// Whether [`Local`]s keep their values under keys of their own
/// (`LARP_FAST_TLS=1`, on Windows).
#[inline]
pub fn fast() -> bool {
    match MODE.load(Relaxed) {
        1 => true,
        2 => false,
        _ => decide(),
    }
}

#[cold]
fn decide() -> bool {
    let on = cfg!(windows) && asked(std::env::var_os("LARP_FAST_TLS").as_deref());
    MODE.store(if on { 1 } else { 2 }, Relaxed);
    on
}

/// Whether `LARP_FAST_TLS`'s value asks for the layer's own keys: `1` or
/// `on` (trimmed, any case); unset or anything else keeps std's.
fn asked(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(|v| v.trim().to_ascii_lowercase())
        .is_some_and(|v| v == "1" || v == "on")
}

/// For the frame line or a start-up line: which thread locals are used.
pub fn describe() -> &'static str {
    if fast() {
        "thread-local values under the layer's own TLS keys (LARP_FAST_TLS=1; unset: std's thread_local)"
    } else {
        "thread-local values in std's thread_local (LARP_FAST_TLS=1 on Windows: the layer's own keys)"
    }
}

/// What the layer's own keys did so far in this process (all 0 without
/// `LARP_FAST_TLS=1` or off Windows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Values made (one per thread and key it used).
    pub made: usize,
    /// Values put back in a slot that other code had cleared.
    pub put_back: usize,
    /// Threads that made a value, and of them those that ended (their
    /// values destroyed). A thread that makes a value again as it ends,
    /// after its values were destroyed (title code told of the thread's
    /// detach can), counts twice; that value is not freed, as with std's.
    pub threads: usize,
    pub threads_ended: usize,
}

#[cfg_attr(not(windows), allow(dead_code))]
mod counters {
    use std::sync::atomic::AtomicUsize;
    pub(super) static MADE: AtomicUsize = AtomicUsize::new(0);
    pub(super) static PUT_BACK: AtomicUsize = AtomicUsize::new(0);
    pub(super) static THREADS: AtomicUsize = AtomicUsize::new(0);
    pub(super) static THREADS_ENDED: AtomicUsize = AtomicUsize::new(0);
}

/// The counts so far.
pub fn counts() -> Counts {
    use counters::*;
    Counts {
        made: MADE.load(Relaxed),
        put_back: PUT_BACK.load(Relaxed),
        threads: THREADS.load(Relaxed),
        threads_ended: THREADS_ENDED.load(Relaxed),
    }
}

impl std::fmt::Display for Counts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} values made on {} threads ({} ended), {} put back after other code cleared their slot",
            self.made, self.threads, self.threads_ended, self.put_back
        )
    }
}

impl<T: 'static> Local<T> {
    #[doc(hidden)]
    pub const fn __new(init: fn() -> T, std: LocalKey<T>) -> Self {
        Local {
            std,
            init,
            #[cfg(windows)]
            key: std::sync::atomic::AtomicU32::new(0),
        }
    }

    /// `f` with this thread's value, made first if this is the first
    /// access. Panics if the value was destroyed (the thread ends), as
    /// std's does.
    #[inline]
    pub fn with<F, R>(&'static self, f: F) -> R
    where
        F: FnOnce(&T) -> R,
    {
        match self.try_with(f) {
            Ok(r) => r,
            Err(_) => panic!("cannot access a Thread Local Storage value during or after destruction"),
        }
    }

    /// [`Local::with`], or an error if the value was destroyed.
    #[inline]
    pub fn try_with<F, R>(&'static self, f: F) -> Result<R, AccessError>
    where
        F: FnOnce(&T) -> R,
    {
        #[cfg(windows)]
        if fast() {
            // SAFETY: the pointer is this thread's live value, which only
            // the thread's exit destroys.
            return self.mine().map(|p| f(unsafe { &*p }));
        }
        self.std.try_with(f).map_err(|_| AccessError)
    }
}

#[cfg(windows)]
mod sys {
    use super::counters::*;
    use super::*;
    use std::sync::atomic::Ordering::{AcqRel, Acquire};
    use windows_sys::Win32::System::Threading::{TLS_OUT_OF_INDEXES, TlsAlloc, TlsFree, TlsGetValue, TlsSetValue};

    /// The value in a key's slot of a value destroyed at the thread's exit.
    const DESTROYED: usize = 1;

    /// A value made on this thread, destroyed at its exit.
    struct Made {
        key: u32,
        value: *mut u8,
        drop: unsafe fn(*mut u8),
    }

    /// The values made on this thread, in order; dropped (as a std thread
    /// local) at the thread's exit, destroying them last first.
    struct Mades(RefCell<Vec<Made>>);

    impl Drop for Mades {
        fn drop(&mut self) {
            THREADS_ENDED.fetch_add(1, Relaxed);
            // A value made while these are destroyed cannot be added here
            // (this thread local is gone: `made` fails) and is kept.
            let mades = std::mem::take(self.0.get_mut());
            for m in mades.into_iter().rev() {
                // SAFETY: the key is this value's; the slot is this thread's.
                unsafe { TlsSetValue(m.key, DESTROYED as *const _) };
                // SAFETY: `value` came from `Box::into_raw` of the type `drop` takes,
                // and nothing else points at it any more (its slot says destroyed).
                unsafe { (m.drop)(m.value) };
            }
        }
    }

    std::thread_local! {
        static MADES: Mades = {
            THREADS.fetch_add(1, Relaxed);
            Mades(RefCell::new(Vec::new()))
        };
    }

    unsafe fn drop_box<T>(value: *mut u8) {
        // SAFETY: the caller's (`Made::drop`).
        drop(unsafe { Box::from_raw(value as *mut T) });
    }

    /// Puts `value` in this thread's slot of `key`, as std does: a failure
    /// ends the process (a value that is not kept would be made again on
    /// every access).
    fn set(key: u32, value: usize) {
        // SAFETY: a key of ours; the slot is this thread's.
        if unsafe { TlsSetValue(key, value as *const _) } == 0 {
            eprintln!("larp: TlsSetValue failed for TLS key {key}");
            std::process::abort();
        }
    }

    impl<T: 'static> Local<T> {
        /// The key, taken from Windows at the first access in the process.
        #[inline]
        fn key(&'static self) -> u32 {
            match self.key.load(Acquire) {
                0 => self.take_key(),
                k => k - 1,
            }
        }

        #[cold]
        fn take_key(&'static self) -> u32 {
            // SAFETY: plain call.
            let key = unsafe { TlsAlloc() };
            if key == TLS_OUT_OF_INDEXES {
                eprintln!("larp: out of TLS keys");
                std::process::abort();
            }
            match self.key.compare_exchange(0, key + 1, AcqRel, Acquire) {
                Ok(_) => key,
                Err(other) => {
                    // SAFETY: ours, unused.
                    unsafe { TlsFree(key) };
                    other - 1
                }
            }
        }

        /// This thread's value, made first if there is none.
        #[inline]
        pub(super) fn mine(&'static self) -> Result<*const T, AccessError> {
            let key = self.key();
            // SAFETY: a key of ours.
            let p = unsafe { TlsGetValue(key) } as usize;
            if p > DESTROYED {
                Ok(p as *const T)
            } else {
                self.make(key, p == DESTROYED)
            }
        }

        #[cold]
        fn make(&'static self, key: u32, destroyed: bool) -> Result<*const T, AccessError> {
            if destroyed {
                return Err(AccessError);
            }
            // A value this thread made already, whose slot other code
            // cleared: that one goes back (this thread's values are only
            // freed at its exit, so a new one each time would pile up).
            let listed = MADES
                .try_with(|m| m.0.borrow().iter().rev().find(|m| m.key == key).map(|m| m.value as usize))
                .ok()
                .flatten();
            if let Some(value) = listed {
                set(key, value);
                let n = PUT_BACK.fetch_add(1, Relaxed) + 1;
                if n.is_power_of_two() {
                    tracing::warn!(key, "thread-local values: a slot of ours was cleared by other code, value put back; {}", counts());
                }
                return Ok(value as *const T);
            }
            let value = (self.init)();
            // The initializer may have made one (by an access of its own):
            // that one stays, as others may already point at it.
            // SAFETY: a key of ours.
            let p = unsafe { TlsGetValue(key) } as usize;
            if p > DESTROYED {
                drop(value);
                return Ok(p as *const T);
            }
            let boxed = Box::into_raw(Box::new(value));
            set(key, boxed as usize);
            let made = Made { key, value: boxed as *mut u8, drop: drop_box::<T> };
            // While the list is destroyed: kept, not destroyed.
            let _ = MADES.try_with(|m| m.0.borrow_mut().push(made));
            let n = MADE.fetch_add(1, Relaxed) + 1;
            if n >= 4096 && n.is_power_of_two() {
                tracing::info!("thread-local values: {}", counts());
            }
            Ok(boxed)
        }
    }
}

impl<T: 'static> Local<Cell<T>> {
    /// Sets this thread's value.
    #[inline]
    pub fn set(&'static self, value: T) {
        self.with(|c| c.set(value));
    }

    /// A copy of this thread's value.
    #[inline]
    pub fn get(&'static self) -> T
    where
        T: Copy,
    {
        self.with(Cell::get)
    }

    /// Takes this thread's value, leaving the default.
    #[inline]
    pub fn take(&'static self) -> T
    where
        T: Default,
    {
        self.with(Cell::take)
    }

    /// Replaces this thread's value, returning the old one.
    #[inline]
    pub fn replace(&'static self, value: T) -> T {
        self.with(|c| c.replace(value))
    }
}

impl<T: 'static> Local<RefCell<T>> {
    /// `f` with this thread's value borrowed.
    #[inline]
    pub fn with_borrow<F, R>(&'static self, f: F) -> R
    where
        F: FnOnce(&T) -> R,
    {
        self.with(|c| f(&c.borrow()))
    }

    /// `f` with this thread's value borrowed mutably.
    #[inline]
    pub fn with_borrow_mut<F, R>(&'static self, f: F) -> R
    where
        F: FnOnce(&mut T) -> R,
    {
        self.with(|c| f(&mut c.borrow_mut()))
    }

    /// Sets this thread's value.
    #[inline]
    pub fn set(&'static self, value: T) {
        self.with(|c| *c.borrow_mut() = value);
    }

    /// Takes this thread's value, leaving the default.
    #[inline]
    pub fn take(&'static self) -> T
    where
        T: Default,
    {
        self.with(RefCell::take)
    }

    /// Replaces this thread's value, returning the old one.
    #[inline]
    pub fn replace(&'static self, value: T) -> T {
        self.with(|c| c.replace(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    crate::fast_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
        static NAMES: RefCell<Vec<u32>> = RefCell::new(Vec::new());
    }

    #[test]
    fn only_1_or_on_asks_for_the_layers_keys() {
        use std::ffi::OsStr;
        assert!(!asked(None));
        for v in ["1", "on", "ON", " 1 ", "on\r\n"] {
            assert!(asked(Some(OsStr::new(v))), "{v:?}");
        }
        for v in ["0", "off", "", "yes", "2"] {
            assert!(!asked(Some(OsStr::new(v))), "{v:?}");
        }
    }

    #[test]
    fn values_are_per_thread() {
        COUNT.set(5);
        NAMES.with_borrow_mut(|n| n.push(1));
        let other = std::thread::spawn(|| {
            let fresh = (COUNT.get(), NAMES.with_borrow(|n| n.len()));
            COUNT.set(9);
            NAMES.with_borrow_mut(|n| n.extend([1, 2, 3]));
            (fresh, COUNT.get(), NAMES.with_borrow(|n| n.len()))
        })
        .join()
        .unwrap();
        assert_eq!(other, ((0, 0), 9, 3));
        assert_eq!(COUNT.get(), 5);
        assert_eq!(COUNT.replace(6), 5);
        assert_eq!(COUNT.take(), 6);
        assert_eq!(NAMES.take(), vec![1]);
        assert_eq!(NAMES.with_borrow(|n| n.len()), 0);
        assert_eq!(fast(), cfg!(windows) && asked(std::env::var_os("LARP_FAST_TLS").as_deref()));
    }

    /// Counts its drops.
    struct Counted(Arc<AtomicUsize>);
    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    static DROPS: std::sync::OnceLock<Arc<AtomicUsize>> = std::sync::OnceLock::new();
    fn drops() -> Arc<AtomicUsize> {
        DROPS.get_or_init(|| Arc::new(AtomicUsize::new(0))).clone()
    }

    crate::fast_local! {
        static HELD: RefCell<Option<Counted>> = RefCell::new(Some(Counted(drops())));
        static SECOND: Cell<u32> = const { Cell::new(0) };
    }

    #[test]
    fn values_are_destroyed_at_thread_exit() {
        let before = drops().load(Ordering::SeqCst);
        let threads: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(|| {
                    HELD.with_borrow(|h| assert!(h.is_some()));
                    SECOND.set(1);
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        // A thread that never touched HELD destroys nothing.
        std::thread::spawn(|| SECOND.set(2)).join().unwrap();
        assert_eq!(drops().load(Ordering::SeqCst) - before, 8);
    }

    crate::fast_local! {
        static BIG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    #[test]
    fn many_threads_many_accesses() {
        let threads: Vec<_> = (0..9)
            .map(|i| {
                std::thread::spawn(move || {
                    for n in 0..100_000u64 {
                        COUNT.set(COUNT.get() + 1);
                        if n % 1000 == 0 {
                            BIG.with_borrow_mut(|b| b.push(i as u8));
                        }
                    }
                    (COUNT.get(), BIG.with_borrow(|b| b.iter().all(|&x| x == i as u8) && b.len() == 100))
                })
            })
            .collect();
        for t in threads {
            assert_eq!(t.join().unwrap(), (100_000, true));
        }
    }

    /// Bytes the process holds from the global allocator (tests only).
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    struct Counting;
    // SAFETY: passes everything to `System`, counting the bytes.
    unsafe impl std::alloc::GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
            LIVE.fetch_add(l.size(), Ordering::Relaxed);
            // SAFETY: the caller's.
            unsafe { std::alloc::System.alloc(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
            LIVE.fetch_sub(l.size(), Ordering::Relaxed);
            // SAFETY: the caller's.
            unsafe { std::alloc::System.dealloc(p, l) }
        }
    }
    #[global_allocator]
    static COUNTING: Counting = Counting;

    /// Values made by the initializers of `MANY`.
    static MANY_MADE: AtomicUsize = AtomicUsize::new(0);
    fn many_init() -> Cell<u64> {
        MANY_MADE.fetch_add(1, Ordering::SeqCst);
        Cell::new(0)
    }
    macro_rules! many {
        ($($name:ident)*) => {
            crate::fast_local! { $(static $name: Cell<u64> = many_init();)* }
            static MANY: &[&Local<Cell<u64>>] = &[$(&$name),*];
        };
    }
    many!(M00 M01 M02 M03 M04 M05 M06 M07 M08 M09 M10 M11 M12 M13 M14 M15 M16 M17 M18 M19
          M20 M21 M22 M23 M24 M25 M26 M27 M28 M29 M30 M31 M32 M33 M34 M35 M36 M37 M38 M39
          M40 M41 M42 M43 M44 M45 M46 M47 M48 M49 M50 M51 M52 M53 M54 M55 M56 M57 M58 M59
          M60 M61 M62 M63 M64 M65 M66 M67 M68 M69 M70 M71 M72 M73 M74 M75 M76 M77 M78 M79);

    const ROUNDS: u64 = 2_000;

    /// One thread's work in `no_value_is_made_twice`: after the start, every
    /// value of `MANY` once, a pause, then `ROUNDS` more accesses of each, a
    /// pause, exit.
    fn many_work(gate: &std::sync::Barrier) {
        gate.wait();
        for l in MANY {
            l.set(l.get() + 1);
        }
        gate.wait();
        gate.wait();
        for _ in 0..ROUNDS {
            for l in MANY {
                l.set(std::hint::black_box(l.get()) + 1);
            }
        }
        for l in MANY {
            assert_eq!(l.get(), ROUNDS + 1);
        }
        gate.wait();
        gate.wait();
    }

    #[cfg(windows)]
    unsafe extern "system" fn many_raw(gate: *mut std::ffi::c_void) -> u32 {
        // SAFETY: the test's barrier, which outlives the thread.
        many_work(unsafe { &*(gate as *const std::sync::Barrier) });
        0
    }

    /// Every value is made once per thread and freed at the thread's exit,
    /// with the keys past the 64 slots in the TEB (the game has more keys
    /// than that in use), on threads started before those keys existed and
    /// by `CreateThread` (as the title starts its own) as well as by std.
    /// Run it alone (`tls::tests::no_value_is_made_twice --exact`, a process
    /// of its own): it needs the first key past 64 slots to be taken after
    /// its threads start, and counts the process's live heap bytes.
    #[test]
    fn no_value_is_made_twice() {
        const STD: usize = 4;
        const RAW: usize = if cfg!(windows) { 4 } else { 0 };
        let gate = Arc::new(std::sync::Barrier::new(STD + RAW + 1));
        let made_before = MANY_MADE.load(Ordering::SeqCst);
        let mut std_threads = Vec::new();
        for _ in 0..STD {
            let gate = gate.clone();
            std_threads.push(std::thread::spawn(move || many_work(&gate)));
        }
        #[cfg(windows)]
        let raw_threads: Vec<_> = (0..RAW)
            .map(|_| {
                use windows_sys::Win32::System::Threading::CreateThread;
                // SAFETY: `many_raw` takes the barrier, kept alive by `gate` until the joins.
                let h = unsafe {
                    CreateThread(
                        std::ptr::null(),
                        0,
                        Some(many_raw),
                        Arc::as_ptr(&gate) as *const _,
                        0,
                        std::ptr::null_mut(),
                    )
                };
                assert!(!h.is_null());
                h
            })
            .collect();
        let threads = STD + RAW;
        // Only now push the keys `MANY` takes past the TEB's 64 slots: the
        // threads were started before any key there was in use (as the
        // title's first threads are, before the layer's keys are taken).
        #[cfg(windows)]
        let fillers: Vec<u32> = {
            use windows_sys::Win32::System::Threading::{TLS_OUT_OF_INDEXES, TlsAlloc};
            let mut v = Vec::new();
            loop {
                // SAFETY: plain call.
                let k = unsafe { TlsAlloc() };
                assert_ne!(k, TLS_OUT_OF_INDEXES);
                v.push(k);
                if k >= 64 {
                    break;
                }
            }
            v
        };
        gate.wait(); // start
        gate.wait(); // each thread made its values
        let made_first = MANY_MADE.load(Ordering::SeqCst) - made_before;
        let live_first = LIVE.load(Ordering::SeqCst);
        gate.wait();
        gate.wait(); // each thread made its accesses
        let made_after = MANY_MADE.load(Ordering::SeqCst) - made_before;
        let live_after = LIVE.load(Ordering::SeqCst);
        gate.wait();
        for t in std_threads {
            t.join().unwrap();
        }
        #[cfg(windows)]
        for h in raw_threads {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
            // SAFETY: our thread's handle.
            unsafe {
                WaitForSingleObject(h, INFINITE);
                CloseHandle(h);
            }
        }
        let live_end = LIVE.load(Ordering::SeqCst);
        #[cfg(windows)]
        for k in fillers {
            // SAFETY: ours.
            unsafe { windows_sys::Win32::System::Threading::TlsFree(k) };
        }
        let accesses = threads as u64 * ROUNDS * MANY.len() as u64;
        let grown = live_after as i64 - live_first as i64;
        println!(
            "{threads} threads x {} values: made {made_first} at the first access, {made_after} after {accesses} more \
             accesses; live heap {grown:+} bytes over those accesses ({:.1} per access), {:+} bytes after the threads ended",
            MANY.len(),
            grown as f64 / accesses as f64,
            live_end as i64 - live_first as i64,
        );
        #[cfg(windows)]
        println!(
            "keys of the values: {}..={}",
            MANY.iter().map(|l| l.key.load(Ordering::SeqCst) - 1).min().unwrap(),
            MANY.iter().map(|l| l.key.load(Ordering::SeqCst) - 1).max().unwrap()
        );
        assert_eq!(made_first, threads * MANY.len());
        assert_eq!(made_after, made_first, "values made again on later accesses");
        assert!(grown < 64 * 1024, "the heap grew {grown} bytes over {accesses} accesses");
    }

    /// Values made by `CLEARED`'s initializer.
    #[cfg(windows)]
    static CLEARED_MADE: AtomicUsize = AtomicUsize::new(0);
    #[cfg(windows)]
    crate::fast_local! {
        static CLEARED: RefCell<Vec<u8>> = {
            CLEARED_MADE.fetch_add(1, Ordering::SeqCst);
            RefCell::new(Vec::with_capacity(64))
        };
    }

    /// Other code clears the thread's slot of a value between accesses (a
    /// stray `TlsSetValue(key, 0)`, or a `TlsFree` of the index, which
    /// empties it on every thread): the thread's value is put back, not a
    /// new one made each time and kept until the thread ends (the heap grew
    /// 0.8 GB a minute that way, run play-20261205-183131). Run it alone
    /// (`--test-threads=1`): it counts the process's live heap bytes.
    #[cfg(windows)]
    #[test]
    fn a_cleared_slot_makes_no_new_value() {
        if !fast() {
            return; // std's thread locals (no key of ours to clear)
        }
        const N: usize = 100_000;
        let (made, grown, kept) = std::thread::spawn(|| {
            use windows_sys::Win32::System::Threading::TlsSetValue;
            CLEARED.with_borrow_mut(|v| v.push(7));
            let key = CLEARED.key.load(Ordering::SeqCst) - 1;
            let made0 = CLEARED_MADE.load(Ordering::SeqCst);
            let live0 = LIVE.load(Ordering::SeqCst);
            for _ in 0..N {
                // SAFETY: this thread's slot of the test's own key.
                unsafe { TlsSetValue(key, std::ptr::null()) };
                CLEARED.with_borrow(|v| std::hint::black_box(v.len()));
            }
            let grown = LIVE.load(Ordering::SeqCst) as i64 - live0 as i64;
            (CLEARED_MADE.load(Ordering::SeqCst) - made0, grown, CLEARED.with_borrow(|v| v.clone()))
        })
        .join()
        .unwrap();
        println!(
            "{N} accesses, each after the slot was cleared: {made} values made again, live heap {grown:+} bytes \
             ({:.1} per access); {}",
            grown as f64 / N as f64,
            counts()
        );
        assert_eq!(kept, vec![7], "the thread's value was replaced");
        assert_eq!(made, 0, "values made again");
        assert!(grown < 64 * 1024, "the heap grew {grown} bytes over {N} accesses");
    }

    #[cfg(windows)]
    crate::fast_local! {
        static CHURN_A: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static CHURN_B: Cell<u64> = const { Cell::new(0) };
        /// Made only in the TLS callback at the thread's detach.
        static AT_DETACH: RefCell<Vec<u8>> = RefCell::new(vec![0u8; 4096]);
    }
    #[cfg(windows)]
    /// What `on_detach` saw: [made before, destroyed, made there].
    static DETACH_SEEN: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
    #[cfg(windows)]
    static DETACH_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// A TLS callback, as larp's `on_thread` that tells title images of a
    /// thread's detach (title code there calls the layer).
    #[cfg(windows)]
    #[used]
    #[unsafe(link_section = ".CRT$XLM")]
    static ON_DETACH: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *mut std::ffi::c_void) = on_detach;
    #[cfg(windows)]
    unsafe extern "system" fn on_detach(_: *mut std::ffi::c_void, reason: u32, _: *mut std::ffi::c_void) {
        if reason != 3 || !DETACH_ON.load(Ordering::SeqCst) {
            return;
        }
        match CHURN_B.try_with(|b| b.get()) {
            Ok(_) => DETACH_SEEN[0].fetch_add(1, Ordering::SeqCst),
            Err(_) => DETACH_SEEN[1].fetch_add(1, Ordering::SeqCst),
        };
        if AT_DETACH.try_with(|v| v.borrow().len()).is_ok() {
            DETACH_SEEN[2].fetch_add(1, Ordering::SeqCst);
        }
    }

    #[cfg(windows)]
    unsafe extern "system" fn churn_raw(_: *mut std::ffi::c_void) -> u32 {
        churn_work();
        0
    }
    #[cfg(windows)]
    fn churn_work() {
        CHURN_A.with_borrow_mut(|v| v.extend_from_slice(&[1u8; 4096]));
        CHURN_B.set(CHURN_B.get() + 1);
    }

    /// Not a check: short-lived threads (std's and `CreateThread`'s), each
    /// making two values and, at its detach, a third: the heap afterwards.
    /// Under Wine (GE-Proton11-14) the TLS callbacks' detach runs after the
    /// thread's values were destroyed: a value made before is gone there
    /// (std's makes a new one), and one first made there is not freed (with
    /// std's thread locals either: about 4 KiB a thread here).
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn churn() {
        let live0 = LIVE.load(Ordering::SeqCst);
        DETACH_ON.store(true, Ordering::SeqCst);
        const N: usize = 2000;
        for _ in 0..N {
            std::thread::spawn(churn_work).join().unwrap();
        }
        let live_std = LIVE.load(Ordering::SeqCst);
        #[cfg(windows)]
        for _ in 0..N {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::{CreateThread, INFINITE, WaitForSingleObject};
            // SAFETY: a thread that takes no parameter; waited for.
            unsafe {
                let h = CreateThread(std::ptr::null(), 0, Some(churn_raw), std::ptr::null(), 0, std::ptr::null_mut());
                assert!(!h.is_null());
                WaitForSingleObject(h, INFINITE);
                CloseHandle(h);
            }
        }
        DETACH_ON.store(false, Ordering::SeqCst);
        let live_raw = LIVE.load(Ordering::SeqCst);
        println!(
            "{N} std threads: heap {:+} bytes ({:.0} per thread); {N} CreateThread threads: {:+} ({:.0} per thread); \
             at detach: made before {}, destroyed {}, made there {}",
            live_std as i64 - live0 as i64,
            (live_std as i64 - live0 as i64) as f64 / N as f64,
            live_raw as i64 - live_std as i64,
            (live_raw as i64 - live_std as i64) as f64 / N as f64,
            DETACH_SEEN[0].load(Ordering::SeqCst),
            DETACH_SEEN[1].load(Ordering::SeqCst),
            DETACH_SEEN[2].load(Ordering::SeqCst),
        );
    }

    std::thread_local! {
        static STD_COUNT: Cell<u64> = const { Cell::new(0) };
    }

    /// Nanoseconds per access with `threads` threads each making `n`
    /// accesses of std's thread local and of a [`Local`] at once.
    fn measure(threads: usize, n: u64) -> (f64, f64) {
        let run = |fast: bool| {
            let start = Arc::new(std::sync::Barrier::new(threads));
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    let start = start.clone();
                    std::thread::spawn(move || {
                        start.wait();
                        let t = std::time::Instant::now();
                        for _ in 0..n {
                            if fast {
                                COUNT.set(std::hint::black_box(COUNT.get()) + 1);
                            } else {
                                STD_COUNT.set(std::hint::black_box(STD_COUNT.get()) + 1);
                            }
                        }
                        t.elapsed().as_nanos() as f64 / (2 * n) as f64
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).sum::<f64>() / threads as f64
        };
        (run(false), run(true))
    }

    /// Not a check: prints the cost per access of std's thread locals and
    /// of [`Local`]s (`cargo test ... tls::tests::cost -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn cost() {
        for threads in [1, 4, 9] {
            let (std, fast) = measure(threads, 2_000_000);
            println!("{threads} threads: std thread_local {std:.1} ns per access, larp_core::tls {fast:.1} ns ({})", describe());
        }
    }
}
