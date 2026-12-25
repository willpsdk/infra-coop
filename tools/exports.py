import sys, struct
import os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pe import PE


def exports(path):
    p = PE(path)
    d = p.data
    pe = struct.unpack_from('<I', d, 0x3c)[0]
    optsz = struct.unpack_from('<H', d, pe + 20)[0]
    magic = struct.unpack_from('<H', d, pe + 24)[0]
    dd = pe + 24 + (96 if magic == 0x10b else 112)
    rva, size = struct.unpack_from('<II', d, dd)
    if not rva:
        return []
    f = p.va2f(p.base + rva)
    if f is None:
        return []
    nfuncs, nnames = struct.unpack_from('<II', d, f + 0x14)
    afuncs, anames, aords = struct.unpack_from('<III', d, f + 0x1C)
    out = []
    fn = p.va2f(p.base + anames)
    for i in range(nnames):
        nr = struct.unpack_from('<I', d, fn + i * 4)[0]
        nf = p.va2f(p.base + nr)
        end = d.find(b'\0', nf)
        out.append(d[nf:end].decode('latin1'))
    return out


# Paths on the command line win; the two below are just the usual suspects.
BASE = os.environ.get("INFRA_DIR", os.getcwd())
DEFAULT = tuple(os.path.join(BASE, "bin", name) for name in ("dedicated.dll", "launcher.dll"))
for path in (sys.argv[1:] or DEFAULT):
    name = os.path.basename(path.replace("\\", "/"))
    try:
        ex = exports(path)
    except Exception as e:
        ex = ["<error: %s>" % e]
    print("=== %s : %d exports ===" % (name, len(ex)))
    for n in ex[:40]:
        print("   ", n)
    print()
