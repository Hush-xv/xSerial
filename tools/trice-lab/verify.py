"""Run the standalone Windows Trice experiment. No serial transport or application imports."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
from pathlib import Path
import socket
import struct
import subprocess as sp
from threading import Barrier, Thread
import time

import psutil

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / 'target/trice-lab'
TRICE = BIN / 'bin/trice_tool_windows_amd64/trice.exe'
XLOG = ROOT / 'target/release/xlog-lab.exe'
FLAGS = ['-logFormat', 'json', '-hs', 'off', '-showID', '%d', '-i', 'til.json']
PROFILE = dict(decoder='trice-2.0.0', encoding='TREX', framing='COBS', endian='little')
TEMPLATES = ('Sample', 'Status', 'Reading')
FILES = ('til.json', 'li.json')


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def save(path, value):
    path.write_text(json.dumps(value, indent=2), encoding='utf-8')


def load(path):
    return json.loads(path.read_bytes())


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def run(folder, *args):
    result = sp.run(args, cwd=folder, capture_output=True, timeout=15, stdin=sp.DEVNULL)
    check(result.returncode == 0, (args, result.returncode, result.stderr[:500], result.stdout[:200]))
    return result


def bind(folder, names, step):
    src = folder / 'app/main.c'
    if not src.exists():
        src.parent.mkdir(parents=True)
        for file in FILES:
            save(folder / file, {})
    includes = (src.read_text().split('void report')[0] if src.exists()
                else '#include "trice.h"\n')
    code = includes + 'void report(int seq) {\n'
    code += ''.join('    trice("info:' + name + ' {}", seq);\n' for name in names)
    src.write_text(code + '}\n', encoding='ascii')
    args = [TRICE, 'bind', '-src', 'app', '-genDir', 'generated', '-til', 'til.json',
            '-li', 'li.json', '-IDMin', '1000', '-IDMax', '1999', '-IDMethod', 'upward']
    result = run(folder, *args)
    step_dir = folder / step
    step_dir.mkdir()
    sidecar, = (p for p in (folder / 'generated').glob('trice_sidecar*.h')
                if f'"{p.name}"' in src.read_text())
    paths = [src, sidecar, *(folder / file for file in FILES)]
    for path in paths:
        (step_dir / path.name).write_bytes(path.read_bytes())
    (step_dir / 'bind.txt').write_bytes(result.stdout + result.stderr)
    before = [digest(p) for p in paths]
    run(folder, *args)
    check(before == [digest(p) for p in paths], 'unstable repeated bind')
    til, li = (load(folder / f) for f in FILES)
    active = {}
    for name in names:
        line = next(i for i, s in enumerate(src.read_text().splitlines(), 1) if name in s)
        ids = [key for key in li if li[key]['Line'] == line
               and til[key]['Strg'] == 'info:' + name + ' {seq}']
        check(len(ids) == 1 and f'iD({ids[0]}u)' in sidecar.read_text(), (name, til, li))
        active[name] = int(ids[0])
    check(len(set(active.values())) == len(names) == sidecar.read_text().count('iD('),
          'duplicate or stale active id')
    return dict(active=active, til=len(til), li=len(li))


def bind_series(root):
    a = root / 'build-a'
    steps = {}
    for stage, names in [('initial', TEMPLATES[:1]), ('added', TEMPLATES[:2]),
                         ('edited', ('Sample', 'Reading')), ('removed', ('Sample',))]:
        steps[stage] = bind(a, names, stage)
    ids = {step['active']['Sample'] for step in steps.values()}
    check(len(ids) == 1, steps)
    b = root / 'build-b'
    steps['other'] = bind(b, ('Other',), 'initial')
    tid = ids.pop()
    check(steps['other']['active']['Other'] == tid, 'missing id collision fixture')
    return steps, tid


def offline(folder, framing='COBS', li='li.json', label='decoded'):
    r = run(folder, TRICE, 'log', '-p', 'FILEBUFFER', '-args', 'capture.bin',
            '-pf', framing, '-li', li, *FLAGS)
    (folder / (label + '.ndjson')).write_bytes(r.stdout)
    (folder / (label + '.stderr')).write_bytes(r.stderr)
    return [json.loads(line) for line in r.stdout.splitlines()], r.stderr


def official(root):
    # v2.0.0 internal/args/structured_test.go, TestReleaseCompatibilityWithV130Dictionaries.
    for mode, fmt, want in [('classic', 'count=%d', {}), ('named', 'value={x}', {'x': 7})]:
        folder = root / mode
        folder.mkdir()
        save(folder / 'til.json', {'100': {'Type': 'TRICE32_1', 'Strg': 'msg:' + fmt + r'\n'}})
        (folder / 'capture.bin').write_bytes(bytes.fromhex('64 40 c0 04 07 00 00 00'))
        rows, err = offline(folder, 'none', 'off')
        check(not err and len(rows) == 1 and rows[0]['id'] == 100 and
              rows[0]['message'] == fmt.split('=')[0] + '=7\n' and
              rows[0].get('fields', {}) == want, (rows, err))


def packet(tid, value, cycle):
    # One short, unstamped 32-bit TREX event. COBS for <254 bytes only.
    wire = struct.pack('<HBBi', 0x4000 | tid, (0xc0 + cycle) & 255, 4, value)
    return b''.join(bytes([len(part) + 1]) + part for part in wire.split(b'\0')) + b'\0'


def build_id(manifest):
    body = {k: v for k, v in manifest.items() if k != 'build'}
    return sha256(json.dumps(body, sort_keys=True).encode()).hexdigest()


def descriptor(folder):
    hashes = {f: digest(folder / f) for f in FILES}
    # A mock firmware identity comes from the lab build, never guessed from a Trice ID.
    manifest = dict(profile=PROFILE, files=hashes, source=digest(folder / 'app/main.c'))
    manifest['build'] = build_id(manifest)
    return manifest


def resolve(registry, identity):
    entry = registry.get(identity)
    if not entry:
        return None
    folder, manifest = entry
    try:
        if manifest['build'] == identity == build_id(manifest) and manifest['profile'] == PROFILE and all(
                digest(folder / f) == manifest['files'][f] for f in FILES):
            return folder
    except (OSError, KeyError, TypeError):
        pass
    return None


def match(root, tid):
    a, b = [root / f'build-{name}' for name in 'ab']
    registry = {}
    for folder in (a, b):
        manifest = descriptor(folder)
        save(folder / 'manifest.json', manifest)
        registry[manifest['build']] = (folder, manifest)
    aid, bid = registry
    save(root / 'registry.json', {key: pair[0].name for key, pair in registry.items()})
    registry = {key: (root / name, load(root / name / 'manifest.json'))
                for key, name in load(root / 'registry.json').items()}
    raw = packet(tid, 7, 0)
    for folder in (a, b):
        (folder / 'capture.bin').write_bytes(raw)
    for identity, expected in [(aid, 'Sample 7'), (bid, 'Other 7'), (aid, 'Sample 7')]:
        selected = resolve(registry, identity)
        check(selected is not None, 'build lookup')
        rows, err = offline(selected)
        check(not err and [r['message'] for r in rows] == [expected], (rows, err))
    check(resolve(registry, 'unknown') is None and resolve(registry, None) is None, 'unknown build')
    check(resolve({aid: (b, registry[aid][1])}, aid) is None, 'wrong dictionary')
    wrong = dict(registry[bid][1], build=aid)
    check(resolve({aid: (b, wrong)}, aid) is None, 'forged build identity')
    for file in FILES:
        bad = root / ('tampered-' + file)
        bad.mkdir()
        for f in FILES:
            (bad / f).write_bytes(b'{}' if f == file else (a / f).read_bytes())
        check(resolve({aid: (bad, registry[aid][1])}, aid) is None, file)
    return aid


def validate(row, tid, value):
    check(row['id'] == tid and row['level'] == 'INFO' and row['message'] == f'Sample {value}'
          and row['fields'] == {'seq': value} and row['file'] == 'main.c'
          and row['line'] == 4, (value, row))


def copy_profile(src, dest):
    dest.mkdir()
    for name in (*FILES, 'manifest.json'):
        (dest / name).write_bytes((src / name).read_bytes())


def check_diagnostics(data, fault):
    if fault:
        # Removing a byte still leaves a legal COBS stream here, but a short TREX payload.
        expected = (b'inconsistent COBS buffer', b'unsupported short non-X0 packet size 7',
                    b'unknown ID  16000')
        check(all(data.count(k) == 1 for k in expected) and data.count(b'ERROR:') == 2
              and data.count(b'WARNING:') == 1, data[:500])
    else:
        check(not data, data[:500])


def live(folder, tid, lane, count, barrier=None, fault=False):
    first = lane * 1000000
    values = range(first, first + count)
    frames = [packet(tid, v, i) for i, v in enumerate(values)]
    if fault:
        broken = packet(tid, 42, 0)
        frames[1:1] = [b'\xff\x02\0', broken[:2] + broken[3:], packet(16000, 7, 0)]
    raw = b''.join(frames)
    (folder / 'capture.bin').write_bytes(raw)
    sent, received, lines, blocks = [], [], [], []
    with socket.socket() as server, (folder / 'live.stderr').open('wb') as err:
        server.bind(('127.0.0.1', 0))
        server.listen(1)
        server.settimeout(6)
        endpoint = '127.0.0.1:%d' % server.getsockname()[1]
        args = [TRICE, 'log', '-p', 'TCP4', '-args', endpoint, '-pf', 'COBS', '-li', 'li.json', *FLAGS]
        with sp.Popen(args, cwd=folder, stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=err) as proc:
            def read():
                for line in proc.stdout:
                    received.append(time.perf_counter_ns())
                    lines.append(line)
                    if len(lines) > count:
                        break

            reader = Thread(target=read)
            reader.start()
            try:
                worker = psutil.Process(proc.pid)
                conn, _ = server.accept()
                with conn:
                    conn.settimeout(5)
                    conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                    if barrier:
                        barrier.wait(12)
                    start = time.perf_counter_ns()
                    epoch = time.time_ns() - start
                    def send(data, records):
                        now = time.perf_counter_ns()
                        blocks.append([epoch + now, len(data)])
                        sent.extend([now] * records)
                        conn.sendall(data)

                    if barrier:
                        # 100 records / 10 ms per lane. Keep all four decoders alive together.
                        for i in range(0, count, 100):
                            time.sleep(max(0, (start + i * 100000 - time.perf_counter_ns()) / 1e9))
                            batch = frames[i:i + 100]
                            send(b''.join(batch), len(batch))
                    else:
                        for pos, byte in enumerate(frames[0]):
                            send(bytes([byte]), int(pos == 0))
                            time.sleep(.002)
                        send(b''.join(frames[1:]), count - 1)
                    deadline = time.monotonic() + 5
                    while len(lines) < count and time.monotonic() < deadline and proc.poll() is None:
                        time.sleep(.002)
                    time.sleep(.05)
                    cpu = worker.cpu_times()
                    peak = worker.memory_info().peak_wset
            finally:
                # TCP4 keeps waiting after EOF. Stop only this run's own decoder.
                if proc.poll() is None:
                    proc.terminate()
                proc.wait(timeout=5)
                reader.join(5)
    (folder / 'events.ndjson').write_bytes(b''.join(lines))
    check(len(lines) == count, (folder, 'record count', len(lines), count))
    for value, line in zip(values, lines, strict=True):
        validate(json.loads(line), tid, value)
    diag = (folder / 'live.stderr').read_bytes()
    check_diagnostics(diag, fault)
    pairs = [(epoch + s, epoch + r) for s, r in zip(sent, received, strict=True)]
    save(folder / 'blocks.json', blocks)
    save(folder / 'event_times.json', [r for _, r in pairs])
    latency = sorted((r - s) / 1e6 for s, r in pairs)
    check(latency[0] >= 0, 'clock error')
    return dict(records=count, raw_bytes=len(raw), duration_s=round((received[-1]-start)/1e9, 4),
                cpu_s=round(cpu.user + cpu.system, 4), peak_working_set_MiB=round(peak/1048576, 2),
                latency_ms={str(p): round(latency[(p * count - 1)//100], 3) for p in (50,95,99,100)})


def archive(root, source, name, mode='pack', fault=False):
    file = root / (name + '.xlog')
    dest = root / (name + '-replay')
    run(root, XLOG, mode, source, file)
    if name == 'sample':
        preview = run(root, XLOG, 'view', file).stdout
        check([line.split(b'  ', 1)[1] for line in preview.splitlines()] ==
              [f'[INFO]  Sample {i}'.encode() for i in range(16)], 'standalone preview')
        (root / 'preview.txt').write_bytes(preview)
    info = run(root, XLOG, 'unpack', file, dest).stdout.decode().strip()
    for f in (*FILES, 'manifest.json', 'capture.bin'):
        check(digest(source / f) == digest(dest / f), ('roundtrip', f))
    check(load(source / 'blocks.json') == load(dest / 'blocks.json'), 'block mismatch')
    if mode != 'compact':
        check(digest(source / 'events.ndjson') == digest(dest / 'events.ndjson'), 'event mismatch')
        check(load(source / 'event_times.json') == load(dest / 'event_times.json'), 'time mismatch')
    else:
        check(not (dest / 'events.ndjson').stat().st_size, 'expected raw only')
    meta = load(dest / 'manifest.json')
    check(resolve({meta['build']: (dest, meta)}, meta['build']) == dest, 'embedded profile')
    _, err = offline(dest)
    check_diagnostics(err, fault)
    check(digest(dest / 'decoded.ndjson') == digest(source / 'events.ndjson'),
          ('re-decode mismatch', err[:200]))
    return dict(size=file.stat().st_size, raw_sha256=digest(dest / 'capture.bin'), index=info)


def main():
    root = ROOT / 'evidence' / ('trice-' + time.strftime('%Y%m%d-%H%M%S'))
    root.mkdir(parents=True)
    print(root, flush=True)
    check(digest(TRICE) == '5efbba3896d2e60120b7eb7bbcf18e0eceabef49070c2a5ddb37bc8c8152a047',
          'expected official Windows amd64 v2.0.0 binary')
    report = dict(tool=run(root, TRICE, 'version').stdout.decode().strip())

    def record(key, value):
        report[key] = value
        save(root / 'results.json', report)
        print(key, value, flush=True)

    a = root / 'build-a'
    steps, tid = bind_series(root)
    record('A_bind', steps)
    official(root)
    unknown = root / 'unknown'
    unknown.mkdir()
    for f in FILES:
        (unknown / f).write_bytes((a / f).read_bytes())
    (unknown / 'capture.bin').write_bytes(packet(16000, 7, 0))
    rows, diag = offline(unknown)
    check(not rows, 'unknown id yielded event')
    record('B_offline', dict(official=2, unknown_events=len(rows), unknown_stderr_bytes=len(diag)))
    for name in ('clean', 'damaged'):
        dest = root / name
        dest.mkdir()
        for f in FILES:
            (dest / f).write_bytes((a / f).read_bytes())
        record('C_' + name, live(dest, tid, 0, 16, fault=name == 'damaged'))
    record('D_match', match(root, tid))
    for name in ('clean', 'damaged'):
        (root / name / 'manifest.json').write_bytes((a / 'manifest.json').read_bytes())
    record('E_mcap', archive(root, root / 'clean', 'sample'))
    record('E_damaged', archive(root, root / 'damaged', 'recovery', fault=True))
    barrier = Barrier(4)
    with ThreadPoolExecutor(max_workers=4) as pool:
        futures = []
        for i in range(4):
            folder = root / f'lane-{i}'
            copy_profile(a, folder)
            futures.append(pool.submit(live, folder, tid, i, 50000, barrier))
        record('F_concurrent', [f.result() for f in futures])
    for mode in ('plain', 'pack', 'compact'):
        record('F_' + mode, archive(root, root / 'lane-0', 'stress-' + mode, mode))


if __name__ == '__main__':
    main()
