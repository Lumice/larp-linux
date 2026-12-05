//! Per-build addresses in known title builds.
//!
//! Only per-build offsets live here (nothing of the title
//! itself). Every lookup checks the build's hash first.

/// First 16 hex digits of the BLAKE3 of the Series X 1.0.2.1 executable.
const BUILD_1_0_2_1: &str = "b99f876b74d4a77f";

/// The watchdog's heartbeat (title+0x71b6338): a time three of the title's
/// functions store there as it advances. The watchdog thread looks at it
/// once a second and ends the process when it has not changed for 30 looks
/// in a row, or when a section the title marked as GPU work has been open
/// for 300 s (the loop's first form only). The handler it calls decodes
/// "GPU Loc Sig" and writes 0x4d8bd421 to address 0: the kill the crash
/// reports show. Only the watchdog reads the heartbeat, and only to see
/// whether it changed, so a value written to it from outside counts as
/// the title advancing.
const HEARTBEAT: usize = 0x71b6338;

/// The address of the title's watchdog heartbeat ([`HEARTBEAT`]) in the
/// image at `base` whose original BLAKE3 is `hash`; `None` for another build.
pub fn watchdog_heartbeat(base: usize, hash: &blake3::Hash) -> Option<usize> {
    hash.to_hex().starts_with(BUILD_1_0_2_1).then_some(base + HEARTBEAT)
}

/// The watchdog's quit flag (bit 0 of the byte at title+0x71b6340): set,
/// its thread leaves before it counts (found in VIctory-NVIDIA #1428).
const WATCHDOG_QUIT: usize = 0x71b6340;

/// Where the watchdog kills the process (title+0x23cf683):
/// `mov dword ptr [0], 0x4d8bd421`.
const WATCHDOG_TRAP: usize = 0x23cf683;
const WATCHDOG_TRAP_BYTES: [u8; 11] = [0xc7, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00, 0x21, 0xd4, 0x8b, 0x4d];

/// The address of the title's watchdog quit flag ([`WATCHDOG_QUIT`]) in the
/// image at `base` whose original BLAKE3 is `hash`, when the watchdog's trap
/// is where it was found; `None` for another build.
pub fn watchdog_quit_flag(base: usize, hash: &blake3::Hash) -> Option<usize> {
    if !hash.to_hex().starts_with(BUILD_1_0_2_1) {
        return None;
    }
    // SAFETY: inside the mapped image of the build the offsets were read
    // from; code is readable.
    let found = unsafe {
        std::slice::from_raw_parts((base + WATCHDOG_TRAP) as *const u8, WATCHDOG_TRAP_BYTES.len())
    };
    (found == WATCHDOG_TRAP_BYTES).then_some(base + WATCHDOG_QUIT)
}

/// What a stack dump during a stall reads of the title (`crate::stacks`),
/// for this build: places the title's own code keeps, read without
/// taking anything (a stalled title holds what it holds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StallSpots {
    /// The watchdog's heartbeat ([`HEARTBEAT`], an rva).
    pub heartbeat: usize,
    /// The count of sections the title marked as GPU work and has open
    /// (a u32 the marking functions add to and take from; the watchdog's
    /// second loop looks at their ages).
    pub gpu_sections: usize,
    /// One of the title's locks (a qword: `0xffffffff_00000000` free; else
    /// the owner's title thread number in the high half and the count in
    /// the low half; the owner's recursion at +16). The only busy thread
    /// of the first watchdog kill (run play-20261205-154606) walked a free
    /// list under this one.
    pub lock: usize,
    /// In the title's static TLS block: the thread's own number in the
    /// title's thread numbering (what its locks store as the owner;
    /// `u32::MAX` until the thread first takes one).
    pub tls_thread_number: usize,
    /// In the title's static TLS block: the thread's slot of the GPU
    /// sections it has open (null: none open), a u32 count at +4 and the
    /// times they opened from +8.
    pub tls_gpu_slot: usize,
}

/// [`StallSpots`] of the image whose original BLAKE3 is `hash`; `None` for
/// another build.
pub(crate) fn stall_spots(hash: &blake3::Hash) -> Option<StallSpots> {
    hash.to_hex().starts_with(BUILD_1_0_2_1).then_some(StallSpots {
        heartbeat: HEARTBEAT,
        gpu_sections: 0x71b6334,
        lock: 0x76b8e70,
        tls_thread_number: 5204,
        tls_gpu_slot: 1032,
    })
}
