# Warp

Warp lets you play an Xbox Series title, from files you supply, on a Linux
PC, through Proton. It is a fork of
[larp](https://github.com/larpcity/larp) by larpcity and its contributors,
with fixes and settings that we tested on Linux. Like larp, Warp is free
software under the GPL, version 3 or later.

**This repository contains no game files.** You need your own, legally owned
copy of the game. Warp is not affiliated with or endorsed by the game's
developer or publisher.

## What's different from larpcity/larp

Each line says what you notice, whether it is on by default, and how to turn
it off. Switches are environment variables; `~/.config/larp/linux.env`
takes them too (see `linux/config.example.env`).

- **A Linux launcher and setup.** Run `./linux/setup.sh` once, then
  `./play.sh`. The setup downloads DLSS, FSR and SDL3 from their makers and
  checks every file against a fixed SHA-256 hash, so the zip itself carries
  no other project's files.
- **Less texture stutter in long sessions.** When video memory is tight,
  Warp no longer throws away all its kept textures every frame. On by
  default. Off: `LARP_TRIM_V2=0` (the second part) and `LARP_TRIM_CAP=0`
  (the first part).
- **Fewer freezes around vehicles.** Guards against a game bug in its
  vehicle memory pool that could freeze the game until it closed. On by
  default. Off: `LARP_VEH_LOCK=0` and `LARP_VEH_FREELIST_GUARD=0`.
- **A cleaner DLSS picture.** DLSS gets the game's transparency mask, which
  can reduce smearing on glass, particles and glossy floors, and broken
  over-bright pixels are clamped before DLSS sees them (fewer bright
  outlines on leaves and the shore). On when DLSS is used. Off:
  `LARP_DLSS_MASK=0` and `LARP_DLSS_SANITIZE=0`.
- **Fewer shader stutters.** With an NVIDIA card under Proton, Warp has the
  driver build the game's large shaders at the start (shader prewarm), so
  later starts find them ready; the second start holds once while it does
  this. When a shader is still not ready, the game waits at most 8 ms per
  frame and skips that object for a moment (pop-in) instead of freezing.
  On under Proton. Off: `LARP_PREWARM_ALL=0` and `LARP_PIPELINE_WAIT_MS=0`.
- **Memory presets and an options file.** `larp-options.ini` picks the
  console mode, memory budgets, resolution and frame cap from your card's
  video memory (presets `16gb`, `12gb`, `8gb`; only `12gb` is tested).
  `larp.exe options --print` shows what it would pick. Your F10 choices
  still win. Off: set your own values in the file, or delete its lines.
- **Gamma for PC monitors.** The picture is made for a PC monitor (gamma
  2.2), not a TV, while the in-game gamma is at its default. On by default.
  Off: `LARP_PC_GAMMA=0`.
- **The picture is scaled once, to your window.** On by default. Off:
  `LARP_SWAP_AT_WINDOW=0`.
- **More room for the game's frame jobs.** A larger job pool (one crash was
  seen without it). On by default. Off: `LARP_JOBPOOL_SCALE=1`.
- **Starts without upstream's replacement shaders.** Those shaders are made
  from the game's own, so the zip does not carry them. Without them the game
  runs, but ray traced shadows and reflections are missing; the setup can
  download them from upstream's release (`./linux/setup.sh
  --with-shader-replace`). Upstream reports that these shaders can make the
  rare "device lost" hang more likely on NVIDIA cards
  ([larp PR #3813](https://github.com/larpcity/larp/pull/3813)): if you see
  it, leave them off.
- **More detail in the log for bug reports.** A memory line every 30 s, a
  line for each frame longer than 100 ms, and thread stacks when the game
  stalls. On by default. Off: `LARP_MEM_LOG=0` and `LARP_HITCH_LOG_MS=0`
  (the stall stacks' switches are in [docs/BUILDING.md](docs/BUILDING.md)).
- **An experimental Windows zip.** The same `larp.exe` with a Windows setup
  and start script. Nobody has tested it on Windows.
- **Upstream's fixes for AMD cards, switched on for AMD cards only.** From
  upstream's AMD test builds: BVH builder fences, first-lane heap indices in
  pixel shaders, size-query heap indices kept apart (amdxc64 crashes),
  killed pixels leaving at the kill, coherent views, loop-exit and join-edge
  forms (register pressure), and pipelines that survive the driver's
  compiler crashes. Most are on by default on Windows only; under Proton
  (RADV) the translation stays as before. AMD Anti-Lag 2 is in the F10 menu
  (off by default; shown on AMD cards only). Handhelds and APUs with
  unified memory are detected and get fewer pipeline and DirectStorage
  workers and smaller copy feeds (`LARP_UMA`, `LARP_UMA_SINGLE_COPY`
  override). Opt-in switches for AMD testers: `LARP_FSR_VERSION`,
  `LARP_FSR_FG_VERSION`, `LARP_HOST_MAX_WAVE`, `LARP_EVEN_PACING`. NVIDIA
  cards run as before. We have not tested any of this on AMD hardware. Not
  carried: upstream's WaveSize(32) on four replacement shaders (the zip has
  no replacement shaders).

## Who it's for

- **Tested:** Linux with an NVIDIA card and GE-Proton, on the system below.
  Other NVIDIA cards with enough video memory should work.
- **Untested, may not run:** AMD cards and the Steam Deck. Nobody here has
  tried them. The Steam Deck is likely too weak for this game, even if it
  starts. Reports are welcome.
- **Experimental and untested:** Windows. For a Windows build that people
  test on Windows, use [upstream larp's releases](https://github.com/larpcity/larp/releases).

Warp carries upstream's fixes for AMD cards (see the list above), switched
on for AMD cards only. We have not tested them on AMD hardware, so AMD cards
stay untested.

Tested on:

- CPU: AMD Ryzen 5 7600X (6 cores / 12 threads)
- GPU: NVIDIA GeForce RTX 5070 12 GB (driver 620.70.06)
- RAM: 32 GB DDR5
- Proton: GE-Proton11-17

## Install and play

1. Download `warp-<version>-linux.zip` from this repository's
   [Releases](../../releases) page and extract it.
2. In a terminal in that folder, run the setup once: `./linux/setup.sh`.
3. Start the game and give it the folder of your own copy of the game (the
   one with `game_scarlett_master.exe`):
   `./play.sh ~/Games/YourGame`. Warp remembers the folder, so
   later you start with `./play.sh` only. You can also add `play.sh` to
   Steam as a non-Steam game.

The first start translates and compiles the game's shaders and takes much
longer than later starts. In the game, **F10** opens the Warp menu and **F9**
shows the performance panel. The package's
[README.txt](tools/release/pkg/README.txt) has the details: what you need,
the options, and where Warp keeps its files. Warp keeps larp's folder names
(`~/.local/share/larp`, `~/.cache/larp`), so larp saves and caches stay
usable.

## Known problems

1. In rare cases, the graphics card stops with a "device lost" error (the
   log says "device removal"): the game freezes or goes black, then closes.
   Starting it again works. Please report it with the log (see below).
2. After a long session, textures can stutter. This version reduces the
   problem more, but it is not yet proven over very long sessions.
   Restarting the game clears it.
3. The first start on a new Proton version rebuilds the pipeline cache,
   once per Proton version: in our test about 7.5 GB more disk and a longer
   hold at start-up.
4. If the game does not start, read `~/.local/share/larp/play.log`.

The Windows zip has its own list in its `README-WINDOWS.txt` (it likely needs
Windows 11).

## Reporting bugs

Open an issue in this repository's [Issues](../../issues) (not upstream's:
upstream did not make Warp). Please include:

- the log file: `~/.local/share/larp/play.log` (on Windows, the zip that
  `bin\larp.exe zip-logs` makes);
- your graphics card and its driver version;
- your Linux distribution (or Steam Deck, or Windows version);
- your Proton version;
- what you did and what happened.

## Credits and licence

- **[larp](https://github.com/larpcity/larp)** by larpcity (formerly
  gamingwithhomie/larp) and its many contributors (GPL-3.0-or-later): the
  project Warp is a fork of. Its own README is kept unchanged in
  [README-upstream.md](README-upstream.md).
- **CNF**: the original `larp` (`1c2a608`, GPL-3.0-or-later).
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors (GPL-3.0-or-later): the base of larp.
- **[VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)** by
  trustno1-coder (GPL-3.0-or-later): the native 1440p output
  (`LARP_NATIVE_1440P`) is ported from it.
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)** by DexNom
  (GPL-3.0-or-later): the 1440p output came to VIctory-NVIDIA from this fork.
- **Darner** (GPL-3.0-or-later): the water mosaic fix, which upstream larp
  ported (Warp only adds a switch to turn it off: `LARP_WATER_FIX=0`).
- **[XCL](https://github.com/ivall/xcl)** by ivall and its contributors
  (GPL-2.0-only), used as a behavioural reference.
- Linux launcher: upstream larp's (tag `v1.2.3-linux.1`), with our changes.

Each commit says what it changes and, where it ports code, where that code
came from. Warp is licensed under **GPL-3.0-or-later**, as larp and VIctory
are; every upstream copyright and licence notice is kept. See
[LICENSE](LICENSE).

## Building from source

See [docs/BUILDING.md](docs/BUILDING.md) for every switch, the options file,
the launcher, cross-building `larp.exe` on Linux, and the release packages.
