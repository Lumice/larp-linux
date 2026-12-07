//! The vehicles' buffer pool's lock held across a record's grow, and its
//! free path refusing link 0xFFFF (`larp_game::hooks::VehLock`).
//!
//! The race: `sub_140BC0380` checks a record's buffer sizes with no lock
//! held, then frees and allocs, each under the pool's lock on its own. Two
//! job threads growing the same record can run A free, B free (nothing),
//! A alloc, B alloc and link the owner node twice; the free list then
//! loops, a walk of it never ends and the title's watchdog ends the
//! process (runs play-20261205-154606 and play-20261206-183355; see
//! `vehfree.rs`, which diagnosed it and only guards the walks).
//!
//! - `LARP_VEH_LOCK` (on when unset; `0` turns it off, for an A/B):
//!   `sub_140BC0380` is detoured to run under the pool's own recursive lock
//!   (title+0x76B8E70), so the check and the grow are one step, and the
//!   free's `is_free_node` (`sub_140AD52D0`) refuses every index from the
//!   head up, 0xFFFF included. Each part is placed only if the title's
//!   bytes are as expected; a warning says when one is not.
//!
//! The log's boot line `veh lock: ... runs under the pool's lock` says the
//! lock path is on. While it is, a count line (the first, then at powers
//! of two) says how often a thread came to grow a record another thread
//! was growing at that moment: each one a time the old race could happen,
//! held back by the lock.
//!
//! With `LARP_VEH_FREELIST_GUARD` / `LARP_VEH_REALLOC_FREE` (`vehfree.rs`,
//! opt-in) the guard's detours run inside this lock as they ran inside the
//! title's own; its "still linked" line is then the check that the race is
//! gone.
//!
//! After mythical - larp 94fe1ed / 38dc0ce, from VIctory-xmem pull request
//! 466 (GPL-3.0-or-later).

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// `sub_140BC0380` as it was, and the lock's take, give and token.
static SLOT_ENSURE: AtomicUsize = AtomicUsize::new(0);
static LOCK_FN: AtomicUsize = AtomicUsize::new(0);
static UNLOCK_FN: AtomicUsize = AtomicUsize::new(0);
static LOCK: AtomicUsize = AtomicUsize::new(0);

/// Records being grown now, by any thread (0: a free entry). A thread that
/// finds no free entry is not counted.
const SLOTS: usize = 32;
static GROWING: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
/// Grows of a record another thread was growing.
static MET: AtomicU64 = AtomicU64::new(0);

/// Whether the switch is on: unless `0`, `off` or `false`.
fn on(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false"
        )
    })
}

/// Notes `record` in `table` as being grown: whether another entry has it
/// already, and the entry taken (to give back), if one was free.
fn claim(table: &[AtomicU64], record: u64) -> (bool, Option<usize>) {
    let met = table.iter().any(|e| e.load(Ordering::Acquire) == record);
    let taken = table.iter().position(|e| {
        e.compare_exchange(0, record, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    });
    (met, taken)
}

fn give_back(table: &[AtomicU64], taken: Option<usize>) {
    if let Some(i) = taken {
        table[i].store(0, Ordering::Release);
    }
}

/// In place of `sub_140BC0380(owner, size, record)`: the title's function
/// with the pool's lock held from its unlocked size check to its tail
/// call's return.
extern "system" fn slot_ensure_locked(owner: u64, size: u64, record: u64) -> u64 {
    let (met, taken) = claim(&GROWING, record);
    if met {
        let count = MET.fetch_add(1, Ordering::Relaxed) + 1;
        if count.is_power_of_two() {
            tracing::info!(
                "veh lock: {count} grows of a vehicle record another thread was growing at that moment, held back \
                 by the pool's lock (LARP_VEH_LOCK; without it each could link a node twice)"
            );
        }
    }
    let [lock_fn, unlock_fn, lock, original] =
        [&LOCK_FN, &UNLOCK_FN, &LOCK, &SLOT_ENSURE].map(|a| a.load(Ordering::Acquire));
    // SAFETY: the title's function as it was and its lock's take and give,
    // stored before the detour was placed; the arguments reach the
    // function as its caller passed them.
    let result = unsafe {
        let enter: extern "system" fn(usize) = std::mem::transmute(lock_fn);
        let leave: extern "system" fn(usize) = std::mem::transmute(unlock_fn);
        let original: extern "system" fn(u64, u64, u64) -> u64 = std::mem::transmute(original);
        enter(lock);
        let result = original(owner, size, record);
        leave(lock);
        result
    };
    give_back(&GROWING, taken);
    result
}

/// Places both parts in the image at `base`, unless `LARP_VEH_LOCK=0` or it
/// is a build we have no offsets for. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !on(std::env::var("LARP_VEH_LOCK").ok().as_deref()) {
        tracing::info!(
            "veh lock: off (LARP_VEH_LOCK=0): the vehicle buffer pool's grow runs as the title has it, and its race \
             can link a node twice and hang the title"
        );
        return;
    }
    let Some(l) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.veh_lock) else {
        tracing::warn!(
            "hook: none for this build (vehicle buffer pool lock): its race can hang the title"
        );
        return;
    };
    LOCK_FN.store(base + l.lock_fn, Ordering::Release);
    UNLOCK_FN.store(base + l.unlock_fn, Ordering::Release);
    LOCK.store(base + l.lock, Ordering::Release);
    let f = l.slot_ensure;
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`; the entry is compared by the call; the hook has the
    // function's signature; no title code runs yet.
    let locked = match unsafe {
        larp_loader::detour(
            base + f.rva,
            f.entry,
            f.rip_relative,
            slot_ensure_locked as *const () as usize,
            &SLOT_ENSURE,
        )
    } {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(
                "hook: vehicle buffer pool slot_ensure at title+{:#x} not placed: {e}; its race can hang the title",
                f.rva
            );
            false
        }
    };
    let at = l.is_free_head_cmp;
    let refuses = match l.is_free_patch() {
        // SAFETY: as above; the patch compares all nine bytes first.
        Some((old, new)) => match unsafe { larp_loader::patch(base + at, &old, &new) } {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(
                    "hook: vehicle buffer pool is_free_node at title+{at:#x} not patched: {e}"
                );
                false
            }
        },
        None => {
            tracing::warn!(
                "hook: vehicle buffer pool is_free_node at title+{at:#x} not patched: its head is out of reach"
            );
            false
        }
    };
    if locked || refuses {
        tracing::info!(
            "veh lock: the vehicle buffer pool's slot_ensure (title+{:#x}) {} under the pool's lock \
             (title+{:#x}); is_free_node (title+{at:#x}) {} (LARP_VEH_LOCK; 0 turns it off)",
            f.rva,
            if locked { "runs" } else { "does NOT run" },
            l.lock,
            if refuses {
                "refuses link 0xFFFF"
            } else {
                "is as the title has it"
            }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    #[test]
    fn the_switch_is_on_unless_turned_off() {
        assert!(on(None));
        assert!(on(Some("1")));
        assert!(on(Some("")));
        assert!(!on(Some("0")));
        assert!(!on(Some(" 0 ")));
        assert!(!on(Some("off")));
        assert!(!on(Some("FALSE")));
    }

    #[test]
    fn a_record_another_thread_grows_is_met() {
        let table: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
        let a = claim(&table, 0x1000);
        assert_eq!(a, (false, Some(0)));
        let b = claim(&table, 0x1000);
        assert_eq!(b, (true, Some(1)));
        // The table is full: met, but not noted.
        assert_eq!(claim(&table, 0x2000), (false, None));
        assert_eq!(claim(&table, 0x1000), (true, None));
        give_back(&table, a.1);
        give_back(&table, None);
        assert_eq!(claim(&table, 0x2000), (false, Some(0)));
        give_back(&table, b.1);
        assert_eq!(claim(&table, 0x1000), (false, Some(1)));
    }

    /// What the stand-ins saw, in order.
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// The stand-in lock, and whether a stand-in `slot_ensure` is running.
    static HELD: AtomicBool = AtomicBool::new(false);
    static INSIDE: AtomicBool = AtomicBool::new(false);

    fn seen(what: String) {
        SEEN.lock().unwrap().push(what);
    }

    extern "system" fn enter(token: usize) {
        let start = Instant::now();
        while HELD
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the lock is never given back"
            );
            std::thread::yield_now();
        }
        seen(format!("enter {token:#x}"));
    }

    extern "system" fn leave(token: usize) {
        seen(format!("leave {token:#x}"));
        HELD.store(false, Ordering::Release);
    }

    /// The first call waits, inside the lock, until the second thread has
    /// come to the same record and is held back.
    extern "system" fn ensure(owner: u64, size: u64, record: u64) -> u64 {
        assert!(
            !INSIDE.swap(true, Ordering::AcqRel),
            "two slot_ensures at once"
        );
        seen(format!("ensure {owner} {size} {record:#x}"));
        if owner == 1 {
            let start = Instant::now();
            while MET.load(Ordering::Acquire) == 0 {
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "the second thread never came"
                );
                std::thread::yield_now();
            }
            // Room for it to take the lock if it could.
            std::thread::sleep(Duration::from_millis(50));
        }
        INSIDE.store(false, Ordering::Release);
        owner * 100 + size
    }

    /// The only test that sets the statics the hook reads.
    #[test]
    fn slot_ensure_runs_whole_under_the_lock() {
        LOCK_FN.store(enter as *const () as usize, Ordering::Release);
        UNLOCK_FN.store(leave as *const () as usize, Ordering::Release);
        LOCK.store(0x76B_8E70, Ordering::Release);
        SLOT_ENSURE.store(ensure as *const () as usize, Ordering::Release);
        let first = std::thread::spawn(|| slot_ensure_locked(1, 7, 0xA000));
        // Once the first is inside, the second comes to the same record.
        let start = Instant::now();
        while !INSIDE.load(Ordering::Acquire) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the first thread never ran"
            );
            std::thread::yield_now();
        }
        let second = std::thread::spawn(|| slot_ensure_locked(2, 9, 0xA000));
        assert_eq!(first.join().unwrap(), 107);
        assert_eq!(second.join().unwrap(), 209);
        assert_eq!(MET.load(Ordering::Acquire), 1);
        assert_eq!(
            *SEEN.lock().unwrap(),
            [
                "enter 0x76b8e70",
                "ensure 1 7 0xa000",
                "leave 0x76b8e70",
                "enter 0x76b8e70",
                "ensure 2 9 0xa000",
                "leave 0x76b8e70"
            ]
        );
        // Both entries given back.
        assert!(GROWING.iter().all(|e| e.load(Ordering::Acquire) == 0));
    }
}
