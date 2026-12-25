import struct, sys

path = sys.argv[1]
d = open(path, 'rb').read()

sig, ver, nstreams, rva_streams = struct.unpack_from('<IIII', d, 0)
assert d[:4] == b'MDMP', "not a minidump"

streams = {}
for i in range(nstreams):
    stype, size, rva = struct.unpack_from('<III', d, rva_streams + i * 12)
    streams[stype] = (size, rva)

EXCEPTION_STREAM, MODULE_LIST, THREAD_LIST, SYSTEM_INFO, MEMORY_LIST = 6, 4, 3, 7, 5


def wstr(rva):
    n = struct.unpack_from('<I', d, rva)[0]
    return d[rva + 4:rva + 4 + n].decode('utf-16-le', 'replace')


mods = []
if MODULE_LIST in streams:
    size, rva = streams[MODULE_LIST]
    n = struct.unpack_from('<I', d, rva)[0]
    off = rva + 4
    for i in range(n):
        base, msize, cksum, tstamp = struct.unpack_from('<QIII', d, off)
        name_rva = struct.unpack_from('<I', d, off + 0x14)[0]
        mods.append((base, msize, wstr(name_rva)))
        off += 108
    mods.sort()


def where(addr):
    for base, msize, name in mods:
        if base <= addr < base + msize:
            return f"{name.split(chr(92))[-1]}+0x{addr - base:X}  (base 0x{base:X})"
    return "<unknown module>"


CODES = {
    0xC0000005: 'ACCESS_VIOLATION', 0xC000001D: 'ILLEGAL_INSTRUCTION',
    0xC0000094: 'INT_DIVIDE_BY_ZERO', 0xC0000096: 'PRIV_INSTRUCTION',
    0x80000003: 'BREAKPOINT', 0xC00000FD: 'STACK_OVERFLOW',
    0xC0000374: 'HEAP_CORRUPTION', 0xC0000409: 'STACK_BUFFER_OVERRUN',
}

if EXCEPTION_STREAM in streams:
    size, rva = streams[EXCEPTION_STREAM]
    thread_id, _align = struct.unpack_from('<II', d, rva)
    e = rva + 8
    code, flags, rec_ptr, addr, nparams = struct.unpack_from('<IIQQI', d, e)
    params = struct.unpack_from('<4Q', d, e + 32)
    print("=== EXCEPTION ===")
    print(f"  thread id   : {thread_id}")
    print(f"  code        : 0x{code:08X}  {CODES.get(code, '?')}")
    print(f"  address     : 0x{addr:X}   -> {where(addr)}")
    print(f"  params      : {[hex(p) for p in params[:nparams]]}")
    if code == 0xC0000005 and nparams >= 2:
        kind = {0: 'read', 1: 'write', 8: 'execute'}.get(params[0], params[0])
        print(f"  -> tried to {kind} address 0x{params[1]:X}")
    ctx_size, ctx_rva = struct.unpack_from('<II', d, e + 152)
    if ctx_size >= 0x2CC:
        c = ctx_rva
        eip = struct.unpack_from('<I', d, c + 0xB8)[0]
        esp = struct.unpack_from('<I', d, c + 0xC4)[0]
        ebp = struct.unpack_from('<I', d, c + 0xB4)[0]
        eax = struct.unpack_from('<I', d, c + 0xB0)[0]
        ebx = struct.unpack_from('<I', d, c + 0xA4)[0]
        ecx = struct.unpack_from('<I', d, c + 0xAC)[0]
        edx = struct.unpack_from('<I', d, c + 0xA8)[0]
        esi = struct.unpack_from('<I', d, c + 0xA0)[0]
        edi = struct.unpack_from('<I', d, c + 0x9C)[0]
        print("\n=== CONTEXT (x86) ===")
        print(f"  eip 0x{eip:08X}  -> {where(eip)}")
        print(f"  eax 0x{eax:08X}  ebx 0x{ebx:08X}  ecx 0x{ecx:08X}  edx 0x{edx:08X}")
        print(f"  esi 0x{esi:08X}  edi 0x{edi:08X}  esp 0x{esp:08X}  ebp 0x{ebp:08X}")

print("\n=== MODULES (game-relevant) ===")
for base, msize, name in mods:
    short = name.split('\\')[-1]
    if any(k in short.lower() for k in ('engine', 'server', 'client', 'vscript', 'tier0', 'infra', 'matchmaking', 'vphysics', 'studiorender', 'datacache')):
        print(f"  0x{base:08X} +0x{msize:06X}  {short}")
