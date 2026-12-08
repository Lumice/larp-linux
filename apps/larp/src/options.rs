//! `larp-options.ini`: the few options a release package ships, read by
//! larp.exe itself so that they work the same from `play.sh`, a `.bat` or a
//! Steam shortcut.
//!
//! ```ini
//! preset = auto        ; auto | 16gb | 12gb | 8gb | deck
//! resolution = auto    ; auto | 1440p | 2160p | 1080p | 720p
//! frame_rate = auto    ; auto (the preset's) | 30 | 40 | 60
//! input = auto         ; auto (keyboard+mouse and pads) | pad | kbm
//! display = borderless ; borderless | windowed
//! wayland = 0          ; read by the Linux launcher, not here
//! ```
//!
//! The file is found as `controls.ini` is: `LARP_OPTIONS_INI`, else
//! `larp-options.ini` in the folder above `larp.exe`'s (the package's root,
//! beside `bin\`), in `larp.exe`'s own folder, then in the working folder.
//! No file: every option at its default (`auto`, borderless).
//!
//! What goes first: a variable already in the environment (set by the user
//! or a launcher, or by `larp run` from the F10 menu's file), then the F10
//! menu's choices (console, budgets, the title's options), then this file,
//! then the preset. The title's options (frame rate, resolution, upscaler
//! mode) are given as if `settings.ini` held them
//! (`larp_hle::settings::preset_default`), and the display mode as F10's
//! own, so the F10 menu still changes them. `--console`, `--stream-budget` and `--card-budget` on the
//! command line beat all of them. One line is said per choice, with where it
//! came from.
//!
//! `preset = auto` picks by the adapter's own memory (`DedicatedVideoMemory`):
//! 15 GiB and more `16gb`, 10 GiB and more `12gb`, else `8gb`; `SteamDeck=1`
//! (set by Steam on a Steam Deck) picks `deck`. Only `12gb` is tested (an
//! RTX 5070 under Proton); the other rows are first guesses.
//!
//! `larp options --print` resolves the file for this host and says what a
//! `larp run` would get, without starting anything. It alone takes
//! `LARP_FAKE_VRAM_MB` in place of the adapter's memory, to show each row.

use std::path::{Path, PathBuf};

use crate::Console;

/// The file's name.
pub const FILE_NAME: &str = "larp-options.ini";

/// A preset: a row of the VRAM table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Gb16,
    Gb12,
    Gb8,
    Deck,
}

impl Preset {
    pub fn name(self) -> &'static str {
        match self {
            Preset::Gb16 => "16gb",
            Preset::Gb12 => "12gb",
            Preset::Gb8 => "8gb",
            Preset::Deck => "deck",
        }
    }

    fn parse(text: &str) -> Option<Preset> {
        [Preset::Gb16, Preset::Gb12, Preset::Gb8, Preset::Deck].into_iter().find(|p| p.name() == text)
    }

    /// The row's values.
    pub fn row(self) -> Row {
        match self {
            Preset::Gb16 => Row {
                console: Console::SeriesX,
                card_budget: None,
                stream_budget: None,
                upscaler_mode: Some("quality"),
                frame_rate: 60,
            },
            Preset::Gb12 => Row {
                console: Console::SeriesX,
                card_budget: Some(9216),
                stream_budget: Some(4000),
                upscaler_mode: None,
                frame_rate: 60,
            },
            Preset::Gb8 => Row {
                console: Console::SeriesS,
                card_budget: Some(6144),
                stream_budget: Some(2500),
                upscaler_mode: Some("balanced"),
                frame_rate: 60,
            },
            Preset::Deck => Row {
                console: Console::SeriesS,
                card_budget: Some(6144),
                stream_budget: Some(1500),
                upscaler_mode: Some("performance"),
                frame_rate: 30,
            },
        }
    }
}

/// A preset's values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub console: Console,
    /// MB; `None`: the system's.
    pub card_budget: Option<u64>,
    /// MB; `None`: the title's own.
    pub stream_budget: Option<u64>,
    /// The title's `upscaler_mode` while F10 sets none; `None`: F10's own.
    pub upscaler_mode: Option<&'static str>,
    pub frame_rate: u32,
}

/// 15 GiB and 10 GiB of the adapter's own memory, in MB.
const GB16_FROM_MB: u64 = 15 * 1024;
const GB12_FROM_MB: u64 = 10 * 1024;

/// The output the file asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Auto,
    P1440,
    P2160,
    P1080,
    P720,
}

impl Resolution {
    fn parse(text: &str) -> Option<Resolution> {
        Some(match text {
            "auto" => Resolution::Auto,
            "1440p" => Resolution::P1440,
            "2160p" => Resolution::P2160,
            "1080p" => Resolution::P1080,
            "720p" => Resolution::P720,
            _ => return None,
        })
    }
}

/// What the file says (each `None`: the line is missing or its value is
/// not one of the key's, which a warning says).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// `None` for `auto`.
    pub preset: Option<Preset>,
    pub resolution: Option<Resolution>,
    /// `None` for `auto`.
    pub frame_rate: Option<u32>,
    /// `true` borderless, `false` windowed.
    pub borderless: Option<bool>,
    /// The `input` line; `None`: the default (`auto`, `pad` on a Deck).
    pub input: Option<Input>,
}

/// The `input` option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Auto,
    Pad,
    Kbm,
}

/// Reads the file's text: `key = value` lines; `;` or `#` starts a
/// comment; case is ignored. The warnings say each line not taken.
pub fn parse(text: &str) -> (Options, Vec<String>) {
    let mut o = Options::default();
    let mut warnings = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split([';', '#']).next().unwrap_or("").trim();
        if line.is_empty() || (line.starts_with('[') && line.ends_with(']')) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            warnings.push(format!("line {}: not a `key = value` line, ignored", n + 1));
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim().to_ascii_lowercase());
        let taken = match key.as_str() {
            "preset" => match value.as_str() {
                "auto" => Some(o.preset = None),
                v => Preset::parse(v).map(|p| o.preset = Some(p)),
            },
            "resolution" => Resolution::parse(&value).map(|r| o.resolution = Some(r)),
            "frame_rate" => match value.as_str() {
                "auto" => Some(o.frame_rate = None),
                "30" | "40" | "60" => Some(o.frame_rate = value.parse().ok()),
                _ => None,
            },
            "display" => match value.as_str() {
                "borderless" => Some(o.borderless = Some(true)),
                "windowed" => Some(o.borderless = Some(false)),
                _ => None,
            },
            "input" => match value.as_str() {
                "auto" => Some(o.input = Some(Input::Auto)),
                "pad" => Some(o.input = Some(Input::Pad)),
                "kbm" => Some(o.input = Some(Input::Kbm)),
                _ => None,
            },
            // The Linux launcher's.
            "wayland" => Some(()),
            _ => {
                warnings.push(format!("line {}: unknown key `{key}`, ignored", n + 1));
                continue;
            }
        };
        if taken.is_none() {
            warnings.push(format!("line {}: `{value}` is not a value of {key}, ignored", n + 1));
        }
    }
    (o, warnings)
}

/// The host as the options see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Host {
    /// The adapter's own memory in MB, and where the figure came from.
    pub vram_mb: Option<u64>,
    pub vram_from: String,
    /// `SteamDeck=1`.
    pub deck: bool,
    pub wine: bool,
    /// The primary monitor's size.
    pub monitor: Option<(u32, u32)>,
}

/// One choice: what it sets, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub what: &'static str,
    pub text: String,
}

/// What the options resolve to for a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub preset: Preset,
    pub row: Row,
    /// Variables to set where the environment has none, with their values.
    pub env: Vec<(&'static str, String)>,
    /// The title's options the preset gives while F10 sets none.
    pub title_defaults: Vec<(&'static str, &'static str)>,
    pub choices: Vec<Choice>,
}

/// Resolves the options for a host: the preset (`auto` by the host), then
/// each option, falling back to the preset's value.
pub fn resolve(o: &Options, host: &Host) -> Plan {
    let mut choices = Vec::new();
    let preset = match o.preset {
        Some(p) => {
            choices.push(Choice { what: "preset", text: format!("{} (larp-options.ini)", p.name()) });
            p
        }
        None => {
            let (p, why) = auto_preset(host);
            choices.push(Choice { what: "preset", text: format!("{} (auto: {why})", p.name()) });
            p
        }
    };
    let row = preset.row();
    let mut env: Vec<(&'static str, String)> = Vec::new();
    choices.push(Choice {
        what: "console",
        text: format!(
            "{} (the preset's; the command line's --console or F10's choice goes first)",
            console_name(row.console)
        ),
    });
    choices.push(Choice {
        what: "card budget",
        text: match row.card_budget {
            Some(mb) => format!("{mb} MB (the preset's; --card-budget or F10's goes first)"),
            None => "the system's (the preset's)".to_owned(),
        },
    });
    choices.push(Choice {
        what: "stream budget",
        text: match row.stream_budget {
            Some(mb) => format!("{mb} MB (the preset's; --stream-budget or F10's goes first)"),
            None => "the title's own (the preset's)".to_owned(),
        },
    });

    // The output.
    let asked = o.resolution.unwrap_or(Resolution::Auto);
    let (resolution, why) = match asked {
        Resolution::Auto => auto_resolution(preset, host),
        r => (r, "larp-options.ini".to_owned()),
    };
    let series_s = row.console == Console::SeriesS;
    let mut title_defaults: Vec<(&'static str, &'static str)> = Vec::new();
    let output = match resolution {
        Resolution::P1440 if series_s => {
            "Series S's own 1920x1080: the 1440p output is for Series X only (LARP_NATIVE_1440P)".to_owned()
        }
        Resolution::P1440 => {
            env.push(("LARP_NATIVE_1440P", "1".to_owned()));
            "2560x1440 (LARP_NATIVE_1440P=1: Series X's picture with Series S's interface settings)".to_owned()
        }
        Resolution::P2160 if series_s => "the console's own: Series S's 1920x1080".to_owned(),
        Resolution::P2160 => "the console's own: Series X's 3840x2160".to_owned(),
        Resolution::P1080 => {
            title_defaults.push(("resolution", "1920x1080"));
            "1920x1080 (the title's resolution option, while F10 sets none)".to_owned()
        }
        Resolution::P720 => {
            title_defaults.push(("resolution", "1280x720"));
            "1280x720 (the title's resolution option, while F10 sets none)".to_owned()
        }
        Resolution::Auto => unreachable!("auto_resolution picks one"),
    };
    choices.push(Choice { what: "resolution", text: format!("{output} ({why})") });

    let (rate, why) = match o.frame_rate {
        Some(r) => (r, "larp-options.ini"),
        None => (row.frame_rate, "the preset's"),
    };
    title_defaults.push(("frame_rate", rate_text(rate)));
    choices.push(Choice { what: "frame rate", text: format!("{rate} ({why}, while F10 sets none)") });

    title_defaults.extend(row.upscaler_mode.map(|m| ("upscaler_mode", m)));
    choices.push(Choice {
        what: "upscaler mode",
        text: match row.upscaler_mode {
            Some(m) => format!("{m} (the preset's, while F10 sets none)"),
            None => "F10's (the preset sets none)".to_owned(),
        },
    });

    // Input: `auto` is keyboard + mouse and pads (LARP_MOUSE=1, which is
    // off under Wine by itself), `pad` the pads alone (the input path as
    // before the keyboard + mouse port), `kbm` keyboard + mouse first with
    // its prompts. A Deck's default is `pad`.
    let (input, why) = match o.input {
        Some(i) => (i, "larp-options.ini"),
        None if host.deck => (Input::Pad, "default on a Steam Deck"),
        None => (Input::Auto, "default"),
    };
    let input_text = match input {
        Input::Auto => {
            env.push(("LARP_MOUSE", "1".to_owned()));
            "auto: keyboard + mouse and pads (LARP_MOUSE=1)"
        }
        Input::Pad => {
            env.push(("LARP_MOUSE", "0".to_owned()));
            "pad: pads only (LARP_MOUSE=0)"
        }
        Input::Kbm => {
            env.push(("LARP_MOUSE", "1".to_owned()));
            env.push(("LARP_CONTROLS", "mnk".to_owned()));
            env.push(("LARP_PROMPTS", "keys".to_owned()));
            "kbm: keyboard + mouse, key prompts (LARP_MOUSE=1, LARP_CONTROLS=mnk, LARP_PROMPTS=keys; F10 changes the last two)"
        }
    };
    choices.push(Choice { what: "input", text: format!("{input_text} ({why})") });

    let borderless = o.borderless.unwrap_or(true);
    if borderless {
        env.push(("LARP_DISPLAY_MODE", "borderless".to_owned()));
    }
    choices.push(Choice {
        what: "display",
        text: format!(
            "{} ({})",
            if borderless { "borderless (LARP_DISPLAY_MODE=borderless)" } else { "windowed" },
            if o.borderless.is_some() { "larp-options.ini" } else { "default" }
        ),
    });

    Plan { preset, row, env, title_defaults, choices }
}

/// A cap's text as `settings.ini` takes it.
fn rate_text(rate: u32) -> &'static str {
    match rate {
        30 => "30",
        40 => "40",
        _ => "60",
    }
}

fn console_name(c: Console) -> &'static str {
    match c {
        Console::SeriesX => "Series X",
        Console::SeriesS => "Series S",
    }
}

/// `preset = auto`: Deck by `SteamDeck=1`, else by the adapter's memory.
fn auto_preset(host: &Host) -> (Preset, String) {
    if host.deck {
        return (Preset::Deck, "SteamDeck=1".to_owned());
    }
    match host.vram_mb {
        Some(mb) if mb >= GB16_FROM_MB => (Preset::Gb16, format!("{mb} MB {}, 15 GiB or more", host.vram_from)),
        Some(mb) if mb >= GB12_FROM_MB => (Preset::Gb12, format!("{mb} MB {}, 10 GiB or more", host.vram_from)),
        Some(mb) => (Preset::Gb8, format!("{mb} MB {}, under 10 GiB", host.vram_from)),
        None => (Preset::Gb8, "no adapter memory known: the smallest desktop row".to_owned()),
    }
}

/// `resolution = auto`: the preset's output.
fn auto_resolution(preset: Preset, host: &Host) -> (Resolution, String) {
    match preset {
        Preset::Gb16 => match host.monitor {
            Some((w, h)) if h <= 1440 => (Resolution::P1440, format!("auto: a {w}x{h} monitor")),
            Some((w, h)) => (Resolution::P2160, format!("auto: a {w}x{h} monitor")),
            None => (Resolution::P2160, "auto: monitor size not known".to_owned()),
        },
        Preset::Gb12 => (Resolution::P1440, "auto: the 12gb preset's".to_owned()),
        Preset::Gb8 => (Resolution::P2160, "auto: the 8gb preset's".to_owned()),
        Preset::Deck => (Resolution::P720, "auto: the deck preset's, letterboxed in 1280x800".to_owned()),
    }
}

/// Where the file is: `explicit` (`LARP_OPTIONS_INI`), else beside `bin\`
/// (the parent of `bin_dir`), in `bin_dir`, then in the working folder.
pub fn find_file(explicit: Option<&str>, bin_dir: &Path, cwd: Option<&Path>) -> Option<PathBuf> {
    let explicit = explicit.map(str::trim).filter(|p| !p.is_empty()).map(PathBuf::from);
    explicit
        .into_iter()
        .chain(bin_dir.parent().map(|root| root.join(FILE_NAME)))
        .chain([bin_dir.join(FILE_NAME)])
        .chain(cwd.map(|d| d.join(FILE_NAME)))
        .find(|p| p.is_file())
}

/// The file's options and where they came from (`None`: no file).
fn read_options() -> (Options, Option<PathBuf>, Vec<String>) {
    let bin_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
    let cwd = std::env::current_dir().ok();
    let explicit = std::env::var("LARP_OPTIONS_INI").ok();
    let Some(path) = find_file(explicit.as_deref(), &bin_dir, cwd.as_deref()) else {
        return (Options::default(), None, Vec::new());
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let (o, w) = parse(&text);
            (o, Some(path), w)
        }
        Err(e) => (Options::default(), Some(path), vec![format!("not read ({e}); the defaults are used")]),
    }
}

/// The host now; `fake_vram` (`options --print` only) replaces the
/// adapter's memory.
fn host(fake_vram: Option<u64>) -> Host {
    let deck = std::env::var("SteamDeck").is_ok_and(|v| v.trim() == "1");
    let (vram_mb, vram_from) = match fake_vram {
        Some(mb) => (Some(mb), "(LARP_FAKE_VRAM_MB)".to_owned()),
        None => match larp_hle::hostinfo::adapter_info() {
            Some(a) => (Some(a.dedicated >> 20), format!("on {} (vendor {:#06x})", a.name, a.vendor)),
            None => (None, "(no adapter)".to_owned()),
        },
    };
    Host { vram_mb, vram_from, deck, wine: larp_hle::hostinfo::on_wine(), monitor: larp_hle::hostinfo::primary_monitor_size() }
}

/// What `larp run` takes from the options: the preset's console and
/// budgets, used where the command line and the F10 menu give none.
pub struct Applied {
    pub preset: Preset,
    pub console: Console,
    pub card_budget: Option<u64>,
    pub stream_budget: Option<u64>,
}

/// Reads the file at `larp run`, before anything reads the variables: sets
/// each variable the environment does not have, gives the title's options
/// the preset's values while F10 sets none, and says each choice.
pub fn apply() -> Applied {
    let (o, path, warnings) = read_options();
    for w in &warnings {
        tracing::warn!("options: {}: {w}", path.as_deref().map_or_else(String::new, |p| p.display().to_string()));
    }
    let host = host(None);
    let plan = resolve(&o, &host);
    match &path {
        Some(p) => println!("options        {}", p.display()),
        None => println!("options        no {FILE_NAME} (LARP_OPTIONS_INI, beside bin\\, beside larp.exe, working folder): defaults"),
    }
    for c in &plan.choices {
        println!("options        {}: {}", c.what, c.text);
    }
    for (var, value) in &plan.env {
        if let Some(have) = std::env::var_os(var) {
            println!("options        {var}={} kept (environment or F10); the options give {value}", have.to_string_lossy());
            continue;
        }
        // SAFETY: at the start, before any thread of ours reads the environment.
        unsafe { std::env::set_var(var, value) };
        if extra_option(var) {
            // The F10 menu may still change it (as a value from its own file).
            larp_hle::settings::set_by_menu(var);
        }
        println!("options        {var}={value}");
    }
    for (key, value) in &plan.title_defaults {
        larp_hle::settings::preset_default(key, value);
    }
    Applied { preset: plan.preset, console: plan.row.console, card_budget: plan.row.card_budget, stream_budget: plan.row.stream_budget }
}

/// Whether `var` is one of the F10 menu's start options (`larp_hle`
/// `settings::extra`), which it may change when not fixed by the user.
fn extra_option(var: &str) -> bool {
    matches!(var, "LARP_DISPLAY_MODE" | "LARP_CONTROLS" | "LARP_PROMPTS")
}

/// `larp options --print`: the file, the host, and each choice, as `larp
/// run` would make them (the environment and F10's file are not read here).
pub fn print() -> anyhow::Result<()> {
    let fake = match std::env::var("LARP_FAKE_VRAM_MB") {
        Ok(v) => Some(v.trim().parse::<u64>().map_err(|_| anyhow::anyhow!("LARP_FAKE_VRAM_MB={v} is not a number of MB"))?),
        Err(_) => None,
    };
    let (o, path, warnings) = read_options();
    let host = host(fake);
    let plan = resolve(&o, &host);
    match &path {
        Some(p) => println!("file           {}", p.display()),
        None => println!("file           none found: every option at its default"),
    }
    for w in &warnings {
        println!("warning        {w}");
    }
    println!(
        "host           {}; adapter memory {}; SteamDeck {}; monitor {}",
        if host.wine { "Wine" } else { "Windows" },
        host.vram_mb.map_or_else(|| "not known".to_owned(), |mb| format!("{mb} MB {}", host.vram_from)),
        if host.deck { "1" } else { "unset" },
        host.monitor.map_or_else(|| "not known".to_owned(), |(w, h)| format!("{w}x{h}")),
    );
    let r = plan.row;
    println!(
        "row            {}: {}, card budget {}, stream budget {}, upscaler mode {}, frame cap {}",
        plan.preset.name(),
        console_name(r.console),
        r.card_budget.map_or_else(|| "the system's".to_owned(), |mb| format!("{mb} MB")),
        r.stream_budget.map_or_else(|| "the title's".to_owned(), |mb| format!("{mb} MB")),
        r.upscaler_mode.unwrap_or("F10's"),
        r.frame_rate
    );
    for c in &plan.choices {
        println!("{:<14} {}", c.what, c.text);
    }
    for (var, value) in &plan.env {
        println!("env            {var}={value} (where the environment has none)");
    }
    for (key, value) in &plan.title_defaults {
        println!("title option   {key} = {value} (while settings.ini and the environment set none)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(vram_mb: Option<u64>, deck: bool, wine: bool) -> Host {
        Host { vram_mb, vram_from: String::new(), deck, wine, monitor: Some((2560, 1440)) }
    }

    fn env_of<'a>(p: &'a Plan, var: &str) -> Option<&'a str> {
        p.env.iter().find(|(v, _)| *v == var).map(|(_, value)| value.as_str())
    }

    #[test]
    fn the_shipped_file_parses_without_warnings() {
        let text = "; larp options. Delete a line to get the default. F10 in the game changes more.\n\
                    preset = auto        ; auto | 16gb | 12gb | 8gb | deck\n\
                    resolution = auto    ; auto | 1440p | 2160p | 1080p | 720p\n\
                    frame_rate = auto    ; auto (the preset's: 60, Deck 30) | 30 | 40 | 60\n\
                    input = auto         ; auto (keyboard+mouse and pads) | pad | kbm\n\
                    display = borderless ; borderless | windowed\n\
                    wayland = 0          ; Linux only: 1 = Wine's Wayland driver (needs GE-Proton)\n";
        let (o, w) = parse(text);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(
            o,
            Options {
                preset: None,
                resolution: Some(Resolution::Auto),
                frame_rate: None,
                borderless: Some(true),
                input: Some(Input::Auto)
            }
        );
    }

    #[test]
    fn bad_lines_are_said_and_left_out() {
        let (o, w) = parse("preset = 6gb\nframe_rate = 50\nfoo = 1\njust words\nRESOLUTION = 1080P\r\n[larp]\n");
        assert_eq!(o.preset, None);
        assert_eq!(o.frame_rate, None);
        assert_eq!(o.resolution, Some(Resolution::P1080));
        assert_eq!(w.len(), 4, "{w:?}");
    }

    /// The VRAM table: 4/8/12/16 GiB adapters × Deck × Wine.
    #[test]
    fn auto_presets_follow_the_adapters_memory_and_the_deck() {
        let cases = [
            (Some(4096), Preset::Gb8),
            (Some(8192), Preset::Gb8),
            (Some(10_239), Preset::Gb8),
            (Some(10_240), Preset::Gb12),
            (Some(12_227), Preset::Gb12),
            (Some(12_288), Preset::Gb12),
            (Some(15_360), Preset::Gb16),
            (Some(16_384), Preset::Gb16),
            (None, Preset::Gb8),
        ];
        for wine in [false, true] {
            for (vram, want) in cases {
                assert_eq!(resolve(&Options::default(), &host(vram, false, wine)).preset, want, "{vram:?} wine {wine}");
                assert_eq!(resolve(&Options::default(), &host(vram, true, wine)).preset, Preset::Deck, "deck {vram:?}");
            }
        }
        // A preset named in the file wins over the host.
        let o = Options { preset: Some(Preset::Gb12), ..Options::default() };
        assert_eq!(resolve(&o, &host(Some(4096), true, true)).preset, Preset::Gb12);
    }

    #[test]
    fn each_row_sets_what_the_table_says() {
        // 12gb: our play setup.
        let p = resolve(&Options::default(), &host(Some(12_227), false, true));
        assert_eq!(p.row, Row { console: Console::SeriesX, card_budget: Some(9216), stream_budget: Some(4000), upscaler_mode: None, frame_rate: 60 });
        assert_eq!(env_of(&p, "LARP_NATIVE_1440P"), Some("1"));
        assert_eq!(env_of(&p, "LARP_DISPLAY_MODE"), Some("borderless"));
        assert_eq!(p.title_defaults, vec![("frame_rate", "60")]);
        // 8gb: Series S's own output, Balanced.
        let p = resolve(&Options::default(), &host(Some(8192), false, true));
        assert_eq!(p.row.console, Console::SeriesS);
        assert_eq!((p.row.card_budget, p.row.stream_budget), (Some(6144), Some(2500)));
        assert_eq!(env_of(&p, "LARP_NATIVE_1440P"), None);
        assert_eq!(p.title_defaults, vec![("frame_rate", "60"), ("upscaler_mode", "balanced")]);
        // 16gb: 1440p path on a 1440p monitor, Series X's 2160 above.
        let p = resolve(&Options::default(), &host(Some(16_384), false, true));
        assert_eq!((p.row.card_budget, p.row.stream_budget), (None, None));
        assert_eq!(env_of(&p, "LARP_NATIVE_1440P"), Some("1"));
        let big = Host { monitor: Some((3840, 2160)), ..host(Some(16_384), false, true) };
        assert_eq!(env_of(&resolve(&Options::default(), &big), "LARP_NATIVE_1440P"), None);
        assert_eq!(p.title_defaults, vec![("frame_rate", "60"), ("upscaler_mode", "quality")]);
        // deck: Series S at 720p, 30 fps, Performance.
        let p = resolve(&Options::default(), &host(Some(1024), true, true));
        assert_eq!(p.row.console, Console::SeriesS);
        assert_eq!(
            p.title_defaults,
            vec![("resolution", "1280x720"), ("frame_rate", "30"), ("upscaler_mode", "performance")]
        );
    }

    #[test]
    fn the_files_values_win_over_the_presets() {
        let o = Options {
            resolution: Some(Resolution::P1080),
            frame_rate: Some(40),
            borderless: Some(false),
            ..Options::default()
        };
        let p = resolve(&o, &host(Some(12_227), false, true));
        assert_eq!(env_of(&p, "LARP_NATIVE_1440P"), None);
        assert_eq!(env_of(&p, "LARP_DISPLAY_MODE"), None);
        assert_eq!(p.title_defaults, vec![("resolution", "1920x1080"), ("frame_rate", "40")]);
        // 1440p on a Series S row is not taken (Series X only).
        let o = Options { resolution: Some(Resolution::P1440), ..Options::default() };
        assert_eq!(env_of(&resolve(&o, &host(Some(8192), false, true)), "LARP_NATIVE_1440P"), None);
    }

    #[test]
    fn input_maps_to_the_mouse_controls_and_prompts_switches() {
        let with = |input: Option<Input>, deck: bool, wine: bool| {
            let p = resolve(&Options { input, ..Options::default() }, &host(Some(12_227), deck, wine));
            (env_of(&p, "LARP_MOUSE").map(str::to_owned), env_of(&p, "LARP_CONTROLS").map(str::to_owned), env_of(&p, "LARP_PROMPTS").map(str::to_owned))
        };
        let s = |v: &str| Some(v.to_owned());
        for wine in [false, true] {
            // Desktop default: auto, keyboard + mouse and pads (D6).
            assert_eq!(with(None, false, wine), (s("1"), None, None), "wine {wine}");
            assert_eq!(with(Some(Input::Auto), false, wine), (s("1"), None, None));
            // A Deck's default: pads.
            assert_eq!(with(None, true, wine), (s("0"), None, None), "deck, wine {wine}");
            // The file wins on a Deck too.
            assert_eq!(with(Some(Input::Auto), true, wine), (s("1"), None, None));
            assert_eq!(with(Some(Input::Pad), false, wine), (s("0"), None, None));
            assert_eq!(with(Some(Input::Kbm), false, wine), (s("1"), s("mnk"), s("keys")));
        }
    }

    #[test]
    fn the_file_is_found_beside_bin_first() {
        let dir = std::env::temp_dir().join(format!("larp-options-test-{}", std::process::id()));
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        assert_eq!(find_file(None, &bin, None), None);
        std::fs::write(bin.join(FILE_NAME), "").unwrap();
        assert_eq!(find_file(None, &bin, None), Some(bin.join(FILE_NAME)));
        std::fs::write(dir.join(FILE_NAME), "").unwrap();
        assert_eq!(find_file(None, &bin, None), Some(dir.join(FILE_NAME)));
        let other = dir.join("other.ini");
        std::fs::write(&other, "").unwrap();
        assert_eq!(find_file(Some(other.to_str().unwrap()), &bin, None), Some(other.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
