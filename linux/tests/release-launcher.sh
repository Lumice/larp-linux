#!/usr/bin/env bash
# Tests of the larp-linux release additions to linux/ (common.sh helpers and
# run.sh --print-env) on a fake package, game and Proton in a temporary
# folder: no Steam, Proton, GPU or network needed.
#
# Run: linux/tests/release-launcher.sh   (exit status 0 when every case passes)
set -euo pipefail

TESTS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
LINUX_DIR="$(cd "$TESTS_DIR/.." && pwd -P)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
failures=0
passes=0

check() {
  if [[ "$2" == "$3" ]]; then
    passes=$((passes + 1)); printf 'ok   %s\n' "$1"
  else
    failures=$((failures + 1)); printf 'FAIL %s\n     got:  %s\n     want: %s\n' "$1" "$2" "$3"
  fi
}

in_common() {
  ( # shellcheck source=/dev/null
    source "$LINUX_DIR/common.sh"; "$@" )
}

# --- larp_proton_check -----------------------------------------------------
mkdir -p "$TMP/p/GE-Proton11-14" "$TMP/p/GE-Proton11-16" "$TMP/p/GE-Proton12-1" \
  "$TMP/p/Proton - Experimental" "$TMP/p/Proton 9.0"
check "GE-Proton11-14 is old" "$(in_common larp_proton_check "$TMP/p/GE-Proton11-14" | cut -d: -f1)" old
check "GE-Proton11-16 is ok" "$(in_common larp_proton_check "$TMP/p/GE-Proton11-16" | cut -d: -f1)" ok
check "GE-Proton12-1 is ok" "$(in_common larp_proton_check "$TMP/p/GE-Proton12-1" | cut -d: -f1)" ok
check "Experimental is ok" "$(in_common larp_proton_check "$TMP/p/Proton - Experimental" | cut -d: -f1)" ok
check "Proton 9.0 is unknown" "$(in_common larp_proton_check "$TMP/p/Proton 9.0" | cut -d: -f1)" unknown

# --- larp_ini_value --------------------------------------------------------
printf 'preset = auto ; x\n; wayland = 1\nWayland=1   ; Linux only\n' > "$TMP/a.ini"
check "ini: last uncommented line, any case" "$(in_common larp_ini_value "$TMP/a.ini" wayland)" 1
check "ini: missing key" "$(in_common larp_ini_value "$TMP/a.ini" display)" ""
check "ini: missing file" "$(in_common larp_ini_value "$TMP/none.ini" wayland)" ""

# --- larp_is_deck ----------------------------------------------------------
check "deck: SteamDeck=1" "$(SteamDeck=1 LARP_LINUX_DECK='' in_common larp_is_deck && echo y || echo n)" y
check "deck: LARP_LINUX_DECK=0 wins" "$(SteamDeck=1 LARP_LINUX_DECK=0 in_common larp_is_deck && echo y || echo n)" n

# --- run.sh --print-env on a fake package ----------------------------------
pkg="$TMP/pkg"; home="$TMP/home"; game="$TMP/game"
mkdir -p "$pkg/bin" "$game" "$home/.local/share/Steam/steamapps/common/Proton - Experimental"
cp -r "$LINUX_DIR" "$pkg/linux"
: > "$pkg/bin/larp.exe"; : > "$game/game_scarlett_master.exe"
printf '#!/bin/sh\n' > "$home/.local/share/Steam/steamapps/common/Proton - Experimental/proton"
printf 'display = borderless\nwayland = 1\n' > "$pkg/larp-options.ini"
pe() {
  env -i HOME="$home" PATH=/usr/bin:/bin "$@" bash "$pkg/linux/run.sh" --print-env "$game" 2>/dev/null
}
field() { sed -n "s/^$1:[[:space:]]*//p"; }
out="$(pe LARP_LINUX_GPU=nvidia LARP_LINUX_LAUNCHER=proton LARP_LINUX_DECK=0)"
check "nvidia: nvapi" "$(field PROTON_ENABLE_NVAPI <<< "$out")" 1
check "nvidia: raw access chains off" "$(field VKD3D_DISABLE_EXTENSIONS <<< "$out")" VK_NV_raw_access_chains
check "nvidia: 4 GiB driver cache" "$(field __GL_SHADER_DISK_CACHE_SIZE <<< "$out")" 4294967296
check "nvidia: wayland from the ini" "$(field PROTON_ENABLE_WAYLAND <<< "$out")" 1
check "nvidia: no forced upscaler" "$(field LARP_UPSCALER <<< "$out")" ""
check "dstorage cache 64" "$(field LARP_DSTORAGE_CACHE_GB <<< "$out")" 64
check "launcher fallback" "$(field Launcher <<< "$out")" proton
check "intro skipped" "$(field 'larp.exe arguments' <<< "$out" | awk '{print $(NF-1), $NF}')" "-- -skipToIIS"
out="$(pe LARP_LINUX_GPU=amd LARP_LINUX_LAUNCHER=proton SteamDeck=1)"
check "deck: wayland ignored" "$(field PROTON_ENABLE_WAYLAND <<< "$out")" ""
check "amd: RADV" "$(field AMD_VULKAN_ICD <<< "$out")" RADV
check "amd: no nvapi" "$(field PROTON_ENABLE_NVAPI <<< "$out")" ""
out="$(env -i HOME="$home" PATH=/usr/bin:/bin LARP_LINUX_GPU=nvidia bash "$pkg/linux/run.sh" --print-env --intro "$game" -- --console series-s 2>/dev/null)"
check "--intro and larp args" "$(field 'larp.exe arguments' <<< "$out" | awk '{print $(NF-2), $(NF-1), $NF}')" "--execute --console series-s"

printf '\n%d passed, %d failed\n' "$passes" "$failures"
[[ "$failures" -eq 0 ]]
