"""Independent expectations and strict Go/Rust JSONL comparison."""
from collections import Counter
from itertools import zip_longest
import json
import re
import struct


def require(ok, message):
    if not ok:
        raise ValueError(message)


def rows(data):
    records = [json.loads(line) for line in data.splitlines() if line.strip()]
    require(records and all(isinstance(r, dict) and isinstance(r.get("message"), str)
                            for r in records), "missing or invalid JSON records")
    return records


def timestamp(value, bits):
    # Go pads these decimal strings; Rust uses variable-width groups.
    require(isinstance(value, str) and re.fullmatch(r"[0-9]+(?:,[0-9]{3})*(?:_[0-9]{3})?", value),
            f"invalid ts{bits}: {value!r}")
    n = int(value.replace(",", "").replace("_", ""))
    require(n < 1 << bits, f"ts{bits} overflow")
    return n


def known_message(id_, go, rust):
    if id_ == 1002:
        return go == "中文测试 xSerial 100%%" and rust == "中文测试 xSerial 100%"
    if id_ == 1005:
        return (go == 'escapes: \\"quote\\" \\ tab\tend\n'
                and rust == 'escapes: "quote" \\ tab\tend\n')
    if id_ not in (1048, 1049, 1113):
        return False
    # v2.0.0 prints the integer bit patterns in Go format diagnostics.
    # Recover each IEEE value, including -0. Never whitelist an ID alone.
    bits, fmt, count = {1048: (32, ".6g", 6), 1049: (64, ".9g", 6),
                        1113: (32, ".3f", 4)}[id_]
    pattern = rf"%!{fmt[-1]}\(int{bits}=(-?[0-9]+)\) "
    if not re.fullmatch(f"(?:{pattern}){{{count}}}", go):
        return False
    values = []
    for item in re.findall(pattern, go):
        raw = int(item).to_bytes(bits // 8, "little", signed=True)
        number, = struct.unpack("<f" if bits == 32 else "<d", raw)
        values.append(format(number, fmt))
    return rust == " ".join(values) + " "


def compare(official, native, locations):
    """Exact record order, no ID-based realignment or numerical tolerance."""
    changes = []
    normalized = Counter()
    for i, (go, rust) in enumerate(zip_longest(official, native), 1):
        if go is None or rust is None:
            changes.append(dict(row=i, key="record", go=go, rust=rust, known=False))
            continue
        same_id = go.get("id") == rust.get("id")
        for key in sorted(go.keys() | rust.keys()):
            a, b = go.get(key), rust.get(key)
            both = key in go and key in rust
            if both and key in ("ts16", "ts32"):
                if timestamp(a, int(key[2:])) == timestamp(b, int(key[2:])):
                    normalized[key] += a != b
                    continue
            if both and json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True):
                continue
            if both and same_id and key == "file":
                path = locations.get(str(go.get("id")), {}).get("File", "")
                if b == path and a == path.replace("\\", "/").split("/")[-1]:
                    normalized["file"] += 1
                    continue
            known = (both and same_id and key == "message"
                     and known_message(go.get("id"), a, b))
            changes.append(dict(row=i, id=go.get("id"), key=key, go=a, rust=b, known=known))
    return changes, dict(normalized)


def validate(profile, stream, events):
    """Independent fixture checks catch omissions even if both decoders agree."""
    ids = [e.get("id") for e in events]
    messages = [e["message"] for e in events]
    if stream == "threads":
        expected = [f"burst {i}" for base in (1000, 2000) for i in range(base, base + 256)]
        require(ids == [1036] * 512 and sorted(messages) == sorted(expected), "thread loss or duplication")
        return
    if stream == "edges":
        expected = ["slice=" + "Z" * n for n in (127, 128, 255, 256)]
        if profile.direct:
            expected.append("Z" * 13)
        require(ids == [1015] * 4 + ([None] if profile.direct else []) + [1036]
                and messages == expected + ["burst 9999"], "dynamic size or X0 boundary")
        return
    expected = [*range(1001, 1036), *range(1040, 1054), *[1054] * 15, *range(1055, 1112)]
    if profile.name == "WAVE":
        expected += [1112, 1113, 1114] * 182 + [1116]
    if profile.name == "SEQ":
        expected += [1115] * 10000 + [1116]
    require(ids == expected + [1036] * 128 + [1037, 1038, 1039], "capture ID sequence")
    require(not ({"ts16", "ts32"} & events[19].keys()) and "ts16" in events[20]
            and "ts32" in events[21] and messages[20] == "stamp16", "stamp layout")
    stamps = [timestamp(e["ts32"], 32) for e in events if "ts32" in e]
    require(any(a > 0xffffff00 and b < 256 for a, b in zip(stamps, stamps[1:])), "stamp wrap")
    for id_, message in zip(ids, messages):
        if 1059 <= id_ <= 1110:
            block, n = divmod(id_ - 1059, 13)
            require(message.rstrip() == f"width{8 << block} n{n}" + "".join(
                f" {v}" for v in range(1, n + 1)), f"parameter matrix #{id_}")
        if id_ in (1048, 1049):
            require("1.25" in message and "-2.5" in message, f"float array #{id_}")
    for id_, prefix, count in [(1036, "burst ", 128), (1115, "seq=", 10000 if profile.stream == 2 else 0),
                               (1114, "stamp16 seq=", 182 if profile.stream == 1 else 0)]:
        require([e["message"] for e in events if e["id"] == id_] ==
                [f"{prefix}{i}" for i in range(count)], f"sequence #{id_}")
