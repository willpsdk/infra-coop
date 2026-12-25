"""Reader for Valve Pak (VPK) v1/v2 directory files.

    python tools/vpk.py list  [--ext mdl] [--grep char]
    python tools/vpk.py find  <substring>
    python tools/vpk.py extract <path/in/vpk> [--out DIR]

INFRA ships infra/pak01_dir.vpk (models, materials, sounds) and
infra/pak02_dir.vpk (maps).  Loose files on disk override VPK entries, which
is how the player-model fix works.
"""

import argparse
import os
import struct
import sys

DEFAULT_GAME_DIR = os.getcwd()


class Entry:
    __slots__ = ("path", "crc", "archive", "offset", "length", "preload", "vpk")

    def __init__(self, path, crc, archive, offset, length, preload, vpk):
        self.path, self.crc, self.archive = path, crc, archive
        self.offset, self.length, self.preload, self.vpk = offset, length, preload, vpk

    @property
    def size(self):
        return self.length + len(self.preload)


class VPK:
    def __init__(self, dir_path):
        self.dir_path = dir_path
        self.prefix = dir_path[:-len("_dir.vpk")] if dir_path.endswith("_dir.vpk") else dir_path
        self.entries = {}
        self._read_tree()

    def _read_tree(self):
        with open(self.dir_path, "rb") as fh:
            blob = fh.read()
        sig, ver, tree_size = struct.unpack_from("<III", blob, 0)
        if sig != 0x55AA1234:
            raise ValueError("not a VPK: %s" % self.dir_path)
        off = 28 if ver == 2 else 12
        self.data_start = off + tree_size

        def cstr():
            nonlocal off
            end = blob.index(b"\0", off)
            s = blob[off:end].decode("latin1")
            off = end + 1
            return s

        while True:
            ext = cstr()
            if not ext:
                break
            while True:
                folder = cstr()
                if not folder:
                    break
                while True:
                    name = cstr()
                    if not name:
                        break
                    crc, preload_len, archive, entry_off, entry_len, term = \
                        struct.unpack_from("<IHHIIH", blob, off)
                    off += 18
                    preload = blob[off:off + preload_len]
                    off += preload_len
                    full = "%s/%s.%s" % (folder, name, ext) if folder != " " else "%s.%s" % (name, ext)
                    self.entries[full.lower()] = Entry(full, crc, archive, entry_off,
                                                       entry_len, preload, self)

    def read(self, path):
        e = self.entries[path.lower()]
        if e.length == 0:
            return e.preload
        if e.archive == 0x7FFF:          # stored in the _dir file itself
            src = self.dir_path
            base = self.data_start
        else:
            src = "%s_%03d.vpk" % (self.prefix, e.archive)
            base = 0
        with open(src, "rb") as fh:
            fh.seek(base + e.offset)
            return e.preload + fh.read(e.length)


def open_all(game_dir):
    vpks = []
    root = os.path.join(game_dir, "infra")
    for name in sorted(os.listdir(root)):
        if name.endswith("_dir.vpk"):
            vpks.append(VPK(os.path.join(root, name)))
    if not vpks:
        sys.exit("no *_dir.vpk found in %s" % root)
    return vpks


def all_entries(vpks):
    for v in vpks:
        for e in v.entries.values():
            yield e


def human(n):
    for unit in ("B", "K", "M", "G"):
        if n < 1024 or unit == "G":
            return "%.0f%s" % (n, unit) if unit != "B" else "%dB" % n
        n /= 1024.0


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("action", choices=["list", "find", "extract"])
    ap.add_argument("target", nargs="?", default="")
    ap.add_argument("--game", default=os.environ.get("INFRA_DIR", DEFAULT_GAME_DIR))
    ap.add_argument("--ext", help="filter by extension, e.g. mdl")
    ap.add_argument("--grep", help="filter by substring in the path")
    ap.add_argument("--out", default=".", help="output directory for extract")
    args = ap.parse_args()

    vpks = open_all(args.game)

    if args.action == "extract":
        for v in vpks:
            if args.target.lower() in v.entries:
                data = v.read(args.target)
                dst = os.path.join(args.out, os.path.basename(args.target))
                os.makedirs(os.path.dirname(dst) or ".", exist_ok=True)
                with open(dst, "wb") as fh:
                    fh.write(data)
                print("wrote %s (%s)" % (dst, human(len(data))))
                return 0
        sys.exit("not found in any VPK: %s" % args.target)

    needle = (args.target or args.grep or "").lower()
    rows = []
    for e in all_entries(vpks):
        if args.ext and not e.path.lower().endswith("." + args.ext.lower()):
            continue
        if needle and needle not in e.path.lower():
            continue
        rows.append(e)
    rows.sort(key=lambda e: e.path)
    for e in rows:
        print("  %-8s %-6s %s" % (os.path.basename(e.vpk.dir_path), human(e.size), e.path))
    print("\n%d entries" % len(rows))
    return 0


if __name__ == "__main__":
    sys.exit(main())
