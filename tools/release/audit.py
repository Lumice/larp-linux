#!/usr/bin/env python3
"""Audit a larp-linux release package before it is published.

  audit.py PKG_DIR --private FILE [--zip ZIP] [--setup linux/setup.sh]

PKG_DIR is the unpacked package (the folder that holds README.txt). Every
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
  text      *.sh: no CRLF, executable, `bash -n` passes.
  sums      SHA256SUMS lists every other file once, with its right hash.
  licence   LICENSE is the GPL version 3 text.
  pins      every SHA-256 setup.sh pins appears in THIRD-PARTY.txt.
  zip       (with --zip) the zip holds exactly the package's files, with
            the same bytes.
"""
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


def audit(root, zip_path=None, setup=None, private=None):
    hits = []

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
        if rel not in ALLOWED:
            hit('files', rel, 'not in the allowlist')
    for rel in sorted(ALLOWED - set(files)):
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
        seen = set()
        for s in strings_of(data):
            for v, how in variants_of(s):
                for what, rx, allow in patterns:
                    for m in re.finditer(rx, v):
                        found = m.group()
                        if any(re.search(a, found) for a in allow):
                            continue
                        key = (what, found)
                        if key in seen:
                            continue
                        seen.add(key)
                        ctx = s[max(0, m.start() - 30):m.end() + 30]
                        hit('strings', rel, f'{what}{how}: {found!r} in {ctx!r}')

        # text
        if rel.endswith('.sh'):
            if b'\r' in data:
                hit('text', rel, 'CRLF line endings')
            if rel in EXECUTABLE and not os.stat(full).st_mode & stat.S_IXUSR:
                hit('text', rel, 'not executable')
            r = subprocess.run(['bash', '-n', full], capture_output=True, text=True)
            if r.returncode != 0:
                hit('text', rel, 'bash -n: ' + r.stderr.strip().replace('\n', ' | '))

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
        pins = set(re.findall(r'(?<![0-9a-f])([0-9a-f]{64})(?![0-9a-f])', open(setup, encoding='utf-8').read()))
        # The 2013 d3dcompiler_47.dll setup.sh recognises in order to replace it: a hash it refuses, not a download.
        pins.discard('e994847e01a6f1e4cbdc5a864616ac262f67ee4f14db194984661a8d927ab7f4')
        for p in sorted(pins):
            if p not in third:
                hit('pins', 'THIRD-PARTY.txt', f'setup.sh pins {p}, which THIRD-PARTY.txt does not list')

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


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('pkg')
    ap.add_argument('--zip')
    ap.add_argument('--setup', help='linux/setup.sh to read the pinned hashes from (default: the package\'s)')
    ap.add_argument('--private', default=os.environ.get('LARP_AUDIT_PRIVATE'),
                    help='the local list of private patterns (default: $LARP_AUDIT_PRIVATE)')
    a = ap.parse_args()
    if not os.path.isdir(a.pkg):
        print(f'audit: {a.pkg} is not a folder', file=sys.stderr)
        return 2
    setup = a.setup or os.path.join(a.pkg, 'linux', 'setup.sh')
    files, hits = audit(a.pkg, a.zip, setup, a.private)
    print(f'audit: {len(files)} files in {os.path.basename(os.path.normpath(a.pkg))}'
          + (f' and {os.path.basename(a.zip)}' if a.zip else ''))
    for h in hits:
        print(h)
    if hits:
        print(f'REFUSED: {len(hits)} problem(s)')
        return 1
    print('PASS: files, binaries, strings, text, sums, licence, pins' + (', zip' if a.zip else ''))
    return 0


if __name__ == '__main__':
    sys.exit(main())
