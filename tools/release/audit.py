#!/usr/bin/env python3
"""Audit a Warp release package before it is published.

  audit.py PKG_DIR --private FILE [--zip ZIP] [--setup SETUP] [--kind linux|windows]
           [--linux-setup linux/setup.sh]
  audit.py --tree DIR --private FILE
                                 (the names and strings checks over every file in DIR)
  audit.py --names-only DIR      (only the names check, over every file in DIR)

PKG_DIR is the unpacked package (the folder that holds README.txt, or
README-WINDOWS.txt for the Windows package; --kind, by default the one whose
setup the folder has: setup.ps1 = windows). Every
check below runs; each problem is printed as one "HIT" line. Exit status 0
when there is none ("PASS"), 1 when there is any ("REFUSED"), 2 on bad
arguments. tools/release/package.sh refuses to publish on exit status 1.

Checks (release design 2026-12-07, section 4):
  files     the file list is exactly the allowlist below: nothing missing,
            nothing more. Named refusals for what must never ship: game
            data, translated or replacement shaders, pipeline caches,
            bench / seed / prewarm records, profiles (.env), other
            projects' DLLs (vkd3d, DXVK, dxgi, d3d12, d3dcompiler) and any
            third-party DLL (setup.sh fetches those, design D2).
  binaries  only bin/larp.exe is a Windows or ELF binary.
  strings   no private path or id in any file, as ASCII/UTF-8 and as
            UTF-16LE strings, also with '_' read as '/' or '-' (paths
            made into symbol names): /home/<name> and /mnt/<name> paths, the
            runner's Z:\\ folders, scratch paths, and every pattern of the
            private list (--private, or LARP_AUDIT_PRIVATE).
  text      *.sh: no CRLF, executable, `bash -n` passes. Windows package:
            its text files (*.bat, *.ps1, *.txt, *.ini; not LICENSE) are pure
            ASCII with CRLF line ends, and README-WINDOWS.txt's first line
            says the package is experimental and untested.
  sums      SHA256SUMS lists every other file once, with its right hash.
  licence   LICENSE is the GPL version 3 text.
  pins      every SHA-256 setup.sh (Windows: setup.ps1) pins appears in
            THIRD-PARTY.txt. Windows, with --linux-setup: setup.ps1 pins
            exactly the SHA-256 values and download URLs that the Linux
            setup.sh pins (less the Linux-only d3dcompiler_47 update and the
            Agility SDK, which this larp.exe does not use on Windows).
  zip       (with --zip) the zip holds exactly the package's files, with
            the same bytes.
  names     no file names the game or its publisher or developer: the
            title in any spelling (full, short, with or without a numeral,
            also in paths), its city (pack names), its Microsoft Store
            product id and the company names, case-insensitive, as whole
            words, in the
            text files and in the exe's ASCII and UTF-16 strings. The
            package says "an Xbox Series title, from files you supply".
            --names-only runs this check alone over a folder.
  tree      (--tree) the names and strings checks over every file of a
            folder: package.sh exports the whole repository at REV there
            (code in crates/ and apps/, docs, tests, scripts, release
            texts), so no source file names the game or a private path,
            id or name either. TREE_OK below lists the few matches that
            are not private, each for one file.
"""
import codecs
import argparse
import hashlib
import os
import re
import stat
import subprocess
import sys
import zipfile

ALLOWED = {
    'README.txt',
    'LICENSE',
    'THIRD-PARTY.txt',
    'SHA256SUMS',
    'larp-options.ini',
    'play.sh',
    'linux/common.sh',
    'linux/run.sh',
    'linux/setup.sh',
    'linux/config.example.env',
    'bin/larp.exe',
}
EXECUTABLE = {'play.sh', 'linux/common.sh', 'linux/run.sh', 'linux/setup.sh'}
BINARY_OK = {'bin/larp.exe'}

# The Windows package (experimental; D1 reversed for Windows only, 2026-12-08).
ALLOWED_WINDOWS = {
    'README-WINDOWS.txt',
    'LICENSE',
    'THIRD-PARTY.txt',
    'SHA256SUMS',
    'larp-options.ini',
    'setup.ps1',
    'setup.bat',
    'play.bat',
    'bin/larp.exe',
}
# Text files that must be pure ASCII with CRLF line ends (Windows PowerShell
# 5.1 reads a .ps1 without a byte order mark in the ANSI code page; cmd.exe
# misreads labels in LF-only .bat files).
WINDOWS_TEXT = re.compile(r'\.(bat|ps1|txt|ini)$')
# linux/setup.sh pins that do not apply on Windows: the 2013 d3dcompiler_47.dll
# it recognises (a hash it refuses) and the Windows SDK cab's DLL it puts in
# its place (Windows has its own d3dcompiler_47.dll).
LINUX_ONLY_PINS = {
    'e994847e01a6f1e4cbdc5a864616ac262f67ee4f14db194984661a8d927ab7f4',
    '3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914',
}
# linux/setup.sh variables holding a download URL that setup.ps1 leaves out.
LINUX_ONLY_URL_VARS = {'AGILITY_URL'}

# (why, regex over the package-relative path, lower case)
FORBIDDEN_PATHS = [
    ('game data', r'\.(rpf|ttpf|xvd|xvc|msixvc)$|(^|/)game_[^/]*$|(^|/)ttdb_[^/]*$'),
    ('a save or the title\'s data', r'(^|/)(saves?|larp-data|data)/'),
    ('a translated or replacement shader', r'\.(dxil|dxbc|hlsl|spv|cso|interface|views)$|(^|/)shader-replace(/|$)|(^|/)shaders/'),
    ('a pipeline or shader cache', r'(^|/)(cache|larp-cache|pipelines|gl-shader-cache)(/|$)|drawn-pipelines\.txt$|\.(blob|pso)$'),
    ('a bench, seed or prewarm record', r'(^|/)bench(/|$)|(^|/)route-[^/]*$|seed|prewarm'),
    ('a profile or overlay (.env)', r'\.env$'),
    ('another project\'s graphics DLL', r'(^|/)(vkd3d|dxvk|d3d12|d3d11|dxgi|d3dcompiler|nvapi)[^/]*$'),
    ('a third-party DLL (setup.sh fetches them, design D2)', r'\.(dll|so|so\.\d+)$'),
    ('a mod', r'(^|/)(mods|vicehook|vicemenu|modelswap)(/|$)'),
    ('run evidence', r'(^|/)(runs|captures|logs?)(/|$)|\.(log|png|jpg|csv)$'),
]
# The one .env file allowed: upstream's commented template for ~/.config/larp/linux.env.
ENV_OK = {'linux/config.example.env'}

# (what, regex over the strings, allowlist regexes for matches that are not private)
# Generic patterns only. The names, ids and addresses that must never ship are
# themselves private, so they are not written here: they come from a local
# file (--private), one "<what><TAB><regex>" per line, '#' comments. Without
# that file the audit refuses.
PRIVATE_STRINGS = [
    ('a /home path', r'/home/[A-Za-z0-9_.-]+', [r'^/home/abuild$']),
    ('a /mnt path', r'/mnt/[A-Za-z0-9_.-]+', []),
    ('a runner path', r'(?i)Z:\\\\?(state|binx|game)\b', []),
    ('a scratch path', r'/tmp/claude|\.claude/', []),
]
# /home/abuild/rpmbuild/BUILD/mingw64-...: openSUSE's public build path of the
# MinGW runtime and libstdc++ linked into larp.exe (assert strings).

# The tree check's allowlist: (repository path, regex over the whole match,
# why it is not private). Only that file, only those matches.
TREE_OK = [
    ('tools/release/audit.py', r'^(/tmp/claude|\.claude/)$',
     "the strings check's own scratch-path pattern above"),
    ('crates/larp-hle/src/modules/xstore.rs', r'^(is_)?trial_(owned_by_this_user|seconds_remaining|unique_id)$',
     "the Store licence's public field names (XStoreGameLicense)"),
]

# The names check (public). The words are kept ROT13-encoded so that this
# file does not name them itself: decode with codecs.decode(w, 'rot13').
def _w(s):
    return codecs.decode(s, 'rot13')


_SEP = r'[\s._-]*'
GAME_NAMES = re.compile(
    r'(?i)(?<![A-Za-z0-9])(?:'
    + _w('tgn') + r'(?:' + _SEP + r'(?:vi|iv|v|6|5|' + _w('bayvar') + r'))?'   # short form, with a numeral
    + r'|' + _w('tenaq') + _SEP + _w('gursg') + _SEP + _w('nhgb')                 # full title
    + r'|' + _w('ebpxfgne') + r'(?:' + _SEP + r'(?:' + _w('tnzrf') + r'|' + _w('abegu') + r'))?'  # publisher / developer
    + r'|' + _w('gnxr') + r'-?' + _w('gjb') + r'(?:' + _SEP + _w('vagrenpgvir') + r')?'  # its parent ("take two" as two words is plain English)
    + r'|' + _w('ivpr') + _SEP + _w('pvgl')                                          # its city (DLC/pack names use it)
    + r'|' + _w('9CYIFFU8849K')                                                      # its Microsoft Store product id
    + r')(?![A-Za-z0-9])')
# The short form also catches its path spellings (glued, space, '_', '.', '-'
# before the numeral: D:\Games\<short><6>) and its edition and comparison
# phrases ("<short> Standard", "<short> <V> style"), since the bare short form
# is itself a hit.


def name_hits(data):
    """(found, context) for each distinct name in the file's strings."""
    seen = set()
    for s in strings_of(data):
        for m in GAME_NAMES.finditer(s):
            found = m.group()
            if found.lower() in seen:
                continue
            seen.add(found.lower())
            yield found, s[max(0, m.start() - 30):m.end() + 30]


# Printable ASCII with UTF-8 letters kept in place (so a word is seen whole).
ASCII_RE = re.compile(rb'(?:[\x20-\x7e]|[\xc2-\xf4][\x80-\xbf]{1,3}){4,}')
UTF16_RE = re.compile(rb'(?:[\x20-\x7e]\x00){4,}')


def variants_of(s):
    """The string, and when it has a '_', the same with each '_' read as '/'
    and as '-'. Tools that turn a path into a symbol name write every '/',
    '-' and '.' as '_': dlltool's import libraries for Rust's raw-dylib
    imports are named after their temporary build path
    (`_head__mnt_<...>_target_<...>_deps_rustcXXXXXX_<dll>_imports_lib`),
    and those names stay in the exe's COFF symbol table."""
    yield s, ''
    if '_' in s:
        yield s.replace('_', '/'), " (written with '_' for '/')"
        yield s.replace('_', '-'), " (written with '_' for '-')"


def string_hits(data, patterns, ok=()):
    """(what, how, found, context) for each distinct private match in the
    file's strings; matches the allow regexes (or ok) accept are skipped."""
    seen = set()
    for s in strings_of(data):
        for v, how in variants_of(s):
            for what, rx, allow in patterns:
                for m in re.finditer(rx, v):
                    found = m.group()
                    if any(re.search(a, found) for a in list(allow) + list(ok)):
                        continue
                    key = (what, found)
                    if key in seen:
                        continue
                    seen.add(key)
                    yield what, how, found, s[max(0, m.start() - 30):m.end() + 30]


def strings_of(data):
    for m in ASCII_RE.finditer(data):
        yield m.group().decode('utf-8', errors='replace')
    for m in UTF16_RE.finditer(data):
        yield m.group().decode('utf-16-le')


def files_of(root):
    out = []
    for dp, dns, fns in os.walk(root):
        dns.sort()
        for f in sorted(fns):
            p = os.path.join(dp, f)
            out.append(os.path.relpath(p, root).replace(os.sep, '/'))
        for d in dns:
            p = os.path.join(dp, d)
            if os.path.islink(p):
                out.append(os.path.relpath(p, root).replace(os.sep, '/'))
    return sorted(out)


def sha256(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def private_patterns(path):
    """The private list: (what, regex, []) per line; None when unreadable."""
    try:
        text = open(path, encoding='utf-8').read()
    except (OSError, TypeError):
        return None
    out = []
    for line in text.splitlines():
        if not line.strip() or line.lstrip().startswith('#'):
            continue
        what, _, rx = line.partition('\t')
        re.compile(rx)
        out.append((what.strip(), rx, []))
    return out


def sh_assignments(text):
    """NAME='value' / NAME="value" lines of a shell script, with ${NAME}
    and $NAME read from the ones before (enough for setup.sh's pins)."""
    values = {}
    for m in re.finditer(r"""^([A-Z][A-Z0-9_]*)=(?:'([^']*)'|"([^"]*)")\s*$""", text, re.M):
        name, single, double = m.group(1), m.group(2), m.group(3)
        if single is not None:
            values[name] = single
        else:
            values[name] = re.sub(r'\$\{?([A-Z][A-Z0-9_]*)\}?', lambda v: values.get(v.group(1), v.group(0)), double)
    return values


def pins_of(text):
    return set(re.findall(r'(?<![0-9a-f])([0-9a-f]{64})(?![0-9a-f])', text))


def audit(root, zip_path=None, setup=None, private=None, kind='linux', linux_setup=None):
    hits = []
    allowed = ALLOWED_WINDOWS if kind == 'windows' else ALLOWED

    def hit(check, path, what):
        hits.append(f'HIT {check}: {path}: {what}')

    extra = private_patterns(private)
    if not extra:
        hit('strings', private or '(none)', 'the private pattern list is missing, unreadable or empty (--private)')
        extra = []
    patterns = PRIVATE_STRINGS + extra

    files = files_of(root)

    # files
    for rel in files:
        full = os.path.join(root, rel)
        if os.path.islink(full):
            hit('files', rel, 'a symbolic link')
        low = rel.lower()
        for why, rx in FORBIDDEN_PATHS:
            if why.startswith('a profile') and rel in ENV_OK:
                continue
            if re.search(rx, low):
                hit('files', rel, why)
        if rel not in allowed:
            hit('files', rel, 'not in the allowlist')
    for rel in sorted(allowed - set(files)):
        hit('files', rel, 'missing')

    for rel in files:
        full = os.path.join(root, rel)
        if os.path.islink(full) or not os.path.isfile(full):
            continue
        with open(full, 'rb') as f:
            data = f.read()

        # binaries
        if (data[:2] == b'MZ' or data[:4] == b'\x7fELF') and rel not in BINARY_OK:
            hit('binaries', rel, 'a Windows or ELF binary')

        # strings
        for what, how, found, ctx in string_hits(data, patterns):
            hit('strings', rel, f'{what}{how}: {found!r} in {ctx!r}')

        # names
        for found, ctx in name_hits(data):
            hit('names', rel, f'names the game or its publisher: {found!r} in {ctx!r}')

        # text
        if rel.endswith('.sh'):
            if b'\r' in data:
                hit('text', rel, 'CRLF line endings')
            if rel in EXECUTABLE and not os.stat(full).st_mode & stat.S_IXUSR:
                hit('text', rel, 'not executable')
            r = subprocess.run(['bash', '-n', full], capture_output=True, text=True)
            if r.returncode != 0:
                hit('text', rel, 'bash -n: ' + r.stderr.strip().replace('\n', ' | '))
        if kind == 'windows' and WINDOWS_TEXT.search(rel.lower()):
            if any(b > 0x7e or (b < 0x20 and b not in (0x09, 0x0a, 0x0d)) for b in data):
                hit('text', rel, 'not pure ASCII')
            if data.count(b'\n') != data.count(b'\r\n') or data.count(b'\r') != data.count(b'\r\n'):
                hit('text', rel, 'not CRLF line ends throughout')
            if not data.endswith(b'\r\n'):
                hit('text', rel, 'no line end at the end')
            if rel == 'README-WINDOWS.txt':
                first = data.split(b'\r\n', 1)[0].lower()
                if b'experimental' not in first or b'untested' not in first:
                    hit('text', rel, 'its first line does not say experimental and untested')

    # sums
    sums_path = os.path.join(root, 'SHA256SUMS')
    if os.path.isfile(sums_path):
        listed = {}
        for n, line in enumerate(open(sums_path, encoding='utf-8', errors='replace'), 1):
            line = line.rstrip('\n')
            m = re.fullmatch(r'([0-9a-f]{64})  (\S.*)', line)
            if not m:
                hit('sums', 'SHA256SUMS', f'line {n} is not "<sha256>  <path>"')
                continue
            if m.group(2) in listed:
                hit('sums', m.group(2), 'listed twice')
            listed[m.group(2)] = m.group(1)
        for rel in files:
            if rel == 'SHA256SUMS':
                continue
            full = os.path.join(root, rel)
            if rel not in listed:
                hit('sums', rel, 'not listed in SHA256SUMS')
            elif os.path.isfile(full) and sha256(full) != listed[rel]:
                hit('sums', rel, 'its SHA-256 differs from SHA256SUMS')
        for rel in listed:
            if rel not in files:
                hit('sums', rel, 'listed in SHA256SUMS but not in the package')

    # licence
    lic = os.path.join(root, 'LICENSE')
    if os.path.isfile(lic):
        head = open(lic, encoding='utf-8', errors='replace').read(400)
        if 'GNU GENERAL PUBLIC LICENSE' not in head or 'Version 3' not in head:
            hit('licence', 'LICENSE', 'not the GPL version 3 text')

    # pins
    if setup and os.path.isfile(setup):
        tp = os.path.join(root, 'THIRD-PARTY.txt')
        third = open(tp, encoding='utf-8').read() if os.path.isfile(tp) else ''
        setup_text = open(setup, encoding='utf-8').read()
        pins = pins_of(setup_text)
        # The 2013 d3dcompiler_47.dll setup.sh recognises in order to replace it: a hash it refuses, not a download.
        pins.discard('e994847e01a6f1e4cbdc5a864616ac262f67ee4f14db194984661a8d927ab7f4')
        name = os.path.basename(setup)
        for p in sorted(pins):
            if p not in third:
                hit('pins', 'THIRD-PARTY.txt', f'{name} pins {p}, which THIRD-PARTY.txt does not list')
        if kind == 'windows' and linux_setup:
            if not os.path.isfile(linux_setup):
                hit('pins', linux_setup, 'the Linux setup.sh to compare with is missing')
            else:
                linux_text = open(linux_setup, encoding='utf-8').read()
                want = pins_of(linux_text) - LINUX_ONLY_PINS
                for p in sorted(want - pins):
                    hit('pins', name, f'linux/setup.sh pins {p}, which {name} does not')
                for p in sorted(pins - want):
                    hit('pins', name, f'{name} pins {p}, which linux/setup.sh does not')
                linux_urls = {v for k, v in sh_assignments(linux_text).items()
                              if v.startswith('https://') and k not in LINUX_ONLY_URL_VARS}
                if any('$' in u for u in linux_urls):
                    hit('pins', 'linux/setup.sh', f'a download URL it could not expand: {sorted(linux_urls)}')
                ps_urls = set(re.findall(r"'(https://[^'\s]*)'", setup_text))
                if re.search(r'"https://', setup_text):
                    hit('pins', name, 'a download URL in double quotes (keep them plain literals)')
                for u in sorted(linux_urls - ps_urls):
                    hit('pins', name, f'linux/setup.sh downloads {u}, which {name} does not')
                for u in sorted(ps_urls - linux_urls):
                    hit('pins', name, f'{name} downloads {u}, which linux/setup.sh does not')

    # zip
    if zip_path:
        try:
            with zipfile.ZipFile(zip_path) as z:
                names = [i.filename for i in z.infolist() if not i.is_dir()]
                tops = {n.split('/', 1)[0] for n in names}
                if len(tops) != 1:
                    hit('zip', zip_path, f'not one top folder: {sorted(tops)}')
                top = next(iter(tops)) + '/' if tops else ''
                inner = sorted(n[len(top):] for n in names)
                for rel in sorted(set(inner) - set(files)):
                    hit('zip', rel, 'in the zip but not in the package folder')
                for rel in sorted(set(files) - set(inner)):
                    hit('zip', rel, 'in the package folder but not in the zip')
                for rel in sorted(set(inner) & set(files)):
                    h = hashlib.sha256(z.read(top + rel)).hexdigest()
                    if h != sha256(os.path.join(root, rel)):
                        hit('zip', rel, 'its bytes in the zip differ from the folder')
        except (OSError, zipfile.BadZipFile) as e:
            hit('zip', zip_path, f'not readable: {e}')

    return files, hits


def names_only(root):
    files = [r for r in files_of(root) if os.path.isfile(os.path.join(root, r))]
    hits = []
    for rel in files:
        with open(os.path.join(root, rel), 'rb') as f:
            data = f.read()
        for found, ctx in name_hits(data):
            hits.append(f'HIT names: {rel}: names the game or its publisher: {found!r} in {ctx!r}')
    return files, hits


def tree(root, private):
    """The names and strings checks over every file under root (the
    repository at a revision), with TREE_OK's per-file exceptions."""
    hits = []
    extra = private_patterns(private)
    if not extra:
        hits.append(f'HIT strings: {private or "(none)"}: the private pattern list is missing, unreadable or empty (--private)')
        extra = []
    patterns = PRIVATE_STRINGS + extra
    files = [r for r in files_of(root) if os.path.isfile(os.path.join(root, r))]
    for rel in files:
        with open(os.path.join(root, rel), 'rb') as f:
            data = f.read()
        ok = [rx for path, rx, _ in TREE_OK if path == rel]
        for what, how, found, ctx in string_hits(data, patterns, ok):
            hits.append(f'HIT strings: {rel}: {what}{how}: {found!r} in {ctx!r}')
        for found, ctx in name_hits(data):
            hits.append(f'HIT names: {rel}: names the game or its publisher: {found!r} in {ctx!r}')
    return files, hits


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('pkg')
    ap.add_argument('--names-only', action='store_true',
                    help='run only the names check over every file in the folder')
    ap.add_argument('--tree', action='store_true',
                    help='run the names and strings checks over every file in the folder (the repository)')
    ap.add_argument('--zip')
    ap.add_argument('--setup', help='the setup to read the pinned hashes from (default: the package\'s '
                    'linux/setup.sh, or setup.ps1 for the Windows package)')
    ap.add_argument('--kind', choices=['linux', 'windows'],
                    help='which package (default: windows when the folder has setup.ps1)')
    ap.add_argument('--linux-setup', help='Windows package: the linux/setup.sh whose pins and URLs setup.ps1 must match')
    ap.add_argument('--private', default=os.environ.get('LARP_AUDIT_PRIVATE'),
                    help='the local list of private patterns (default: $LARP_AUDIT_PRIVATE)')
    a = ap.parse_args()
    if not os.path.isdir(a.pkg):
        print(f'audit: {a.pkg} is not a folder', file=sys.stderr)
        return 2
    if a.names_only:
        files, hits = names_only(a.pkg)
        print(f'audit (names): {len(files)} files in {os.path.basename(os.path.normpath(a.pkg))}')
        for h in hits:
            print(h)
        if hits:
            print(f'REFUSED: {len(hits)} problem(s)')
            return 1
        print('PASS: names')
        return 0
    if a.tree:
        files, hits = tree(a.pkg, a.private)
        print(f'audit (tree): {len(files)} files in {os.path.basename(os.path.normpath(a.pkg))}')
        for h in hits:
            print(h)
        if hits:
            print(f'REFUSED: {len(hits)} problem(s)')
            return 1
        print('PASS: names, strings')
        return 0
    kind = a.kind or ('windows' if os.path.isfile(os.path.join(a.pkg, 'setup.ps1')) else 'linux')
    setup = a.setup or os.path.join(a.pkg, *(['setup.ps1'] if kind == 'windows' else ['linux', 'setup.sh']))
    files, hits = audit(a.pkg, a.zip, setup, a.private, kind, a.linux_setup)
    print(f'audit ({kind}): {len(files)} files in {os.path.basename(os.path.normpath(a.pkg))}'
          + (f' and {os.path.basename(a.zip)}' if a.zip else ''))
    for h in hits:
        print(h)
    if hits:
        print(f'REFUSED: {len(hits)} problem(s)')
        return 1
    print('PASS: files, binaries, strings, names, text, sums, licence, pins' + (', zip' if a.zip else ''))
    return 0


if __name__ == '__main__':
    sys.exit(main())
