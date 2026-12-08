# larp-linux

A fork of [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)
(tag `v1.2.0`) with fixes and diagnostics for running `larp.exe` under Proton
or Wine on Linux. larp is itself a modified version of
[VIctory](https://github.com/Marvisak/VIctory), a compatibility layer that runs
an Xbox Series title natively on Windows from files the user supplies.

**This repository contains no game files, code or assets.** You need a legally
owned copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher.

## Credits

- **CNF**: the original `larp` (`1c2a608`, GPL-3.0-or-later).
- **[gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)** and its
  many contributors (GPL-3.0-or-later): the fork this repository is based on.
  Everything up to its tag `v1.2.0` is theirs; its own README follows below,
  unchanged.
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors (GPL-3.0-or-later): the base of larp.
- **[VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)** by
  trustno1-coder (GPL-3.0-or-later): the native 1440p output
  (`LARP_NATIVE_1440P`) is ported from it.
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)** by DexNom
  (GPL-3.0-or-later): the 1440p output came to VIctory-NVIDIA from this fork.
- **Darner** (GPL-3.0-or-later): the water mosaic fix (`LARP_WATER_FIX`, on
  by default), and several of the fork's own features (see its credits
  below).
- **[XCL](https://github.com/ivall/xcl)** by ivall and its contributors
  (GPL-2.0-only), used as a behavioural reference.

Each commit on top of `v1.2.0` says what it changes and, where it ports or
re-applies code, where that code came from.

## Linux (Proton)

Our commits on top of `v1.2.0` are behind environment switches. Unset, they
behave as `v1.2.0`, except for the defaults listed after the switches.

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
or `deck` with `SteamDeck=1`; only `12gb` is tested), `resolution`,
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

### Windows users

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

---

# larp (Community Enhanced Fork)

[![CI](https://github.com/gamingwithhomie/larp/actions/workflows/ci.yml/badge.svg)](https://github.com/gamingwithhomie/larp/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/gamingwithhomie/larp?label=latest%20stable)](https://github.com/gamingwithhomie/larp/releases/latest)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)

A modified version of [VIctory](https://github.com/Marvisak/VIctory), a
compatibility layer that runs an Xbox Series title natively on Windows from
files the user supplies.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher.

> **Questions, Saves & Setup Help:** Use **[GitHub Discussions (Q&A)](https://github.com/gamingwithhomie/larp/discussions)** or join **[Fluxer](https://fluxer.gg/AIsq2bg7)** (keep **GitHub Issues** for bug reports with `zip-logs`).
>
> **Want to Help Review or Contribute?** Read **[CONTRIBUTING.md](CONTRIBUTING.md)** and check the **[Maintainer & Triage Call (#909)](https://github.com/gamingwithhomie/larp/discussions/909)**.
>
> **Radicle P2P Mirror (backup if GitHub is unavailable):** **`rad:z2nvNqdyYH5xcH1zYiBKDdUS7C2cn`** — browse on **[app.radicle.xyz](https://app.radicle.xyz/nodes/iris.radicle.xyz/rad:z2nvNqdyYH5xcH1zYiBKDdUS7C2cn)** or clone directly via `rad clone rad:z2nvNqdyYH5xcH1zYiBKDdUS7C2cn` / `git clone https://iris.radicle.xyz/z2nvNqdyYH5xcH1zYiBKDdUS7C2cn.git`.

---

## Documentation Hub

| Guide | What It Covers |
|---|---|
| **[Releases — Which One Do I Download?](docs/releases.md)** | Stable vs AMD channels, FULL vs UPDATE zips, updating without recompiling shaders, verifying SHA-256 |
| **[Setup, Quick Start & Save Migration](docs/setup-and-quickstart.md)** | Required `Larp\` folder structure, `nv-profile`, VRAM presets (`series-s` vs `series-x`), laptop iGPU fix, save transfers, AmericasLauncher |
| **[Troubleshooting, Exit Codes & Crash Offsets](docs/troubleshooting-and-crashes.md)** | Instant fixes for `-2005270523`, `-1073741819` (AMD), `-1073740791` (`WaterTarget`), `-2147483645` (`+0x3e42541`, `+0x247af2d`, etc.) |
| **[Controls, Mouse & Keyboard, DualSense & Mods](docs/controls-and-input.md)** | Raw Input mouse capture, default PC action-game keys, custom [`controls.example.ini`](docs/controls.example.ini), native DualSense USB/BT, `mods\` loader |
| **[Community FAQ (Q&A)](docs/faq.md)** | Why RAM/FPS is better (UMA), Ray Tracing & resolution defaults, 5–10 min 8 GB crash fix, Profile Inspector `victory.exe` mistake, building from source |
| **[CLI & Environment Variables Reference](docs/environment-variables.md)** | Every `larp.exe` command and `LARP_*` environment switch |

---

## Original Stock Source vs. Enhanced Fork

Both the **untouched original `larp` release (`1c2a608`)** and our **Community Enhanced Fork** are preserved in this repository:

| Version | Branch / Release | Direct Source ZIP |
|---|---|---|
| **Enhanced Fork (Recommended)** | [`main`](https://github.com/gamingwithhomie/larp/tree/main) / [**Latest Release**](https://github.com/gamingwithhomie/larp/releases/latest) | [Download Enhanced Source (.zip)](https://github.com/gamingwithhomie/larp/archive/refs/heads/main.zip) |
| **Original Stock `larp` (`1c2a608`)** | [`stock-original`](https://github.com/gamingwithhomie/larp/tree/stock-original) branch / `v1c2a608-stock-original` git tag (archive — not on the Releases page) | [Download Stock Source (.zip)](https://github.com/gamingwithhomie/larp/archive/refs/tags/v1c2a608-stock-original.zip) |

---

## 5-Step Quick Start

> **Easiest:** Download the **FULL** zip from [**Releases**](https://github.com/gamingwithhomie/larp/releases/latest) (e.g. `larp-v1.1.11-windows-nvidia-FULL.zip`, or `-linux-proton-FULL.zip`; AMD Radeon users use the latest **`-amd`** pre-release such as `v1.1.11-amd`) — it is the complete ready-to-run `Larp\` folder (`configure.cmd`, `series-s.cmd`, `series-x.cmd`, `bin\larp.exe`, `bin\dlss\`, `bin\fsr\`, `bin\D3D12\`, `bin\shader-replace\`). No separate base/CNF package needed. Extract it, run `configure.cmd` once (point it at your own game folder), then `series-x.cmd` / `series-s.cmd`. The smaller **UPDATE** zip (`~15.7 MB`) is only for people who already have a working `Larp\` folder (it replaces `bin\larp.exe` and keeps saves, settings, and shader cache intact).

1. **Extract the FULL release zip** (or, if updating, extract the UPDATE zip over your existing `Larp\` folder).
2. **Run `configure.cmd`** and select your unpacked game folder (containing `game_scarlett_master.exe` and `.rpf` files).
3. **NVIDIA GPUs — Set Shader Heap once.** In File Explorer, Shift-right-click the extracted folder containing `configure.cmd` and select **Copy as path**. Open **Windows PowerShell as Administrator**, type `cd -LiteralPath ` (including the space), paste the quoted folder path, and press Enter. From that folder run:
   ```powershell
   .\bin\larp.exe nv-profile --mb 2048
   ```
   Use `--mb 1024` for 8–10 GB VRAM cards. Run `.\bin\larp.exe nv-profile` from the same folder to check the setting.
4. **Laptops / CPUs with Integrated Graphics:** Go to **Windows Settings > System > Display > Graphics**, add `Larp\bin\larp.exe`, and set it to **High Performance** (your dedicated GPU).
5. **Launch via `series-s.cmd`** (recommended for 8–12 GB VRAM) or **`series-x.cmd`** (16 GB+ VRAM). **Wait for the shader compilation counter at the top of the window to reach 100%** — keyboard, mouse, and controller input are intentionally held until compilation finishes!

---

## Fast Self-Diagnosis (Most Common Issues)

*(Full details and register/offset tables in **[docs/troubleshooting-and-crashes.md](docs/troubleshooting-and-crashes.md)**.)*

| Symptom / Error | Cause & Fix |
|---|---|
| **`exit -2005270523`** (`0x887A0005` after loading screen) | **GPU Device Removed.** On NVIDIA, run `& "C:\path\to\Larp\bin\larp.exe" nv-profile --mb 2048` (or `1024`) from **Admin PowerShell**. On 8–12 GB cards, use `series-s.cmd` and set `stream_budget = 2500` in `options.ini`. |
| **`exit -1073741819`** (`0xC0000005` on **AMD RX 9060 XT / 9070 / 9070 XT**) | If the fault is in **`amdxc64.dll`** during shader compilation, update to the newest **Windows AMD** package from the **AMD Radeon [Test]** pre-release and clear `Larp\cache` before relaunching. See [release channels](docs/releases.md#channels). |
| **`exit -1073740791`** (`WaterTarget: no host copy`) | **Wrong GPU or out of VRAM.** Force `Larp\bin\larp.exe` to **High Performance** in Windows Graphics Settings (fixes laptops/iGPUs), launch `series-s.cmd`, and set `stream_budget = 2000` in `options.ini`. |
| **`exit -2147483645`** (`+0x3e42541` in `crashes.log` after title screen) | **Missing texture DB file.** Verify `<game_dir>\data\ttdb\graphics\ttdb_graphics.ttpf` (`34,411,776` bytes) exists — incomplete game dumps sometimes omit the `graphics\` subfolder. |
| **`exit -2147483645`** (`+0x247af2d` at `System Init`, Frame 0) | **Custom output resolution assert.** **Fixed in [v4+](https://github.com/gamingwithhomie/larp/releases/latest)** (`2560x1440`, `1920x1080`, `1664x936`, `1280x720` now launch cleanly via legacy UI layout + 2 MiB-aligned UI pool sizing). On older builds, delete `resolution = ...` from `settings.ini`. |
| **`Error: no replacement shaders: none of these folders exists`** | You ran `larp.exe` outside the full Larp package. Place `larp.exe` inside **`Larp\bin\`** next to `shader-replace\`, `dlss\`, and `fsr\`, and launch via `series-s.cmd` / `series-x.cmd`. |
| **Keyboard / Mouse / Controller doesn't respond at startup** | Wait for the pipeline compilation bar at the top of the screen to finish! For DualSense/controllers, also **close Steam and DS4Windows** so they don't hijack the controller. |
| **Where is `controls.ini`? / How to transfer Darner saves?** | `controls.ini` is optional — copy [`docs/controls.example.ini`](docs/controls.example.ini) to `Larp\controls.ini` to customize keys. For saves, copy **both** `saves\` and `storage\` into `Larp\data\7952987A\` ([guide](docs/setup-and-quickstart.md#4-migrating-game-saves-darner--victory--foxhound--larp)). |
| **Missing voice audio on phone calls** | **Fixed in [`v2026.12.05-enhanced-v5`](https://github.com/gamingwithhomie/larp/releases/latest) and later releases** — ported `DECODE_CONVERT_OPUS` + `CONVERT_PCM` sample-rate conversion (`xapu.dll`) and XMA2 overlap carry/resume (`acphal.dll`). Update `Larp\bin\larp.exe` to the latest release. |

---

## Reporting Bugs (`larp zip-logs`)

If you hit an issue not covered above, generate a sanitized log archive (your **Windows username is automatically stripped**):

```powershell
& "C:\path\to\Larp\bin\larp.exe" zip-logs
```

Attach the generated `Larp\logs\larp-logs-*.zip` along with your GPU, driver version, CPU, RAM, and launcher (`series-s` / `series-x`) in **[GitHub Issues](https://github.com/gamingwithhomie/larp/issues)** or our **[Fluxer Community Channel](https://fluxer.gg/AIsq2bg7)**.

---

## What's Added in This Fork (Up to v1.1.11 / v1.1.11-amd)

### Recent Release Highlights
- **v1.1.11 (Current Stable — Windows NVIDIA + Linux/Proton, Cache: NONE from `v1.1.7`–`v1.1.10`):**
  - **Hot Drawn-Pipeline Residency (`drawn-pipelines.txt`):** Records only the graphics pipelines actual draws use (zero hot-path lock contention, saved every 20 s and on exit) and keeps that hot subset resident from your 2nd launch onward — eliminating first-use driving hitches on 16–32 GB PCs without needing 64 GB RAM. Includes a built-in 4 GiB Windows commit-headroom OOM guard, `LARP_PRELOAD=1` skip, and `LARP_KEEP_DRAWN_PIPELINES=0` opt-out.
- **v1.1.11-amd (AMD Radeon [Pre-release Test]):**
  - Includes everything from `v1.1.9` + `v1.1.10` + `v1.1.11` (`#819` float null UAV, `drawn-pipelines.txt`, +12% FPS speedups, direct mouse camera, Series S 4K UI cap, auto TAA bypass with FSR, since reverted) **plus**:
  - **Pixel-shader `WaveReadLaneFirst` heap-index scalarization (#906, `LARP_HEAP_FIRST_LANE=1` on Windows AMD):** targets remaining `0x887A0006` low-VA view-heap page faults on RDNA 2/3/4 (`#151`, `#636`, `#430`) without touching compute shaders.
  - **AMD `amdxc64.dll` compiler-crash survival (#669, `LARP_COMPILER_GUARD=1`):** catches parallel compiler access violations (`#208`) on worker threads, records bad keys to `warm-bad.txt`, replaces the worker, and caps default AMD workers at 8.
  - **Opt-in AMD Radeon Anti-Lag 2 (#671, `F10 -> antilag2` or `LARP_ANTILAG2=1`)** and **Windows-only `LARP_NO_LIVE_QUADS` gate (#1039)** fixing `#1087` rainbow glass/glow on RDNA 4 under Linux/Proton.
- **v1.1.10 (Cache: NONE):**
  - **Direct 1:1 mouse camera ON by default** for KBM (`LARP_MOUSE_CAMERA=stick` or `0`/`off` to restore right-stick emulation).
  - **Series S 4K UI overlay swapchain cap (#1071)**, **Series X shorthand sub-4K presets & virtual-HUD UI pool fix (#1024)**, **automatic game TAA bypass with DLSS/FSR/DittoSR (#518, `LARP_KEEP_GAME_TAA=1` opt-out)** (since reverted: under DLSS/FSR/DittoSR the title runs its FidelityFX path instead of TAA2, so there is no second temporal pass to bypass; `taa` at `default` now keeps the title's own value and `LARP_KEEP_GAME_TAA` is gone), **Series S mode 7→6 TAA2 fallback & auto-detected `dlss\`/`fsr\` folders (#444)**, **built-in RTX 40/50 MFG Unlocker `2x`–`6x` (#640)**, **F10 Streamline/larp FG pacing switch (#503)**, **opt-in warmed graphics pipeline residency (#915, `LARP_KEEP_GRAPHICS_PIPELINES=1`, 64 GB+ RAM)**, **bounded parallel DXC builds (#531)**, and 14 maintainer-merged CPU/memory/stability fixes (`#768`, `#778`, `#805`, `#809`, `#911`, `#914`, `#934`, `#939`, `#940`, `#1095`, `#1096`, `#1106`, `#1111`, `#1127`).
- **v1.1.9 (Cache: NONE):**
  - **Measured RTX 3070 Ti A/B speedup:** **+12% median FPS** (`20.9 → 23.4`), **-20% p95** (`60.3 → 48.0 ms`), **-21% p99** (`66.6 → 52.7 ms`), **-41% longest spike** (`714.5 → 420.6 ms`) via once-per-submission buffer uploads, AVX2 shadow diffing, lock-free `RangeSet`, and DirectStorage scratch reuse (`#926`, `#899`, `#820`, `#811`, `#827`, `#868`, `#866`).
  - **RTX 5090 / Blackwell world-entry crash fix (#819)** (typed null UAVs match float channel formats), **8–12 GB VRAM pressure relief (#887, #641 `LARP_KEPT_MIPS_MB=512`)**, stale DLSS history reset (`#590`), and opt-in `LARP_REFLEX_SLEEP=0` (`#871`, `#770`).
- **v1.1.8 (Cache: NONE):**
  - Progressive host RAM leak fixed (`#795`, `#826`), 5-second periodic stutters removed (`#464`, `#497`), audio stutter/crackle fixed (`#515`, `#860` `LARP_AUDIO_LOCK=1`), hybrid-GPU laptop auto-selection (`#852`), DualSense R2 stuck-trigger fix (`#875`), 240Hz+ DSC borderless fix (`#804`), native `5120×1440` (`#508`), reversible F10 performance preset (`#824`), Linux/SteamOS/Proton `#755`/`#738`/`#720`/`#498`, and `v1.1.8-amd` live-quads breakthrough (`#353`/`#430`).
- **v1.1.7:** driver/adapter/PIX-scoped Windows PSO blobs (`#376`), NVIDIA 616.x 40–139 GB `ptxas` OOM leak fix (`#249`/`#452`), RAM-aware 9/12 pipeline workers (~8% faster cold compile) + blob-writer exit flush, configurable `LARP_PIPELINE_CACHE_DIR` / `pipeline_cache_dir` (`#512`), MFG Unlocker auto-Streamline backend (`#492`/`#438`/`#473`), per-minute `memory:` diagnostics (`#468`), Agility SDK loader (`#139`), crash stack-dump/watchdog switches (`#140`), full mouse button mapping, and optional Defender cache exclusion `.bat`.
- **v1.1.3 – v1.1.6:** `#335` BRDF/LUT drop fix, `#240` d16 integer view fix, `#227` dual-heap (1M + 2M) replacement shaders across all channels, `#153` vehicle auto-center & handbrake, `#296` live ultrawide HUD placement/scale, `#247` AMD loop register reduction, `#320`/`#301`/`#306` cross-page shader/readback/hot-path perf, `#309` `LARP_SKIP_INTRO`/`LARP_SKIP_BINK`, `#211` frame-82 audio lock fix, BC7 texture decode fix, native `3440×1440`, tabbed `F10` menu + live Controls editor, black ground tiles & save safety fixes.
- **v1.0.6 – v1.1.2:** FULL ready-to-run zips, FG UI/HUD exclusion, MVFG any-GPU frame gen, Streamline FG, DittoSR, direct 1:1 mouse camera & world-map mouse, first-person view (`F7`), wave64 stall-guard retry, Wine/Proton fixes, phone-call Opus/XMA2 audio fix, custom resolutions (`1440p`/`1080p`/`936p`/`720p`), water mosaic fix, aspect-ratio pillarbox, and 9-language UI localisation.

### Core Built-in Features
- **10-Language UI Localisation (`--lang` / `LARP_LANGUAGE` / `F10` Language Menu):** English, Deutsch, Français, Español, Polski, Português (Brasil), Русский, Türkçe, 简体中文, and 繁體中文.
- **Full Mouse & Keyboard + Live `F10 → Controls` Editor (`LARP_CONTROLS=auto|mnk|pad`):** Raw Input mouse look, direct 1:1 camera, world-map mouse, full mouse-button bindings, keyboard driving toggle, and custom `controls.ini`.
- **Native DualSense / DualSense Edge / DualShock 4 HID** (USB & Bluetooth) with rumble, lightbar (`LARP_DS_LIGHTBAR`), adaptive triggers (`LARP_DS_TRIGGERS=1`), and PlayStation / PC keycap prompts (`LARP_PROMPTS=auto|playstation|keys|xbox`).
- **Upscalers & Frame Gen:** DLSS, FSR, DittoSR, MVFG, NVIDIA Streamline FG (`LARP_FG_BACKEND=streamline`), Reflex, HDR10 (`LARP_HDR=1`), live Exposure slider, and `LARP_MFG_UNLOCKER=1`.
- **Built-in Tools:** `larp nv-profile` (auto NVIDIA shader heap without Profile Inspector), `larp zip-logs` (sanitized log packager), startup hardware/driver advisor, `mods\` DLL/ASI loader, and `LARP_TRAINER=1`.

---

## Building from Source

Requirements: Windows 10/11 x64, Rust (`stable`), Visual Studio 2022 C++ Build Tools, and Windows 10/11 SDK (`dxc.exe`).

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'
cargo test --workspace
cargo build --release -p larp
# Then copy target\release\larp.exe into your Larp\bin\ folder!
```

See **[CONTRIBUTING.md](CONTRIBUTING.md)** for PR rules, CI checks, and how to join our triage/reviewer team.

---

## Credits, Contributors & License

### Upstream Foundations
- **CNF (`larp` commit `1c2a608`, `GPL-3.0-or-later`)** — original `larp` base preserved untouched on the [`stock-original`](https://github.com/gamingwithhomie/larp/tree/stock-original) branch.
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and contributors (`GPL-3.0-or-later`).
- **[Darner](https://github.com/tyr0nsur/Darner)** and contributors (`GPL-3.0-or-later`) for DualSense HID, button prompts, `nv-profile`, HDR10, exposure, AMD `amdxc64` fixes, phone audio, direct mouse camera, and Z-ROX controller hold.
- **[XCL](https://github.com/ivall/xcl)** by ivall and contributors (`GPL-2.0-only`) as behavioral reference.

### Community Contributors & Maintainers
Huge thanks to everyone whose PRs, debugging, DRED/RGD captures, and hardware testing made this fork possible:
- **Core Reviewers, GPU, Shaders, Memory & Stability:** `@vanya890`, `@ZerefDragnee1l`, `@Kal0s-design`, `@weidana678-star`, `@snakeed`, `@erdtreefaithful`, `@yyc160`, `@kadiratesdev`, `@ambrosia-works`, `@Lakanya`, `@smacket-dev`, `@prikhi`, `@SteamEngineAmur`, `@ExzoTikStyle`, `@unluckiestly`, `@mikakod`, `@az1111mb`, `@HolyRoses`, `@DriifterSelf`, `@Logan1h`, `@iws322112`, `@rtho782`, `@kirksw`, `@talfour`, `@Sans0001010`, `@owsware`, `@Bud-Open`, **Mitto** (`drawn-pipelines.txt` hot-PSO residency design).
- **AMD RDNA Debugging, Live-Quads Breakthrough & Community Forks:** `@Dyll-Dot`, `@Skilletz-ttv`, `@Spo7ty`, `@iceboerg00` (`larp-amd`), `@Bov3rs` (`larp-amd`), `@Zelbrad` (`VIda-LARP`), `@StormicK` (`larp-amd-linux`), `@MrStuffnStuff` ([`MrStuffnStuff/larp-amd-linux`](https://github.com/MrStuffnStuff/larp-amd-linux)).
- **Linux / SteamOS / Proton:** `@cadae`, `@r32601366`.
- **Controls, Input, Ultrawide, UI & Localisation:** `@greedtv92`, `@IndianStalker`, `@Kassadd`, `@860776819`, `@Logard0`, `@Lynat1k`, `@Wraithstalker90`, `@H-Bole`, `@Magn-coder`, `@SheppardX`, `@Omnicrash`, `@compl3xity1337`.
- **Fluxer Community Moderators:** **Xinsys** (`Xinsys#6772`) and **NotPecunia** (`9soqko#7988`).

Licensed under **GPL-3.0-or-later**. See [LICENSE](LICENSE).

