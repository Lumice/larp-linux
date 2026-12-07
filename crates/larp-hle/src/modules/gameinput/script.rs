//! Scripted gamepad input, `LARP_SCRIPT_INPUT=<path>` (or upstream's name,
//! `LARP_INPUT_SCRIPT`; the first wins): timed steps that press host pad
//! slot 0's buttons, sticks and triggers, for runs nobody plays (a
//! benchmark route). Slot 0 is then always connected: the script's state on
//! top of the host pad there (buttons added, a stick or trigger the script
//! sets taking its value), or the script's alone with none there. The steps
//! run in the poll thread, so a reading is made per change of the merged
//! state. Unset: nothing changes.
//!
//! One step a line, `#` starts a comment:
//!
//! ```text
//! <when> <what>
//! <when>: <seconds>s           since the process started
//!         f<frame>             frames begun
//!         +<seconds>s          after the step before
//!         ready+<seconds>s     after the title got its input: the end of
//!                              the pipeline hold at its menu (or, in a run
//!                              with no hold, 30 s after the start)
//!         world+<seconds>s     after the world showed: WORLD_FRAMES frames
//!                              in a row of WORLD_DRAWS draws or more each
//!                              (on average between polls); a run still
//!                              going at the step before counts from that
//!                              step (the title's menu draws about 11)
//! <what>: press <button> [<ms>]   down, held <ms> (150), up
//!         down <button> | up <button>
//!         stick <l|r> <x> <y>     -1 to 1, up positive; held until the
//!                                 next; 0 0 hands it back to the host
//!         trigger <l|r> <v>       0 to 1; 0 hands it back to the host
//!         mark <name>             nothing pressed; a log line (phases)
//! ```
//!
//! Buttons: A, B, X, Y, MENU, VIEW, UP, DOWN, LEFT, RIGHT, LEFT_SHOULDER,
//! RIGHT_SHOULDER, LEFT_STICK, RIGHT_STICK (any case). Steps happen in file
//! order, each at the first poll at or after its moment and never before
//! the step above it; a step's `ready` or `world` is the first such moment
//! at or after the step above happened. Steps due at the same poll happen
//! in that poll. Each step taken, and each anchor seen, logs one INFO line
//! (`input script:`). A bad line refuses the whole script.

use std::fmt;
use std::time::{Duration, Instant};

use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER,
    RIGHT_STICK, Source, UP, VIEW, X, Y,
};

const BUTTONS: [(&str, u32); 14] = [
    ("A", A),
    ("B", B),
    ("X", X),
    ("Y", Y),
    ("MENU", MENU),
    ("VIEW", VIEW),
    ("UP", UP),
    ("DOWN", DOWN),
    ("LEFT", LEFT),
    ("RIGHT", RIGHT),
    ("LEFT_SHOULDER", LEFT_SHOULDER),
    ("RIGHT_SHOULDER", RIGHT_SHOULDER),
    ("LEFT_STICK", LEFT_STICK),
    ("RIGHT_STICK", RIGHT_STICK),
];

const PRESS: Duration = Duration::from_millis(150);

/// The `world` anchor: this many frames in a row of [`WORLD_DRAWS`] draws
/// or more. Menus, title cards and loading screens draw tens to hundreds;
/// the city draws thousands (the perf triage's in-world frames: over 1,000).
const WORLD_DRAWS: u64 = 1000;
const WORLD_FRAMES: u64 = 60;

/// `ready` in a run where the title is never held at its menu.
const READY_WITHOUT_HOLD: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Anchor {
    /// The process start.
    Start,
    /// The step before.
    Before,
    Ready,
    World,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    After(Anchor, Duration),
    Frame(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Press(u32, Duration),
    Down(u32),
    Up(u32),
    /// Left (0) or right (1), x, y.
    Stick(usize, f32, f32),
    Trigger(usize, f32),
    /// Index into the script's names.
    Mark(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Step {
    when: When,
    what: What,
}

fn button_name(bit: u32) -> &'static str {
    BUTTONS.iter().find(|b| b.1 == bit).map_or("?", |b| b.0)
}

fn side_name(side: usize) -> &'static str {
    if side == 0 { "l" } else { "r" }
}

impl fmt::Display for When {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            When::After(anchor, d) => {
                let s = d.as_secs_f64();
                match anchor {
                    Anchor::Start => write!(f, "{s}s"),
                    Anchor::Before => write!(f, "+{s}s"),
                    Anchor::Ready => write!(f, "ready+{s}s"),
                    Anchor::World => write!(f, "world+{s}s"),
                }
            }
            When::Frame(n) => write!(f, "f{n}"),
        }
    }
}

fn when(word: &str) -> Result<When, String> {
    if let Some(frame) = word.strip_prefix('f') {
        return frame
            .parse()
            .map(When::Frame)
            .map_err(|_| format!("bad frame `{word}`"));
    }
    let (anchor, rest) = if let Some(rest) = word.strip_prefix("ready+") {
        (Anchor::Ready, rest)
    } else if let Some(rest) = word.strip_prefix("world+") {
        (Anchor::World, rest)
    } else if let Some(rest) = word.strip_prefix('+') {
        (Anchor::Before, rest)
    } else {
        (Anchor::Start, word)
    };
    let Some(seconds) = rest.strip_suffix('s') else {
        return Err(format!(
            "`{word}` is no time (`<seconds>s`, `+<seconds>s`, `ready+<seconds>s`, `world+<seconds>s` or `f<frame>`)"
        ));
    };
    seconds
        .parse::<f64>()
        .ok()
        .filter(|s| *s >= 0.0)
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .map(|d| When::After(anchor, d))
        .ok_or_else(|| format!("bad time `{word}`"))
}

fn button(word: &str) -> Result<u32, String> {
    BUTTONS
        .iter()
        .find(|b| b.0.eq_ignore_ascii_case(word))
        .map(|b| b.1)
        .ok_or_else(|| format!("unknown button `{word}`"))
}

fn side(word: &str) -> Result<usize, String> {
    match word {
        "l" | "L" => Ok(0),
        "r" | "R" => Ok(1),
        _ => Err(format!("`{word}` is neither l nor r")),
    }
}

fn level(word: &str, low: f32) -> Result<f32, String> {
    word.parse::<f32>()
        .ok()
        .filter(|v| (low..=1.0).contains(v))
        .ok_or_else(|| format!("`{word}` is not a number from {low} to 1"))
}

fn what(words: &[&str], names: &mut Vec<String>) -> Result<What, String> {
    Ok(match words {
        ["press", b] => What::Press(button(b)?, PRESS),
        ["press", b, ms] => {
            let ms = ms
                .parse::<u64>()
                .ok()
                .filter(|&ms| ms > 0)
                .ok_or_else(|| format!("`{ms}` is no hold in milliseconds"))?;
            What::Press(button(b)?, Duration::from_millis(ms))
        }
        ["down", b] => What::Down(button(b)?),
        ["up", b] => What::Up(button(b)?),
        ["stick", s, x, y] => What::Stick(side(s)?, level(x, -1.0)?, level(y, -1.0)?),
        ["trigger", s, v] => What::Trigger(side(s)?, level(v, 0.0)?),
        ["mark", name] => {
            names.push((*name).to_owned());
            What::Mark(names.len() - 1)
        }
        _ => return Err("not a step (press, down, up, stick, trigger, mark <name>)".into()),
    })
}

/// A script's steps and its marks' names.
#[derive(Debug, PartialEq)]
struct Script {
    steps: Vec<Step>,
    names: Vec<String>,
}

/// The steps of a script, or the first bad line (from 1) and what is wrong.
/// A UTF-8 byte order mark before the first line is skipped (upstream #991).
fn parse(text: &str) -> Result<Script, (usize, String)> {
    let mut steps = Vec::new();
    let mut names = Vec::new();
    for (i, line) in text.trim_start_matches('\u{FEFF}').lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default();
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some((first, rest)) = words.split_first() else {
            continue;
        };
        let step = when(first).and_then(|when| what(rest, &mut names).map(|what| Step { when, what }));
        steps.push(step.map_err(|e| (i + 1, e))?);
    }
    Ok(Script { steps, names })
}

/// A moment of the run: when, and the frame begun by then.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Moment {
    at: Instant,
    frame: u64,
}

/// What a poll sees of the title.
#[derive(Clone, Copy, Debug)]
struct Seen {
    now: Instant,
    /// Frames begun.
    frame: u64,
    /// Draws run on the host since the start.
    drawn: u64,
    /// The pipeline hold at the title's menu (`larp_gpu::pipeline::input_hold`).
    hold: Option<bool>,
}

/// Finds the world in the draws per frame.
#[derive(Debug, Default)]
struct World {
    /// The last poll that saw a new frame: frame, draws so far.
    last: Option<(u64, u64)>,
    /// The frame the current run of busy frames began after.
    run_from: Option<u64>,
    /// Whether the current run has been told.
    told: bool,
}

impl World {
    /// Takes a poll; the run's first frame once it is long enough, the
    /// first poll it is (then not again for the same run).
    fn see(&mut self, frame: u64, drawn: u64) -> Option<(u64, u64)> {
        let Some((last_frame, last_drawn)) = self.last else {
            self.last = Some((frame, drawn));
            return None;
        };
        if frame <= last_frame {
            return None;
        }
        self.last = Some((frame, drawn));
        let per_frame = drawn.saturating_sub(last_drawn) / (frame - last_frame);
        if per_frame < WORLD_DRAWS {
            self.run_from = None;
            self.told = false;
            return None;
        }
        let from = *self.run_from.get_or_insert(last_frame);
        if self.told || frame - from < WORLD_FRAMES {
            return None;
        }
        self.told = true;
        Some((from, per_frame))
    }
}

impl World {
    /// The frame the run going now began after, once it has been told.
    fn told_run(&self) -> Option<u64> {
        self.run_from.filter(|_| self.told)
    }
}

/// What a poll did, for the log.
#[derive(Debug, PartialEq)]
enum Did {
    Ready { without_hold: bool },
    /// The world's run began after `from` and was found at this poll.
    World { from: u64, per_frame: u64 },
    Step(usize),
}

/// The script's state: its steps in order and what has happened.
struct Player {
    steps: Vec<Step>,
    /// The next step to happen.
    next: usize,
    started: Instant,
    /// The last step taken (the start before any).
    before: Moment,
    ready: Option<Moment>,
    world: World,
    /// Worlds found: when, and the frame their run began after.
    worlds: Vec<(Moment, u64)>,
    /// The next step's anchor moment, once known (kept if the world goes).
    base: Option<Instant>,
}

impl Player {
    fn new(steps: Vec<Step>, started: Instant) -> Self {
        Self {
            steps,
            next: 0,
            started,
            before: Moment { at: started, frame: 0 },
            ready: None,
            world: World::default(),
            worlds: Vec::new(),
            base: None,
        }
    }

    /// The moment the step's anchor was met, once it is.
    fn anchor_at(&self, anchor: Anchor) -> Option<Instant> {
        match anchor {
            Anchor::Start => Some(self.started),
            Anchor::Before => Some(self.before.at),
            Anchor::Ready => self.ready.map(|r| r.at.max(self.before.at)),
            // The world going now, or the first found after the step
            // before.
            Anchor::World => self
                .worlds
                .iter()
                .find(|(m, from)| m.at >= self.before.at || self.world.told_run() == Some(*from))
                .map(|(m, _)| m.at.max(self.before.at)),
        }
    }

    /// Brings the script up to `seen`: anchors first, then every step due,
    /// in order. Returns what happened, in order.
    fn advance(&mut self, seen: Seen) -> (Vec<Did>, Vec<What>) {
        let mut did = Vec::new();
        let here = Moment { at: seen.now, frame: seen.frame };
        if self.ready.is_none() {
            let without_hold = seen.hold.is_none() && seen.now.saturating_duration_since(self.started) >= READY_WITHOUT_HOLD;
            if seen.hold == Some(false) || without_hold {
                self.ready = Some(here);
                did.push(Did::Ready { without_hold });
            }
        }
        if let Some((from, per_frame)) = self.world.see(seen.frame, seen.drawn) {
            self.worlds.push((here, from));
            did.push(Did::World { from, per_frame });
        }
        let mut taken = Vec::new();
        while let Some(step) = self.steps.get(self.next).copied() {
            let due = match step.when {
                When::Frame(n) => (seen.frame >= n).then_some(seen.now),
                When::After(anchor, delay) => {
                    if self.base.is_none() {
                        self.base = self.anchor_at(anchor);
                    }
                    self.base.map(|b| b + delay).filter(|due| *due <= seen.now)
                }
            };
            let Some(due) = due else { break };
            // The step's own moment, so `+` steps do not drift by the poll.
            self.before = Moment { at: due.max(self.before.at), frame: seen.frame };
            self.base = None;
            did.push(Did::Step(self.next));
            taken.push(step.what);
            self.next += 1;
        }
        (did, taken)
    }
}

/// The pad the script holds.
#[derive(Debug, Default, PartialEq)]
struct Held {
    buttons: u32,
    /// A press's release: when, and the button.
    releases: Vec<(Instant, u32)>,
    sticks: [Option<(f32, f32)>; 2],
    triggers: [Option<f32>; 2],
}

impl Held {
    /// Releases the presses due by `now`.
    fn release(&mut self, now: Instant) {
        let buttons = &mut self.buttons;
        self.releases.retain(|&(at, bit)| {
            let due = at <= now;
            if due {
                *buttons &= !bit;
            }
            !due
        });
    }

    fn take(&mut self, what: What, now: Instant) {
        // A button's latest step decides when it goes up: a release an
        // earlier press left pending is dropped (upstream #748).
        match what {
            What::Press(bit, held) => {
                self.buttons |= bit;
                self.releases.retain(|&(_, b)| b != bit);
                self.releases.push((now + held, bit));
            }
            What::Down(bit) => {
                self.buttons |= bit;
                self.releases.retain(|&(_, b)| b != bit);
            }
            What::Up(bit) => {
                self.buttons &= !bit;
                self.releases.retain(|&(_, b)| b != bit);
            }
            What::Stick(s, x, y) => self.sticks[s] = (x != 0.0 || y != 0.0).then_some((x, y)),
            What::Trigger(s, v) => self.triggers[s] = (v != 0.0).then_some(v),
            What::Mark(_) => {}
        }
    }

    /// The host pad with the script's state on top.
    fn over(&self, pad: PadState) -> PadState {
        let [(left_x, left_y), (right_x, right_y)] = [
            self.sticks[0].unwrap_or((pad.left_x, pad.left_y)),
            self.sticks[1].unwrap_or((pad.right_x, pad.right_y)),
        ];
        PadState {
            buttons: pad.buttons | self.buttons,
            left_trigger: self.triggers[0].unwrap_or(pad.left_trigger),
            right_trigger: self.triggers[1].unwrap_or(pad.right_trigger),
            left_x,
            left_y,
            right_x,
            right_y,
        }
    }
}

/// The host's input with the script's pad on host slot 0.
struct Scripted {
    host: Box<dyn Source>,
    player: Player,
    names: Vec<String>,
    held: Held,
}

impl Scripted {
    /// Brings the script up to now: releases first, so a press made in this
    /// poll is seen down by at least one reading.
    fn advance(&mut self) {
        let now = Instant::now();
        self.held.release(now);
        if self.player.next >= self.player.steps.len() && self.player.ready.is_some() {
            return;
        }
        let seen = Seen {
            now,
            frame: larp_gpu::frame::current(),
            drawn: larp_gpu::draws_run(),
            hold: larp_gpu::pipeline::input_hold(),
        };
        let (did, taken) = self.player.advance(seen);
        let elapsed = now.saturating_duration_since(self.player.started).as_secs_f64();
        let frame = seen.frame;
        let mut taken = taken.into_iter();
        for d in did {
            match d {
                Did::Ready { without_hold } => tracing::info!(
                    "input script: ready (the title has its input) at {elapsed:.1} s, frame {frame}{}",
                    if without_hold { ", no hold seen" } else { "" }
                ),
                Did::World { from, per_frame } => tracing::info!(
                    "input script: world (frames {from}-{frame} of {WORLD_DRAWS} draws or more, now {per_frame} a frame) at {elapsed:.1} s, frame {frame}"
                ),
                Did::Step(i) => {
                    let step = self.player.steps[i];
                    let Some(what) = taken.next() else { break };
                    let all = self.player.steps.len();
                    match what {
                        What::Mark(n) => tracing::info!(
                            "input script: step {} of {all} ({}) at {elapsed:.1} s, frame {frame}: mark {}",
                            i + 1,
                            step.when,
                            self.names[n]
                        ),
                        _ => tracing::info!(
                            "input script: step {} of {all} ({}) at {elapsed:.1} s, frame {frame}: {}",
                            i + 1,
                            step.when,
                            Shown(what)
                        ),
                    }
                    self.held.take(what, now);
                }
            }
        }
    }
}

/// A step's action for the log.
struct Shown(What);

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            What::Press(b, held) => write!(f, "press {} {} ms", button_name(b), held.as_millis()),
            What::Down(b) => write!(f, "down {}", button_name(b)),
            What::Up(b) => write!(f, "up {}", button_name(b)),
            What::Stick(s, x, y) => write!(f, "stick {} {x} {y}", side_name(s)),
            What::Trigger(s, v) => write!(f, "trigger {} {v}", side_name(s)),
            What::Mark(n) => write!(f, "mark #{n}"),
        }
    }
}

impl Source for Scripted {
    fn pad(&mut self, slot: usize) -> Option<PadState> {
        let host = self.host.pad(slot);
        if slot != 0 {
            return host;
        }
        self.advance();
        Some(self.held.over(host.unwrap_or_default()))
    }
    fn keys(&mut self) -> Vec<super::KeyState> {
        self.host.keys()
    }
    fn rumbler(&self) -> super::Rumbler {
        self.host.rumbler()
    }
}

/// When the process was created; the script's seconds count from it.
fn process_start() -> Instant {
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: our own process and four valid out pointers.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let now = Instant::now();
    // FILETIME: 100 ns units since 1601, 11,644,473,600 s before 1970.
    let created = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let created = Duration::from_nanos(created.saturating_mul(100));
    let since_1601 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + Duration::from_secs(11_644_473_600);
    let start = since_1601
        .checked_sub(created)
        .filter(|_| ok != 0 && created != Duration::ZERO)
        .and_then(|age| now.checked_sub(age));
    match start {
        Some(start) => start,
        None => {
            tracing::warn!("input script: no process start time; seconds count from now");
            now
        }
    }
}

/// The script's path: `LARP_SCRIPT_INPUT`, else `LARP_INPUT_SCRIPT`, and the
/// variable that named it; unset or empty: none.
fn script_path(
    get: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<(&'static str, std::path::PathBuf)> {
    ["LARP_SCRIPT_INPUT", "LARP_INPUT_SCRIPT"]
        .into_iter()
        .find_map(|name| get(name).filter(|p| !p.is_empty()).map(|p| (name, p.into())))
}

/// The host's input, with the script `LARP_SCRIPT_INPUT` names played on
/// slot 0; the host's alone when it is unset, unreadable or has a bad line.
pub(super) fn wrap(host: Box<dyn Source>) -> Box<dyn Source> {
    let Some((name, path)) = script_path(|n| std::env::var_os(n)) else {
        return host;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!(path = %path.display(), %e, "input script ({name}): not read, none is played");
            return host;
        }
    };
    match parse(&text) {
        Ok(Script { steps, names }) => {
            let started = process_start();
            tracing::info!(
                path = %path.display(),
                steps = steps.len(),
                process_age_s = format_args!("{:.1}", started.elapsed().as_secs_f64()),
                world_draws = WORLD_DRAWS,
                world_frames = WORLD_FRAMES,
                "input script ({name}): played on pad slot 0, which is connected from now on"
            );
            Box::new(Scripted {
                host,
                player: Player::new(steps, started),
                names,
                held: Held::default(),
            })
        }
        Err((line, e)) => {
            tracing::warn!(path = %path.display(), line, "input script ({name}): refused, none is played: {e}");
            host
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    fn step(when: When, what: What) -> Step {
        Step { when, what }
    }

    #[test]
    fn parses_every_form() {
        let text = "\
# a route
2.5s press A
f300 press start_is_no_button_but_this_line_is_skipped_below
";
        assert_eq!(parse(text), Err((3, "unknown button `start_is_no_button_but_this_line_is_skipped_below`".into())));
        let text = "\
2.5s press A          # comment
f300 press b 400
+1s down DOWN
ready+20s up down
world+0.5s stick l 0 1
+20s stick L 0 0
world+0s trigger r 0.25
0s mark still

";
        let script = parse(text).unwrap();
        assert_eq!(script.names, vec!["still".to_owned()]);
        assert_eq!(
            script.steps,
            vec![
                step(When::After(Anchor::Start, Duration::from_millis(2500)), What::Press(A, PRESS)),
                step(When::Frame(300), What::Press(B, Duration::from_millis(400))),
                step(When::After(Anchor::Before, S(1)), What::Down(DOWN)),
                step(When::After(Anchor::Ready, S(20)), What::Up(DOWN)),
                step(When::After(Anchor::World, Duration::from_millis(500)), What::Stick(0, 0.0, 1.0)),
                step(When::After(Anchor::Before, S(20)), What::Stick(0, 0.0, 0.0)),
                step(When::After(Anchor::World, S(0)), What::Trigger(1, 0.25)),
                step(When::After(Anchor::Start, S(0)), What::Mark(0)),
            ]
        );
    }

    #[test]
    fn refuses_bad_lines_with_their_number() {
        for (text, line) in [
            ("1s press A\nsoon press A\n", 2),
            ("1s press A 0\n", 1),
            ("1s stick l 0 2\n", 1),
            ("1s trigger r -0.5\n", 1),
            ("world+s press A\n", 1),
            ("later+1s press A\n", 1),
            ("+-1s press A\n", 1),
            ("1s mark\n", 1),
            ("1s mark a b\n", 1),
            ("fx press A\n", 1),
        ] {
            assert_eq!(parse(text).map_err(|e| e.0), Err(line), "{text:?}");
        }
    }

    #[test]
    fn when_shows_as_written() {
        for word in ["2.5s", "+1s", "ready+20s", "world+0.5s", "f300"] {
            assert_eq!(when(word).unwrap().to_string(), word);
        }
    }

    #[test]
    fn the_first_name_set_wins() {
        let both = |n: &str| Some(std::ffi::OsString::from(format!("{n}.txt")));
        assert_eq!(script_path(both).unwrap().0, "LARP_SCRIPT_INPUT");
        let old = |n: &str| (n == "LARP_INPUT_SCRIPT").then(|| std::ffi::OsString::from("a.txt"));
        assert_eq!(script_path(old).unwrap(), ("LARP_INPUT_SCRIPT", "a.txt".into()));
        let empty = |n: &str| (n == "LARP_SCRIPT_INPUT").then(std::ffi::OsString::new);
        assert_eq!(script_path(empty), None);
        assert_eq!(script_path(|_| None), None);
    }

    /// A run of the title: the clock, frames and draws, driven by a test.
    struct Run {
        t0: Instant,
        player: Player,
        frame: u64,
        drawn: u64,
        hold: Option<bool>,
        log: Vec<(f64, Did)>,
        taken: Vec<(f64, What)>,
    }

    impl Run {
        fn new(script: &str) -> Self {
            let t0 = Instant::now();
            Self {
                t0,
                player: Player::new(parse(script).unwrap().steps, t0),
                frame: 0,
                drawn: 0,
                hold: None,
                log: Vec::new(),
                taken: Vec::new(),
            }
        }

        /// Runs `seconds` at 60 frames a second of `draws` each, polled
        /// every 8 ms.
        fn play(&mut self, from: f64, seconds: f64, draws: u64) {
            let polls = (seconds * 125.0).round() as u64;
            for p in 1..=polls {
                let t = from + p as f64 * 0.008;
                let frame = (t * 60.0) as u64;
                if frame > self.frame {
                    self.drawn += (frame - self.frame) * draws;
                    self.frame = frame;
                }
                let now = self.t0 + Duration::from_secs_f64(t);
                let (did, taken) = self.player.advance(Seen { now, frame: self.frame, drawn: self.drawn, hold: self.hold });
                self.log.extend(did.into_iter().map(|d| (t, d)));
                self.taken.extend(taken.into_iter().map(|w| (t, w)));
            }
        }

        fn at(&self, what: What) -> f64 {
            self.taken.iter().find(|(_, w)| *w == what).map(|(t, _)| *t).expect("taken")
        }
    }

    #[test]
    fn steps_happen_at_their_moment_in_order() {
        let mut run = Run::new("1s press A\n0.5s press B\n+2s press X\nf240 press Y\n");
        run.play(0.0, 6.0, 10);
        // A at 1 s; B was due earlier but waits for A (same poll); X 2 s
        // after A's moment; Y at frame 240 (4 s).
        assert!((run.at(What::Press(A, PRESS)) - 1.0).abs() < 0.009);
        assert_eq!(run.at(What::Press(B, PRESS)), run.at(What::Press(A, PRESS)));
        assert!((run.at(What::Press(X, PRESS)) - 3.0).abs() < 0.009);
        assert!((run.at(What::Press(Y, PRESS)) - 4.0).abs() < 0.02);
        assert_eq!(run.taken.len(), 4);
        let steps: Vec<usize> = run.log.iter().filter_map(|(_, d)| if let Did::Step(i) = d { Some(*i) } else { None }).collect();
        assert_eq!(steps, vec![0, 1, 2, 3]);
    }

    #[test]
    fn relative_steps_do_not_drift_by_the_poll() {
        let script: String = (0..100).map(|_| "+0.101s press A 10\n").collect();
        let mut run = Run::new(&script);
        run.play(0.0, 11.0, 10);
        assert_eq!(run.taken.len(), 100);
        // The 100th is due at 10.1 s; polls are 8 ms apart.
        let last = run.taken.last().unwrap().0;
        assert!((10.1..10.1 + 0.009).contains(&last), "{last}");
    }

    #[test]
    fn ready_waits_for_the_hold_to_end() {
        let mut run = Run::new("ready+2s press A\n");
        run.play(0.0, 5.0, 10);
        assert!(run.taken.is_empty(), "no hold yet, not 30 s: not ready");
        run.hold = Some(true);
        run.play(5.0, 20.0, 10);
        assert!(run.taken.is_empty(), "held");
        run.hold = Some(false);
        run.play(25.0, 5.0, 10);
        let ready = run.log.iter().find_map(|(t, d)| matches!(d, Did::Ready { without_hold: false }).then_some(*t)).unwrap();
        assert!((ready - 25.008).abs() < 0.001);
        assert!((run.at(What::Press(A, PRESS)) - (ready + 2.0)).abs() < 0.009);
    }

    #[test]
    fn ready_comes_without_a_hold_after_30_s() {
        let mut run = Run::new("ready+1s press A\n");
        run.play(0.0, 32.0, 10);
        assert!(run.log.iter().any(|(t, d)| *d == Did::Ready { without_hold: true } && (*t - 30.0).abs() < 0.009));
        assert!((run.at(What::Press(A, PRESS)) - 31.0).abs() < 0.009);
    }

    #[test]
    fn ready_before_the_step_above_counts_from_that_step() {
        let mut run = Run::new("10s press A\nready+1s press B\n");
        run.hold = Some(false);
        run.play(0.0, 12.0, 10);
        assert!((run.at(What::Press(B, PRESS)) - 11.0).abs() < 0.009);
    }

    #[test]
    fn world_comes_after_a_load() {
        // The title's menu (11 draws), a press, loading (50), the city (3,000).
        let mut run = Run::new("5s press A\nworld+2s stick l 0 1\n+20s stick l 0 0\n");
        run.play(0.0, 8.0, 11);
        run.play(8.0, 10.0, 50);
        assert_eq!(run.taken.len(), 1, "menu and loading are no world");
        assert!(!run.log.iter().any(|(_, d)| matches!(d, Did::World { .. })));
        run.play(18.0, 30.0, 3000);
        let world = run.log.iter().find_map(|(t, d)| matches!(d, Did::World { .. }).then_some(*t)).unwrap();
        // 60 frames after the run began at 18 s.
        assert!((world - 19.0).abs() < 0.03, "{world}");
        let moved = run.at(What::Stick(0, 0.0, 1.0));
        assert!((moved - (world + 2.0)).abs() < 0.009);
        assert!((run.at(What::Stick(0, 0.0, 0.0)) - (moved + 20.0)).abs() < 0.009);
    }

    #[test]
    fn a_world_going_at_the_step_above_counts_from_that_step() {
        // The world shows at 1 s; a late press at 10 s; world+2s is 12 s.
        let mut run = Run::new("10s press A\nworld+2s press B\n");
        run.play(0.0, 15.0, 3000);
        assert!((run.at(What::Press(B, PRESS)) - 12.0).abs() < 0.009);
    }

    #[test]
    fn a_world_gone_before_the_step_above_does_not_count() {
        // A world from 0 to 3 s, loading from 3 s, the press at 5 s, the
        // next world from 8 s (found at 9 s).
        let mut run = Run::new("5s press A\nworld+1s press B\n");
        run.play(0.0, 3.0, 3000);
        run.play(3.0, 5.0, 50);
        assert!(run.taken.len() == 1);
        run.play(8.0, 5.0, 3000);
        assert!((run.at(What::Press(B, PRESS)) - 10.0).abs() < 0.03);
    }

    #[test]
    fn a_world_found_is_kept_when_the_draws_drop_before_the_step() {
        let mut run = Run::new("world+5s press A\n");
        run.play(0.0, 2.0, 3000);
        run.play(2.0, 10.0, 100);
        assert!((run.at(What::Press(A, PRESS)) - 6.0).abs() < 0.03);
    }

    #[test]
    fn world_counts_draws_per_frame_between_polls() {
        let mut w = World::default();
        assert_eq!(w.see(0, 0), None);
        // Two frames of 1,500 between polls: busy.
        assert_eq!(w.see(2, 3000), None);
        // No new frame: nothing changes.
        assert_eq!(w.see(2, 3000), None);
        assert_eq!(w.see(62, 3000 + 60 * 1500), Some((0, 1500)));
        // Told once per run.
        assert_eq!(w.see(63, 3000 + 61 * 1500), None);
        // A quiet frame ends the run; the next run is told again.
        assert_eq!(w.see(64, 3000 + 61 * 1500 + 10), None);
        assert_eq!(w.see(124, 3000 + 61 * 1500 + 10 + 60 * 999), None);
        assert_eq!(w.see(125, 3000 + 61 * 1500 + 10 + 60 * 999 + 1000), None);
        assert_eq!(w.see(185, 3000 + 61 * 1500 + 10 + 60 * 999 + 1000 + 60 * 1000), Some((124, 1000)));
    }

    #[test]
    fn held_presses_release_and_sticks_hand_back() {
        let t = Instant::now();
        let mut held = Held::default();
        held.take(What::Press(A, Duration::from_millis(100)), t);
        held.take(What::Down(B), t);
        held.take(What::Stick(0, 0.0, 1.0), t);
        held.take(What::Trigger(1, 0.5), t);
        let host = PadState { buttons: X, left_x: 0.3, left_y: -0.3, right_x: 0.7, ..PadState::default() };
        let pad = held.over(host);
        assert_eq!(pad.buttons, A | B | X);
        assert_eq!((pad.left_x, pad.left_y, pad.right_x), (0.0, 1.0, 0.7));
        assert_eq!(pad.right_trigger, 0.5);
        held.release(t + Duration::from_millis(99));
        assert_eq!(held.buttons, A | B);
        held.release(t + Duration::from_millis(100));
        assert_eq!(held.buttons, B);
        held.take(What::Up(B), t);
        held.take(What::Stick(0, 0.0, 0.0), t);
        held.take(What::Trigger(1, 0.0), t);
        held.take(What::Mark(0), t);
        assert_eq!(held.over(host), host);
    }

    /// Upstream #991: PowerShell 5's `-Encoding UTF8` and Notepad's "UTF-8
    /// with BOM" start the file with a byte order mark; the first step is
    /// still read, and a bad line is still named by its number.
    #[test]
    fn a_byte_order_mark_does_not_refuse_the_script() {
        let script = parse("\u{FEFF}1s press X\r\nf10 down X\r\n").expect("the script is read");
        assert_eq!(
            script.steps,
            vec![step(When::After(Anchor::Start, S(1)), What::Press(X, PRESS)), step(When::Frame(10), What::Down(X))]
        );
        assert_eq!(parse("\u{FEFF}1s press X\nnope\n").unwrap_err().0, 2);
    }

    /// Upstream #748: `down` holds the button until an `up`, so the release a
    /// `press` of the same button left pending must not let it go; a second
    /// press holds it for its own time from when it is made.
    #[test]
    fn a_held_button_outlasts_an_earlier_press_of_it() {
        let t = Instant::now();
        let mut held = Held::default();
        held.take(What::Press(A, Duration::from_millis(1)), t);
        held.take(What::Down(A), t);
        held.release(t + Duration::from_millis(20));
        assert_eq!(held.buttons & A, A);

        let mut held = Held::default();
        held.take(What::Press(B, Duration::from_millis(1)), t);
        held.take(What::Press(B, Duration::from_millis(10_000)), t);
        held.release(t + Duration::from_millis(20));
        assert_eq!(held.buttons & B, B);
        held.release(t + Duration::from_millis(10_000));
        assert_eq!(held.buttons & B, 0);

        // An `up` drops the press's pending release too.
        let mut held = Held::default();
        held.take(What::Press(X, Duration::from_millis(100)), t);
        held.take(What::Up(X), t);
        assert!(held.releases.is_empty());
    }
}
