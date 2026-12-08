//! Xbox Series shaders to host shaders.
//!
//! An Xbox Series shader is a standard DXBC container ([`dxbc`]). Its `DXIL`
//! part ([`dxil`]) may carry Xbox additions around the LLVM bitcode: an
//! `XDAT` table before it indexing blobs after it, among them `xbop`
//! (compiler options) and the zlib-compressed GFX10 code. The bitcode may use
//! console-only intrinsics, so the GFX10 code is translated in general.

pub mod bvh;
pub mod dxbc;
pub mod dxil;
pub mod emit;
pub mod gfx10;
pub mod io;
pub mod ir;
pub mod native;
pub mod resource;
pub mod spill;
pub mod structure;

pub use dxbc::{Container, FourCC, Part};
pub use dxil::{DxilProgram, ShaderKind, XboxExtras};
pub use native::{
    HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, native_programs,
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShaderError {
    #[error("not a DXBC container")]
    NotDxbc,
    #[error("malformed shader: {0}")]
    Malformed(&'static str),
    #[error("GFX10 code at {offset:#x}: {reason}")]
    Isa { offset: usize, reason: &'static str },
    /// Valid code the translator cannot handle yet: an opcode name or a construct.
    #[error("GFX10 code at {offset:#x}: {what} is not supported")]
    Unsupported { offset: usize, what: &'static str },
}

/// The translator's own sources, by which translations kept on disk tell
/// whether this translator made them (`larp-gpu` `shader_cache`): a
/// rebuild that changed no file here keeps them (the fork larp-amd,
/// 4436f8f1). Every source file of the crate but the data files of the
/// rules by hash (`emit/by_hash/*.rs` and `emit/sites/table.rs`, the
/// tables read by the code of `emit::by_hash` and `emit::sites`): each
/// translation is kept by what of them applies to its program instead
/// ([`emit::rules_for`]).
pub fn sources() -> &'static [&'static str] {
    &[
        include_str!("bvh.rs"),
        include_str!("dxbc.rs"),
        include_str!("dxil.rs"),
        include_str!("emit/alike.rs"),
        include_str!("emit/bitcode.rs"),
        include_str!("emit/bitcode/opt.rs"),
        include_str!("emit/bitcode/pairs.rs"),
        include_str!("emit/buffer_tests.rs"),
        include_str!("emit/by_hash.rs"),
        include_str!("emit/container.rs"),
        include_str!("emit/counted.rs"),
        include_str!("emit/halves.rs"),
        include_str!("emit/host.rs"),
        include_str!("emit/intersect.rs"),
        include_str!("emit/lower.rs"),
        include_str!("emit/lower/perm.rs"),
        include_str!("emit/made.rs"),
        include_str!("emit/mod.rs"),
        include_str!("emit/own_bits.rs"),
        include_str!("emit/rect.rs"),
        include_str!("emit/rayquery.rs"),
        include_str!("emit/sampler.rs"),
        include_str!("emit/shader.rs"),
        include_str!("emit/sites.rs"),
        include_str!("emit/threading.rs"),
        include_str!("emit/validator.rs"),
        include_str!("emit/wave.rs"),
        include_str!("gfx10/fields.rs"),
        include_str!("gfx10/mod.rs"),
        include_str!("gfx10/opcodes.rs"),
        include_str!("gfx10/sp3.rs"),
        include_str!("io.rs"),
        include_str!("ir.rs"),
        include_str!("lib.rs"),
        include_str!("native.rs"),
        include_str!("resource.rs"),
        include_str!("spill.rs"),
        include_str!("structure.rs"),
    ]
}

/// The switches the translation of a shader reads (`LARP_...`): part of
/// what a kept translation was made with.
pub const SWITCHES: &[&str] = &[
    "LARP_BVH_FENCES",
    "LARP_COHERENT_VIEWS",
    "LARP_HEAP_FIRST_LANE",
    "LARP_HOST_WAVE",
    "LARP_JOIN_EDGES",
    "LARP_LOOP_EXIT",
    "LARP_LOOP_REPORT",
    "LARP_MESH_EDGE_FLAGS",
    "LARP_SHADER_LOOP_LIMIT",
    "LARP_SHADER_OPT",
    "LARP_WATER_FIX",
];

/// `LARP_WATER_FIX` (on by default): the water mosaic fix (upstream larp 9a42871,
/// Issue #24). Thread (0,0) of a compute group writes the constants of a group's
/// shared-memory set-up even when its own pixel left early (`emit::lower`,
/// `first_thread_init`), and an `s_cbranch_execz` whose skipped region holds a loop that
/// never ends with an empty EXEC is kept (`ir::without_skips`). `0`, `off`, `false`, `no`
/// or an empty value: every translation is as before the fix, byte for byte. The switch
/// is one of [`SWITCHES`], so translations kept on disk are told apart by it.
pub fn water_fix() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| water_fix_from(std::env::var("LARP_WATER_FIX").ok().as_deref()))
}

/// [`water_fix`] from the switch's value: on unless it is an off word.
fn water_fix_from(value: Option<&str>) -> bool {
    !matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("" | "0" | "off" | "false" | "no"))
}

#[cfg(test)]
mod tests {
    /// Offline A/B over a folder of title containers (`*.cdxil`), not run by default:
    /// `LARP_CORPUS_DIR=<dir> LARP_CORPUS_OUT=<file> [LARP_CORPUS_WAVE=32] [LARP_WATER_FIX=1] <test exe> --ignored
    /// corpus_translations`. Writes one line per container, sorted: its file stem, then the
    /// BLAKE3 of its translation (the whole [`emit::HostShader`]: DXIL and bindings) or
    /// `ERR <reason>`. Two runs' files differ in exactly the translations a switch changes.
    #[test]
    #[ignore = "reads a corpus named by LARP_CORPUS_DIR"]
    fn corpus_translations() {
        let dir = std::env::var_os("LARP_CORPUS_DIR").expect("LARP_CORPUS_DIR");
        let out = std::env::var_os("LARP_CORPUS_OUT").expect("LARP_CORPUS_OUT");
        let threads: usize = std::env::var("LARP_CORPUS_THREADS").ok().and_then(|t| t.parse().ok()).unwrap_or(2);
        // `LARP_CORPUS_WAVE=32`: translate as for a host of 32-lane waves (NVIDIA), as the
        // runtime does once it knows its adapter (`larp-gpu` `host.rs`).
        if let Some(lanes) = std::env::var("LARP_CORPUS_WAVE").ok().and_then(|w| w.parse().ok()) {
            crate::emit::set_host_max_wave(lanes);
        }
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .expect("the corpus folder")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "cdxil"))
            .collect();
        files.sort();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let lines = std::sync::Mutex::new(Vec::with_capacity(files.len()));
        std::thread::scope(|s| {
            for _ in 0..threads.max(1) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(path) = files.get(i) else { break };
                        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        let bytes = std::fs::read(path).expect("a corpus file");
                        let line = match std::panic::catch_unwind(|| crate::emit::translate(&bytes)) {
                            Ok(Ok(h)) => format!("{stem}\t{}", blake3::hash(format!("{h:?}").as_bytes()).to_hex()),
                            Ok(Err(e)) => format!("{stem}\tERR {e}"),
                            Err(_) => format!("{stem}\tERR panic"),
                        };
                        lines.lock().unwrap().push(line);
                    }
                });
            }
        });
        let mut lines = lines.into_inner().unwrap();
        lines.sort();
        std::fs::write(&out, lines.join("\n") + "\n").expect("the output file");
        eprintln!(
            "{} containers, water fix {}, host wave32 {}",
            lines.len(),
            crate::water_fix(),
            crate::emit::host_uses_wave32()
        );
    }
}
