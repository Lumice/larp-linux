//! What keeps the wait limit (`LARP_PIPELINE_WAIT_MS`, `super::make::ready`;
//! [`WINE_BUDGET_MS`] by default under Wine, off on Windows) from skipping a
//! draw whose loss lasts.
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
//! - the limit already skipped one of its draws ([`Keep::SkippedOnce`],
//!   from upstream c048b3a: a one-time draw no rule here knows is lost
//!   once per pipeline at most);
//! - within [`Limits::hold_frames`] frames after the world starts (the
//!   title's render phases are built, `super::make::wait_until_all_made`) or
//!   after a load (the first game tick after [`LOAD_GAP`] frames with none:
//!   the loading screen's frames are not ticked);
//! - within [`Limits::hold_frames`] frames after [`QUIET_RUN`] frames in a
//!   row that drew with fewer than [`BUSY_PIPELINES`] pipelines (a loading
//!   screen, a menu, a fade): [`Holds::used`], counted at each frame's
//!   first draw, so the world's first frame after a loading screen is held
//!   from its first draw on. In play-20261205-203012 the loading screen ran
//!   at 60 fps for 7 s and was ticked, so neither hold above lasted to the
//!   world's first frame (48733, 110 frames after they ended): its first
//!   draws, before the burst rule counted 16 pipelines not made, were the
//!   one-time lighting look-up bakes (`PS_AreaLightIlluminance`,
//!   `PS_AnisotropicPhaseFunction`, skipped once in the two earlier runs
//!   with the limit too), and skin stayed dark and oily for the whole run;
//! - more than [`Limits::max_pending`] pipelines are queued and not made at
//!   the draw (`super::make::waiting`: the asks of every recording thread,
//!   and the title's creations, not only this frame's asks so far).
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
/// The budget when `LARP_PIPELINE_WAIT_MS` is unset under Wine: what our
/// play setup runs with. On Windows the limit stays off unless set (a
/// native driver's pipeline cache does not have the hitch it hides).
pub(super) const WINE_BUDGET_MS: u64 = 8;
pub(super) const HOLD_FRAMES: u64 = 300;

/// Frames with no game tick that make the next tick a load's end.
pub(super) const LOAD_GAP: u64 = 30;

/// A frame that draws with fewer pipelines than this is a quiet one (a
/// loading screen draws with 1 to 11, the world with hundreds).
pub(super) const BUSY_PIPELINES: u64 = 32;

/// Quiet frames in a row that hold ([`Holds::used`]).
pub(super) const QUIET_RUN: u64 = 3;

impl Limits {
    /// From the variables' values: the budget is the whole number of
    /// milliseconds given, or [`WINE_BUDGET_MS`] when it is unset and `wine`.
    /// `None` (the limit off) for 0, any other value, or unset on Windows.
    pub(super) fn parse(
        budget: Option<&str>,
        max_pending: Option<&str>,
        hold_frames: Option<&str>,
        wine: bool,
    ) -> Option<Limits> {
        let ms = match budget {
            Some(v) => v.trim().parse::<u64>().ok().filter(|&ms| ms > 0)?,
            None if wine => WINE_BUDGET_MS,
            None => return None,
        };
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
    AfterQuiet,
    /// The limit already skipped a draw of this pipeline once (upstream
    /// c048b3a, #335): its next draws wait in full, so a one-time draw no
    /// rule above knows is lost at most once per pipeline, not every time.
    SkippedOnce,
}

impl Keep {
    pub(super) const ALL: [Keep; 8] = [
        Keep::Named,
        Keep::Hash,
        Keep::WritesUav,
        Keep::Burst,
        Keep::AfterWorldStart,
        Keep::AfterLoad,
        Keep::AfterQuiet,
        Keep::SkippedOnce,
    ];

    pub(super) fn text(self) -> &'static str {
        match self {
            Keep::Named => "named one-time pass",
            Keep::Hash => "listed shader hash",
            Keep::WritesUav => "pixel shader writes a UAV",
            Keep::Burst => "burst of pipelines not made",
            Keep::AfterWorldStart => "after the world's start",
            Keep::AfterLoad => "after a load",
            Keep::AfterQuiet => "after frames with few pipelines",
            Keep::SkippedOnce => "skipped once already",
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
    // The decoration blends, all variants (two hashes also lasting; upstream #335).
    "PS_DecorationBlend_",
    // The lighting look-up tables, drawn once as the world's first frame
    // begins (the shader file e4d137db: its full-screen vertex shader and
    // every table). Skipped in play-20261205-192550, -195104 and -203012
    // (one draw each), and skin stayed dark and oily.
    "VS_screenTransformS_e4d137db_",
    "PS_AreaLightIlluminance_",
    "PS_AnisotropicPhaseFunction_",
    "PS_IntegrateEnvBRDF",
    "PS_IridescenceSpectralIntegration_",
    // Also drawn once at the world's first frame in the same three runs.
    "PS_SampleFromHigherResGrid_",
    // Caches filled at a load and then carried: the sky's reflection, the
    // water's wave disturbers, static geometry into the trail map, a
    // probe's faces. (A per-frame pass named here costs only the wait for
    // its first making.)
    "ps_sky_paraboloid_reflection_",
    "PS_SurfaceWaveDisturbers_",
    "VS_Trail_Static_Geo_",
    "PS_RenderFaces_",
];

/// Shader hashes (first 16 hex digits, as logged) of the same passes, as
/// seen skipped: in case a container holds no entry name.
pub(super) const NEVER_SKIP_HASHES: &[&str] = &[
    "42ac930cbc57650f", // PS_ResetExposure_396dfccc
    "519f4440b7429d67", // PS_BakeDecorations_0010_b1e4d949
    "2cdb8b7466ba0b3f", // PS_BakeDecorations_1010_b1e4d949
    "8919e24c5ce2816a", // PS_AreaLightIlluminance_e4d137db
    "2a0d503ba0532798", // PS_AnisotropicPhaseFunction_e4d137db
    "5067d502a1b4ffb4", // PS_SampleFromHigherResGrid_d1cb1475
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
    /// The frame whose pipelines are counted (`u64::MAX`: none yet), how
    /// many it drew with so far, and the quiet frames in a row before it
    /// ([`Holds::used`]).
    seen: AtomicU64,
    used: AtomicU64,
    quiet_run: AtomicU64,
}

impl Holds {
    pub(super) const fn new() -> Holds {
        Holds {
            until: AtomicU64::new(0),
            why: AtomicU8::new(0),
            asks: Mutex::new((u64::MAX, 0)),
            last_tick: AtomicU64::new(u64::MAX),
            seen: AtomicU64::new(u64::MAX),
            used: AtomicU64::new(0),
            quiet_run: AtomicU64::new(0),
        }
    }

    /// Nothing is skipped from `frame` for `frames` frames (a hold already
    /// longer stays).
    pub(super) fn hold(&self, frame: u64, frames: u64, why: Keep) {
        let until = frame.saturating_add(frames);
        if self.until.fetch_max(until, Relaxed) < until {
            self.why.store(why.index() as u8, Relaxed);
        }
    }

    /// A draw or dispatch in `frame` uses a pipeline, the first time in
    /// that frame (made or not). The first such use of a frame closes the
    /// frame before it: one that used fewer than [`BUSY_PIPELINES`] (or a
    /// frame with no draws) is quiet, and after [`QUIET_RUN`] quiet frames
    /// in a row nothing is skipped for [`Limits::hold_frames`] frames from
    /// this one, before this draw is decided. Returns the quiet run when a
    /// busy frame ends one of at least [`QUIET_RUN`] (a loading screen's
    /// end, for the log), else `None`. A use counted for a frame already
    /// closed (a thread late with the frame number) is ignored.
    pub(super) fn used(&self, frame: u64, limits: &Limits) -> Option<u64> {
        let seen = self.seen.load(Relaxed);
        if seen == frame {
            self.used.fetch_add(1, Relaxed);
            return None;
        }
        if seen != u64::MAX && frame < seen {
            return None;
        }
        if self.seen.compare_exchange(seen, frame, Relaxed, Relaxed).is_err() {
            // Another thread closed the frame first: count this use in it.
            if self.seen.load(Relaxed) == frame {
                self.used.fetch_add(1, Relaxed);
            }
            return None;
        }
        let count = self.used.swap(1, Relaxed);
        if seen == u64::MAX {
            return None;
        }
        let empty = frame - seen - 1;
        let before = self.quiet_run.load(Relaxed);
        let run = if count < BUSY_PIPELINES { before + 1 + empty } else { empty };
        self.quiet_run.store(run, Relaxed);
        if run >= QUIET_RUN {
            self.hold(frame, limits.hold_frames, Keep::AfterQuiet);
            return None;
        }
        // A busy frame closed: did it end a quiet run long enough to hold?
        (run == 0 && before >= QUIET_RUN).then_some(before)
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
/// `first_ask_in_frame`) or in the queue (`queued`: pipelines queued and not
/// made, this one included), or a hold.
pub(super) fn never_skip(
    holds: &Holds,
    limits: &Limits,
    frame: u64,
    first_ask_in_frame: bool,
    queued: u64,
    fixed: Option<Keep>,
) -> Option<Keep> {
    let mut burst = first_ask_in_frame && holds.ask(frame, limits);
    if !burst && queued > limits.max_pending {
        holds.hold(frame, limits.hold_frames, Keep::Burst);
        burst = true;
    }
    fixed.or(burst.then_some(Keep::Burst)).or_else(|| holds.held(frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits { budget: Duration::from_millis(8), max_pending: 3, hold_frames: 10 };

    #[test]
    fn limits_parse() {
        for wine in [false, true] {
            assert_eq!(Limits::parse(Some("0"), None, None, wine), None);
            assert_eq!(Limits::parse(Some("x"), None, None, wine), None);
            assert_eq!(
                Limits::parse(Some(" 8 "), None, None, wine),
                Some(Limits { budget: Duration::from_millis(8), max_pending: MAX_PENDING, hold_frames: HOLD_FRAMES })
            );
            assert_eq!(
                Limits::parse(Some("4"), Some("2"), Some(" 0"), wine),
                Some(Limits { budget: Duration::from_millis(4), max_pending: 2, hold_frames: 0 })
            );
            // A bad override keeps its default.
            assert_eq!(
                Limits::parse(Some("4"), Some("-1"), Some("lots"), wine).map(|l| (l.max_pending, l.hold_frames)),
                Some((16, 300))
            );
        }
    }

    /// Unset: 8 ms under Wine, off on Windows; `0` turns it off on both.
    #[test]
    fn the_limit_is_on_by_default_under_wine_only() {
        assert_eq!(
            Limits::parse(None, None, None, true),
            Some(Limits { budget: Duration::from_millis(WINE_BUDGET_MS), max_pending: MAX_PENDING, hold_frames: HOLD_FRAMES })
        );
        assert_eq!(WINE_BUDGET_MS, 8);
        assert_eq!(Limits::parse(None, Some("4"), None, true).map(|l| l.max_pending), Some(4));
        assert_eq!(Limits::parse(None, Some("4"), None, false), None);
        assert_eq!(Limits::parse(None, None, None, false), None);
        assert_eq!(Limits::parse(Some("0"), None, None, true), None);
        assert_eq!(Limits::parse(Some(""), None, None, true), None);
    }

    #[test]
    fn names_match_by_prefix() {
        assert!(named("PS_ResetExposure_396dfccc_Wrapped"));
        assert!(named("PS_STUDIOSHOT_PBR_MATERIAL_SKIN_LIGHTING_72c2682d_Wrapped"));
        assert!(named("PS_OctaOrthoVSplit_e9795e82_Wrapped"));
        assert!(named("PS_BakeDecorations_0010_b1e4d949_Wrapped"));
        assert!(named("PS_ClearUint32_f05fef9c_Wrapped"));
        assert!(named("PS_InteriorDraw_3e9c96e1_Wrapped"));
        // The lighting look-up tables of the world's first frame.
        assert!(named("PS_AreaLightIlluminance_e4d137db_Wrapped"));
        assert!(named("PS_AnisotropicPhaseFunction_e4d137db_Wrapped"));
        assert!(named("PS_IntegrateEnvBRDF_Beckmann_e4d137db_Wrapped"));
        assert!(named("PS_IntegrateEnvBRDF_e4d137db_Wrapped"));
        assert!(named("VS_screenTransformS_e4d137db_Wrapped"));
        assert!(named("PS_SampleFromHigherResGrid_d1cb1475_Wrapped"));
        assert!(named("VS_Trail_Static_Geo_1f38d2c5_Wrapped"));
        // Per-frame passes are not.
        assert!(!named("PS_DeferredTextured_c5fd36bb_Wrapped"));
        assert!(!named("PS_VehicleInteriorDepthBounds_245b5f3c_Wrapped"));
        assert!(!named("PS_ClearCoatSomething_00000000_Wrapped"));
        assert!(!named("MS_VS_TransformD_c5fd36bb_Wrapped"));
        // The same full-screen vertex shader name from another file is not.
        assert!(!named("VS_screenTransformS_00000000_Wrapped"));
        assert!(!named("PS_DeferredPedTexturedNC_Packed_00000000_Wrapped"));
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
            assert_eq!(never_skip(&holds, &LIMITS, 5, true, 0, None), None);
        }
        // A fourth is, and holds from frame 5 for 10 frames.
        assert_eq!(never_skip(&holds, &LIMITS, 5, true, 0, None), Some(Keep::Burst));
        // Asks again in the frame are not counted, but are in the hold.
        assert_eq!(never_skip(&holds, &LIMITS, 5, false, 0, None), Some(Keep::Burst));
        assert_eq!(never_skip(&holds, &LIMITS, 14, true, 0, None), Some(Keep::Burst));
        assert_eq!(never_skip(&holds, &LIMITS, 15, true, 0, None), None);
        // A new frame counts anew.
        for _ in 0..2 {
            assert_eq!(never_skip(&holds, &LIMITS, 16, true, 0, None), None);
        }
    }

    #[test]
    fn fixed_reasons_come_first_and_still_count() {
        let holds = Holds::new();
        for _ in 0..3 {
            assert_eq!(never_skip(&holds, &LIMITS, 7, true, 0, Some(Keep::Named)), Some(Keep::Named));
        }
        // The fourth not-made pipeline of the frame makes the burst.
        assert_eq!(never_skip(&holds, &LIMITS, 7, true, 0, None), Some(Keep::Burst));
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

    /// Draws a frame with `pipelines` pipelines (each used once).
    fn frame(holds: &Holds, limits: &Limits, frame: u64, pipelines: u64) -> Option<u64> {
        let mut ended = None;
        for _ in 0..pipelines {
            ended = ended.or(holds.used(frame, limits));
        }
        ended
    }

    #[test]
    fn quiet_frames_hold_the_next_busy_ones_from_their_first_draw() {
        let holds = Holds::new();
        // The world, busy: nothing held.
        for f in 100..110 {
            assert_eq!(frame(&holds, &LIMITS, f, 200), None);
        }
        assert_eq!(holds.held(109), None);
        // A loading screen: few pipelines per frame, and one frame with no draws.
        for f in 110..120 {
            if f != 115 {
                assert_eq!(frame(&holds, &LIMITS, f, 4), None);
            }
        }
        // The world's first frame: its first draw closes the loading
        // screen's last frame, and is held before it is decided.
        assert_eq!(holds.used(120, &LIMITS), None);
        assert_eq!(holds.held(120), Some(Keep::AfterQuiet));
        assert_eq!(never_skip(&holds, &LIMITS, 120, true, 0, None), Some(Keep::AfterQuiet));
        frame(&holds, &LIMITS, 120, 199);
        // Its end is said once, with the quiet run (10 frames, one with no draws).
        assert_eq!(frame(&holds, &LIMITS, 121, 200), Some(10));
        assert_eq!(frame(&holds, &LIMITS, 122, 200), None);
        // The hold lasts hold_frames frames from the first busy one.
        assert_eq!(holds.held(129), Some(Keep::AfterQuiet));
        assert_eq!(holds.held(130), None);
    }

    #[test]
    fn short_quiet_runs_do_not_hold() {
        let holds = Holds::new();
        frame(&holds, &LIMITS, 10, 200);
        // Two quiet frames (fewer than QUIET_RUN), then busy again.
        frame(&holds, &LIMITS, 11, 5);
        frame(&holds, &LIMITS, 12, 5);
        assert_eq!(frame(&holds, &LIMITS, 13, 200), None);
        assert_eq!(frame(&holds, &LIMITS, 14, 200), None);
        assert_eq!(holds.held(14), None);
        // Busy frames only: never held.
        for f in 15..40 {
            frame(&holds, &LIMITS, f, BUSY_PIPELINES);
        }
        assert_eq!(holds.held(39), None);
        // Frames with no draws at all are quiet: a gap of QUIET_RUN holds.
        frame(&holds, &LIMITS, 40 + QUIET_RUN, 1);
        assert!(holds.held(40 + QUIET_RUN).is_some());
    }

    #[test]
    fn a_late_frame_number_is_ignored() {
        let holds = Holds::new();
        frame(&holds, &LIMITS, 50, 200);
        frame(&holds, &LIMITS, 51, 200);
        // A thread still drawing with frame 50 neither reopens it nor counts.
        assert_eq!(frame(&holds, &LIMITS, 50, 5), None);
        assert_eq!(frame(&holds, &LIMITS, 52, 200), None);
        assert_eq!(holds.held(52), None);
    }

    #[test]
    fn a_queue_of_pipelines_not_made_is_a_burst() {
        let holds = Holds::new();
        // The first not-made pipeline of a frame, with more than max_pending queued.
        assert_eq!(never_skip(&holds, &LIMITS, 30, true, LIMITS.max_pending + 1, None), Some(Keep::Burst));
        assert_eq!(holds.held(39), Some(Keep::Burst));
        assert_eq!(never_skip(&holds, &LIMITS, 40, true, LIMITS.max_pending, None), None);
    }

    /// play-20261205-203012 with the default limits: the game's first tick
    /// (48183), the render phases built (48352), a loading screen at 60 fps
    /// with up to 11 draws a frame until the world's first frame (48733),
    /// whose first draws were the lighting look-up bakes. Before, every hold
    /// had ended at 48652 and the first 16 were skipped.
    #[test]
    fn world_entry_of_play_20261205_203012_is_held() {
        let limits = Limits { budget: Duration::from_millis(8), max_pending: MAX_PENDING, hold_frames: HOLD_FRAMES };
        let holds = Holds::new();
        for f in 48000..48733 {
            if f >= 48183 {
                holds.ticked(f, limits.hold_frames);
            }
            if f == 48352 {
                holds.hold(f, limits.hold_frames, Keep::AfterWorldStart);
            }
            frame(&holds, &limits, f, 6);
        }
        assert_eq!(holds.used(48733, &limits), None);
        // The look-up bakes, by any rule: held whatever their names.
        for _ in 0..3 {
            assert_eq!(never_skip(&holds, &limits, 48733, true, 1, None), Some(Keep::AfterQuiet));
        }
        // And named too.
        let lut = [
            Stage { stage: "vertex", hash: "ce57291b5a1750ca", name: Some("VS_screenTransformS_e4d137db_Wrapped") },
            Stage { stage: "pixel", hash: "2a0d503ba0532798", name: Some("PS_AnisotropicPhaseFunction_e4d137db_Wrapped") },
        ];
        assert_eq!(classify(&lut, |_| false).map(|k| k.0), Some(Keep::Named));
        let nameless = [Stage { stage: "pixel", hash: "8919e24c5ce2816a", name: None }];
        assert_eq!(classify(&nameless, |_| false).map(|k| k.0), Some(Keep::Hash));
    }

    /// Offline: how the rules take the pipelines of a cache's list
    /// (`LARP_TEST_PIPELINE_CACHE`: its `pipelines` folder). Reads only.
    #[test]
    #[ignore]
    fn listed_pipelines_by_rule() {
        use std::collections::{BTreeMap, HashMap};
        let Ok(dir) = std::env::var("LARP_TEST_PIPELINE_CACHE") else { return };
        super::super::blobs::use_pipeline_cache(dir.into());
        let mut list = Vec::new();
        super::super::created::visit_list(|listed| list.push(listed));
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

    /// Upstream c048b3a (#335): a pipeline the limit skipped once is kept
    /// from then on, whatever the holds say; the decoration blends are kept
    /// by name, and the one-time look-up tables are lasting (never limited).
    #[test]
    fn skipped_once_and_upstream_335_passes_are_kept() {
        let holds = Holds::new();
        assert_eq!(never_skip(&holds, &LIMITS, 5000, false, 0, None), None);
        assert_eq!(never_skip(&holds, &LIMITS, 5000, false, 0, Some(Keep::SkippedOnce)), Some(Keep::SkippedOnce));
        assert!(named("PS_DecorationBlend_0010_b1e4d949_Wrapped"));
        for lut in ["a467d848ace5810d", "8992ac65c3b6b5eb", "f9b6e2728e0628b0", "1b86ffadd1d70850", "fcee612943c008e0"] {
            assert!(crate::draw::BAKE_PIXEL_SHADERS.contains(&lut), "{lut}");
        }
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
