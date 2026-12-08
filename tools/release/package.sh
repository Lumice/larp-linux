#!/usr/bin/env bash
# Builds the larp-linux release package from the allowlist, then audits it.
#
#   tools/release/package.sh --exe LARP_EXE --out DIR --private FILE [--version V] [--rev REV] [--no-strip]
#
# LARP_EXE  a release larp.exe built from REV (build paths remapped; see the
#           release design, section 4). Its debug sections and the import
#           libraries' path-named symbols are stripped for the package
#           (x86_64-w64-mingw32-strip) unless --no-strip; keep the
#           unstripped file for crash symbols.
# DIR       where larp-linux-V/ and larp-linux-V.zip are written. Nothing
#           there is overwritten: an existing larp-linux-V stops the script.
# V         the package version (default 1.2.3.1).
# FILE      the audit's local list of private patterns (names, ids and
#           addresses that must never ship; kept outside the repository).
#           LARP_AUDIT_PRIVATE gives it too. Without it the audit refuses.
# REV       the git revision the package's text files come from (default
#           HEAD); they are read with `git show`, so the working tree's
#           uncommitted changes never reach a package.
#
# The package (design D1-D3: Linux and Steam Deck only; no third-party DLLs,
# setup.sh fetches them; no shader-replace/):
#   README.txt LICENSE THIRD-PARTY.txt SHA256SUMS larp-options.ini play.sh
#   linux/{common.sh,run.sh,setup.sh,config.example.env} bin/larp.exe
# tools/release/audit.py runs over the folder and the zip; any problem it
# reports deletes the attempt and the script exits 1. Nothing is uploaded.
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

NAME="larp-linux-$VERSION"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd -P)"
if [[ -e "$OUT/$NAME" || -e "$OUT/$NAME.zip" ]]; then
  printf 'package: %s/%s exists; not overwritten (use another --out)\n' "$OUT" "$NAME" >&2
  exit 1
fi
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

STAGE="$(mktemp -d "$OUT/.staging.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/$NAME"
mkdir -p "$PKG/bin" "$PKG/linux"

for entry in "${FILES[@]}"; do
  dest="${entry%% *}"
  src="${entry#* }"
  git -C "$REPO" show "$COMMIT:$src" > "$PKG/$dest"
  case "$dest" in
    *.sh) chmod 755 "$PKG/$dest" ;;
    *) chmod 644 "$PKG/$dest" ;;
  esac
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

(cd "$PKG" && find . -type f ! -name SHA256SUMS -printf '%P\n' | LC_ALL=C sort | xargs -d '\n' sha256sum --) > "$STAGE/SHA256SUMS"
mv "$STAGE/SHA256SUMS" "$PKG/SHA256SUMS"
chmod 644 "$PKG/SHA256SUMS"

# A zip with fixed times (the commit's) and sorted entries, so the same
# inputs give the same zip; *.sh keep their executable bit.
EPOCH="$(git -C "$REPO" log -1 --format=%ct "$COMMIT")"
python3 -I - "$STAGE" "$NAME" "$EPOCH" <<'PY'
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

if ! python3 -I "$REPO/tools/release/audit.py" "$PKG" --zip "$STAGE/$NAME.zip" --private "$PRIVATE"; then
  printf 'package: the audit refused this package; nothing was written to %s\n' "$OUT" >&2
  exit 1
fi

mv "$PKG" "$OUT/$NAME"
mv "$STAGE/$NAME.zip" "$OUT/$NAME.zip"
{
  printf 'package %s\n' "$NAME"
  printf 'commit %s\n' "$COMMIT"
  printf 'exe in   %s  (%s)\n' "$(sha256sum "$EXE" | cut -d ' ' -f 1)" "$([[ "$STRIP" -eq 1 ]] && echo 'unstripped; keep for crash symbols' || echo 'as packaged')"
  printf 'exe out  %s  bin/larp.exe\n' "$(sha256sum "$OUT/$NAME/bin/larp.exe" | cut -d ' ' -f 1)"
  printf 'zip      %s  %s.zip (%s bytes)\n' "$(sha256sum "$OUT/$NAME.zip" | cut -d ' ' -f 1)" "$NAME" "$(stat -c %s "$OUT/$NAME.zip")"
} > "$OUT/$NAME.info"
cat "$OUT/$NAME.info"
printf 'package: written to %s (local only; publishing needs the owner'"'"'s OK)\n' "$OUT"
