#!/usr/bin/env bash
# Warp Linux setup. Upstream larp's linux/setup.sh (tag v1.2.3-linux.1;
# gamingwithhomie and contributors), GPL-3.0-or-later, changed for the
# Warp release (Lumice/larp-linux): see "Warp" comments. Warp is a fork of larp.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
SCRIPT_PATH="$SCRIPT_DIR/$(basename "${BASH_SOURCE[0]}")"
# shellcheck source=/dev/null
source "$SCRIPT_DIR/common.sh"

REPO_ROOT="$(larp_repo_root)"
larp_load_config "$REPO_ROOT"

CHECK_ONLY=0
SKIP_D3DCOMPILER=0
FORCE_D3DCOMPILER=0
SKIP_FSR=0
DLSS_SOURCE_ARG=""
# Warp: vendor DLL fetches (design D2) and the optional shader folder.
SKIP_DLSS=0
SKIP_SDL=0
WITH_AGILITY=0
WITH_SHADER_REPLACE="${LARP_LINUX_SHADER_REPLACE:-0}"

usage() {
  cat <<'EOF'
Usage: linux/setup.sh [options]

Prepare runtime directories, Proton prefix, native d3dcompiler_47.dll (for ray tracing),
and optional NVIDIA DLSS symlinks outside the larp repository.

Options:
  --check              Check current Linux setup status without modifying anything
  --dlss-dir <dir>     Copy/symlink user-provided nvngx_dlss.dll from <dir>
  --skip-d3dcompiler   Skip winetricks installation of native d3dcompiler_47.dll
  --force-d3dcompiler  Reinstall native d3dcompiler_47.dll via winetricks even if present
  --skip-fsr           AMD: do not fetch AMD's signed FidelityFX DLLs (FSR 4 upscaling and frame generation)
  --skip-dlss          NVIDIA: do not fetch NVIDIA's DLSS DLLs
  --skip-sdl           do not fetch SDL3.dll (Warp then reads pads through XInput)
  --with-agility       also fetch Microsoft's Agility SDK D3D12 runtime (does nothing under Proton)
  --with-shader-replace
                       fetch upstream larp's compiled replacement shaders (ray traced
                       shadows and reflections) from upstream's own release
                       (LARP_LINUX_SHADER_REPLACE=1 in linux.env does the same).
                       Upstream reports they can make the rare "device lost" hang
                       more likely on NVIDIA; if you see it, leave them off.
  -h, --help           Show this help message

Every download is checked against a SHA-256 pinned in this script. A failed
or changed download leaves that part off; setup goes on.
EOF
}

ORIG_ARGS=("$@")
while [[ $# -gt 0 ]]; do
  case "$1" in
    --check)
      CHECK_ONLY=1
      shift
      ;;
    --dlss-dir)
      if [[ $# -lt 2 ]]; then
        printf 'error: --dlss-dir requires a directory argument.\n' >&2
        exit 1
      fi
      DLSS_SOURCE_ARG="$2"
      shift 2
      ;;
    --skip-d3dcompiler)
      SKIP_D3DCOMPILER=1
      shift
      ;;
    --force-d3dcompiler)
      FORCE_D3DCOMPILER=1
      shift
      ;;
    --skip-fsr)
      SKIP_FSR=1
      shift
      ;;
    --skip-dlss)
      SKIP_DLSS=1
      shift
      ;;
    --skip-sdl)
      SKIP_SDL=1
      shift
      ;;
    --with-agility)
      WITH_AGILITY=1
      shift
      ;;
    --with-shader-replace)
      WITH_SHADER_REPLACE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'error: unknown option: %s\n' "$1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

GPU_VENDOR="$(larp_detect_gpu)"
PROTON_DIR="$(larp_find_proton || true)"

# Warp (design D2): the pinned third-party downloads. Each SHA-256 is
# of the file larp loads; THIRD-PARTY.txt lists the same values.
# NVIDIA DLSS 310.9.16 (NVIDIA RTX SDK licence), from NVIDIA's DLSS SDK
# repository. Hashes: the 310.9.16 DLLs upstream larp's own release package
# ships (bin/dlss).
DLSS_VERSION='310.9.16'
DLSS_BASE="https://github.com/NVIDIA/DLSS/raw/v${DLSS_VERSION}/lib/Windows_x86_64/rel"
DLSS_DLLS=(
  'nvngx_dlss.dll d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e'
  'nvngx_dlssd.dll b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee'
  'nvngx_dlssg.dll 8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7'
)
# SDL 3.4.20 (zlib licence), the official Windows x64 build. The DLL's hash:
# the SDL3.dll upstream larp's package ships (3.4.20.0). The zip's: not pinned.
SDL_VERSION='3.4.20'
SDL_URL="https://github.com/libsdl-org/SDL/releases/download/release-${SDL_VERSION}/SDL3-${SDL_VERSION}-win32-x64.zip"
SDL_ZIP_SHA256=''
SDL_DLL_SHA256='66844f10251cc1c10619ed5d8e4e3224f564900ee6d69ba87d63de782addae40'
# Microsoft Agility SDK 1.620 (larp's agility.rs asks for SDK version 620;
# package 1.620.2, as agility.rs says; NuGet has no 1.620.0).
# Opt-in, and no hash pinned yet (see --with-agility).
AGILITY_VERSION='1.620.2'
AGILITY_URL="https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/${AGILITY_VERSION}/microsoft.direct3d.d3d12.${AGILITY_VERSION}.nupkg"
AGILITY_NUPKG_SHA256=''
# Upstream larp v1.2.3's compiled replacement shaders (opt-in), from
# upstream's v1.2.3 FULL zip (the repository is now larpcity/larp; v1.2.3
# has no Linux zip, and the folder is the same on every platform). Both
# hashes are of that zip as GitHub serves it (the zip's matches GitHub's
# own asset digest); its 243 files have the same names as a dxc build of
# the Warp tree's shaders/replace (unchanged from v1.2.3).
SHADER_REPLACE_VERSION='v1.2.3'
SHADER_REPLACE_URL="https://github.com/larpcity/larp/releases/download/${SHADER_REPLACE_VERSION}/larp-${SHADER_REPLACE_VERSION}-windows-FULL.zip"
SHADER_REPLACE_ZIP_SHA256='fe327978f17801c4fb8e0afb344db21d95fe9382c462578db70c8adf6fd37449'
SHADER_REPLACE_MANIFEST_SHA256='8184ee01a49e00af9353e44278fcb3936f4407efaf4aa0ef08c5979590bb4a04'

# Warp: what is tested, said by every setup run (README.txt says the same).
warp_platform_note() {
  printf 'Warp is tested only on Linux with an NVIDIA card (RTX 5070 12 GB, GE-Proton).\n'
  printf 'Other NVIDIA cards with enough video memory should work.\n'
  printf 'Untested, may not run: AMD cards and the Steam Deck. Reports are welcome.\n'
  printf 'Experimental and untested: the Windows zip.\n'
  if larp_is_deck; then
    printf 'note: this is a Steam Deck. Nobody has tested Warp on it, and the Deck is likely too weak for this game even if it starts.\n' >&2
  elif [[ "$GPU_VENDOR" == "amd" ]]; then
    printf 'note: this is an AMD card. Nobody has tested Warp on AMD cards; it may not run.\n' >&2
  fi
}
warp_platform_note

if [[ "$CHECK_ONLY" -eq 1 ]]; then
  printf 'Warp Linux setup check\n'
  printf '  repo:        %s\n' "$REPO_ROOT"
  printf '  data dir:    %s\n' "$LARP_LINUX_DATA"
  printf '  cache dir:   %s\n' "$LARP_LINUX_CACHE"
  printf '  wineprefix:  %s\n' "$WINEPREFIX"
  printf '  gpu:         %s\n' "$GPU_VENDOR"
  printf '  proton:      %s\n' "${PROTON_DIR:-MISSING}"
  printf '  umu-run:     %s\n' "$(command -v umu-run || echo 'missing (Proton'"'"'s own script is used)')"
  printf '  steam deck:  %s\n' "$(larp_is_deck && echo yes || echo no)"
  if [[ -n "$PROTON_DIR" ]]; then
    printf '  proton chk:  %s\n' "$(larp_proton_check "$PROTON_DIR")"
  fi
  printf '  SDL3.dll:    %s\n' "$([[ -f "$LARP_LINUX_SDL_DIR/SDL3.dll" ]] && echo "present ($LARP_LINUX_SDL_DIR)" || echo missing)"
  printf '  shader-replace: %s\n' "$([[ -d "$LARP_LINUX_SHADER_REPLACE_DIR" ]] && echo "present ($LARP_LINUX_SHADER_REPLACE_DIR)" || echo 'not fetched (ray traced shadows and reflections off)')"
  printf '  winetricks:  %s\n' "$(command -v winetricks || echo MISSING)"
  if [[ -f "$WINEPREFIX/pfx/system.reg" ]]; then
    printf '  prefix init: yes\n'
  else
    printf '  prefix init: no\n'
  fi
  if larp_has_old_d3dcompiler; then
    printf '  d3dcompiler: outdated 2013 version (run setup to upgrade)\n'
  elif larp_has_native_d3dcompiler; then
    printf '  d3dcompiler: native d3dcompiler_47.dll present (version not checked)\n'
  else
    printf '  d3dcompiler: missing or Wine builtin (host ray tracing disabled)\n'
  fi
  if [[ "$GPU_VENDOR" == "nvidia" ]]; then
    for dll in nvngx_dlss.dll nvngx_dlssg.dll nvngx_dlssd.dll; do
      if [[ -e "$LARP_LINUX_DLSS_DIR/$dll" ]]; then
        printf '  %s: present (%s)\n' "$dll" "$LARP_LINUX_DLSS_DIR/$dll"
      else
        printf '  %s: missing in %s\n' "$dll" "$LARP_LINUX_DLSS_DIR"
      fi
    done
  fi
  exit 0
fi

missing_tools=()
# Warp: umu-run is not required: Proton's own script stands in (needs python3).
if ! command -v umu-run >/dev/null 2>&1 && ! command -v python3 >/dev/null 2>&1; then
  missing_tools+=("umu-run or python3")
fi
if [[ "$SKIP_D3DCOMPILER" -eq 0 ]] && ! command -v winetricks >/dev/null 2>&1; then
  missing_tools+=(winetricks)
fi

if [[ "${#missing_tools[@]}" -gt 0 ]]; then
  larp_reexec_in_nix "$REPO_ROOT" "$SCRIPT_PATH" "${ORIG_ARGS[@]}" || true
  printf 'error: missing required runtime tool(s): %s\n' "${missing_tools[*]}" >&2
  if [[ -f "$REPO_ROOT/flake.nix" ]]; then
    printf 'Install them with your package manager or run: nix develop "%s"\n' "$REPO_ROOT" >&2
  else
    printf 'Install them with your package manager.\n' >&2
  fi
  exit 1
fi

if [[ -z "$PROTON_DIR" ]]; then
  printf 'error: no Steam Proton installation found.\n' >&2
  printf 'Install Proton Experimental via Steam, or set PROTONPATH=/path/to/proton.\n' >&2
  exit 1
fi
proton_check="$(larp_proton_check "$PROTON_DIR")"
if [[ "$proton_check" != ok:* ]]; then
  printf 'warning: Proton %s\n' "$proton_check" >&2
fi

mkdir -p \
  "$LARP_LINUX_DATA/data" \
  "$LARP_LINUX_DLSS_DIR" \
  "$LARP_LINUX_FSR_DIR" \
  "$LARP_LINUX_SDL_DIR" \
  "$WINEPREFIX" \
  "$LARP_LINUX_CACHE/gl-shader-cache" \
  "$LARP_LINUX_CACHE/dstorage" \
  "$LARP_LINUX_CACHE/images" \
  "$LARP_LINUX_CACHE/pipelines" \
  "$LARP_LINUX_CACHE/shaders"

PV_RW="$(larp_collect_pv_paths "$REPO_ROOT" "$LARP_LINUX_DATA" "$LARP_LINUX_CACHE" "$WINEPREFIX")"
if [[ -n "$PV_RW" ]]; then
  export PRESSURE_VESSEL_FILESYSTEMS_RW="$PV_RW"
fi

export GAMEID="${GAMEID:-umu-default}"
export PROTONPATH="$PROTON_DIR"

if [[ ! -f "$WINEPREFIX/pfx/system.reg" ]]; then
  printf 'Initializing Proton prefix at %s...\n' "$WINEPREFIX"
  larp_run_in_prefix cmd /c exit 0
fi

if [[ "$SKIP_D3DCOMPILER" -eq 0 ]]; then
  if [[ "$FORCE_D3DCOMPILER" -eq 1 ]] || ! larp_has_native_d3dcompiler; then
    printf 'Installing native Microsoft d3dcompiler_47.dll into %s/pfx (for host ray tracing)...\n' "$WINEPREFIX"
    WINEPREFIX="$WINEPREFIX/pfx" winetricks -q d3dcompiler_47
  else
    printf 'Native d3dcompiler_47.dll already present in %s/pfx.\n' "$WINEPREFIX"
  fi
  if larp_has_old_d3dcompiler; then
    (
      set -e
      for tool in curl cabextract sha256sum; do
        if ! command -v "$tool" >/dev/null 2>&1; then
          printf 'error: %s is required to update the outdated d3dcompiler_47.dll.\n' "$tool" >&2
          exit 1
        fi
      done
      tmp="$(mktemp -d)"
      trap 'rm -rf "$tmp"' EXIT
      printf 'Updating the 2013 d3dcompiler_47.dll to the Microsoft Windows SDK version...\n'
      curl -fsSL 'https://download.microsoft.com/download/38ab8f6d-3676-4860-ae84-3361308b9d7f/KIT_BUNDLE_WINDOWSSDK_MEDIACREATION/Installers/61d57a7a82309cd161a854a6f4619e52.cab' -o "$tmp/compiler.cab"
      cabextract -q -L -F fil3585cb2ea5db13cc0838f8d06b5c9679 -d "$tmp" "$tmp/compiler.cab"
      printf '%s  %s\n' '3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914' "$tmp/fil3585cb2ea5db13cc0838f8d06b5c9679" | sha256sum -c -
      dll="$(larp_wine_system32_dir)/d3dcompiler_47.dll"
      cp -n "$dll" "$dll.old-2013"
      cp "$tmp/fil3585cb2ea5db13cc0838f8d06b5c9679" "$dll"
    )
  fi
fi

if [[ "$GPU_VENDOR" == "nvidia" ]]; then
  dlss_src="${DLSS_SOURCE_ARG:-${LARP_DLSS_SOURCE_DIR:-}}"
  if [[ -n "$dlss_src" ]]; then
    if [[ -f "$dlss_src/nvngx_dlss.dll" ]]; then
      ln -sf "$(larp_abspath "$dlss_src/nvngx_dlss.dll")" "$LARP_LINUX_DLSS_DIR/nvngx_dlss.dll"
      printf 'Linked user-supplied nvngx_dlss.dll from %s\n' "$dlss_src"
    else
      printf 'warning: --dlss-dir / LARP_DLSS_SOURCE_DIR (%s) does not contain nvngx_dlss.dll\n' "$dlss_src" >&2
    fi
  fi

  # Warp (D2): NVIDIA's DLSS DLLs from NVIDIA's own DLSS SDK
  # repository, checked against the pins below. A file already there (the
  # user's, or one fetched before) is kept.
  if [[ "$SKIP_DLSS" -eq 0 ]]; then
    for entry in "${DLSS_DLLS[@]}"; do
      name="${entry%% *}"
      sum="${entry##* }"
      dest="$LARP_LINUX_DLSS_DIR/$name"
      [[ -e "$dest" || -L "$dest" ]] && continue
      printf 'Fetching %s (NVIDIA DLSS %s)...\n' "$name" "$DLSS_VERSION"
      if ! larp_fetch_verified "$DLSS_BASE/$name" "$dest" "$sum"; then
        printf 'warning: could not fetch %s (or its SHA-256 differs): DLSS stays off until it is there. Run setup again later, or pass --dlss-dir.\n' "$name" >&2
      fi
    done
  fi

  # Warp: the driver's frame generation / ray reconstruction DLLs only
  # where the pinned fetch above left none (the tested set is all 310.9.16).
  nv_wine_dir="$(larp_find_nvidia_wine_dir || true)"
  if [[ -n "$nv_wine_dir" ]]; then
    for dll in nvngx_dlssg.dll nvngx_dlssd.dll; do
      if [[ ! -e "$LARP_LINUX_DLSS_DIR/$dll" && -e "$nv_wine_dir/$dll" ]]; then
        ln -s "$nv_wine_dir/$dll" "$LARP_LINUX_DLSS_DIR/$dll"
        printf 'Linked %s -> %s\n' "$LARP_LINUX_DLSS_DIR/$dll" "$nv_wine_dir/$dll"
      fi
    done
  fi

  if [[ ! -e "$LARP_LINUX_DLSS_DIR/nvngx_dlss.dll" ]]; then
    cat <<EOF
note: nvngx_dlss.dll was not found in $LARP_LINUX_DLSS_DIR.
The download from NVIDIA did not work (or was skipped), so DLSS stays off.
Run setup again later, or copy nvngx_dlss.dll into $LARP_LINUX_DLSS_DIR, or re-run with --dlss-dir /path/to/dir.
EOF
  fi
fi

# AMD: FSR 4 needs AMD's signed FidelityFX DLLs (SDK v2.4.0, MIT-licensed SDK,
# DLLs fetched from GPUOpen's repository, never committed). linux/run.sh points
# LARP_FSR_PATH at this folder when the loader is there.
FSR_BASE='https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin'
FSR_DLLS=(
  'amd_fidelityfx_loader_dx12.dll e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb'
  'amd_fidelityfx_upscaler_dx12.dll aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace'
  'amd_fidelityfx_framegeneration_dx12.dll e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6'
)
# Warp: also on Intel and unknown GPUs (FSR 3.1 there; untested).
if [[ "$GPU_VENDOR" != "nvidia" && "$SKIP_FSR" -eq 0 \
      && -f "$REPO_ROOT/bin/fsr/amd_fidelityfx_loader_dx12.dll" ]]; then
  # A release package ships them in bin/fsr, which larp.exe loads by itself.
  printf 'FidelityFX DLLs (FSR 4): in the package (bin/fsr), nothing to fetch.\n'
elif [[ "$GPU_VENDOR" != "nvidia" && "$SKIP_FSR" -eq 0 ]]; then
  fsr_ok=1
  for entry in "${FSR_DLLS[@]}"; do
    name="${entry%% *}"
    sum="${entry##* }"
    dest="$LARP_LINUX_FSR_DIR/$name"
    if printf '%s  %s\n' "$sum" "$dest" | sha256sum -c --status 2>/dev/null; then
      continue
    fi
    printf 'Fetching %s (FidelityFX SDK 2.4.0)...\n' "$name"
    # Optional: no network or a changed file leaves FSR off; the setup goes on.
    if ! curl -fsSL --retry 3 "$FSR_BASE/$name" -o "$dest.part" \
        || ! printf '%s  %s\n' "$sum" "$dest.part" | sha256sum -c --status; then
      rm -f "$dest.part"
      printf 'warning: could not fetch %s (or its SHA-256 differs): FSR 4 stays off. Run setup again later, or pass --skip-fsr.\n' "$name" >&2
      fsr_ok=0
      break
    fi
    mv "$dest.part" "$dest"
  done
  if [[ "$fsr_ok" -eq 1 ]]; then
    printf 'FidelityFX DLLs (FSR 4) ready in %s.\n' "$LARP_LINUX_FSR_DIR"
  fi
fi

# Warp (D2): SDL3.dll, for pads SDL knows (Steam Input, PlayStation,
# Switch and others). The official Windows build from libsdl.org's GitHub
# releases; only SDL3.dll is taken from the zip and checked.
if [[ "$SKIP_SDL" -eq 0 ]]; then
  if printf '%s  %s\n' "$SDL_DLL_SHA256" "$LARP_LINUX_SDL_DIR/SDL3.dll" | sha256sum -c --status 2>/dev/null; then
    printf 'SDL3.dll %s already in %s.\n' "$SDL_VERSION" "$LARP_LINUX_SDL_DIR"
  elif ! command -v unzip >/dev/null 2>&1; then
    printf 'warning: unzip is not installed: SDL3.dll not fetched (pads are read through XInput).\n' >&2
  else
    printf 'Fetching SDL3.dll (SDL %s)...\n' "$SDL_VERSION"
    sdl_tmp="$(mktemp -d -p "$LARP_LINUX_CACHE")"
    if curl -fsSL --retry 3 "$SDL_URL" -o "$sdl_tmp/sdl.zip" \
        && { [[ -z "$SDL_ZIP_SHA256" ]] || printf '%s  %s\n' "$SDL_ZIP_SHA256" "$sdl_tmp/sdl.zip" | sha256sum -c --status; } \
        && unzip -q -o -j "$sdl_tmp/sdl.zip" SDL3.dll -d "$sdl_tmp" \
        && printf '%s  %s\n' "$SDL_DLL_SHA256" "$sdl_tmp/SDL3.dll" | sha256sum -c --status; then
      mkdir -p "$LARP_LINUX_SDL_DIR"
      mv "$sdl_tmp/SDL3.dll" "$LARP_LINUX_SDL_DIR/SDL3.dll"
      printf 'SDL3.dll ready in %s.\n' "$LARP_LINUX_SDL_DIR"
    else
      printf 'warning: could not fetch SDL3.dll (or its SHA-256 differs): pads are read through XInput. Run setup again later, or pass --skip-sdl.\n' >&2
    fi
    rm -rf "$sdl_tmp"
  fi
fi

# Warp (D2), opt-in: Microsoft's Agility SDK runtime (D3D12Core.dll,
# d3d12SDKLayers.dll) from the NuGet package. Under Proton, d3d12 is
# vkd3d-proton, which never loads it, and our larp.exe has no
# D3D12SDKVersion export, so it does nothing on Linux; kept for a copy of the
# package used on Windows. No hash is pinned yet: it refuses until one is.
if [[ "$WITH_AGILITY" -eq 1 ]]; then
  agility_dir="$LARP_LINUX_DATA/agility/D3D12"
  agility_tmp="$(mktemp -d -p "$LARP_LINUX_CACHE")"
  printf 'Fetching the Agility SDK %s (NuGet Microsoft.Direct3D.D3D12)...\n' "$AGILITY_VERSION"
  if larp_fetch_verified "$AGILITY_URL" "$agility_tmp/agility.nupkg" "$AGILITY_NUPKG_SHA256" \
      && command -v unzip >/dev/null 2>&1 \
      && unzip -q -o -j "$agility_tmp/agility.nupkg" 'build/native/bin/x64/D3D12Core.dll' 'build/native/bin/x64/d3d12SDKLayers.dll' -d "$agility_tmp/out"; then
    mkdir -p "$agility_dir"
    mv "$agility_tmp/out/"*.dll "$agility_dir/"
    printf 'Agility SDK ready in %s (used on Windows only).\n' "$agility_dir"
  else
    printf 'warning: the Agility SDK was not fetched (no pinned hash, no network, or another file). Nothing on Linux needs it.\n' >&2
  fi
  rm -rf "$agility_tmp"
fi

# Warp, opt-in (default off; LARP_LINUX_SHADER_REPLACE=1 or
# --with-shader-replace): upstream larp's compiled replacement shaders
# (bin/shader-replace/ of upstream's own v1.2.3 release zip). They are
# reworked from the title's shaders, so the Warp package does not
# carry them. Without them larp translates every program and ray traced
# shadows, reflections and some indirect light are missing. The folder is
# checked file by file (larp_dir_manifest_sha256) against the pin below.
case "${WITH_SHADER_REPLACE,,}" in
  1|on|true|yes)
    if [[ -d "$LARP_LINUX_SHADER_REPLACE_DIR" ]] \
        && [[ "$(larp_dir_manifest_sha256 "$LARP_LINUX_SHADER_REPLACE_DIR")" == "$SHADER_REPLACE_MANIFEST_SHA256" ]]; then
      printf 'shader-replace (upstream larp %s) already in %s.\n' "$SHADER_REPLACE_VERSION" "$LARP_LINUX_SHADER_REPLACE_DIR"
    elif ! command -v unzip >/dev/null 2>&1 || ! command -v curl >/dev/null 2>&1; then
      printf 'warning: curl and unzip are needed to fetch shader-replace; not fetched.\n' >&2
    else
      printf 'Fetching upstream larp %s'"'"'s release zip for its shader-replace folder...\n' "$SHADER_REPLACE_VERSION"
      sr_tmp="$(mktemp -d -p "$LARP_LINUX_CACHE")"
      sr_ok=0
      if curl -fsSL --retry 3 "$SHADER_REPLACE_URL" -o "$sr_tmp/larp.zip" \
          && { [[ -z "$SHADER_REPLACE_ZIP_SHA256" ]] || printf '%s  %s\n' "$SHADER_REPLACE_ZIP_SHA256" "$sr_tmp/larp.zip" | sha256sum -c --status; }; then
        sr_prefix="$(unzip -Z1 "$sr_tmp/larp.zip" 2>/dev/null | grep -m 1 -E '(^|/)bin/shader-replace/$' || true)"
        if [[ -z "$sr_prefix" ]]; then
          sr_prefix="$(unzip -Z1 "$sr_tmp/larp.zip" 2>/dev/null | grep -m 1 -E '(^|/)bin/shader-replace/' | sed -E 's#(bin/shader-replace/).*#\1#' || true)"
        fi
        if [[ -n "$sr_prefix" ]] && unzip -q "$sr_tmp/larp.zip" "${sr_prefix}*" -d "$sr_tmp/x" \
            && [[ "$(larp_dir_manifest_sha256 "$sr_tmp/x/$sr_prefix")" == "$SHADER_REPLACE_MANIFEST_SHA256" ]]; then
          rm -rf "$LARP_LINUX_SHADER_REPLACE_DIR"
          mkdir -p "$(dirname "$LARP_LINUX_SHADER_REPLACE_DIR")"
          mv "$sr_tmp/x/$sr_prefix" "$LARP_LINUX_SHADER_REPLACE_DIR"
          sr_ok=1
        fi
      fi
      rm -rf "$sr_tmp"
      if [[ "$sr_ok" -eq 1 ]]; then
        printf 'shader-replace ready in %s; linux/run.sh uses it.\n' "$LARP_LINUX_SHADER_REPLACE_DIR"
        printf 'note: upstream reports these shaders can make the rare "device lost" hang more likely on NVIDIA; if you see it, leave them off.\n'
      else
        printf 'warning: could not fetch shader-replace (or its files differ from the pinned ones): Warp runs without it.\n' >&2
      fi
    fi
    ;;
esac

printf 'Setup complete.\n'
