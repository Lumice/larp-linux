#!/usr/bin/env bash
# larp Linux launcher. Upstream larp's linux/run.sh (tag v1.2.3-linux.1;
# gamingwithhomie and contributors), GPL-3.0-or-later, changed for the
# larp-linux release (Lumice/larp-linux): see "larp-linux" comments.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
SCRIPT_PATH="$SCRIPT_DIR/$(basename "${BASH_SOURCE[0]}")"
# shellcheck source=/dev/null
source "$SCRIPT_DIR/common.sh"

REPO_ROOT="$(larp_repo_root)"
larp_load_config "$REPO_ROOT"

DRY_RUN=0
RUN_SETUP=0
NO_TAIL=0
PRINT_ENV=0
INTRO="${LARP_LINUX_INTRO:-0}"
PROFILE="release"
GAME_ARG=""
PASS_ARGS=()

usage() {
  cat <<'EOF'
Usage: linux/run.sh [options] [game_exe_or_dir] [-- extra larp args...]

Launch an Xbox Series title via larp.exe inside Proton (umu-run).

Options:
  --dry-run                Prepare without passing --execute to larp.exe
  --setup                  Run linux/setup.sh before launching
  --profile <name>         Binary profile: release (default), diag, or tracy
  --gpu <auto|nvidia|amd|intel>  Override GPU vendor detection
  --no-tail                Do not stream play.log to stdout while running
  --print-env              Print resolved environment and command, then exit
  --intro                  Play the title's intro video (default: skipped)
  -h, --help               Show this help message

The game path given once is saved, so later starts need none.
larp-options.ini (beside bin/) holds the game options; larp.exe reads it.
The launcher reads only its `wayland` line (1 = Wine's Wayland driver).
EOF
}

ORIG_ARGS=("$@")
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --setup)
      RUN_SETUP=1
      shift
      ;;
    --profile)
      if [[ $# -lt 2 ]]; then
        printf 'error: --profile requires an argument.\n' >&2
        exit 1
      fi
      PROFILE="$2"
      shift 2
      ;;
    --gpu)
      if [[ $# -lt 2 ]]; then
        printf 'error: --gpu requires auto, nvidia, or amd.\n' >&2
        exit 1
      fi
      export LARP_LINUX_GPU="$2"
      shift 2
      ;;
    --no-tail)
      NO_TAIL=1
      shift
      ;;
    --print-env)
      PRINT_ENV=1
      shift
      ;;
    --intro)
      INTRO=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    --)
      shift
      PASS_ARGS+=("$@")
      break
      ;;
    -*)
      PASS_ARGS+=("$1")
      shift
      ;;
    *)
      if [[ -z "$GAME_ARG" ]]; then
        GAME_ARG="$1"
      else
        PASS_ARGS+=("$1")
      fi
      shift
      ;;
  esac
done

case "$PROFILE" in
  release|diag|tracy) ;;
  *)
    printf 'error: invalid profile "%s" (expected release, diag, or tracy).\n' "$PROFILE" >&2
    exit 1
    ;;
esac

if [[ "$RUN_SETUP" -eq 1 && "$PRINT_ENV" -eq 0 ]]; then
  "$SCRIPT_DIR/setup.sh"
fi

if [[ "$PRINT_ENV" -eq 0 ]] && ! command -v umu-run >/dev/null 2>&1; then
  larp_reexec_in_nix "$REPO_ROOT" "$SCRIPT_PATH" "${ORIG_ARGS[@]}" || true
  # larp-linux: without umu-run, Proton's own script starts larp (below).
fi

# larp-linux: the game path given last is saved here and used when none is given.
GAME_PATH_FILE="$LARP_LINUX_DATA/game-path.txt"
SAVED_GAME=""
[[ -r "$GAME_PATH_FILE" ]] && SAVED_GAME="$(head -n 1 "$GAME_PATH_FILE")"
GAME_INPUT="${GAME_ARG:-${LARP_GAME_EXE:-$SAVED_GAME}}"
if [[ -z "$GAME_INPUT" ]]; then
  printf 'error: no game executable specified.\n' >&2
  printf 'Pass /path/to/game_scarlett_master.exe (or its folder) once, or set LARP_GAME_EXE in ~/.config/larp/linux.env.\n' >&2
  exit 1
fi

if [[ -d "$GAME_INPUT" ]]; then
  if [[ -f "$GAME_INPUT/game_scarlett_master.exe" ]]; then
    GAME_EXE="$GAME_INPUT/game_scarlett_master.exe"
  elif [[ -f "$GAME_INPUT/game/game_scarlett_master.exe" ]]; then
    GAME_EXE="$GAME_INPUT/game/game_scarlett_master.exe"
  else
    printf 'error: could not find game_scarlett_master.exe inside directory "%s".\n' "$GAME_INPUT" >&2
    exit 1
  fi
else
  GAME_EXE="$GAME_INPUT"
fi

if [[ ! -f "$GAME_EXE" ]]; then
  printf 'error: game executable not found: %s\n' "$GAME_EXE" >&2
  exit 1
fi
GAME_EXE="$(larp_abspath "$GAME_EXE")"
GAME_DIR="$(dirname "$GAME_EXE")"
if [[ "$PRINT_ENV" -eq 0 && "$GAME_EXE" != "$SAVED_GAME" ]]; then
  mkdir -p "$LARP_LINUX_DATA"
  printf '%s\n' "$GAME_EXE" > "$GAME_PATH_FILE"
fi

LARP_EXE="$REPO_ROOT/target/x86_64-pc-windows-msvc/$PROFILE/larp.exe"
if [[ ! -f "$LARP_EXE" && -f "$REPO_ROOT/target/x86_64-pc-windows-gnu/$PROFILE/larp.exe" ]]; then
  # larp-linux: our builds use the windows-gnu target.
  LARP_EXE="$REPO_ROOT/target/x86_64-pc-windows-gnu/$PROFILE/larp.exe"
fi
if [[ ! -f "$LARP_EXE" && -f "$REPO_ROOT/bin/larp.exe" ]]; then
  # Release package layout: prebuilt binary beside the linux/ folder.
  LARP_EXE="$REPO_ROOT/bin/larp.exe"
fi
if [[ ! -f "$LARP_EXE" ]]; then
  printf 'error: larp.exe not found at %s\n' "$LARP_EXE" >&2
  printf 'Build it first with: %s/build.sh%s, or use a release package (bin/larp.exe).\n' "$SCRIPT_DIR" "$([[ "$PROFILE" == "release" ]] || printf ' --%s' "$PROFILE")" >&2
  exit 1
fi

PROTON_DIR="$(larp_find_proton || true)"
if [[ -z "$PROTON_DIR" ]]; then
  printf 'error: no Steam Proton installation found. Set PROTONPATH=/path/to/proton.\n' >&2
  exit 1
fi
PROTON_CHECK="$(larp_proton_check "$PROTON_DIR")"
if [[ "$PROTON_CHECK" != ok:* ]]; then
  printf 'warning: Proton %s\n' "$PROTON_CHECK" >&2
fi
LAUNCHER="$(larp_launcher)"
if [[ "$LAUNCHER" == "proton" && "$PRINT_ENV" -eq 0 ]]; then
  printf 'note: umu-run is not installed: starting through %s/proton without the Steam runtime. Installing umu-launcher is recommended.\n' "$PROTON_DIR" >&2
fi

if [[ ! -f "$WINEPREFIX/pfx/system.reg" ]]; then
  printf 'warning: Proton prefix %s is not initialized yet; run %s/setup.sh first for best results.\n' "$WINEPREFIX" "$SCRIPT_DIR" >&2
elif larp_has_old_d3dcompiler; then
  printf 'warning: d3dcompiler_47.dll is an outdated 2013 version; run %s/setup.sh to update it for host ray tracing.\n' "$SCRIPT_DIR" >&2
elif ! larp_has_native_d3dcompiler; then
  printf 'warning: native d3dcompiler_47.dll is not installed in %s/pfx; host ray tracing will stay disabled until %s/setup.sh runs.\n' "$WINEPREFIX" "$SCRIPT_DIR" >&2
fi

if [[ -n "${LARP_RESOLUTION:-}" ]]; then
  printf 'warning: LARP_RESOLUTION=%s is set; Xbox Series X builds allocate a fixed 64 MiB 4K backbuffer arena and can assert on lower resolutions.\n' "$LARP_RESOLUTION" >&2
fi

GPU_VENDOR="$(larp_detect_gpu)"
IS_DECK=0
larp_is_deck && IS_DECK=1
OPTIONS_INI="$REPO_ROOT/larp-options.ini"
CPUS="$(nproc 2>/dev/null || echo 8)"
PRELOAD_DEFAULT="$(( (CPUS * 3) / 4 ))"
[[ "$PRELOAD_DEFAULT" -lt 4 ]] && PRELOAD_DEFAULT=4
[[ "$PRELOAD_DEFAULT" -gt 18 ]] && PRELOAD_DEFAULT=18

DSTORAGE_DEFAULT="$(( (CPUS * 2) / 3 ))"
[[ "$DSTORAGE_DEFAULT" -lt 4 ]] && DSTORAGE_DEFAULT=4
[[ "$DSTORAGE_DEFAULT" -gt 16 ]] && DSTORAGE_DEFAULT=16

export GAMEID="${GAMEID:-umu-default}"
export PROTONPATH="$PROTON_DIR"
# When LARP_PIPELINE_BLOBS=0 (#732 RADV/RDNA2 workaround), avoid forcing
# vkd3d-proton's pipeline_library_app_cache unless the user set VKD3D_CONFIG.
_blobs_lower="${LARP_PIPELINE_BLOBS:-1}"
_blobs_lower="${_blobs_lower,,}"
if [[ "$_blobs_lower" != "0" && "$_blobs_lower" != "off" ]]; then
  export VKD3D_CONFIG="${VKD3D_CONFIG:-pipeline_library_app_cache}"
fi

export LARP_CACHE_DIR="${LARP_CACHE_DIR:-$(larp_to_wine_path "$LARP_LINUX_CACHE")}"
export LARP_DATA_DIR="${LARP_DATA_DIR:-$(larp_to_wine_path "$LARP_LINUX_DATA/data")}"

SHADER_REPLACE_DIR="$REPO_ROOT/target/shader-replace"
if [[ ! -d "$SHADER_REPLACE_DIR" && -d "$REPO_ROOT/bin/shader-replace" ]]; then
  # Release package layout.
  SHADER_REPLACE_DIR="$REPO_ROOT/bin/shader-replace"
fi
if [[ ! -d "$SHADER_REPLACE_DIR" && -d "$LARP_LINUX_SHADER_REPLACE_DIR" ]]; then
  # larp-linux: the package has none; setup.sh --with-shader-replace fetches
  # upstream's. Without it larp runs every program translated (one warning).
  SHADER_REPLACE_DIR="$LARP_LINUX_SHADER_REPLACE_DIR"
fi
if [[ -d "$SHADER_REPLACE_DIR" && -z "${LARP_SHADER_REPLACE:-}" ]]; then
  export LARP_SHADER_REPLACE
  LARP_SHADER_REPLACE="$(larp_to_wine_path "$SHADER_REPLACE_DIR")"
fi

# larp-linux: no LARP_FRAME_RATE here. larp-options.ini's frame_rate (60;
# 30 on a Deck) applies, and an environment value would lock F10's.
# Leave LARP_PRELOAD_THREADS unset unless the user chose one so larp's
# RAM- and UMA-aware worker cap protects 16 GB systems and handhelds (#456, #755).
export LARP_DSTORAGE_WORKERS="${LARP_DSTORAGE_WORKERS:-$DSTORAGE_DEFAULT}"
export LARP_DSTORAGE_STAGING_MB="${LARP_DSTORAGE_STAGING_MB:-128}"
export LARP_DSTORAGE_CACHE_GB="${LARP_DSTORAGE_CACHE_GB:-64}"

# larp-linux: SDL3.dll (pads) from setup.sh's fetch.
if [[ -z "${LARP_SDL_PATH:-}" && -f "$LARP_LINUX_SDL_DIR/SDL3.dll" ]]; then
  LARP_SDL_PATH="$(larp_to_wine_path "$LARP_LINUX_SDL_DIR")"
  export LARP_SDL_PATH
fi

# larp-linux: Wine's Wayland driver when larp-options.ini says `wayland = 1`
# (or LARP_LINUX_WAYLAND=1). Not on a Deck: gamescope runs X11 programs.
WAYLAND="${LARP_LINUX_WAYLAND:-$(larp_ini_value "$OPTIONS_INI" wayland)}"
case "${WAYLAND,,}" in
  1|on|true|yes)
    if [[ "$IS_DECK" -eq 1 ]]; then
      printf 'note: wayland = 1 is ignored on a Steam Deck.\n' >&2
    else
      export PROTON_ENABLE_WAYLAND="${PROTON_ENABLE_WAYLAND:-1}"
    fi
    ;;
esac

dlss_symlinks=()
case "$GPU_VENDOR" in
  nvidia)
    export PROTON_FORCE_NVAPI="${PROTON_FORCE_NVAPI:-1}"
    # larp-linux: dxvk-nvapi for DLSS and Reflex (Proton's own switch, too).
    export PROTON_ENABLE_NVAPI="${PROTON_ENABLE_NVAPI:-1}"
    # larp-linux: stopped Xid 13/109 GPU faults on a 4090 (Marvisak/VIctory#542).
    export VKD3D_DISABLE_EXTENSIONS="${VKD3D_DISABLE_EXTENSIONS:-VK_NV_raw_access_chains}"
    export VKD3D_FILTER_DEVICE_NAME="${VKD3D_FILTER_DEVICE_NAME:-NVIDIA}"
    export DXVK_FILTER_DEVICE_NAME="${DXVK_FILTER_DEVICE_NAME:-NVIDIA}"
    export __GL_SHADER_DISK_CACHE="${__GL_SHADER_DISK_CACHE:-1}"
    export __GL_SHADER_DISK_CACHE_SKIP_CLEANUP="${__GL_SHADER_DISK_CACHE_SKIP_CLEANUP:-1}"
    export __GL_SHADER_DISK_CACHE_PATH="${__GL_SHADER_DISK_CACHE_PATH:-$LARP_LINUX_CACHE/gl-shader-cache}"
    # larp-linux: larp's pipelines need more than the driver's 1 GiB default (4 GiB tested).
    export __GL_SHADER_DISK_CACHE_SIZE="${__GL_SHADER_DISK_CACHE_SIZE:-4294967296}"

    if [[ -e "$LARP_LINUX_DLSS_DIR/nvngx_dlss.dll" ]]; then
      export LARP_DLSS_PATH="${LARP_DLSS_PATH:-$(larp_to_wine_path "$LARP_LINUX_DLSS_DIR")}"
      # larp-linux: upscaler, its scale, Reflex and frame generation are not
      # set here. larp picks DLSS by itself when it is ready, the preset in
      # larp-options.ini gives the scale, and F10 changes all of them (an
      # environment value would lock them in F10). Set them in linux.env to force.
      dlss_symlinks+=("$LARP_LINUX_DLSS_DIR/nvngx_dlss.dll")
      if [[ -e "$LARP_LINUX_DLSS_DIR/nvngx_dlssg.dll" ]]; then
        dlss_symlinks+=("$LARP_LINUX_DLSS_DIR/nvngx_dlssg.dll")
      fi
      if [[ -e "$LARP_LINUX_DLSS_DIR/nvngx_dlssd.dll" ]]; then
        dlss_symlinks+=("$LARP_LINUX_DLSS_DIR/nvngx_dlssd.dll")
      fi
    fi
    ;;
  amd)
    export AMD_VULKAN_ICD="${AMD_VULKAN_ICD:-RADV}"
    # The glass prepass is left out for AMD's Windows compiler (amdxc64), which
    # RADV is not: keep it.
    export LARP_AMD_GLASS_PREPASS="${LARP_AMD_GLASS_PREPASS:-1}"
    # FSR 4 in place of FSR 3.1, when this Proton can (larp_proton_has_fsr4).
    if larp_proton_has_fsr4 "$PROTON_DIR"; then
      export PROTON_FSR4_UPGRADE="${PROTON_FSR4_UPGRADE:-1}"
    fi
    if [[ -z "${LARP_FSR_PATH:-}" && -f "$LARP_LINUX_FSR_DIR/amd_fidelityfx_loader_dx12.dll" ]]; then
      LARP_FSR_PATH="$(larp_to_wine_path "$LARP_LINUX_FSR_DIR")"
      export LARP_FSR_PATH
    elif [[ -z "${LARP_FSR_PATH:-}" && -f "$REPO_ROOT/bin/fsr/amd_fidelityfx_loader_dx12.dll" ]]; then
      # Release package: the DLLs it ships.
      LARP_FSR_PATH="$(larp_to_wine_path "$REPO_ROOT/bin/fsr")"
      export LARP_FSR_PATH
    fi
    if [[ "${LARP_RADV_TRANSFER_QUEUE:-0}" == "1" ]]; then
      case ",${RADV_EXPERIMENTAL:-}," in
        *,transfer_queue,*) ;;
        ,,) export RADV_EXPERIMENTAL="transfer_queue" ;;
        *) export RADV_EXPERIMENTAL="${RADV_EXPERIMENTAL},transfer_queue" ;;
      esac
    fi
    # larp-linux: no LARP_UPSCALER / _SCALE here either (see the NVIDIA part).
    ;;
  *)
    # larp-linux: Intel and unknown GPUs: FSR 3.1 when setup.sh fetched it (untested).
    if [[ -z "${LARP_FSR_PATH:-}" && -f "$LARP_LINUX_FSR_DIR/amd_fidelityfx_loader_dx12.dll" ]]; then
      LARP_FSR_PATH="$(larp_to_wine_path "$LARP_LINUX_FSR_DIR")"
      export LARP_FSR_PATH
    fi
    ;;
esac

PV_RW="$(larp_collect_pv_paths \
  "$REPO_ROOT" \
  "$GAME_DIR" \
  "$LARP_LINUX_DATA" \
  "$LARP_LINUX_CACHE" \
  "$WINEPREFIX" \
  "$LARP_LINUX_DLSS_DIR" \
  "${dlss_symlinks[@]+"${dlss_symlinks[@]}"}")"
if [[ -n "$PV_RW" ]]; then
  export PRESSURE_VESSEL_FILESYSTEMS_RW="$PV_RW"
fi

LARP_EXE_WIN="$(larp_to_wine_path "$LARP_EXE")"
GAME_EXE_WIN="$(larp_to_wine_path "$GAME_EXE")"
LOG_WIN="$(larp_to_wine_path "$LARP_LINUX_LOG")"

RUN_ARGS=("run" "$GAME_EXE_WIN")
if [[ "$DRY_RUN" -eq 0 ]]; then
  RUN_ARGS+=("--execute")
fi
RUN_ARGS+=("${PASS_ARGS[@]+"${PASS_ARGS[@]}"}")
# larp-linux: skip the intro video, as upstream's Windows launch.ps1 does.
# Title arguments go after larp's own `--`.
if [[ "$INTRO" != "1" ]]; then
  has_dashdash=0
  for arg in "${PASS_ARGS[@]+"${PASS_ARGS[@]}"}"; do
    [[ "$arg" == "--" ]] && has_dashdash=1
  done
  if [[ "$has_dashdash" -eq 0 ]]; then
    RUN_ARGS+=("--")
  fi
  RUN_ARGS+=("-skipToIIS")
fi

if [[ "$PRINT_ENV" -eq 1 ]]; then
  OPTIONS_SHOWN="$OPTIONS_INI"
  [[ -f "$OPTIONS_INI" ]] || OPTIONS_SHOWN="$OPTIONS_INI (missing: every option at its default)"
  cat <<EOF
GPU vendor:                   $GPU_VENDOR
Steam Deck:                   $([[ "$IS_DECK" -eq 1 ]] && echo yes || echo no)
PROTONPATH:                   $PROTONPATH
Proton check:                 $PROTON_CHECK
Launcher:                     $LAUNCHER
larp-options.ini:             $OPTIONS_SHOWN
PROTON_ENABLE_WAYLAND:        ${PROTON_ENABLE_WAYLAND:-}
PROTON_ENABLE_NVAPI:          ${PROTON_ENABLE_NVAPI:-}
PROTON_FORCE_NVAPI:           ${PROTON_FORCE_NVAPI:-}
PROTON_FSR4_UPGRADE:          ${PROTON_FSR4_UPGRADE:-}
AMD_VULKAN_ICD:               ${AMD_VULKAN_ICD:-}
VKD3D_CONFIG:                 ${VKD3D_CONFIG:-}
VKD3D_DISABLE_EXTENSIONS:     ${VKD3D_DISABLE_EXTENSIONS:-}
__GL_SHADER_DISK_CACHE_PATH:  ${__GL_SHADER_DISK_CACHE_PATH:-}
__GL_SHADER_DISK_CACHE_SIZE:  ${__GL_SHADER_DISK_CACHE_SIZE:-}
LARP_AMD_GLASS_PREPASS:       ${LARP_AMD_GLASS_PREPASS:-}
LARP_FSR_PATH:                ${LARP_FSR_PATH:-}
LARP_SDL_PATH:                ${LARP_SDL_PATH:-}
LARP_DSTORAGE_CACHE_GB:       $LARP_DSTORAGE_CACHE_GB
WINEPREFIX:                   $WINEPREFIX
LARP_LINUX_DATA:              $LARP_LINUX_DATA
LARP_LINUX_CACHE:             $LARP_LINUX_CACHE
PRESSURE_VESSEL_FILESYSTEMS_RW=${PRESSURE_VESSEL_FILESYSTEMS_RW:-}
LARP_CACHE_DIR:               $LARP_CACHE_DIR
LARP_DATA_DIR:                $LARP_DATA_DIR
LARP_SHADER_REPLACE:          ${LARP_SHADER_REPLACE:-}
LARP_DLSS_PATH:               ${LARP_DLSS_PATH:-}
LARP_UPSCALER:                ${LARP_UPSCALER:-}
LARP_UPSCALER_SCALE:          ${LARP_UPSCALER_SCALE:-}
LARP_FRAME_GENERATION:        ${LARP_FRAME_GENERATION:-}
LARP_FRAME_GENERATOR:         ${LARP_FRAME_GENERATOR:-}
LARP_REFLEX:                  ${LARP_REFLEX:-}
LARP_DISPLAY_MODE:            ${LARP_DISPLAY_MODE:-}
LARP_PRELOAD_THREADS:         ${LARP_PRELOAD_THREADS:-}
LARP_DSTORAGE_WORKERS:        $LARP_DSTORAGE_WORKERS
LARP_EXE_WIN:                 $LARP_EXE_WIN
GAME_EXE_WIN:                 $GAME_EXE_WIN
LOG_WIN:                      $LOG_WIN
larp.exe arguments:           ${RUN_ARGS[*]}
EOF
  exit 0
fi

mkdir -p "$(dirname "$LARP_LINUX_LOG")" "$LARP_LINUX_DATA/data" "$LARP_LINUX_CACHE/gl-shader-cache"
: > "$LARP_LINUX_LOG"

BATCH_ARGS=()
for arg in "${RUN_ARGS[@]}"; do
  # Quote any argument that contains spaces for cmd.exe.
  if [[ "$arg" == *[[:space:]]* ]]; then
    BATCH_ARGS+=("\"$arg\"")
  else
    BATCH_ARGS+=("$arg")
  fi
done

BATCH_FILE="$(mktemp -p "$LARP_LINUX_CACHE" larp-launch.XXXXXX.cmd)"
BATCH_WIN="$(larp_to_wine_path "$BATCH_FILE")"

cat > "$BATCH_FILE" <<EOF
@echo off
"$LARP_EXE_WIN" ${BATCH_ARGS[*]} > "$LOG_WIN" 2>&1
set LARP_RC=%ERRORLEVEL%
echo [larp exited with code %LARP_RC%] >> "$LOG_WIN"
exit /b %LARP_RC%
EOF

TAIL_PID=""
cleanup() {
  if [[ -n "$TAIL_PID" ]]; then
    kill "$TAIL_PID" 2>/dev/null || true
    wait "$TAIL_PID" 2>/dev/null || true
  fi
  rm -f "$BATCH_FILE"
}
trap cleanup EXIT

if [[ "$NO_TAIL" -eq 0 ]]; then
  tail -n +1 -f "$LARP_LINUX_LOG" &
  TAIL_PID=$!
fi

set +e
larp_run_in_prefix cmd /c "$BATCH_WIN"
UMU_RC=$?
set -e

sleep 0.2
LARP_RC="$(sed -n 's/^\[larp exited with code \([0-9-]*\)\].*/\1/p' "$LARP_LINUX_LOG" | tail -n 1 | tr -d '\r')"

if [[ "$UMU_RC" -ne 0 ]]; then
  exit "$UMU_RC"
fi
if [[ -n "$LARP_RC" && "$LARP_RC" -ne 0 ]]; then
  exit "$LARP_RC"
fi
