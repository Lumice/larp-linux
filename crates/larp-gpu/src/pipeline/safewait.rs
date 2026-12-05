//! What keeps the opt-in wait limit (`LARP_PIPELINE_WAIT_MS`,
//! `super::make::ready`) from skipping a draw whose loss lasts.
//!
//! With the limit on, a draw whose graphics pipeline is not made within the
//! frame's limit is skipped. In one run (play-20261205-195104) that skipped
//! the title's one-time exposure reset (`PS_ResetExposure`) two frames after
//! a load: the exposure never started and the scene stayed dark until the
//! title was restarted. Of the 16,026 draws of 863 pipelines skipped at
//! that load, others were one-time too: 13 studio-shot lighting passes
//! (`PS_STUDIOSHOT_*_LIGHTING`), the interiors' set-up draws, clears, the
//! water's top-down caches, the boat hull atlas, the grass trail map and
//! the imposter (octahedral) captures.
//!
//! A draw is never skipped, and waits as it would without the limit, when:
//!
//! - one of its shaders is named in [`NEVER_SKIP_NAMES`] (by the title's
//!   name for it, the `<stage>_<name>_<8 hex>_Wrapped` entry its container
//!   holds, matched by prefix: one entry covers a shader's variants), or its
//!   hash is in [`NEVER_SKIP_HASHES`] (those seen skipped, in case a
//!   container holds no name);
//! - its pixel shader can write through unordered access (a buffer or
//!   image store or atomic in its console code, or code that does not
//!   decode): what it writes is read later, by other passes or frames;
//! - more than [`Limits::max_pending`] pipelines not made yet were asked
//!   for in the frame (a load's burst), and for [`Limits::hold_frames`]
//!   frames after;
//! - within [`Limits::hold_frames`] frames after the world starts (the
//!   title's render phases are built, `super::make::wait_until_all_made`) or
//!   after a load (the first game tick after [`LOAD_GAP`] frames with none:
//!   the loading screen's frames are not ticked).
//!
//! Each such decision is said once per pipeline in the pipeline log
//! (`super::pipelog::never_skipped`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// The wait limit's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Limits {
    /// What title threads may wait per frame, all together
    /// (`LARP_PIPELINE_WAIT_MS`).
    pub(super) budget: Duration,
    /// More pipelines not made than this asked for in one frame is a burst
    /// (`LARP_PIPELINE_WAIT_MAX_PENDING`, default 16).
    pub(super) max_pending: u64,
    /// Frames after the world's start, a load or a burst in which nothing
    /// is skipped (`LARP_PIPELINE_WAIT_HOLD_FRAMES`, default 300).
    pub(super) hold_frames: u64,
}

pub(super) const MAX_PENDING: u64 = 16;
pub(super) const HOLD_FRAMES: u64 = 300;

/// Frames with no game tick that make the next tick a load's end.
pub(super) const LOAD_GAP: u64 = 30;

impl Limits {
    /// From the variables' values; `None` (the limit off) unless the budget
    /// is a whole number of milliseconds above 0.
    pub(super) fn parse(budget: Option<&str>, max_pending: Option<&str>, hold_frames: Option<&str>) -> Option<Limits> {
        let ms = budget?.trim().parse::<u64>().ok().filter(|&ms| ms > 0)?;
        let count = |raw: Option<&str>, default: u64| raw.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default);
        Some(Limits {
            budget: Duration::from_millis(ms),
            max_pending: count(max_pending, MAX_PENDING),
            hold_frames: count(hold_frames, HOLD_FRAMES),
        })
    }
}

/// Why a draw was not skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keep {
    Named,
    Hash,
    WritesUav,
    Burst,
    AfterWorldStart,
    AfterLoad,
}

impl Keep {
    pub(super) const ALL: [Keep; 6] =
        [Keep::Named, Keep::Hash, Keep::WritesUav, Keep::Burst, Keep::AfterWorldStart, Keep::AfterLoad];

    pub(super) fn text(self) -> &'static str {
        match self {
            Keep::Named => "named one-time pass",
            Keep::Hash => "listed shader hash",
            Keep::WritesUav => "pixel shader writes a UAV",
            Keep::Burst => "burst of pipelines not made",
            Keep::AfterWorldStart => "after the world's start",
            Keep::AfterLoad => "after a load",
        }
    }

    pub(super) fn index(self) -> usize {
        Keep::ALL.iter().position(|&k| k == self).unwrap_or(0)
    }

    fn from_index(i: u8) -> Keep {
        Keep::ALL[usize::from(i).min(Keep::ALL.len() - 1)]
    }
}

/// The title's names (prefixes of the container's entry name) of the
/// shaders whose draws are never skipped: work the title does once, at a
/// load or when a cache is made, whose loss lasts. From the draws the limit
/// skipped in runs play-20261205-195104 and -192550.
pub(super) const NEVER_SKIP_NAMES: &[&str] = &[
    // The exposure: reset once after a load, then carried from frame to frame.
    "PS_ResetExposure_",
    "PS_CalculateExposure_",
    // Studio-shot (character and vehicle preview) lighting.
    "PS_STUDIOSHOT_",
    // Interiors: their depth, stencil and the draws that set them up.
    "PS_InteriorDrawClearDepth_",
    "PS_InteriorDraw_",
    "VS_BlitInteriorStencilQuads_",
    // Clears of targets later passes read.
    "PS_Clear_",
    "PS_ClearUint32_",
    "VS_Clear_",
    "VS_screenTransformClearRipple_",
    // The water's top-down caches.
    "PS_CoarseWaterHeightTopDown_",
    "PS_NormalsTopDown_",
    "PS_FlowDirection_",
    // The boat hull atlas, the grass trail map, imposter captures.
    "VS_GeometryToBoatHullAtlas_",
    "PS_TrailMapPropGrassFlatten_",
    "PS_OctaOrtho",
    // The decoration (skin) bake, all variants (also lasting, `super::make::Pending::lasting`).
    "PS_BakeDecorations_",
];

/// Shader hashes (first 16 hex digits, as logged) of the same passes, as
/// seen skipped: in case a container holds no entry name.
pub(super) const NEVER_SKIP_HASHES: &[&str] = &[
    "42ac930cbc57650f", // PS_ResetExposure_396dfccc
    "519f4440b7429d67", // PS_BakeDecorations_0010_b1e4d949
    "2cdb8b7466ba0b3f", // PS_BakeDecorations_1010_b1e4d949
];

/// Whether `name` (a container's entry name) is one of [`NEVER_SKIP_NAMES`].
pub(super) fn named(name: &str) -> bool {
    NEVER_SKIP_NAMES.iter().any(|prefix| name.starts_with(prefix))
}

/// One of a pipeline's shaders, as [`classify`] sees it.
pub(super) struct Stage<'a> {
    pub(super) stage: &'a str,
    pub(super) hash: &'a str,
    pub(super) name: Option<&'a str>,
}

/// Whether a pipeline's draws are never skipped for what its shaders are,
/// and what said so (a name or a hash): by name, by hash, then a pixel
/// shader that writes through unordered access (`writes_uav(i)` of the
/// `i`th stage, asked only of pixel stages and only if nothing else
/// matched).
pub(super) fn classify(stages: &[Stage<'_>], mut writes_uav: impl FnMut(usize) -> bool) -> Option<(Keep, String)> {
    if let Some(name) = stages.iter().filter_map(|s| s.name).find(|n| named(n)) {
        return Some((Keep::Named, name.to_owned()));
    }
    if let Some(s) = stages.iter().find(|s| NEVER_SKIP_HASHES.contains(&s.hash)) {
        return Some((Keep::Hash, format!("{} {}", s.stage, s.hash)));
    }
    stages
        .iter()
        .enumerate()
        .find(|(i, s)| s.stage == "pixel" && writes_uav(*i))
        .map(|(_, s)| (Keep::WritesUav, format!("{} {} {}", s.stage, s.hash, s.name.unwrap_or("?"))))
}

/// The frames in which nothing is skipped, whatever the pipeline.
pub(super) struct Holds {
    /// Nothing is skipped before this frame (0: no hold yet), and why.
    until: AtomicU64,
    why: AtomicU8,
    /// The frame counted, and the pipelines not made asked for in it.
    asks: Mutex<(u64, u64)>,
    /// The frame of the last game tick (`u64::MAX`: none yet).
    last_tick: AtomicU64,
}

impl Holds {
    pub(super) const fn new() -> Holds {
        Holds { until: AtomicU64::new(0), why: AtomicU8::new(0), asks: Mutex::new((u64::MAX, 0)), last_tick: AtomicU64::new(u64::MAX) }
    }

    /// Nothing is skipped from `frame` for `frames` frames (a hold already
    /// longer stays).
    pub(super) fn hold(&self, frame: u64, frames: u64, why: Keep) {
        let until = frame.saturating_add(frames);
        if self.until.fetch_max(until, Relaxed) < until {
            self.why.store(why.index() as u8, Relaxed);
        }
    }

    /// The hold `frame` is in, if any.
    pub(super) fn held(&self, frame: u64) -> Option<Keep> {
        (frame < self.until.load(Relaxed)).then(|| Keep::from_index(self.why.load(Relaxed)))
    }

    /// A pipeline not made is asked for in `frame`, the first time in that
    /// frame: whether that makes more than `limits.max_pending` (a burst,
    /// which holds for `limits.hold_frames`).
    pub(super) fn ask(&self, frame: u64, limits: &Limits) -> bool {
        let count = {
            let mut asks = self.asks.lock().unwrap_or_else(|e| e.into_inner());
            if asks.0 != frame {
                *asks = (frame, 0);
            }
            asks.1 += 1;
            asks.1
        };
        let burst = count > limits.max_pending;
        if burst {
            self.hold(frame, limits.hold_frames, Keep::Burst);
        }
        burst
    }

    /// A game tick began in `frame`: the first after [`LOAD_GAP`] frames
    /// without one (or the first of all) ends a load, and holds.
    pub(super) fn ticked(&self, frame: u64, hold_frames: u64) {
        let last = self.last_tick.swap(frame, Relaxed);
        if last == u64::MAX || frame.saturating_sub(last) > LOAD_GAP {
            self.hold(frame, hold_frames, Keep::AfterLoad);
        }
    }
}

/// Whether a draw whose pipeline is not made is never skipped, and why: for
/// what its shaders are (`fixed`), a burst in its frame (counted when
/// `first_ask_in_frame`), or a hold.
pub(super) fn never_skip(
    holds: &Holds,
    limits: &Limits,
    frame: u64,
    first_ask_in_frame: bool,
    fixed: Option<Keep>,
) -> Option<Keep> {
    let burst = first_ask_in_frame && holds.ask(frame, limits);
    fixed.or(burst.then_some(Keep::Burst)).or_else(|| holds.held(frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits { budget: Duration::from_millis(8), max_pending: 3, hold_frames: 10 };

    #[test]
    fn limits_parse() {
        assert_eq!(Limits::parse(None, Some("4"), None), None);
        assert_eq!(Limits::parse(Some("0"), None, None), None);
        assert_eq!(Limits::parse(Some("x"), None, None), None);
        assert_eq!(
            Limits::parse(Some(" 8 "), None, None),
            Some(Limits { budget: Duration::from_millis(8), max_pending: MAX_PENDING, hold_frames: HOLD_FRAMES })
        );
        assert_eq!(
            Limits::parse(Some("4"), Some("2"), Some(" 0")),
            Some(Limits { budget: Duration::from_millis(4), max_pending: 2, hold_frames: 0 })
        );
        // A bad override keeps its default.
        assert_eq!(Limits::parse(Some("4"), Some("-1"), Some("lots")).map(|l| (l.max_pending, l.hold_frames)), Some((16, 300)));
    }

    #[test]
    fn names_match_by_prefix() {
        assert!(named("PS_ResetExposure_396dfccc_Wrapped"));
        assert!(named("PS_STUDIOSHOT_PBR_MATERIAL_SKIN_LIGHTING_72c2682d_Wrapped"));
        assert!(named("PS_OctaOrthoVSplit_e9795e82_Wrapped"));
        assert!(named("PS_BakeDecorations_0010_b1e4d949_Wrapped"));
        assert!(named("PS_ClearUint32_f05fef9c_Wrapped"));
        assert!(named("PS_InteriorDraw_3e9c96e1_Wrapped"));
        // Per-frame passes are not.
        assert!(!named("PS_DeferredTextured_c5fd36bb_Wrapped"));
        assert!(!named("PS_VehicleInteriorDepthBounds_245b5f3c_Wrapped"));
        assert!(!named("PS_ClearCoatSomething_00000000_Wrapped"));
        assert!(!named("MS_VS_TransformD_c5fd36bb_Wrapped"));
    }

    #[test]
    fn classify_by_name_hash_then_uav() {
        let stage = |stage, hash, name| Stage { stage, hash, name };
        let exposure = [stage("vertex", "aaaa", Some("VS_Fullscreen_1_Wrapped")), stage("pixel", "bbbb", Some("PS_ResetExposure_396dfccc_Wrapped"))];
        assert_eq!(classify(&exposure, |_| panic!("not asked")), Some((Keep::Named, "PS_ResetExposure_396dfccc_Wrapped".into())));
        let nameless = [stage("vertex", "aaaa", None), stage("pixel", "42ac930cbc57650f", None)];
        assert_eq!(classify(&nameless, |_| panic!("not asked")), Some((Keep::Hash, "pixel 42ac930cbc57650f".into())));
        let uav = [stage("mesh", "cccc", None), stage("pixel", "dddd", Some("PS_Something_1_Wrapped"))];
        assert_eq!(classify(&uav, |i| i == 1), Some((Keep::WritesUav, "pixel dddd PS_Something_1_Wrapped".into())));
        // A mesh or vertex shader's writes are not asked about.
        assert_eq!(classify(&uav, |i| i == 0), None);
        let plain = [stage("mesh", "cccc", Some("MS_VS_TransformD_1_Wrapped")), stage("pixel", "dddd", Some("PS_DeferredTextured_1_Wrapped"))];
        assert_eq!(classify(&plain, |_| false), None);
    }

    #[test]
    fn a_burst_holds_for_its_frames() {
        let holds = Holds::new();
        // Three pipelines not made in frame 5: not a burst.
        for _ in 0..3 {
            assert_eq!(never_skip(&holds, &LIMITS, 5, true, None), None);
        }
        // A fourth is, and holds from frame 5 for 10 frames.
        assert_eq!(never_skip(&holds, &LIMITS, 5, true, None), Some(Keep::Burst));
        // Asks again in the frame are not counted, but are in the hold.
        assert_eq!(never_skip(&holds, &LIMITS, 5, false, None), Some(Keep::Burst));
        assert_eq!(never_skip(&holds, &LIMITS, 14, true, None), Some(Keep::Burst));
        assert_eq!(never_skip(&holds, &LIMITS, 15, true, None), None);
        // A new frame counts anew.
        for _ in 0..2 {
            assert_eq!(never_skip(&holds, &LIMITS, 16, true, None), None);
        }
    }

    #[test]
    fn fixed_reasons_come_first_and_still_count() {
        let holds = Holds::new();
        for _ in 0..3 {
            assert_eq!(never_skip(&holds, &LIMITS, 7, true, Some(Keep::Named)), Some(Keep::Named));
        }
        // The fourth not-made pipeline of the frame makes the burst.
        assert_eq!(never_skip(&holds, &LIMITS, 7, true, None), Some(Keep::Burst));
    }

    #[test]
    fn world_start_and_loads_hold() {
        let holds = Holds::new();
        assert_eq!(holds.held(0), None);
        assert_eq!(holds.held(100), None);
        holds.hold(100, 10, Keep::AfterWorldStart);
        assert_eq!(holds.held(100), Some(Keep::AfterWorldStart));
        assert_eq!(holds.held(109), Some(Keep::AfterWorldStart));
        assert_eq!(holds.held(110), None);
        // The first tick of all holds (the world's first frames).
        holds.ticked(200, 10);
        assert_eq!(holds.held(205), Some(Keep::AfterLoad));
        // Ticks every frame do not hold anew.
        for f in 201..=230 {
            holds.ticked(f, 10);
        }
        assert_eq!(holds.held(229), None);
        // A tick after a stretch of frames without one (a loading screen) does.
        holds.ticked(230 + LOAD_GAP + 1, 10);
        assert_eq!(holds.held(230 + LOAD_GAP + 5), Some(Keep::AfterLoad));
        // A shorter hold does not cut a longer one, nor rename it.
        holds.hold(300, 50, Keep::AfterWorldStart);
        holds.hold(301, 5, Keep::Burst);
        assert_eq!(holds.held(340), Some(Keep::AfterWorldStart));
    }

    /// Offline: how the rules take the pipelines of a cache's list
    /// (`LARP_TEST_PIPELINE_CACHE`: its `pipelines` folder). Reads only.
    #[test]
    #[ignore]
    fn listed_pipelines_by_rule() {
        use std::collections::{BTreeMap, HashMap};
        let Ok(dir) = std::env::var("LARP_TEST_PIPELINE_CACHE") else { return };
        super::super::blobs::use_pipeline_cache(dir.into());
        let list = super::super::created::list();
        let bytes = super::super::created::container_bytes();
        let mut stored = super::super::created::ListedShaders::new(&bytes);
        let mut writes: HashMap<String, bool> = HashMap::new();
        let mut by_rule: BTreeMap<&str, u64> = BTreeMap::new();
        let mut uav_names: BTreeMap<String, u64> = BTreeMap::new();
        let mut named_names: BTreeMap<String, u64> = BTreeMap::new();
        for listed in &list {
            if listed.shaders.iter().any(|(stage, _)| *stage == "compute") {
                *by_rule.entry("compute (lasting)").or_default() += 1;
                continue;
            }
            let Some(shaders) = listed.shaders.iter().map(|(stage, hash)| stored.resolve(stage, hash)).collect::<Option<Vec<_>>>() else {
                *by_rule.entry("no stored shader").or_default() += 1;
                continue;
            };
            let stages: Vec<Stage<'_>> =
                shaders.iter().map(|s| Stage { stage: s.stage, hash: &s.hash, name: s.entry_name() }).collect();
            let got = classify(&stages, |i| *writes.entry(shaders[i].hash.clone()).or_insert_with(|| shaders[i].writes_unordered()));
            match got {
                None => *by_rule.entry("may be skipped").or_default() += 1,
                Some((k, detail)) => {
                    *by_rule.entry(k.text()).or_default() += 1;
                    let name = detail.rsplit(' ').next().unwrap_or("?").to_owned();
                    let cut = name.rfind('_').and_then(|e| name[..e].rfind('_')).map_or(name.clone(), |i| name[..i].to_owned());
                    let names = if k == Keep::WritesUav { &mut uav_names } else { &mut named_names };
                    *names.entry(cut).or_default() += 1;
                }
            }
        }
        println!("listed {}: {by_rule:?}", list.len());
        let mut uav: Vec<_> = uav_names.into_iter().collect();
        uav.sort_by(|a, b| b.1.cmp(&a.1));
        println!("pixel shaders that write UAVs, by pipelines ({} names): {:?}", uav.len(), &uav[..uav.len().min(60)]);
        println!("named: {named_names:?}");
    }

    #[test]
    fn keep_texts_and_indices() {
        for (i, k) in Keep::ALL.iter().enumerate() {
            assert_eq!(k.index(), i);
            assert_eq!(Keep::from_index(i as u8), *k);
            assert!(!k.text().is_empty());
        }
    }
}
