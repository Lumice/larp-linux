#!/usr/bin/env bash
# Offline tests of tools/release/package.sh and audit.py: both packages
# (Linux and the experimental Windows one), their layout, line ends, the
# Windows setup's pins against linux/setup.sh, reproducible zips, and the
# audit refusing planted problems. No network, no Wine, no PowerShell.
#
#   tools/release/tests/packages.sh [REV]
#
# REV: the commit whose files are packaged (default HEAD). A fake larp.exe
# is used (--no-strip), so the real exe is not needed.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
REV="${1:-HEAD}"
VERSION="1.2.3.1"
# As package.sh names them (stem warp-V).
NAME="warp-$VERSION-linux"
WIN_NAME="warp-$VERSION-windows-experimental"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
PASS=0
FAIL=0
ok() { PASS=$((PASS + 1)); printf 'ok   %s\n' "$1"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL %s\n' "$1"; }
check() { if eval "$2"; then ok "$1"; else bad "$1"; fi; }

# A fake exe: "MZ" and some bytes, no private strings.
printf 'MZ' > "$TMP/larp.exe"
head -c 4096 /dev/zero >> "$TMP/larp.exe"
# (The regex does not match its own text, so this file passes the tree check.)
printf 'a test pattern\tZZ-NEVER-IN-A-PACK[A]GE-ZZ\n' > "$TMP/private.txt"

run_package() {
  "$REPO/tools/release/package.sh" --exe "$TMP/larp.exe" --out "$1" --private "$TMP/private.txt" \
    --rev "$REV" --no-strip > "$1.log" 2>&1
}

check 'package.sh builds and audits both packages (1st)' 'run_package "$TMP/out1"'
check 'package.sh builds and audits both packages (2nd)' 'run_package "$TMP/out2"'
for n in "$NAME" "$WIN_NAME"; do
  check "$n.zip is reproducible" \
    '[[ "$(sha256sum < "$TMP/out1/$n.zip")" == "$(sha256sum < "$TMP/out2/$n.zip")" ]]'
done
check 'the audit said PASS for the Windows package' 'grep -q "^audit (windows): 9 files in $WIN_NAME and $WIN_NAME.zip" "$TMP/out1.log" && [[ "$(grep -c "^PASS:" "$TMP/out1.log")" -eq 3 ]]'
check 'the tree check passed over every file of the repository' 'grep -q "^audit (tree): $(git -C "$REPO" ls-tree -r --name-only "$REV" | wc -l) files in repo-tree$" "$TMP/out1.log" && grep -q "^PASS: names, strings$" "$TMP/out1.log"'
check 'package.sh refuses to overwrite' '! run_package "$TMP/out1"'

W="$TMP/out1/$WIN_NAME"
L="$TMP/out1/$NAME"

# Layout.
check 'Windows zip: exactly the allowlisted files under one top folder' 'python3 -I - "$TMP/out1/$WIN_NAME.zip" "$WIN_NAME" <<'"'"'PY'"'"'
import sys, zipfile
z = zipfile.ZipFile(sys.argv[1])
want = sorted(sys.argv[2] + "/" + f for f in ["LICENSE", "README-WINDOWS.txt", "SHA256SUMS", "THIRD-PARTY.txt",
    "bin/larp.exe", "larp-options.ini", "play.bat", "setup.bat", "setup.ps1"])
sys.exit(0 if sorted(i.filename for i in z.infolist()) == want else 1)
PY'
check 'Windows and Linux packages carry the same larp.exe' 'cmp -s "$W/bin/larp.exe" "$L/bin/larp.exe"'
check 'Windows package: no linux/ and no .sh' '[[ ! -e "$W/linux" ]] && ! ls "$W" | grep -q "\.sh$"'
check 'Linux package unchanged: 11 files, no Windows files' '[[ "$(find "$L" -type f | wc -l)" -eq 11 && ! -e "$L/setup.ps1" && ! -e "$L/play.bat" ]]'

# Line ends and text.
for f in setup.ps1 setup.bat play.bat README-WINDOWS.txt THIRD-PARTY.txt larp-options.ini; do
  check "$f: CRLF throughout and pure ASCII" 'python3 -I -c "import sys; d=open(sys.argv[1],\"rb\").read(); sys.exit(0 if d.count(b\"\\n\")==d.count(b\"\\r\\n\")==d.count(b\"\\r\") and d.endswith(b\"\\r\\n\") and all(b<0x7f for b in d) else 1)" "$W/$f"'
done
check 'repository copies of the Windows files are LF (CRLF is added by package.sh)' '! grep -lq $'"'"'\r'"'"' "$REPO"/tools/release/pkg/windows/*'
check 'Linux scripts stay LF' '! grep -lq $'"'"'\r'"'"' "$L"/linux/*.sh "$L/play.sh"'
check 'README-WINDOWS.txt: first line says experimental and untested' 'head -n 1 "$W/README-WINDOWS.txt" | grep -qi "experimental.*untested"'
check 'README-WINDOWS.txt: points to upstream'"'"'s tested Windows builds' 'grep -q "https://github.com/larpcity/larp/releases" "$W/README-WINDOWS.txt"'
check 'setup.bat runs setup.ps1 with -ExecutionPolicy Bypass -File' 'grep -q "powershell.exe .*-ExecutionPolicy Bypass -File \"%~dp0setup.ps1\" %\*" "$W/setup.bat"'
check 'play.bat starts bin\larp.exe run <game> --execute, intro skipped' 'grep -qF "\"%LARP_ROOT%\\bin\\larp.exe\" run \"%LARP_GAME_EXE%\" --execute %* -- -skipToIIS" "$W/play.bat"'
check 'play.bat keeps cache and data in the package folder' 'grep -qF "set \"LARP_CACHE_DIR=%LARP_ROOT%\\cache\"" "$W/play.bat" && grep -qF "set \"LARP_DATA_DIR=%LARP_ROOT%\\data\"" "$W/play.bat"'
check 'Windows larp-options.ini: no Wine-only key switched on (no wayland line)' '! grep -qi "^[[:space:]]*wayland" "$W/larp-options.ini"'
check 'Windows larp-options.ini: the Linux template minus the wayland line, same keys' '[[ "$(grep -o "^[a-z_]* =" "$W/larp-options.ini" | sort | tr "\n" " ")" == "$(grep -v "^wayland" "$L/larp-options.ini" | grep -o "^[a-z_]* =" | sort | tr "\n" " ")" ]]'
check 'setup.ps1: no registry, service, admin or system writes' '! grep -Eiq "HKLM:|HKCU:|Set-ItemProperty|New-ItemProperty|reg(\.exe)? add|RunAs|Start-Process|-Verb|Set-ExecutionPolicy|\\\$env:(TEMP|TMP|LOCALAPPDATA|APPDATA|ProgramFiles)|SetEnvironmentVariable|nv-profile --mb|Add-MpPreference" "$W/setup.ps1"'
check 'setup.ps1: downloads only through Save-Url (one DownloadFile, no Invoke-WebRequest)' '[[ "$(grep -c "DownloadFile(" "$W/setup.ps1")" -eq 1 ]] && ! grep -q "Invoke-WebRequest\|Start-BitsTransfer" "$W/setup.ps1"'
check 'setup.ps1: shader-replace only with -WithShaderReplace' 'grep -q "^    if (\$WithShaderReplace) {" "$W/setup.ps1"'

# The pins: setup.ps1's (url, sha256) pairs are linux/setup.sh's, read
# independently of audit.py: bash expands setup.sh's own assignments.
cat > "$TMP/pins.sh" <<'SH'
set -eu
grep -E "^[A-Z][A-Z0-9_]*=('|\")" "$1" | grep -v '\$(' > "$2/vars.sh"
sed -n '/^DLSS_DLLS=(/,/^)/p; /^FSR_DLLS=(/,/^)/p' "$1" >> "$2/vars.sh"
# shellcheck source=/dev/null
source "$2/vars.sh"
for e in "${DLSS_DLLS[@]}"; do printf 'dlss %s/%s %s\n' "$DLSS_BASE" "${e%% *}" "${e##* }"; done
for e in "${FSR_DLLS[@]}"; do printf 'fsr %s/%s %s\n' "$FSR_BASE" "${e%% *}" "${e##* }"; done
printf 'sdl %s %s\n' "$SDL_URL" "$SDL_DLL_SHA256"
printf 'sr %s %s %s\n' "$SHADER_REPLACE_URL" "$SHADER_REPLACE_ZIP_SHA256" "$SHADER_REPLACE_MANIFEST_SHA256"
SH
bash "$TMP/pins.sh" "$L/linux/setup.sh" "$TMP" | sort > "$TMP/pins-linux.txt"
python3 -I - "$W/setup.ps1" > "$TMP/pins-windows-unsorted.txt" <<'PY'
import re, sys
t = open(sys.argv[1], encoding='ascii').read()
v = dict(re.findall(r"^\$(\w+) = '([^']*)'\r?$", t, re.M))
def files(name):
    block = re.search(r"^\$" + name + r" = @\((.*?)^\)", t, re.M | re.S).group(1)
    return re.findall(r"Name = '([^']+)';\s*Sha256 = '([0-9a-f]{64})'", block)
for n, s in files('DlssFiles'):
    print('dlss', v['DlssBase'] + '/' + n, s)
for n, s in files('FsrFiles'):
    print('fsr', v['FsrBase'] + '/' + n, s)
print('sdl', v['SdlUrl'], v['SdlDllSha256'])
print('sr', v['ShaderReplaceUrl'], v['ShaderReplaceZipSha256'], v['ShaderReplaceManifestSha256'])
PY
sort "$TMP/pins-windows-unsorted.txt" > "$TMP/pins-windows.txt"
check 'setup.ps1 pins the same URLs and SHA-256 values as linux/setup.sh (8 lines)' \
  'diff "$TMP/pins-linux.txt" "$TMP/pins-windows.txt" && [[ "$(wc -l < "$TMP/pins-linux.txt")" -eq 8 ]]'

# setup.ps1's manifest rule (Get-DirManifest), modelled in Python, equals
# linux/common.sh's larp_dir_manifest_sha256 (sorted by byte value, '/' in
# paths, "<sha>  <path>\n" lines).
mkdir -p "$TMP/m/sub" "$TMP/m/Sub2"
printf 'a' > "$TMP/m/b.dxil"; printf 'b' > "$TMP/m/B.dxil"; printf 'c' > "$TMP/m/sub/a.views"
printf 'd' > "$TMP/m/Sub2/z"; printf 'e' > "$TMP/m/_x.interface"
sh_manifest="$(bash -c 'source "$1/linux/common.sh"; larp_dir_manifest_sha256 "$2"' _ "$L" "$TMP/m")"
py_manifest="$(python3 -I - "$TMP/m" <<'PY'
import hashlib, os, sys
root = sys.argv[1]
rels = []
for dp, dns, fns in os.walk(root):
    for f in fns:
        rels.append(os.path.relpath(os.path.join(dp, f), root).replace(os.sep, '/'))
rels.sort(key=lambda r: r.encode('utf-16-le'))  # .NET StringComparer.Ordinal compares UTF-16 code units
text = ''.join(hashlib.sha256(open(os.path.join(root, r), 'rb').read()).hexdigest() + '  ' + r + '\n' for r in rels)
print(hashlib.sha256(text.encode('utf-8')).hexdigest())
PY
)"
check 'Get-DirManifest rule = larp_dir_manifest_sha256' '[[ -n "$sh_manifest" && "$sh_manifest" == "$py_manifest" ]]'
check 'setup.ps1 sorts with StringComparer.Ordinal and hashes "<sha>  <path>`n" lines' \
  'grep -qF "[Array]::Sort(\$rels, [StringComparer]::Ordinal)" "$W/setup.ps1" && grep -qF "(Get-Sha256 \$byRel[\$rel]) + '"'"'  '"'"' + \$rel + \"\`n\"" "$W/setup.ps1"'

# The audit refuses planted problems in a copy of the Windows package.
audit_copy() {  # $1 = name, $2 = command run in the copy; prints the audit output
  rm -rf "$TMP/plant"; cp -a "$W" "$TMP/plant"
  (cd "$TMP/plant" && eval "$2")
  python3 -I "$REPO/tools/release/audit.py" "$TMP/plant" --private "$TMP/private.txt" \
    --linux-setup "$L/linux/setup.sh" > "$TMP/plant.log" 2>&1 && return 1
  grep -q "$3" "$TMP/plant.log"
}
check 'audit refuses a DLL in the Windows package' \
  'audit_copy dll "printf MZ > bin/SDL3.dll" "HIT files: bin/SDL3.dll: a third-party DLL"'
check 'audit refuses shader-replace in the Windows package' \
  'audit_copy sr "mkdir -p bin/shader-replace && printf x > bin/shader-replace/0123456789abcdef.pixel.dxil" "HIT files: bin/shader-replace/0123456789abcdef.pixel.dxil: a translated or replacement shader"'
check 'audit refuses an LF-only .bat' \
  'audit_copy lf "sed -i \"s/\r$//\" play.bat" "HIT text: play.bat: not CRLF"'
check 'audit refuses non-ASCII in setup.ps1' \
  'audit_copy ascii "printf \"# caf\xc3\xa9\r\n\" >> setup.ps1" "HIT text: setup.ps1: not pure ASCII"'
check 'audit refuses a README-WINDOWS.txt without the warning line' \
  'audit_copy readme "sed -i 1d README-WINDOWS.txt" "HIT text: README-WINDOWS.txt: its first line"'
check 'audit refuses a pin that differs from linux/setup.sh' \
  'audit_copy pin "sed -i s/66844f10251cc1c10619ed5d8e4e3224f564900ee6d69ba87d63de782addae40/66844f10251cc1c10619ed5d8e4e3224f564900ee6d69ba87d63de782addae41/ setup.ps1 THIRD-PARTY.txt" "HIT pins: setup.ps1: linux/setup.sh pins 66844f10"'
check 'audit refuses a download URL that differs from linux/setup.sh' \
  'audit_copy url "sed -i s#release-3.4.20/SDL3#release-3.4.21/SDL3# setup.ps1" "HIT pins: setup.ps1: setup.ps1 downloads https://github.com/libsdl-org/SDL/releases/download/release-3.4.21"'
check 'audit refuses a Linux file in the Windows package' \
  'audit_copy sh "cp \"$L/play.sh\" play.sh" "HIT files: play.sh: not in the allowlist"'

# The names check: planted names (written ROT13 here, as in audit.py, so this
# file does not name them either), and plain English it must let pass.
rot13() { tr 'A-Za-z' 'N-ZA-Mn-za-m' <<< "$1"; }
SHORT="$(rot13 'TGN IV')"
FULL="$(rot13 'Tenaq Gursg Nhgb')"
PUB="$(rot13 'Ebpxfgne Tnzrf')"
plant_ps1() { printf '# D:\\Games\\%s\r\n' "$SHORT" >> setup.ps1; }
plant_exe() { printf '\0%s\0' "$PUB" >> bin/larp.exe; }
plant_readme() { printf '%s\n' "${FULL^^}" >> README.txt; }
check 'audit refuses the short title in setup.ps1 (Windows)' \
  'audit_copy name1 plant_ps1 "HIT names: setup.ps1: names the game"'
check 'audit refuses the publisher in the exe strings (Windows)' \
  'audit_copy name2 plant_exe "HIT names: bin/larp.exe: names the game"'
lin_copy() {  # like audit_copy, for the Linux package
  rm -rf "$TMP/lplant"; cp -a "$L" "$TMP/lplant"
  (cd "$TMP/lplant" && eval "$2")
  python3 -I "$REPO/tools/release/audit.py" "$TMP/lplant" --private "$TMP/private.txt" > "$TMP/lplant.log" 2>&1 && return 1
  grep -q "$3" "$TMP/lplant.log"
}
check 'audit refuses the full title in README.txt (Linux, upper case)' \
  'lin_copy name3 plant_readme "HIT names: README.txt: names the game"'
names_dir() {  # $1 = file content; exit status of --names-only over one planted file
  rm -rf "$TMP/ndir"; mkdir -p "$TMP/ndir/docs"; printf '%s\n' "$1" > "$TMP/ndir/docs/planted.md"
  python3 -I "$REPO/tools/release/audit.py" "$TMP/ndir" --names-only > "$TMP/ndir.log" 2>&1
}
check '--names-only refuses a planted repo file' '! names_dir "Runs $SHORT." && grep -q "HIT names: docs/planted.md" "$TMP/ndir.log"'
check '--names-only lets plain English pass' 'names_dir "Ops that take two sources; git.gtahub.st; an Xbox Series title, from files you supply."'

# The leak patterns another fork shipped (scout 2026-12-08): its Store id, its
# city's pack name, the short form in paths and in edition/comparison phrases.
STORE="$(rot13 '9CYIFFU8849K')"
CITY="$(rot13 'Ivpr Pvgl')"
S="$(rot13 'TGN')"
plant_store() { printf '$StoreId = "%s"\r\n' "$STORE" >> setup.ps1; }
plant_city() { printf '%s Pack\r\n' "$CITY" >> README-WINDOWS.txt; }
check 'audit refuses the Store product id in setup.ps1 (Windows)' \
  'audit_copy name4 plant_store "HIT names: setup.ps1: names the game"'
check 'audit refuses the city pack name in README-WINDOWS.txt (Windows)' \
  'audit_copy name5 plant_city "HIT names: README-WINDOWS.txt: names the game"'
check '--names-only refuses the Store id in lower case' '! names_dir "store id ${STORE,,}" && grep -q "HIT names: docs/planted.md" "$TMP/ndir.log"'
check '--names-only refuses the city written glued' '! names_dir "pack: ${CITY// /}" && grep -q "HIT names: docs/planted.md" "$TMP/ndir.log"'
check '--names-only refuses the city with an underscore' '! names_dir "${CITY// /_}_Pack" && grep -q "HIT names: docs/planted.md" "$TMP/ndir.log"'
for p in 'D:\'"$S"'6' 'D:\Games\'"$S"'6\' "/games/${S}_6/" "$S 6" "${S,,}6.exe" "PC / $S Standard" "$S V style controls"; do
  check "--names-only refuses '$(rot13 "$p")' (ROT13 shown)" \
    '! names_dir "$p" && grep -q "HIT names: docs/planted.md" "$TMP/ndir.log"'
done
check '--names-only lets "vice versa" and a city with no vice pass' 'names_dir "and vice versa; a city map; ViceHook; vice-president"'

# The tree check (package.sh --tree over the repository at REV) covers code
# too: planted names, private patterns and paths under crates/ and apps/ are
# refused, and TREE_OK's exceptions hold only for their own file.
tree_plant() {  # $1 = repo path, $2 = content; exit status of --tree over a copy of the repository with it
  rm -rf "$TMP/tree"; mkdir -p "$TMP/tree"
  git -C "$REPO" archive --format=tar "$REV" | tar -xf - -C "$TMP/tree"
  mkdir -p "$TMP/tree/$(dirname "$1")"; printf '%s\n' "$2" >> "$TMP/tree/$1"
  python3 -I "$REPO/tools/release/audit.py" "$TMP/tree" --tree --private "$TMP/tree-private.txt" > "$TMP/tree.log" 2>&1
}
printf 'a test pattern\tZZ-NEVER-IN-A-PACK[A]GE-ZZ\na trial pattern\t(?i)TRIAL_[A-Z_]+\n' > "$TMP/tree-private.txt"
# The planted texts are put together here, so this file's own text matches
# none of them (it is in the tree the check reads).
P_PRIV="ZZ-NEVER-IN-A-PACK""AGE-ZZ"
P_HOME="/ho""me/someone/src"
P_RUNNER='let p = r"Z:\''game\x.exe";'
P_TRIAL="trial""_unique_id"
check '--tree passes the repository as it is' 'tree_plant crates/larp-core/src/planted.rs "// nothing"'
check '--tree refuses a name in a test fn under crates/' \
  '! tree_plant crates/larp-hle/src/planted.rs "fn flies_with_${S,,}_vi_keys() {}" && grep -q "HIT names: crates/larp-hle/src/planted.rs" "$TMP/tree.log"'
check '--tree refuses a private pattern in a comment under crates/' \
  '! tree_plant crates/larp-gpu/src/planted.rs "/// see $P_PRIV" && grep -q "HIT strings: crates/larp-gpu/src/planted.rs: a test pattern" "$TMP/tree.log"'
check '--tree refuses a /home path in a doc comment under apps/' \
  '! tree_plant apps/larp/src/planted.rs "//! built in $P_HOME" && grep -q "HIT strings: apps/larp/src/planted.rs: a /home path" "$TMP/tree.log"'
check '--tree refuses a runner path in a test under crates/' \
  '! tree_plant crates/larp-hle/src/planted.rs "$P_RUNNER" && grep -q "HIT strings: crates/larp-hle/src/planted.rs: a runner path" "$TMP/tree.log"'
check '--tree: the Store licence fields pass only in xstore.rs' \
  '! tree_plant crates/larp-hle/src/planted.rs "$P_TRIAL" && grep -q "HIT strings: crates/larp-hle/src/planted.rs: a trial pattern" "$TMP/tree.log" && ! grep -q "xstore.rs" "$TMP/tree.log"'
check '--tree refuses a name in a file with no extension under tests/' \
  '! tree_plant tests/planted "${S}6" && grep -q "HIT names: tests/planted" "$TMP/tree.log"'
check '--tree refuses without the private list' \
  '! python3 -I "$REPO/tools/release/audit.py" "$TMP/tree" --tree > "$TMP/tree.log" 2>&1 && grep -q "private pattern list is missing" "$TMP/tree.log"'

printf '%d passed, %d failed\n' "$PASS" "$FAIL"
[[ "$FAIL" -eq 0 ]]
