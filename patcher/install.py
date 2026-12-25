"""Reversible file updates for the INFRA installer."""

import hashlib
import os
from pathlib import Path
from tempfile import NamedTemporaryFile


BEGIN = b"// >>> infra-multiplayer (managed by infra_mp.py)"
END = b"// <<< infra-multiplayer"

# Previous releases generated a whole unmarked file. Only replace exact copies.
LEGACY_CONFIGS = {
    "69093888c0376dd552ae72fb99c96ee8a315224f0c489843110081a7256b7d4f",
    "7cbc9a280f1de81a3310400ea6e5c86e77e8ca8ba059f4eda13dca326af1a7b0",
}


def managed_block(data, body):
    """Keep the original bytes around our block, including the final newline."""
    data = data or b""
    if BEGIN not in data and END not in data:
        if body is None:
            return data
        return data + b"\r\n" + BEGIN + b"\r\n" + body + b"\r\n" + END + b"\r\n"

    before, _, rest = data.partition(BEGIN)
    if data.count(BEGIN) != 1 or data.count(END) != 1 or END not in rest:
        raise ValueError("Incomplete or duplicate infra-multiplayer markers")
    after = rest.partition(END)[2]
    if body is not None:
        return before + BEGIN + b"\r\n" + body + b"\r\n" + END + after

    for newline in (b"\r\n", b"\n"):
        if before.endswith(newline):
            before = before[:-len(newline)]
            break
    if after.startswith((b"\n", b"\r\n")):
        after = after.partition(b"\n")[2]
    return before + after


def update_config(data, settings):
    normalized = (data or b"").replace(b"\r\n", b"\n")
    if hashlib.sha256(normalized).hexdigest() in LEGACY_CONFIGS:
        data = None
    if data is None and settings is not None:
        return managed_block(None, settings).lstrip(b"\r\n")
    result = managed_block(data, settings)
    if not result and (data is None or data.startswith(BEGIN)):
        return None
    return result


def read_optional(path):
    return path.read_bytes() if path.exists() else None


def replace_file(path, data):
    if data is None:
        path.unlink()
        return

    path.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=path.parent, delete=False) as output:
        temp = Path(output.name)
    try:
        temp.write_bytes(data)
        os.replace(temp, path)
    finally:
        temp.unlink(missing_ok=True)


def commit(changes):
    """Roll back earlier replacements if e.g. a running game locks the next DLL."""
    previous = {}
    try:
        for path, data in changes.items():
            old = read_optional(path)
            if old != data:
                replace_file(path, data)
                previous[path] = old
    except OSError:
        for path in reversed(previous):
            replace_file(path, previous[path])
        raise
