import os
import sys, re, struct
sys.path.insert(0, "tools")
from pe import PE
import capstone

BASE = os.environ.get("INFRA_DIR", os.getcwd())
MODULES = [
    ("server.dll", BASE + "/infra/bin/server.dll", 0x10431c50),
    ("client.dll", BASE + "/infra/bin/client.dll", 0x103a35e0),
    ("engine.dll", BASE + "/bin/engine.dll",       0x1025baa0),
]
NAME_OK = re.compile(rb"^[A-Za-z_][A-Za-z0-9_]{2,63}$")

def cstr(p, va, limit=200):
    try:
        b = p.read(va, limit)
    except Exception:
        return None
    if not b:
        return None
    return b.split(b"\0")[0]

def scan(label, path, ctor):
    p = PE(path)
    md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_32)
    calls = []
    for m in re.finditer(b"\xe8", p.data):
        o = m.start()
        va = p.f2va(o)
        if va is None:
            continue
        rel = struct.unpack_from("<i", p.data, o + 1)[0]
        if va + 5 + rel == ctor:
            calls.append(va)
    found = []
    for c in calls:
        best = None
        for back in range(8, 72):
            s = c - back
            f = p.va2f(s)
            if f is None:
                continue
            ins = list(md.disasm(p.data[f:f + back], s))
            if ins and ins[-1].address + ins[-1].size == c:
                best = ins
        if not best:
            continue
        pushes = []
        for i in best:
            if i.mnemonic == "push":
                try:
                    pushes.append(int(i.op_str, 16))
                except ValueError:
                    pushes.append(None)
        if len(pushes) < 3 or None in pushes[-3:]:
            continue
        name_va, default_va, flags = pushes[-1], pushes[-2], pushes[-3]
        if flags > 0xFFFFFF:
            continue
        name = cstr(p, name_va, 64)
        if not name or not NAME_OK.match(name):
            continue
        helptext = None
        if len(pushes) >= 4 and pushes[-4]:
            h = cstr(p, pushes[-4])
            if h and 3 < len(h) < 160 and all(32 <= ch < 127 for ch in h):
                helptext = h.decode()
        found.append((name.decode(), flags, helptext, c))
    return found

DEV = 2
for label, path, ctor in MODULES:
    rows = scan(label, path, ctor)
    hidden = sorted(set((n, f, h) for n, f, h, c in rows if f & DEV))
    print("=== %s : %d registrations parsed, %d hidden by FCVAR_DEVELOPMENTONLY ===" % (
        label, len(rows), len(hidden)))
    for n, f, h in hidden:
        print("   %-38s flags 0x%-6X %s" % (n, f, h or ""))
    print()
