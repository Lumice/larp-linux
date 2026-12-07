//! Prewarm of the host driver's own shader cache (`LARP_PREWARM_ALL`; on
//! by default under Wine with an NVIDIA GPU, `0` turns it off, `1` turns it
//! on under Wine with another GPU): at the start-up hold, the listed graphics
//! pipelines whose blob is on disk are created from it and released,
//! not passed over (`super::blobs::pipeline`), so the driver makes and
//! caches their code before the world starts.
//!
//! Why: a pipeline's blob holds the driver's pipeline cache data and its
//! SPIR-V, and the first creation from it in a driver cache's life can
//! still take the driver up to 1.4 s (mesh pipelines with blobs of 384 KB
//! and more: 23 of the 25 creations over 200 ms in six logged runs); the
//! next run made the same pipeline from the same blob in 27 ms. With the
//! listed pipelines passed over at the start, that first creation came
//! at the pipeline's first draw, on the title's thread: the hitches of play.
//!
//! - Only blobs of at least `LARP_PREWARM_MIN_KB` (default 128; 0 = all):
//!   where the slow creations were, and what the driver's cache can hold
//!   (NVIDIA's index takes 32-bit offsets, so a cache past 4 GiB is not
//!   read back).
//! - Each pipeline prewarmed is written to a record beside the blobs
//!   (`prewarmed-<tag>.txt`, the tag a hash of `__GL_SHADER_DISK_CACHE_PATH`,
//!   so another driver cache has its own record) and is not prewarmed
//!   again: the driver keeps its code. A record of a cache since deleted
//!   only leaves those pipelines to their first draw, as without this.
//! - It stops when the driver's cache file reaches
//!   `LARP_PREWARM_NV_LIMIT_MB` (default 3900 MiB, under NVIDIA's 4 GiB;
//!   0 = no limit), read under `__GL_SHADER_DISK_CACHE_PATH` if that is
//!   set and readable.
//! - One line when the hold ends: how many were prewarmed, in what time,
//!   and how many were left (under the size, in the record, past the limit).
//! - On by default only under Wine with an NVIDIA adapter: the limit reads
//!   NVIDIA's cache file, and other drivers' caches are untested here.
//! - Under Wine only. On Windows (`host::on_wine` false) the switch is
//!   refused with one warning: its limit reads NVIDIA's Linux cache, which
//!   is not there, so it would fill the driver's shared Windows cache
//!   without a bound and may evict other programs' entries; and its gain
//!   was measured under vkd3d-proton, whose blobs hold SPIR-V the driver
//!   compiles again, while a native blob holds the driver's own code.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The prewarm's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Settings {
    pub(super) on: bool,
    /// `LARP_PREWARM_ALL` is unset: [`Settings::with_default`] decides.
    pub(super) unset: bool,
    /// Blobs smaller than this are left to their first draw.
    pub(super) min_bytes: u64,
    /// Stop at a driver cache file of this many bytes (`None`: no limit).
    pub(super) nv_limit: Option<u64>,
    /// `__GL_SHADER_DISK_CACHE_PATH`, if set.
    pub(super) nv_path: Option<String>,
}

pub(super) const MIN_KB: u64 = 128;
pub(super) const NV_LIMIT_MB: u64 = 3900;

impl Settings {
    pub(super) fn parse(on: Option<&str>, min_kb: Option<&str>, nv_limit_mb: Option<&str>, nv_path: Option<&str>) -> Settings {
        let unset = on.is_none();
        let on = matches!(on.map(str::trim), Some(v) if !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false") && !v.eq_ignore_ascii_case("off"));
        let number = |raw: Option<&str>, default: u64| raw.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default);
        let limit_mb = number(nv_limit_mb, NV_LIMIT_MB);
        Settings {
            on,
            unset,
            min_bytes: number(min_kb, MIN_KB) * 1024,
            nv_limit: (limit_mb > 0).then_some(limit_mb * 1024 * 1024),
            nv_path: nv_path.map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned),
        }
    }

    /// The default for an unset `LARP_PREWARM_ALL`: on under Wine (`wine`)
    /// with an NVIDIA adapter (`nvidia`), off otherwise. A set value is kept.
    pub(super) fn with_default(mut self, wine: bool, nvidia: bool) -> Settings {
        if self.unset {
            self.on = wine && nvidia;
        }
        self
    }

    /// These settings on a host: on Windows (not `wine`) the prewarm is
    /// off, and the second value says whether it was asked for there.
    pub(super) fn on_host(mut self, wine: bool) -> (Settings, bool) {
        let refused = self.on && !wine;
        if refused {
            self.on = false;
        }
        (self, refused)
    }

    /// The record's file name: one per driver cache.
    pub(super) fn record_name(&self) -> String {
        let path = self.nv_path.as_deref().unwrap_or("");
        let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        format!("prewarmed-{hash:016x}.txt")
    }
}

fn settings() -> &'static Settings {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        let var = |name: &str| std::env::var(name).ok();
        let wine = crate::host::on_wine();
        // Asked first at the start-up hold, long after the host is made; never
        // made from here (no D3D12 device for a lookup, and no re-entry).
        let nvidia = crate::host::host_if_initialized().is_some_and(|h| h.is_nvidia());
        let (s, refused) = Settings::parse(
            var("LARP_PREWARM_ALL").as_deref(),
            var("LARP_PREWARM_MIN_KB").as_deref(),
            var("LARP_PREWARM_NV_LIMIT_MB").as_deref(),
            var("__GL_SHADER_DISK_CACHE_PATH").as_deref(),
        )
        .with_default(wine, nvidia)
        .on_host(wine);
        if refused {
            tracing::warn!(
                "pipelines: LARP_PREWARM_ALL is ignored on Windows: its limit reads NVIDIA's Linux shader cache, so \
                 here it could fill the driver's shared cache without a bound (it is for Wine/Proton only)"
            );
        }
        if s.on {
            tracing::info!(
                min_kb = s.min_bytes / 1024,
                nv_limit_mb = s.nv_limit.map_or(0, |b| b / (1024 * 1024)),
                nv_cache = s.nv_path.as_deref().unwrap_or("(not set)"),
                record = %s.record_name(),
                "pipelines: listed ones with a blob are created from it at the start-up hold, so the driver caches \
                 their code (LARP_PREWARM_ALL; on by default under Wine with an NVIDIA GPU, 0 turns it off)"
            );
        } else if wine {
            tracing::info!(
                nvidia,
                "pipelines: no prewarm of the driver's cache (LARP_PREWARM_ALL is 0, or unset with a GPU that is not \
                 NVIDIA's)"
            );
        }
        s
    })
}

/// Whether the prewarm is on.
pub(super) fn on() -> bool {
    settings().on
}

/// What is decided of a listed pipeline whose blob is on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Want {
    Prewarm,
    Small,
    Recorded,
    Stopped,
}

pub(super) fn want(s: &Settings, recorded: &HashSet<String>, stopped: bool, name: &str, bytes: u64) -> Want {
    if bytes < s.min_bytes {
        Want::Small
    } else if recorded.contains(name) {
        Want::Recorded
    } else if stopped {
        Want::Stopped
    } else {
        Want::Prewarm
    }
}

/// The record's names, from its text.
pub(super) fn parse_record(text: &str) -> HashSet<String> {
    text.lines().map(str::trim).filter(|l| l.len() == 32 && l.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_owned).collect()
}

/// The blobs' folder (set by [`use_dir`]) and what its record holds.
static DIR: OnceLock<PathBuf> = OnceLock::new();

/// The folder of this host's blobs, where the record is kept.
pub(super) fn use_dir(dir: &Path) {
    let _ = DIR.set(dir.to_path_buf());
}

fn recorded() -> &'static HashSet<String> {
    static RECORDED: OnceLock<HashSet<String>> = OnceLock::new();
    RECORDED.get_or_init(|| {
        let Some(dir) = DIR.get() else { return HashSet::new() };
        std::fs::read_to_string(dir.join(settings().record_name())).map(|t| parse_record(&t)).unwrap_or_default()
    })
}

/// Counts: prewarmed, their µs, left small, left recorded, left past the limit.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static STOPPED: AtomicBool = AtomicBool::new(false);
/// The driver cache's size when the prewarm began.
static NV_AT_START: OnceLock<Option<u64>> = OnceLock::new();

/// Whether the listed pipeline `name`, its entry `bytes` long, is created
/// from its blob now rather than passed over (with the prewarm on).
pub(super) fn wanted(name: &str, bytes: u64) -> bool {
    let s = settings();
    if !s.on {
        return false;
    }
    NV_AT_START.get_or_init(|| nv_bytes(s));
    let w = want(s, recorded(), STOPPED.load(Relaxed), name, bytes);
    match w {
        Want::Prewarm => return true,
        Want::Small => COUNTS[2].fetch_add(1, Relaxed),
        Want::Recorded => COUNTS[3].fetch_add(1, Relaxed),
        Want::Stopped => COUNTS[4].fetch_add(1, Relaxed),
    };
    false
}

/// The record's file, opened to append, and lines not flushed yet.
static WRITER: Mutex<Option<(std::io::BufWriter<std::fs::File>, u64)>> = Mutex::new(None);

/// `name` was created from its blob for the prewarm, in `took`.
pub(super) fn done(name: &str, took: Duration) {
    let n = COUNTS[0].fetch_add(1, Relaxed) + 1;
    COUNTS[1].fetch_add(u64::try_from(took.as_micros()).unwrap_or(u64::MAX), Relaxed);
    {
        let mut writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        if writer.is_none()
            && let Some(dir) = DIR.get()
        {
            match std::fs::OpenOptions::new().create(true).append(true).open(dir.join(settings().record_name())) {
                Ok(f) => *writer = Some((std::io::BufWriter::new(f), 0)),
                Err(e) => tracing::warn!(error = %e, "pipelines: the prewarm's record cannot be written"),
            }
        }
        if let Some((w, unflushed)) = writer.as_mut() {
            let _ = writeln!(w, "{name}");
            *unflushed += 1;
            if *unflushed >= 256 {
                let _ = w.flush();
                *unflushed = 0;
            }
        }
    }
    if n % 256 == 0 {
        check_limit();
    }
}

/// Stops the prewarm if the driver's cache has reached the limit.
fn check_limit() {
    let s = settings();
    let (Some(limit), Some(now)) = (s.nv_limit, nv_bytes(s)) else { return };
    if now >= limit && !STOPPED.swap(true, Relaxed) {
        tracing::warn!(
            nv_cache_mb = now / (1024 * 1024),
            limit_mb = limit / (1024 * 1024),
            prewarmed = COUNTS[0].load(Relaxed),
            "pipelines: the prewarm stops, the driver's shader cache is at its limit (LARP_PREWARM_NV_LIMIT_MB)"
        );
    }
}

/// The largest `.bin` under the driver cache's folder, if it is set and
/// can be read: NVIDIA keeps `GLCache/<app>/<hash>/<n>.bin` there.
fn nv_bytes(s: &Settings) -> Option<u64> {
    let path = s.nv_path.as_deref()?;
    // A Unix path, seen through Wine's drive for the root.
    let dir = if path.starts_with('/') { PathBuf::from(format!("Z:{path}")) } else { PathBuf::from(path) };
    largest_bin(&dir, 4)
}

/// The size of the largest `.bin` file at most `depth` folders below `dir`.
pub(super) fn largest_bin(dir: &Path, depth: u32) -> Option<u64> {
    let mut largest = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let found = if meta.is_dir() {
            if depth == 0 { None } else { largest_bin(&entry.path(), depth - 1) }
        } else if entry.path().extension().is_some_and(|e| e == "bin") {
            Some(meta.len())
        } else {
            None
        };
        largest = largest.max(found);
    }
    largest
}

/// Says what the prewarm did, once (when the start-up hold ends), and
/// writes out the record.
pub(super) fn say() {
    if !on() {
        return;
    }
    if let Some((w, _)) = WRITER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        let _ = w.flush();
    }
    static SAID: AtomicBool = AtomicBool::new(false);
    if SAID.swap(true, Relaxed) {
        return;
    }
    let s = settings();
    let mb = |b: Option<u64>| b.map_or(-1, |b| (b / (1024 * 1024)) as i64);
    tracing::info!(
        prewarmed = COUNTS[0].load(Relaxed),
        prewarm_s = format_args!("{:.1}", COUNTS[1].load(Relaxed) as f64 / 1e6),
        left_under_min_kb = COUNTS[2].load(Relaxed),
        left_in_record = COUNTS[3].load(Relaxed),
        left_past_nv_limit = COUNTS[4].load(Relaxed),
        stopped_at_nv_limit = STOPPED.load(Relaxed),
        nv_cache_mb_before = mb(NV_AT_START.get().copied().flatten()),
        nv_cache_mb_now = mb(nv_bytes(s)),
        "pipelines: prewarm done (LARP_PREWARM_ALL; prewarm_s is the driver's time summed over the workers)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_parse() {
        let off = Settings::parse(None, None, None, None);
        assert!(!off.on);
        assert_eq!(off.min_bytes, 128 * 1024);
        assert_eq!(off.nv_limit, Some(3900 * 1024 * 1024));
        assert_eq!(off.nv_path, None);
        assert!(!Settings::parse(Some("0"), None, None, None).on);
        assert!(!Settings::parse(Some(" off"), None, None, None).on);
        let on = Settings::parse(Some("1"), Some("0"), Some("0"), Some(" /x/nv "));
        assert!(on.on);
        assert_eq!(on.min_bytes, 0);
        assert_eq!(on.nv_limit, None);
        assert_eq!(on.nv_path.as_deref(), Some("/x/nv"));
        // Bad numbers keep their defaults.
        let bad = Settings::parse(Some("1"), Some("-3"), Some("big"), Some(""));
        assert_eq!((bad.min_bytes, bad.nv_limit, bad.nv_path), (128 * 1024, Some(3900 * 1024 * 1024), None));
    }

    /// Unset: on under Wine with an NVIDIA adapter only; a set value wins
    /// on every host (and `on_host` still refuses it on Windows).
    #[test]
    fn the_prewarm_is_on_by_default_under_wine_with_nvidia() {
        for (wine, nvidia, want) in [(true, true, true), (true, false, false), (false, true, false), (false, false, false)] {
            let unset = Settings::parse(None, None, None, None).with_default(wine, nvidia);
            assert_eq!(unset.on, want, "unset, wine {wine}, nvidia {nvidia}");
            let (on_host, refused) = unset.on_host(wine);
            assert_eq!((on_host.on, refused), (want, false), "unset, wine {wine}, nvidia {nvidia}");
            let off = Settings::parse(Some("0"), None, None, None).with_default(wine, nvidia);
            assert!(!off.on, "0, wine {wine}, nvidia {nvidia}");
            let asked = Settings::parse(Some("1"), None, None, None).with_default(wine, nvidia);
            assert!(asked.on, "1, wine {wine}, nvidia {nvidia}");
            assert_eq!(asked.on_host(wine).0.on, wine, "1, wine {wine}, nvidia {nvidia}");
        }
    }

    /// On Windows the prewarm is refused (and said to be), whatever its
    /// limits; under Wine the settings are kept as they are.
    #[test]
    fn the_prewarm_is_refused_on_windows() {
        let asked = Settings::parse(Some("1"), Some("0"), Some("0"), Some("/x/nv"));
        assert_eq!(asked.clone().on_host(true), (asked.clone(), false));
        let (windows, refused) = asked.clone().on_host(false);
        assert!(refused && !windows.on);
        assert_eq!(Settings { on: true, ..windows }, asked);
        let unset = Settings::parse(None, None, None, None);
        assert_eq!(unset.clone().on_host(false), (unset.clone(), false));
        assert_eq!(unset.clone().on_host(true), (unset, false));
        let off = Settings::parse(Some("0"), None, None, None);
        assert_eq!(off.clone().on_host(false), (off, false));
    }

    #[test]
    fn record_name_follows_the_driver_cache() {
        let a = Settings::parse(Some("1"), None, None, Some("/a/nvidia-glcache-larp"));
        let b = Settings::parse(Some("1"), None, None, Some("/a/nvidia-glcache-larp2"));
        let none = Settings::parse(Some("1"), None, None, None);
        assert_ne!(a.record_name(), b.record_name());
        assert_ne!(a.record_name(), none.record_name());
        assert_eq!(a.record_name(), Settings::parse(None, Some("1"), None, Some("/a/nvidia-glcache-larp")).record_name());
        assert!(a.record_name().starts_with("prewarmed-") && a.record_name().ends_with(".txt"));
    }

    #[test]
    fn what_is_prewarmed() {
        let s = Settings::parse(Some("1"), Some("256"), None, None);
        let recorded = parse_record("0123456789abcdef0123456789abcdef\nnot a name\n\n");
        assert_eq!(recorded.len(), 1);
        let name = "fedcba9876543210fedcba9876543210";
        assert_eq!(want(&s, &recorded, false, name, 255 * 1024), Want::Small);
        assert_eq!(want(&s, &recorded, false, name, 256 * 1024), Want::Prewarm);
        assert_eq!(want(&s, &recorded, false, "0123456789abcdef0123456789abcdef", 900 * 1024), Want::Recorded);
        assert_eq!(want(&s, &recorded, true, name, 900 * 1024), Want::Stopped);
        let all = Settings::parse(Some("1"), Some("0"), None, None);
        assert_eq!(want(&all, &recorded, false, name, 33), Want::Prewarm);
    }

    #[test]
    fn largest_bin_looks_two_folders_down() {
        let root = std::env::temp_dir().join(format!("larp-prewarm-test-{}", std::process::id()));
        let deep = root.join("GLCache").join("app").join("hash");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("1.bin"), vec![0u8; 300]).unwrap();
        std::fs::write(deep.join("1.toc"), vec![0u8; 900]).unwrap();
        std::fs::write(deep.join("2.bin"), vec![0u8; 32]).unwrap();
        assert_eq!(largest_bin(&root, 4), Some(300));
        assert_eq!(largest_bin(&root, 1), None);
        assert_eq!(largest_bin(&root.join("missing"), 4), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
