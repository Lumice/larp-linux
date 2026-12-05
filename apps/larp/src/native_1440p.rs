//! A 2560x1440 output for the Series X retail image (1.0.2.1) in place of
//! its 3840x2160 one (`LARP_NATIVE_1440P=1`). Off by default: without the
//! switch nothing here runs.
//!
//! Series X's settings preset has the legacy UI flag at 0 and no legacy UI
//! size; its UI setup (`0x247AD10`) makes the UI targets at the output size
//! in a pool of 64 MiB and asserts that no more than 0x1FFFFF of the pool is
//! left over (`int3` at `0x247AF2D`). With a 2560x1440 output and nothing
//! else changed (the `resolution` option alone) the two 1440p targets leave
//! 0x2200000 over and the title stops there at its start.
//!
//! Series S's preset sets three video settings: the legacy UI flag (1), the
//! legacy UI size (3840x2160) and the output size (1920x1080); the UI
//! layout, the title's screen size and the pause map's targets read what
//! they need from them. Here the title's settings get what Series S's
//! preset gives them, with a 2560x1440 output, through a jump from the
//! settings collection's copy (`0x1D70B98`, which every settings store goes
//! through) to code in `int3` padding (`0x55FF285`), and the UI pool grows
//! to 0x5E00000 for two legacy 4K surfaces and two 1440p targets. The title
//! then makes a 1440p output, lays its UI out on the 3840x2160 size it is
//! authored for and scales it onto the 1440p targets. The display mode the
//! title is told of stays 3840x2160 (`larp_gpu::dxgi`), as on Series S.
//!
//! The scene's size is left to the title's FidelityFX path, which the layer
//! answers (`larp_gpu::dlss`): DLSS or FSR at the chosen mode of the 1440p
//! output. The frontend's draws that project against the legacy 4K canvas
//! get a 3840x2160 viewport (`larp_gpu::draw`, the same switch).
//!
//! Ported from VIctory-NVIDIA (trustno1-coder/VIctory-NVIDIA @ cec481f4,
//! `apps/victory/src/native_1440p.rs`), itself after DexNom's fork
//! (DexNom/VIctory), all GPL-3.0-or-later. Every place is checked against
//! the stock bytes first (BLAKE3 hashes where more than a few bytes: no
//! bytes of the title are in this repository); another build is refused,
//! not patched.

/// The retail build the places are known for (1.0.2.1).
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The output size.
const WIDTH: u32 = 2560;
const HEIGHT: u32 = 1440;

/// The SDR display mode in the image (checked, not written).
const SDR_MODE: usize = 0x0615_c100;
const STOCK_SDR_MODE: &str = "abfb5438d8153b6a0b8d08f33f4f0066e5383925b55aacc5f669131f3f51d4cf";
const LEGACY_UI_WIDTH: u32 = 3840;
const LEGACY_UI_HEIGHT: u32 = 2160;
/// The UI memory pool's size in the UI setup: `mov ecx, 0x4000000`.
const UI_POOL: usize = 0x0247_ad4a;
const STOCK_UI_POOL: [u8; 5] = [0xb9, 0, 0, 0, 4];
/// The settings collection's copy (`0x1D70750`): its last store of the
/// video block and the `vzeroupper` after it (11 bytes). The video settings
/// start at collection `+0x450`: the legacy UI flag at `+0x638` (byte), the
/// legacy UI size at `+0x63C/+0x640`, the output size at `+0x654/+0x658`.
const SETTINGS_COPY: usize = 0x01d7_0b98;
const STOCK_SETTINGS_COPY: &str = "9d8829e6720f7624fd7004b8905ccfd6e1d9c6610ec186100f8350e091344038";
const SETTINGS_COPY_LEN: usize = 11;
/// Padding (`int3`, from `0x55FF284`) between two functions.
const SETTINGS_CAVE: usize = 0x055f_f285;
const SETTINGS_CAVE_LEN: usize = 59;

/// Whether the switch is on.
pub fn asked() -> bool {
    std::env::var("LARP_NATIVE_1440P").is_ok_and(|v| v.trim() == "1")
}

/// Our code for the cave: the copy's store (as `vmovdqu`, the same store),
/// then the three settings as Series S has them, with a 2560x1440 output,
/// and the jump back after the patched site.
fn settings_cave_bytes() -> Result<Vec<u8>, String> {
    let pair = |w: u32, h: u32| (u64::from(h) << 32 | u64::from(w)).to_le_bytes();
    let mut cave = Vec::with_capacity(SETTINGS_CAVE_LEN);
    cave.extend_from_slice(&[0xc5, 0xfe, 0x7f, 0x86, 0x38, 0x06, 0, 0]); // vmovdqu [rsi+0x638], ymm0
    cave.extend_from_slice(&[0xc6, 0x86, 0x38, 0x06, 0, 0, 0x01]); // mov byte [rsi+0x638], 1
    cave.extend_from_slice(&[0x48, 0xb8]); // mov rax, legacy size
    cave.extend_from_slice(&pair(LEGACY_UI_WIDTH, LEGACY_UI_HEIGHT));
    cave.extend_from_slice(&[0x48, 0x89, 0x86, 0x3c, 0x06, 0, 0]); // mov [rsi+0x63c], rax
    cave.extend_from_slice(&[0x48, 0xb8]); // mov rax, output size
    cave.extend_from_slice(&pair(WIDTH, HEIGHT));
    cave.extend_from_slice(&[0x48, 0x89, 0x86, 0x54, 0x06, 0, 0]); // mov [rsi+0x654], rax
    cave.extend_from_slice(&[0xc5, 0xf8, 0x77]); // vzeroupper
    let back = (SETTINGS_COPY + SETTINGS_COPY_LEN) as i64 - (SETTINGS_CAVE + cave.len() + 5) as i64;
    cave.push(0xe9); // jmp back
    cave.extend_from_slice(&i32::try_from(back).map_err(|e| e.to_string())?.to_le_bytes());
    if cave.len() > SETTINGS_CAVE_LEN {
        return Err("settings cave code too long".to_owned());
    }
    Ok(cave)
}

/// `jmp cave` and NOPs over the copy's last store.
fn settings_copy_bytes() -> Result<[u8; SETTINGS_COPY_LEN], String> {
    let mut site = [0x90; SETTINGS_COPY_LEN];
    site[0] = 0xe9;
    let to = SETTINGS_CAVE as i64 - (SETTINGS_COPY + 5) as i64;
    site[1..5].copy_from_slice(&i32::try_from(to).map_err(|e| e.to_string())?.to_le_bytes());
    Ok(site)
}

/// Bytes of one RGBA8 UI surface in 64 KiB tiles (128x128 pixels each).
fn ui_surface_bytes(width: u32, height: u32) -> u64 {
    u64::from(width.div_ceil(128)) * u64::from(height.div_ceil(128)) * (64 << 10)
}

/// The UI pool's size: two 3840x2160 legacy UI surfaces and two 2560x1440
/// UI targets, rounded up to 2 MiB (0x5E00000), within the title's
/// leftover check.
fn ui_pool_size() -> u32 {
    let bytes = 2 * ui_surface_bytes(LEGACY_UI_WIDTH, LEGACY_UI_HEIGHT) + 2 * ui_surface_bytes(WIDTH, HEIGHT);
    bytes.next_multiple_of(2 << 20) as u32
}

/// The patches as `(rva, stock bytes, new bytes, what)`, for the image as
/// mapped at `base`: every place checked first, an error means none is
/// used.
fn patches(blake3_hex: &str, base: usize) -> Result<Vec<(usize, Vec<u8>, Vec<u8>, &'static str)>, String> {
    if !blake3_hex.eq_ignore_ascii_case(RETAIL_BUILD) {
        return Err(format!("the 1440p output is known only for the retail build {}", &RETAIL_BUILD[..16]));
    }
    // SAFETY: the image of that build, mapped at `base`: these ranges are in
    // its mapped sections.
    let bytes = |rva: usize, len: usize| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) };
    let same = |b: &[u8], hash: &str| blake3::hash(b).to_hex().as_str() == hash;
    if !same(bytes(SDR_MODE, 16), STOCK_SDR_MODE) {
        return Err("unexpected Series X SDR mode".to_owned());
    }
    let pool = bytes(UI_POOL, 5);
    if pool != STOCK_UI_POOL {
        return Err("unexpected Series X UI pool size".to_owned());
    }
    let mut new_pool = pool.to_vec();
    new_pool[1..].copy_from_slice(&ui_pool_size().to_le_bytes());
    let site = bytes(SETTINGS_COPY, SETTINGS_COPY_LEN);
    if !same(site, STOCK_SETTINGS_COPY) {
        return Err("unexpected settings copy".to_owned());
    }
    let code = settings_cave_bytes()?;
    let cave = bytes(SETTINGS_CAVE, code.len());
    if !cave.iter().all(|b| *b == 0xcc) {
        return Err("settings cave is not free padding".to_owned());
    }
    Ok(vec![
        (UI_POOL, pool.to_vec(), new_pool, "UI pool for the legacy 4K UI surfaces"),
        // The cave before the jump to it.
        (SETTINGS_CAVE, cave.to_vec(), code, "Series S's output settings with a 2560x1440 output (code)"),
        (SETTINGS_COPY, site.to_vec(), settings_copy_bytes()?.to_vec(), "the settings copy jumps to its code"),
    ])
}

/// With `LARP_NATIVE_1440P=1` on Series X: the title's output becomes
/// 2560x1440 (the module's notes). Call before the title runs. Every place
/// is checked before any is written; a failed write puts back those
/// written. Whether the output is 1440p.
pub fn install(blake3_hex: &str, base: usize) -> bool {
    if !asked() {
        return false;
    }
    if let Some((w, h)) = larp_hle::settings::requested_resolution() {
        println!("output         LARP_NATIVE_1440P left out: the settings ask for {w}x{h} (LARP_RESOLUTION / resolution), upstream's own path");
        return false;
    }
    if larp_hle::console::current() != larp_hle::console::Console::SeriesX {
        println!("output         LARP_NATIVE_1440P left out: Series X only (Series S's own output is 1920x1080)");
        return false;
    }
    let patches = match patches(blake3_hex, base) {
        Ok(p) => p,
        Err(e) => {
            println!("output         LARP_NATIVE_1440P left out: {e}; the output stays the title's own");
            return false;
        }
    };
    let mut done: Vec<&(usize, Vec<u8>, Vec<u8>, &str)> = Vec::new();
    for p in &patches {
        let (rva, old, new, what) = p;
        // SAFETY: the image of this exact build at `base`, its bytes compared
        // first (above, and again by the patch); no title code runs yet; the
        // cave is padding no code enters until the jump to it is written.
        if let Err(e) = unsafe { larp_loader::patch(base + rva, old, new) } {
            println!("output         LARP_NATIVE_1440P left out: title+{rva:#x} ({what}) not patched: {e}");
            for (rva, old, new, _) in done.iter().rev() {
                // SAFETY: as above; the bytes written a moment ago.
                let _ = unsafe { larp_loader::patch(base + rva, new, old) };
            }
            return false;
        }
        done.push(p);
    }
    println!(
        "output         2560x1440 for the Series X image (LARP_NATIVE_1440P): Series S's legacy UI settings, UI pool {:#x}; the scene from the upscaler's mode",
        ui_pool_size()
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ui_pool_holds_two_legacy_surfaces_and_two_1440p_targets() {
        assert_eq!(ui_surface_bytes(3840, 2160), 510 << 16);
        assert_eq!(ui_surface_bytes(2560, 1440), 240 << 16);
        assert_eq!(ui_pool_size(), 0x5e0_0000);
        let used = 2 * (510u64 << 16) + 2 * (240 << 16);
        assert!(u64::from(ui_pool_size()) - used <= 0x1f_ffff);
        // The stock pool with two 1440p targets: the 0x2200000 left over
        // that the title's check stops on (rax at title+0x247af2d).
        assert_eq!(0x400_0000 - 2 * (240u64 << 16), 0x220_0000);
    }

    #[test]
    fn the_cave_jumps_back_after_the_settings_copy() {
        let site = settings_copy_bytes().unwrap();
        assert_eq!(site[0], 0xe9);
        let to = i32::from_le_bytes(site[1..5].try_into().unwrap());
        assert_eq!((SETTINGS_COPY + 5).wrapping_add_signed(to as isize), SETTINGS_CAVE);
        assert!(site[5..].iter().all(|b| *b == 0x90));
        let code = settings_cave_bytes().unwrap();
        assert!(code.len() <= SETTINGS_CAVE_LEN);
        let back = i32::from_le_bytes(code[code.len() - 4..].try_into().unwrap());
        assert_eq!((SETTINGS_CAVE + code.len()).wrapping_add_signed(back as isize), SETTINGS_COPY + SETTINGS_COPY_LEN);
        let output = (u64::from(HEIGHT) << 32 | u64::from(WIDTH)).to_le_bytes();
        assert!(code.windows(8).any(|w| w == output));
    }
}
