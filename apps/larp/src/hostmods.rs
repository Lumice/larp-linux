//! Our host-DLL loader (LARP_LOAD_DLLS / LARP_MODS_DIR), kept beside upstream's
//! `mods` loader (`<larp-root>\mods` and the like), which it does not replace.
//!
//! Opt-in mods: host DLLs loaded into larp's process once the title is
//! mapped and every hook is placed, before any title code runs. Off by
//! default: with neither switch set nothing here runs.
//!
//! - `LARP_LOAD_DLLS`: DLL paths separated by `;`, loaded in that order.
//! - `LARP_MODS_DIR`: a folder; every `*.dll` in it is loaded, by name order,
//!   after the `LARP_LOAD_DLLS` ones. Other files (`.asi` plugins, logs) are
//!   left to the mods that use them.
//!
//! Each DLL is loaded with `LoadLibraryExW(LOAD_WITH_ALTERED_SEARCH_PATH)`,
//! so the DLLs it imports are found beside it. A DLL that exports
//! `victory_on_title_mapped` (VIctory's host-DLL contract, version 1, as
//! ScriptHook VI's `hosts/victory/load_host_dlls.patch` defines it) is then
//! called with the mapped title. A DLL that does not load, or returns nonzero,
//! is logged and skipped; the title runs on.
//!
//! The path the hosted start is told is the title's own, or
//! `LARP_MODS_TITLE_PATH` when set: ScriptHook VI keeps its data beside that
//! path (`<dir>\shvi\`), and the game folder is read-only here.
//!
//! Mods that find the title by its module name (ViceHook) see
//! `larp-image-<hash>.dll` (`larp_loader::prepare`), not VIctory's
//! `victory-image-<hash>.dll`.

use std::path::{Path, PathBuf};

/// The DLLs `LARP_LOAD_DLLS` names: `;`-separated, trimmed, empty entries
/// dropped.
fn listed(value: &str) -> Vec<PathBuf> {
    value
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The `*.dll` files (any case) among `files`, by name.
fn dlls_in(files: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut dlls: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")))
        .collect();
    dlls.sort_by_key(|p| p.file_name().map(|n| n.to_ascii_lowercase()));
    dlls
}

/// `listed` then `in_dir`, each path once (Windows paths: case does not
/// matter, nor `/` against `\`).
fn merged(listed: Vec<PathBuf>, in_dir: Vec<PathBuf>) -> Vec<PathBuf> {
    let key = |p: &Path| p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let mut seen = std::collections::HashSet::new();
    listed
        .into_iter()
        .chain(in_dir)
        .filter(|p| seen.insert(key(p)))
        .collect()
}

/// Every mod DLL the switches name, in load order. Empty when neither is set.
fn wanted(load_dlls: Option<&str>, mods_dir: Option<&Path>) -> Vec<PathBuf> {
    let in_dir = match mods_dir {
        Some(dir) => match std::fs::read_dir(dir) {
            Ok(entries) => dlls_in(
                entries
                    .filter_map(Result::ok)
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                    .map(|e| e.path()),
            ),
            Err(e) => {
                println!("mods           {}: not read ({e})", dir.display());
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    merged(load_dlls.map(listed).unwrap_or_default(), in_dir)
}

/// Loads the mods the switches name and tells each hosted-start mod about
/// the title at `base` (`size` bytes, from `exe`). Call once, after the hooks
/// and before the title's main thread starts.
pub fn load(base: usize, size: u64, exe: &Path) {
    let load_dlls = std::env::var("LARP_LOAD_DLLS").ok();
    let mods_dir = std::env::var_os("LARP_MODS_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
    if load_dlls.is_none() && mods_dir.is_none() {
        return;
    }
    let dlls = wanted(load_dlls.as_deref(), mods_dir.as_deref());
    if dlls.is_empty() {
        println!("mods           none found");
        return;
    }
    let title = std::env::var_os("LARP_MODS_TITLE_PATH")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| exe.to_owned());
    for dll in &dlls {
        println!("mod            {}: {}", dll.display(), host::load(dll, base, size, &title));
    }
}

#[cfg(windows)]
mod host {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    /// VIctory's host-DLL contract, version 1 (ScriptHook VI's
    /// `VictoryTitleInfo`, 32 bytes).
    #[repr(C)]
    struct TitleInfo {
        struct_size: u32,
        version: u32,
        image_base: *mut c_void,
        image_size: u64,
        exe_path: *const u16,
    }
    const _: () = assert!(size_of::<TitleInfo>() == 32);

    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    /// Loads `dll` and calls its hosted start, if it has one. Returns what
    /// happened, for the log.
    pub(super) fn load(dll: &Path, base: usize, size: u64, title: &Path) -> String {
        let path = wide(dll);
        // SAFETY: a NUL-terminated path; the module stays loaded for the run.
        let module = unsafe { LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if module.is_null() {
            return format!("not loaded ({})", std::io::Error::last_os_error());
        }
        // SAFETY: a NUL-terminated name and a loaded module.
        let entry = unsafe { GetProcAddress(module, c"victory_on_title_mapped".as_ptr().cast()) };
        if entry.is_null() {
            return format!("loaded at {module:p}");
        }
        // Kept for the whole run: the mod may hold on to the path.
        let title_w: &'static [u16] = Vec::leak(wide(title));
        let info = TitleInfo {
            struct_size: size_of::<TitleInfo>() as u32,
            version: 1,
            image_base: base as *mut c_void,
            image_size: size,
            exe_path: title_w.as_ptr(),
        };
        // SAFETY: the export's contract (`int __cdecl (const TitleInfo*)`);
        // `info` outlives the call.
        let entry: unsafe extern "C" fn(*const TitleInfo) -> i32 = unsafe { std::mem::transmute(entry) };
        let rc = unsafe { entry(&info) };
        format!("loaded at {module:p}, victory_on_title_mapped returned {rc}")
    }
}

#[cfg(not(windows))]
mod host {
    use std::path::Path;

    pub(super) fn load(_: &Path, _: usize, _: u64, _: &Path) -> String {
        "not loaded (host DLLs need Windows)".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_splits_on_semicolons_and_drops_blanks() {
        assert_eq!(
            listed(r" Z:\a\one.dll ;;Z:\b\two.DLL; "),
            [PathBuf::from(r"Z:\a\one.dll"), PathBuf::from(r"Z:\b\two.DLL")]
        );
        assert!(listed("").is_empty());
        assert!(listed(" ; ").is_empty());
    }

    #[test]
    fn a_folder_gives_its_dlls_by_name_and_nothing_else() {
        let files = ["zeta.dll", "ViceMenu.asi", "Alpha.DLL", "ViceHook.log", "beta.dll", "noext"]
            .map(PathBuf::from);
        assert_eq!(dlls_in(files), ["Alpha.DLL", "beta.dll", "zeta.dll"].map(PathBuf::from));
    }

    #[test]
    fn a_dll_named_twice_loads_once_listed_first() {
        let listed = vec![PathBuf::from(r"Z:\mods\B.dll"), PathBuf::from(r"Z:\other\a.dll")];
        let in_dir = vec![PathBuf::from("Z:/mods/a.dll"), PathBuf::from(r"z:\MODS\b.DLL")];
        assert_eq!(
            merged(listed, in_dir),
            [r"Z:\mods\B.dll", r"Z:\other\a.dll", "Z:/mods/a.dll"].map(PathBuf::from)
        );
    }

    #[test]
    fn nothing_is_wanted_without_a_switch() {
        assert!(wanted(None, None).is_empty());
        assert!(wanted(Some(" ; "), None).is_empty());
    }

    #[test]
    fn a_folder_on_disk_is_read() {
        let dir = std::env::temp_dir().join(format!("larp-mods-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub.dll")).unwrap();
        for name in ["b.dll", "a.asi", "A.dll"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let got = wanted(Some(r"Z:\first.dll"), Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        // the folder named sub.dll is not a DLL
        assert_eq!(got, [PathBuf::from(r"Z:\first.dll"), dir.join("A.dll"), dir.join("b.dll")]);
        assert!(wanted(None, Some(Path::new(r"Z:\no\such\dir"))).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_dll_loads_or_says_why_not() {
        let title = Path::new(r"Z:\title\game_scarlett_master.exe");
        // a DLL without the hosted-start export: loaded, nothing called
        let got = host::load(Path::new("version.dll"), 0x1_4000_0000, 0x1000, title);
        assert!(got.starts_with("loaded at ") && !got.contains("victory_on_title_mapped"), "{got}");
        let got = host::load(Path::new(r"Z:\no\such\mod.dll"), 0x1_4000_0000, 0x1000, title);
        assert!(got.starts_with("not loaded ("), "{got}");
    }
}
