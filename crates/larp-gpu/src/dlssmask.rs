//! The title's reactive or transparency-and-composition mask handed to DLSS
//! as its bias-current-colour mask (`LARP_DLSS_MASK`; `tc` by default, `0`
//! turns it off; it does anything only while DLSS is the upscaler).
//!
//! The title's FidelityFX dispatch names, beside colour, depth, motion
//! vectors and exposure, a reactive mask (`ffxDispatchDescUpscale` +0xD8)
//! and a transparency-and-composition mask (+0x108). FSR reads both
//! ([`crate::fsr`] passes the title's whole description on); DLSS was given
//! neither, so where the title marks a pixel as one whose history should
//! not be trusted (its ray-traced reflections, particles, transparency),
//! DLSS kept the history: speckles that boil with a still camera and
//! smears in motion (seen in run play-20261206-185808).
//!
//! NGX's input for that is `DLSS.Input.Bias.Current.Color.Mask`: one
//! channel (the red one is read), 0 = no bias, 1 = take the current frame's
//! colour, at the render size, the same area as the colour. FidelityFX's
//! reactive mask has the same meaning and range (0 = keep history as
//! usual, towards 1 = rely on the current frame; `ffx_upscale.h`,
//! "reactive"), at the render size, so it is handed over as it is, with no
//! pass of ours. The transparency-and-composition mask is a weaker hint in
//! FSR (it softens FSR's lock of thin features), not the same meaning, but
//! it is what the default (`tc`) hands: many hours of play with it showed no
//! issue, while `1` (the reactive mask) handed DLSS nothing in one run.
//!
//! NGX makes its own shader view of what it is given, from the resource's
//! format, and reads it in the non-pixel shader resource state. A host copy
//! with a typeless or depth format cannot be viewed so: such a mask is not
//! handed (said once). The title states the masks in the state its mask
//! pass left them in, not a read one (`crate::fsr` module comment): the
//! mask is moved for the evaluation and back by a transition of the
//! title's kind, as `crate::fsr` does.
//!
//! The feature's parameter map lives as long as the feature, so with the
//! switch on the mask is set at every evaluation, to null where this one has
//! none: no resource of an earlier frame stays named in the map.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use crate::object::This;

/// NGX's parameter for the mask.
pub(crate) const PARAM: &std::ffi::CStr = c"DLSS.Input.Bias.Current.Color.Mask";
/// Its name for the log.
const PARAM_NAME: &str = "DLSS.Input.Bias.Current.Color.Mask";

/// Which of the title's masks is handed (`LARP_DLSS_MASK`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// None (`0`, `off`, `false`, `no`, empty, or a value not known).
    Off,
    /// The reactive mask (`1`, `on`, `true`, `reactive`).
    Reactive,
    /// The transparency-and-composition mask (unset, `tc`, `transparency`).
    Composition,
}

impl Source {
    /// Where its `FfxApiResource` is in `ffxDispatchDescUpscale`.
    pub(crate) fn offset(self) -> Option<usize> {
        match self {
            Source::Off => None,
            Source::Reactive => Some(0xD8),
            Source::Composition => Some(0x108),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Source::Off => "off",
            Source::Reactive => "reactive",
            Source::Composition => "transparency-and-composition",
        }
    }
}

/// `LARP_DLSS_MASK`'s value as a [`Source`]: unset is `tc` (the default);
/// anything not known is off.
pub(crate) fn parse(value: Option<&str>) -> Source {
    let Some(v) = value else { return Source::Composition };
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" | "reactive" => Source::Reactive,
        "tc" | "transparency" | "composition" => Source::Composition,
        _ => Source::Off,
    }
}

/// The source asked for this run (read once, said once).
pub(crate) fn source() -> Source {
    static SOURCE: OnceLock<Source> = OnceLock::new();
    *SOURCE.get_or_init(|| {
        let raw = std::env::var("LARP_DLSS_MASK").ok();
        let source = parse(raw.as_deref());
        if source != Source::Off {
            tracing::info!(
                mask = source.name(),
                param = PARAM_NAME,
                "DLSS: the title's upscaler mask is handed to DLSS as its bias-current-colour mask (LARP_DLSS_MASK; tc \
                 by default, 0 turns it off)"
            );
        } else if raw.as_deref().is_some_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no")) {
            let value = raw.as_deref().unwrap_or("");
            tracing::warn!(value, "DLSS: LARP_DLSS_MASK not known (1, reactive, tc or 0); off");
        } else {
            tracing::info!("DLSS: LARP_DLSS_MASK=0: no mask is handed to DLSS");
        }
        source
    })
}

/// DXGI formats NGX cannot make a shader view of: typeless and depth.
pub(crate) fn viewable(format: u32) -> bool {
    const TYPELESS: [u32; 16] = [1, 5, 9, 15, 19, 23, 27, 33, 39, 44, 48, 53, 60, 90, 92, 94];
    const DEPTH: [u32; 4] = [20, 40, 45, 55];
    format != 0 && !TYPELESS.contains(&format) && !DEPTH.contains(&format)
}

/// A DXGI format's name, for the log line (the number for others).
pub(crate) fn format_name(format: u32) -> String {
    let name = match format {
        2 => "R32G32B32A32_FLOAT",
        10 => "R16G16B16A16_FLOAT",
        11 => "R16G16B16A16_UNORM",
        16 => "R32G32_FLOAT",
        24 => "R10G10B10A2_UNORM",
        26 => "R11G11B10_FLOAT",
        28 => "R8G8B8A8_UNORM",
        34 => "R16G16_FLOAT",
        35 => "R16G16_UNORM",
        41 => "R32_FLOAT",
        49 => "R8G8_UNORM",
        54 => "R16_FLOAT",
        56 => "R16_UNORM",
        61 => "R8_UNORM",
        65 => "A8_UNORM",
        87 => "B8G8R8A8_UNORM",
        _ => return format!("DXGI_FORMAT {format}"),
    };
    format!("{name} ({format})")
}

/// The barrier around the evaluation, as legacy states (from, to), for a
/// mask the title states in `stated` (`FfxApiResourceState`): none where
/// that holds a compute read already.
pub(crate) fn move_for_read(stated: u32) -> Option<(u32, u32)> {
    const NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;
    (stated & crate::ffx::STATE_COMPUTE_READ == 0)
        .then(|| (crate::fsr::legacy_state(stated), NON_PIXEL_SHADER_RESOURCE))
}

/// Why no mask was handed at an evaluation (each said once).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    /// The title named none at the source's place.
    NoneNamed,
    /// It has no host copy.
    NoHostCopy,
    /// Its host copy's format cannot be viewed by NGX.
    NotViewable,
}

static HANDED: AtomicU64 = AtomicU64::new(0);
static NOT_HANDED: AtomicU64 = AtomicU64::new(0);

/// A mask taken for one evaluation: the host copy to hand, and the
/// transition made for it (undone by [`Taken::put_back`]).
pub(crate) struct Taken {
    pub(crate) raw: *mut c_void,
    title: This,
    moved: Option<(u32, u32)>,
}

impl Taken {
    /// Puts the mask back in the state the title stated (after the
    /// evaluation is recorded).
    pub(crate) fn put_back(&self, list: &crate::host::HostList) {
        if let Some((from, to)) = self.moved {
            crate::barriers::title_transition(list, self.title as usize, u32::MAX, to, from);
        }
    }
}

/// The mask the title names at `source`'s place in `desc`, made ready on
/// `list` for DLSS to read (moved to a read state where the title states
/// none). None: not handed (switch off, or a reason said once).
pub(crate) fn take(list: &crate::host::HostList, desc: *const u8, source: Source, render: [u32; 2]) -> Option<Taken> {
    let offset = source.offset()?;
    // SAFETY: the title's description of the upscale dispatch, 0x1B0 bytes;
    // `FfxApiResource` is the resource, its description, then its state at
    // +0x28.
    let (title, stated) = unsafe {
        (
            desc.add(offset).cast::<usize>().read_unaligned() as This,
            desc.add(offset + 0x28).cast::<u32>().read_unaligned(),
        )
    };
    if title.is_null() {
        not_handed(source, Missing::NoneNamed, None);
        return None;
    }
    let Some(host) = crate::resource::host_resource(title) else {
        not_handed(source, Missing::NoHostCopy, None);
        return None;
    };
    // SAFETY: a live resource.
    let hd = unsafe { host.GetDesc() };
    let format = hd.Format.0 as u32;
    if !viewable(format) {
        not_handed(source, Missing::NotViewable, Some(format));
        return None;
    }
    let moved = move_for_read(stated);
    if let Some((from, to)) = moved {
        crate::barriers::title_transition(list, title as usize, u32::MAX, from, to);
    }
    let taken = Taken { raw: std::ptr::null_mut(), title, moved };
    let Some(raw) = crate::dlss::input(list, title) else {
        taken.put_back(list);
        not_handed(source, Missing::NoHostCopy, None);
        return None;
    };
    if HANDED.fetch_add(1, Relaxed) == 0 {
        tracing::info!(
            mask = source.name(),
            param = PARAM_NAME,
            format = format_name(format),
            size = format_args!("{}x{}", hd.Width, hd.Height),
            render = format_args!("{}x{}", render[0], render[1]),
            title_state = format_args!("{stated:#x}"),
            moved = moved.map_or("no".to_owned(), |(f, t)| format!("{f:#x} to {t:#x} and back")),
            "DLSS: the title's mask reaches DLSS (LARP_DLSS_MASK; first evaluation with it)"
        );
    }
    Some(Taken { raw, ..taken })
}

fn not_handed(source: Source, why: Missing, format: Option<u32>) {
    NOT_HANDED.fetch_add(1, Relaxed);
    static SAID: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];
    if SAID[why as usize].swap(true, Relaxed) {
        return;
    }
    let text = match why {
        Missing::NoneNamed => "the title's dispatch names no such mask",
        Missing::NoHostCopy => "the mask the title names has no host copy",
        Missing::NotViewable => "the mask's host format is typeless or depth, which NGX cannot view",
    };
    tracing::warn!(
        mask = source.name(),
        why = text,
        format = format.map_or("-".to_owned(), format_name),
        "DLSS: an evaluation without the title's mask (LARP_DLSS_MASK; said once per reason; counted)"
    );
}

/// For the upscaler's report: evaluations with and without the mask since
/// the start (the switch on).
#[cfg(feature = "diagnostics")]
pub(crate) fn counts() -> (u64, u64) {
    (HANDED.load(Relaxed), NOT_HANDED.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_is_off_unless_asked() {
        // Unset = tc (the default); 0 = off.
        assert_eq!(parse(None), Source::Composition);
        assert_eq!(parse(Some("")), Source::Off);
        assert_eq!(parse(Some("0 ")), Source::Off);
        assert_eq!(parse(Some("no")), Source::Off);
        assert_eq!(parse(Some("0")), Source::Off);
        assert_eq!(parse(Some("off")), Source::Off);
        assert_eq!(parse(Some("2")), Source::Off);
        assert_eq!(parse(Some(" 1 ")), Source::Reactive);
        assert_eq!(parse(Some("Reactive")), Source::Reactive);
        assert_eq!(parse(Some("on")), Source::Reactive);
        assert_eq!(parse(Some("tc")), Source::Composition);
        assert_eq!(parse(Some("TRANSPARENCY")), Source::Composition);
    }

    #[test]
    fn offsets_are_the_descriptions() {
        // ffxDispatchDescUpscale: header 0x10, list 0x10, then 0x30 each:
        // colour 0x18, depth 0x48, MV 0x78, exposure 0xA8, reactive 0xD8,
        // transparency-and-composition 0x108, output 0x138.
        assert_eq!(Source::Off.offset(), None);
        assert_eq!(Source::Reactive.offset(), Some(0x18 + 4 * 0x30));
        assert_eq!(Source::Composition.offset(), Some(0x18 + 5 * 0x30));
        assert_eq!(Source::Composition.offset().unwrap() + 0x30, 0x138);
        assert_eq!(std::mem::size_of::<crate::ffx::Resource>(), 0x30);
        assert_eq!(std::mem::offset_of!(crate::ffx::Resource, state), 0x28);
    }

    #[test]
    fn typed_single_channel_masks_are_viewable() {
        for f in [61, 54, 56, 41, 28, 10, 65] {
            assert!(viewable(f), "{f}");
        }
        // R8, R16, R32 typeless; D16, D32, D24S8; unknown.
        for f in [60, 53, 39, 55, 40, 45, 0] {
            assert!(!viewable(f), "{f}");
        }
    }

    #[test]
    fn a_mask_stated_unread_is_moved_to_non_pixel_read() {
        // Unordered access (the mask pass's write): moved from 0x8.
        assert_eq!(move_for_read(crate::ffx::STATE_UNORDERED_ACCESS), Some((0x8, 0x40)));
        // Render target (1 << 8): moved from 0x4.
        assert_eq!(move_for_read(1 << 8), Some((0x4, 0x40)));
        // Already readable by a compute shader: left as it is.
        assert_eq!(move_for_read(crate::ffx::STATE_COMPUTE_READ), None);
        assert_eq!(move_for_read(crate::ffx::STATE_PIXEL_COMPUTE_READ), None);
    }

    #[test]
    fn log_names_the_format() {
        assert_eq!(format_name(61), "R8_UNORM (61)");
        assert_eq!(format_name(54), "R16_FLOAT (54)");
        assert_eq!(format_name(999), "DXGI_FORMAT 999");
    }
}
