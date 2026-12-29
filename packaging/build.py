"""Offline Windows release. Run from a Git checkout using Python 3.11+."""
from pathlib import Path
import hashlib
import json
import os
import re
import subprocess
import tempfile
import time
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
ARCH = 'x86_64-pc-windows-msvc'
TARGET = Path('target/full-x64')
DIST = Path('target/distribution')
PACK = Path('packaging')


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def scan(name, data):
    lower = data.lower()
    for value in (str(ROOT), str(Path.home()), str(ROOT).replace('\\', '/'),
                  Path.home().as_posix()):
        for encoding in ('utf8', 'utf-16le'):
            check(value.lower().encode(encoding) not in lower, f'local path in {name}')
    check(not re.search(rb'-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----|ghp_\w{36}|sk-proj-[\w-]{40,}', data),
          f'credential marker in {name}')


def read(path):
    check(path.is_file() and path.absolute() == path.resolve(), f'unsafe input {path}')
    data = path.read_bytes()
    scan(path, data)
    return data


def checksums(entries):
    return ''.join(f'{digest(data)}  {name}\n' for name, data in sorted(entries.items())).encode()


def archive(folder, name, entries):
    check(len(entries) == len(set(k.casefold() for k in entries)), 'duplicate filename')
    file = folder / (name + '.zip')
    with zipfile.ZipFile(file, 'x', compression=zipfile.ZIP_DEFLATED, compresslevel=5) as out:
        for key, data in sorted(entries.items()):
            check(not Path(key).anchor and '..' not in Path(key).parts and '\\' not in key,
                  f'unsafe member {key}')
            out.writestr(name + '/' + key, data)
    with zipfile.ZipFile(file) as test:
        check(len(test.namelist()) == len(entries), 'archive length')
        for key, data in entries.items():
            check(test.read(name + '/' + key) == data, f'archive mismatch {key}')


def dependencies():
    rows = (PACK / 'licenses/Rust-dependencies.txt').read_text(encoding='utf-8').splitlines()[2:]
    pinned = {(n, v): h for n, v, _, _, h in (r.split(' | ') for r in rows)}
    lock = tomllib.loads(Path('Cargo.lock').read_text(encoding='utf8'))
    registry = {(p['name'], p['version']): p['checksum'] for p in lock['package'] if 'checksum' in p}
    tree = subprocess.check_output(['cargo', 'tree', '--offline', '--locked', '--target', ARCH,
                                    '-p', 'xserial-lab', '-e', 'normal,build', '--prefix', 'none',
                                    '--format', '{p}']).decode()
    for line in tree.splitlines():
        name, version, *_ = line.split()
        key = name, version.lstrip('v')
        if key in registry:
            check(key in pinned, f'update license inventory for {key}')
    cache = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo')) / 'registry/cache'
    for key, checksum in pinned.items():
        check(registry.get(key) == checksum, f'update lock or inventory for {key}')
        name = '-'.join(key) + '.crate'
        path = next(cache.glob('index.crates.io-*/' + name), None)
        check(path is not None, f'missing Cargo cache {name}')
        data = path.read_bytes()
        check(digest(data) == checksum, f'crate mismatch {name}')
        yield 'registry-sources/' + name, data


def main():
    os.chdir(ROOT)
    env = os.environ.copy()
    check(not any(x in env for x in ('RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS')),
          'unexpected rustflags')
    env['CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS'] = (
        f'-C target-feature=+crt-static --remap-path-prefix={Path.home()}=builder '
        f'--remap-path-prefix={ROOT}=xSerial -C link-arg=/PDBALTPATH:%_PDB%')
    subprocess.run(['cargo', 'build', '--offline', '--locked', '--release', '-p', 'xserial-lab',
                    '--bin', 'xserial', '--bin', 'xserial-trice', '--target', ARCH,
                    '--target-dir', TARGET], env=env, check=True)
    app = {'xserial-trice.portable': b'', 'README.txt': read(PACK / 'README.txt'),
           'xserial.appearance.json': read(PACK / 'preset.json')}
    cfg = json.loads(app['xserial.appearance.json'])
    check(set(cfg) == set('theme ui mono body log zoom optics performance'.split())
          and not cfg['optics'].get('media_key') and not cfg['performance'].get('adapter')
          and not re.search(r'[/\\]|://', json.dumps(cfg)), 'nonportable preset')
    for name in ('xserial.exe', 'xserial-trice.exe'):
        data = read(TARGET / ARCH / 'release' / name)
        check(data.startswith(b'MZ'), name)
        app[name] = data
    inputs = json.loads(read(PACK / 'inputs.json'))
    check({'assets/spectrum/' + k for k in ('preview.jpg', 'Prism-Spectrum.mp4',
          'Prism-Spectrum-30.mp4')} | {'trice.exe', 'licenses/Codex-Prism/NOTICE',
          'licenses/Codex-Prism/LICENSE', 'licenses/Rust-licenses.zip'} <= inputs.keys(),
          'missing resources')
    for name, expected in inputs.items():
        check(name == 'trice.exe' or name.startswith(('licenses/', 'assets/spectrum/')), name)
        check(not Path(name).anchor and '..' not in Path(name).parts, name)
        data = read((Path('resources') if name.startswith('assets/') else PACK) / name)
        check(digest(data) == expected, f'changed input {name}')
        app[name] = data
    app['SHA256SUMS.txt'] = checksums(app)
    paths = subprocess.check_output(['git', 'ls-files', '-z', '--', 'Cargo.toml', 'Cargo.lock',
        '.cargo/config.toml', 'src-gpui', 'crates', 'vendor', 'resources/icons',
        'tools/trice-lab/fixtures', 'tools/trice-simulator/fixtures']).decode().split('\0')
    source = {}
    for name in filter(None, paths):
        check(not name.endswith(('.log', '.pdb', '.exe', '.bak', '.xlog', '.tmp', '.dmp'))
              and ('/' + name).find('/target/') == -1, name)
        source[name] = read(Path(name))
    for name in ['inputs.json', 'README.txt', 'preset.json', 'BUILD.txt', 'build.py']:
        source['packaging/' + name] = read(PACK / name)
    for name in inputs:
        if name != 'trice.exe':
            source[('resources/' if name.startswith('assets/') else 'packaging/') + name] = app[name]
    source['BUILD.txt'] = source['packaging/BUILD.txt']
    source.update(dependencies())
    source['SHA256SUMS.txt'] = checksums(source)
    DIST.mkdir(parents=True, exist_ok=True)
    dest = DIST / time.strftime('xSerial-%Y%m%d-%H%M%S')
    with tempfile.TemporaryDirectory(dir=DIST, prefix='.pack-') as tmp:
        out = Path(tmp) / 'verified'
        out.mkdir()
        archive(out, 'xSerial-Full-win-x64', app)
        archive(out, 'xSerial-Source', source)
        (out / 'SHA256SUMS.txt').write_bytes(checksums({p.name: p.read_bytes() for p in out.glob('*.zip')}))
        out.rename(dest)
    print(dest, len(app), len(source))


if __name__ == '__main__':
    main()
