#!/usr/bin/env bash
# Builds the Warp release packages from their allowlists, then audits them.
#
#   tools/release/package.sh --exe LARP_EXE --out DIR --private FILE [--version V] [--rev REV] [--no-strip]
#
# LARP_EXE  a release larp.exe built from REV (build paths remapped; see the
#           release design, section 4). Its debug sections and the import
#           libraries' path-named symbols are stripped for the package
#           (x86_64-w64-mingw32-strip) unless --no-strip; keep the
#           unstripped file for crash symbols.
# DIR       where the packages (folders and zips) are written. Nothing there
#           is overwritten: an existing package folder or zip stops the script.
# V         the package version (default 1.2.3.1).
# FILE      the audit's local list of private patterns (names, ids and
#           addresses that must never ship; kept outside the repository).
#           LARP_AUDIT_PRIVATE gives it too. Without it the audit refuses.
# REV       the git revision the package's text files come from (default
#           HEAD); they are read with `git show`, so the working tree's
#           uncommitted changes never reach a package.
#
# Two packages, the same stripped larp.exe in both:
#   warp-V-linux (design D1-D3: Linux; no third-party DLLs, setup.sh fetches
#   them; no shader-replace/):
#     README.txt LICENSE THIRD-PARTY.txt SHA256SUMS larp-options.ini play.sh
#     linux/{common.sh,run.sh,setup.sh,config.example.env} bin/larp.exe
#   warp-V-windows-experimental (D1 reversed for Windows only, 2026-12-08:
#   untested on real Windows; setup.ps1 fetches the same pinned files):
#     README-WINDOWS.txt LICENSE THIRD-PARTY.txt SHA256SUMS larp-options.ini
#     setup.ps1 setup.bat play.bat bin/larp.exe
#   Its text files get CRLF line ends here (the repository keeps them LF).
# tools/release/audit.py runs over each folder and zip, and its names
# check (--names-only) over the repository's own text files at REV
# (READMEs, docs, launcher and release texts, locales; not code); any
# problem it reports deletes the attempt and the script exits 1. Nothing is
# uploaded.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
EXE="" OUT="" VERSION="1.2.3.1" REV="HEAD" STRIP=1 PRIVATE="${LARP_AUDIT_PRIVATE:-}"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --exe) EXE="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --rev) REV="$2"; shift 2 ;;
    --no-strip) STRIP=0; shift ;;
    --private) PRIVATE="$2"; shift 2 ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d'; exit 0 ;;
    *) printf 'package: unknown argument %s\n' "$1" >&2; exit 2 ;;
  esac
done
[[ -n "$EXE" && -n "$OUT" ]] || { printf 'package: --exe and --out are needed (--help)\n' >&2; exit 2; }
[[ -f "$EXE" ]] || { printf 'package: no exe at %s\n' "$EXE" >&2; exit 2; }
[[ "$VERSION" =~ ^[0-9A-Za-z._-]+$ ]] || { printf 'package: bad version %s\n' "$VERSION" >&2; exit 2; }

# The packages' name stem, in one place (shown name Warp; repo and tag stem warp-linux).
STEM="warp-$VERSION"
NAME="$STEM-linux"
WIN_NAME="$STEM-windows-experimental"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd -P)"
for n in "$NAME" "$WIN_NAME"; do
  if [[ -e "$OUT/$n" || -e "$OUT/$n.zip" ]]; then
    printf 'package: %s/%s exists; not overwritten (use another --out)\n' "$OUT" "$n" >&2
    exit 1
  fi
done
COMMIT="$(git -C "$REPO" rev-parse --verify "$REV^{commit}")"

# (package path, repository path)
FILES=(
  "README.txt tools/release/pkg/README.txt"
  "THIRD-PARTY.txt tools/release/pkg/THIRD-PARTY.txt"
  "larp-options.ini tools/release/pkg/larp-options.ini"
  "play.sh tools/release/pkg/play.sh"
  "LICENSE LICENSE"
  "linux/common.sh linux/common.sh"
  "linux/run.sh linux/run.sh"
  "linux/setup.sh linux/setup.sh"
  "linux/config.example.env linux/config.example.env"
)
WIN_FILES=(
  "README-WINDOWS.txt tools/release/pkg/windows/README-WINDOWS.txt"
  "THIRD-PARTY.txt tools/release/pkg/windows/THIRD-PARTY.txt"
  "larp-options.ini tools/release/pkg/windows/larp-options.ini"
  "setup.ps1 tools/release/pkg/windows/setup.ps1"
  "setup.bat tools/release/pkg/windows/setup.bat"
  "play.bat tools/release/pkg/windows/play.bat"
  "LICENSE LICENSE"
)

STAGE="$(mktemp -d "$OUT/.staging.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/$NAME"
WIN_PKG="$STAGE/$WIN_NAME"
mkdir -p "$PKG/bin" "$PKG/linux" "$WIN_PKG/bin"

for entry in "${FILES[@]}"; do
  dest="${entry%% *}"
  src="${entry#* }"
  git -C "$REPO" show "$COMMIT:$src" > "$PKG/$dest"
  case "$dest" in
    *.sh) chmod 755 "$PKG/$dest" ;;
    *) chmod 644 "$PKG/$dest" ;;
  esac
done
# Windows text files: CRLF (cmd.exe needs it for .bat files; Notepad and
# PowerShell read it everywhere). LICENSE stays as the repository has it.
for entry in "${WIN_FILES[@]}"; do
  dest="${entry%% *}"
  src="${entry#* }"
  case "$dest" in
    LICENSE) git -C "$REPO" show "$COMMIT:$src" > "$WIN_PKG/$dest" ;;
    *) git -C "$REPO" show "$COMMIT:$src" | sed -e 's/\r$//' -e 's/$/\r/' > "$WIN_PKG/$dest" ;;
  esac
  chmod 644 "$WIN_PKG/$dest"
done

if [[ "$STRIP" -eq 1 ]]; then
  command -v x86_64-w64-mingw32-strip >/dev/null || { printf 'package: x86_64-w64-mingw32-strip is missing (or pass --no-strip)\n' >&2; exit 1; }
  # strip writes a new PE time stamp (now, or SOURCE_DATE_EPOCH): keep the
  # exe's own, so the same exe always gives the same bytes.
  PE_TIME="$(python3 -I -c 'import struct,sys
d=open(sys.argv[1],"rb").read(4096)
o=struct.unpack_from("<I",d,0x3c)[0]
assert d[o:o+4]==b"PE\0\0"
print(struct.unpack_from("<I",d,o+8)[0])' "$EXE")"
  # The COFF symbols of Rust's raw-dylib import libraries (dlltool names them
  # after their temporary build folder, deps/rustcXXXXXX: this machine's path
  # and a random part in every build) go too. Function names stay, for panic
  # backtraces.
  SOURCE_DATE_EPOCH="$PE_TIME" x86_64-w64-mingw32-strip --strip-debug \
    --wildcard --strip-symbol='*_dll_imports_lib*' -o "$PKG/bin/larp.exe" "$EXE"
else
  cp "$EXE" "$PKG/bin/larp.exe"
fi
chmod 644 "$PKG/bin/larp.exe"
cp "$PKG/bin/larp.exe" "$WIN_PKG/bin/larp.exe"
chmod 644 "$WIN_PKG/bin/larp.exe"

# SHA256SUMS of a package folder ($1), then its zip ($1.zip) with fixed
# times (the commit's) and sorted entries, so the same inputs give the same
# zip; *.sh keep their executable bit.
EPOCH="$(git -C "$REPO" log -1 --format=%ct "$COMMIT")"
seal() {
  local dir="$1"
  (cd "$dir" && find . -type f ! -name SHA256SUMS -printf '%P\n' | LC_ALL=C sort | xargs -d '\n' sha256sum --) > "$STAGE/SHA256SUMS"
  mv "$STAGE/SHA256SUMS" "$dir/SHA256SUMS"
  chmod 644 "$dir/SHA256SUMS"
  python3 -I - "$STAGE" "$(basename "$dir")" "$EPOCH" <<'PY'
import os, sys, time, zipfile
stage, name, epoch = sys.argv[1], sys.argv[2], int(sys.argv[3])
dt = time.gmtime(max(epoch, 315532800))[:6]
root = os.path.join(stage, name)
paths = []
for dp, dns, fns in os.walk(root):
    for f in fns:
        paths.append(os.path.relpath(os.path.join(dp, f), stage))
with zipfile.ZipFile(os.path.join(stage, name + '.zip'), 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for rel in sorted(paths):
        info = zipfile.ZipInfo(rel.replace(os.sep, '/'), dt)
        mode = os.stat(os.path.join(stage, rel)).st_mode & 0o777
        info.external_attr = (0o100000 | mode) << 16
        info.compress_type = zipfile.ZIP_DEFLATED
        with open(os.path.join(stage, rel), 'rb') as f:
            z.writestr(info, f.read())
PY
}
seal "$PKG"
seal "$WIN_PKG"

# The repository's own text at REV (everything but the code in crates/,
# apps/ and shaders/): no file there may name the game either.
REPO_TEXT="$STAGE/repo-text"
mkdir -p "$REPO_TEXT"
git -C "$REPO" ls-tree -r --name-only "$COMMIT" \
  | grep -Ev '^(crates|apps|shaders)/' \
  | grep -E '\.(md|txt|ini|sh|ps1|bat|cmd|env|ya?ml|json|toml)$|(^|/)[A-Z][A-Z-]*$' \
  | while IFS= read -r src; do
      mkdir -p "$REPO_TEXT/$(dirname "$src")"
      git -C "$REPO" show "$COMMIT:$src" > "$REPO_TEXT/$src"
    done

refused=0
python3 -I "$REPO/tools/release/audit.py" "$REPO_TEXT" --names-only || refused=1
python3 -I "$REPO/tools/release/audit.py" "$PKG" --zip "$STAGE/$NAME.zip" --private "$PRIVATE" || refused=1
# The Windows package's pins and URLs are checked against the Linux package's setup.sh.
python3 -I "$REPO/tools/release/audit.py" "$WIN_PKG" --zip "$STAGE/$WIN_NAME.zip" --private "$PRIVATE" \
  --linux-setup "$PKG/linux/setup.sh" || refused=1
if [[ "$refused" -ne 0 ]]; then
  printf 'package: the audit refused a package; nothing was written to %s\n' "$OUT" >&2
  exit 1
fi

for n in "$NAME" "$WIN_NAME"; do
  mv "$STAGE/$n" "$OUT/$n"
  mv "$STAGE/$n.zip" "$OUT/$n.zip"
done
{
  printf 'package %s\n' "$STEM"
  printf 'commit %s\n' "$COMMIT"
  printf 'exe in   %s  (%s)\n' "$(sha256sum "$EXE" | cut -d ' ' -f 1)" "$([[ "$STRIP" -eq 1 ]] && echo 'unstripped; keep for crash symbols' || echo 'as packaged')"
  printf 'exe out  %s  bin/larp.exe (both packages)\n' "$(sha256sum "$OUT/$NAME/bin/larp.exe" | cut -d ' ' -f 1)"
  for n in "$NAME" "$WIN_NAME"; do
    printf 'zip      %s  %s.zip (%s bytes)\n' "$(sha256sum "$OUT/$n.zip" | cut -d ' ' -f 1)" "$n" "$(stat -c %s "$OUT/$n.zip")"
  done
} > "$OUT/$STEM.info"
cat "$OUT/$STEM.info"
printf 'package: written to %s (local only; publishing needs the owner'"'"'s OK)\n' "$OUT"
