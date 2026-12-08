# Building Warp from source

Developer notes for Warp, a fork of [larp](https://github.com/larpcity/larp)
(GPL-3.0-or-later). Players do not need this page: see the
[README](../README.md) and the package's
[README.txt](../tools/release/pkg/README.txt).

The program keeps larp's names: the executable is `larp.exe`, the switches
are `LARP_*`, the crates are `larp-*`, and the options file is
`larp-options.ini`. Only the name people see is Warp.

## Switches (Linux, Proton)

Our commits on top of upstream larp are behind environment switches. This
list was first written against upstream's `v1.2.0`, our first base; where it
says `v1.2.0`, read "upstream larp without our commits". Unset, the switches
behave as upstream does, except for the defaults listed after them.

Opt-in switches:

- `LARP_NATIVE_1440P=1`: 2560x1440 output for the Series X image (only on the
  retail build it checks by hash; off when `LARP_RESOLUTION` is set).
- `LARP_LOAD_DLLS` / `LARP_MODS_DIR`: load mod DLLs before the title's main
  thread starts (`LARP_MODS_TITLE_PATH` changes the title path they are told).
- `LARP_MOUSE=1` (the default on Windows): keyboard and mouse through Raw
  Input (then `LARP_CONTROLS` as in `v1.2.0`), with `controls.ini` in the
  data dir (`LARP_CONTROLS_INI` names another file).
- `LARP_VIEW_IMAGES_REUSE=1`: reuse view images of the same size.
- `LARP_FAST_TLS=1`: thread locals under the layer's own TLS keys.
- `LARP_PERF1_FEED_GRAPHICS=1`, `LARP_PERF1_SUBMIT=1`: copies of small
  submissions on the graphics queue, and hashed range grouping.
- `LARP_PERF2_RECORD=1`: a table entry a list's build finds anew has its
  record read once, not three times. Unit-tested only; not yet tried in game.
- `LARP_PERF2_NODIV=1`: a view heap's descriptor index by a shift, not a
  64-bit division. Unit-tested only; not yet tried in game.
- `LARP_PERF2_INPUTS=1`: the vertex buffers' recording visits only the slots
  the pipeline reads, not all 32. Unit-tested only; not yet tried in game.
- `LARP_PERF3_MERGE=1` (or `all`): held parts whose memory waits are already
  met go to the card with the part before them as one host submission (`1`
  does not merge into a part that ends at a write a value wait names; `all`
  does). Unit-tested only; not yet tried in game.
- `LARP_PERF3_BUFFERS3=1`: three swap-chain back buffers, not two
  (Streamline's own count still wins). Not yet tried in game.
- `LARP_PIPELINE_LOG=1`, `LARP_VOICE_LOG=1`: logs of pipelines made after
  start-up, and of voice streams.
- `LARP_CORPUS_WAVE=32`: offline shader corpus A/B as for a 32-lane host.

Defaults that differ from `v1.2.0`, and new switches that are on (`0` turns
each of those off):

- Under Wine, keyboard and mouse are off unless `LARP_MOUSE=1`, and DualSense
  HID is off unless `LARP_DUALSENSE` is set; on Windows both are on, as in
  `v1.2.0`.
- The water mosaic fix and its wave64 retry are on, as in `v1.2.0`
  (`LARP_WATER_FIX=0` gives the shader translation as before them). Shader
  translations kept on disk by an older build that had it off are made
  again once.
- `LARP_PC_GAMMA`: encode for a PC monitor (gamma 2.2, or the number given,
  1.6 to 3.2) while the in-game gamma is at its default. F10 Gamma still
  wins.
- `LARP_SWAP_AT_WINDOW`: the swap chain is made at the window's size.
- `LARP_JOBPOOL_SCALE` (default 4; `0` or `1`: the title's own size): a
  larger pool for the title's frame job graph (38.5 KB per context).
- `LARP_VEH_FREELIST_GUARD`, `LARP_VEH_REALLOC_FREE`: guards for the title's
  vehicle buffer pool lists, behind the pool's lock (`LARP_VEH_LOCK`).
- `LARP_PIPELINE_WAIT_MS=<n>` (8 by default under Wine; off on Windows
  unless set): wait at most n ms per frame for graphics pipelines (pop-in
  instead of a stall); one-time passes are never skipped
  (`LARP_PIPELINE_WAIT_MAX_PENDING`, `LARP_PIPELINE_WAIT_HOLD_FRAMES`). It
  replaces `v1.2.0`'s budgeted wait of the same name.
- `LARP_PREWARM_ALL` (on by default under Wine/Proton with an NVIDIA GPU;
  `1` turns it on with another GPU; ignored on Windows): create the listed
  large pipelines at start-up so the driver caches them
  (`LARP_PREWARM_MIN_KB`, default 128; `LARP_PREWARM_NV_LIMIT_MB`, default
  3900).
- The alias pool's host copies share memory when the card budget (the
  system's, or `--card-budget` where lower) is under 10 GiB, as before; the
  start line now says which and why (`LARP_ALIAS_SHARE=1`/`0` still decides
  it for the run).
- Without a `shader-replace` folder (beside `larp.exe`, or the build's
  `target\shader-replace`) `larp run` no longer stops: every program runs as
  translated, and a warning says what is missing (the ray traced shadows,
  indirect-light and reflection traces, particle collision, projected
  decals, the underwater tile classifiers). A folder that
  `LARP_SHADER_REPLACE` names must still be readable.
- `LARP_DLSS_MASK` (default `tc`; `1` or `reactive` hands the reactive mask
  instead, `0` none): under DLSS, the title's transparency-and-composition
  mask is handed to DLSS as its bias-current-colour mask.
- `LARP_DLSS_SANITIZE`: DLSS colour input clamped as FidelityFX clamps it;
  `LARP_NIS_HDR_GAIN` (default 4) bounds NIS in HDR.
- `LARP_XMA_TABLES`: XMA samples to 16 bits without a C library call.
- `LARP_KEEP_DRAWN_MAX` / `LARP_KEEP_DRAWN_MB`: under Wine, the drawn-pipeline
  residency is capped at 4000 pipelines and 768 MB of blobs.
- Logs: a memory line every 30 s (`LARP_MEM_LOG`, with a walk of the memory
  map: `LARP_MEM_WALK`), a line per frame longer than 100 ms
  (`LARP_HITCH_LOG_MS`), the job pool (`LARP_JOBPOOL_LOG`), submission,
  draw (`perf2`) and queue (`perf3`) counters every 5 s
  (`LARP_PERF1_COUNTERS`), and every thread's stack at 3 s and 25 s of a
  stall (`LARP_STALL_DUMP_S`, `LARP_STALL_DUMP2_S`, `LARP_STALL_DUMP_GAP_S`,
  `LARP_STALL_DUMP_MAX`).

`larp-options.ini` (beside `bin\`, beside `larp.exe`, in the working folder,
or where `LARP_OPTIONS_INI` points) holds the few options a release package
ships: `preset` (`auto` picks `16gb`, `12gb` or `8gb` by the adapter's memory,
or `deck` with `SteamDeck=1`; only `12gb` is tested, `deck` is not), `resolution`,
`frame_rate`, `input` (`auto`: keyboard + mouse and pads, the default on a
desktop; `pad`: pads only, the default on a Steam Deck; `kbm`) and `display`. Each preset row gives a console, card and stream
budgets, an upscaler mode and a frame cap. The environment, the command line
and the F10 menu go first; the title's options it gives can still be changed
in F10. `larp options --print` says what a run would choose on this host
(`LARP_FAKE_VRAM_MB` stands in for the adapter's memory there only).

The launcher in `linux/` is upstream's (tag `v1.2.3-linux.1`) with our
release changes: `setup.sh` fetches DLSS (NVIDIA), FSR (other GPUs) and
`SDL3.dll` from their vendors and checks each against a pinned SHA-256
(`--with-shader-replace` also fetches upstream's own replacement shaders; off
by default); `run.sh` sets no frame cap, upscaler or Reflex itself (the
options file and F10 do), sets the NVIDIA cache and nvapi switches, reads
`wayland` from `larp-options.ini`, skips the intro (`--intro` keeps it),
saves the game path, warns on a Proton older than GE-Proton 11-16, and starts
through Proton's own script when `umu-run` is missing. `--print-env` shows
what a start would use. Tests: `linux/tests/*.sh`.

It can be cross-built on Linux for `x86_64-pc-windows-gnu` with mingw-w64
(`cargo build --release -p larp --target x86_64-pc-windows-gnu`, with `DXC`
pointing at a `dxc` build). Link libstdc++ and libgcc statically, or put the
MinGW runtime DLLs beside `larp.exe`. The release profile uses fat LTO with
one codegen unit (as Darner builds) where `v1.2.0` used thin LTO, so a release
build takes longer.

## Windows users

This line is made and tested for Proton and Wine on Linux; nobody has run it
on Windows yet. On Windows, keyboard and mouse and the PlayStation pads' HID
mode are on by default, as in `v1.2.0` (under Wine they stay off unless
`LARP_MOUSE=1` and `LARP_DUALSENSE` are set). Prefer an MSVC build of this
branch (`cargo build --release -p larp` on Windows, with the Windows SDK's
`dxc`) and keep upstream's `D3D12\` folder beside `larp.exe`. The MinGW-built
`larp.exe` made for Proton cannot use the Agility SDK in `D3D12\`: it runs on
Windows' own Direct3D 12, which must support enhanced barriers, so use
Windows 11 with a current driver (Windows 10 is not expected to work), and it
behaves like upstream's `LARP_AGILITY=0`. Switches meant for Linux:
`LARP_PREWARM_ALL` (ignored on Windows), `LARP_FAST_TLS` (leave it off with an
MSVC build), and `LARP_KEEP_DRAWN_MAX` / `LARP_KEEP_DRAWN_MB` (their default
caps apply only under Wine; on Windows there is no cap unless you set one).
`LARP_PERF1_FEED_GRAPHICS` has not run on any native driver. The extra log
lines can be turned off with `LARP_PERF1_COUNTERS=0`, `LARP_MEM_LOG=0` and
`LARP_JOBPOOL_LOG=0`; under Windows the memory line's labels assume Wine.

Licensed under **GPL-3.0-or-later**, as larp and VIctory are. See
[LICENSE](LICENSE).

## Release packages

`tools/release/package.sh` builds both release zips (`warp-<version>-linux.zip`
and `warp-<version>-windows-experimental.zip`) from a release `larp.exe`
built from a commit, takes the package's text files from that commit with
`git show`, strips the exe's debug sections, and runs
`tools/release/audit.py` over each folder and zip (allowlisted files only,
no private strings, pinned downloads, reproducible zips). It refuses on any
problem the audit reports. `tools/release/tests/packages.sh` tests it offline
with a fake exe. Run `tools/release/package.sh --help` for its options.
