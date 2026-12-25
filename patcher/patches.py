"""Binary patch definitions and stock file hashes for INFRA build 6905."""

STOCK_MD5 = {
    "bin/engine.dll": "89efd698474e17ec92db2514e3c4b2f0",
    "infra/bin/server.dll": "e1dad3fcb821de98bdebcf2df839b3e8",
    "infra/bin/client.dll": "a30c4d2ab039b6da7a6ec4148008ffaf",
}


def u32(v):
    return bytes([v & 0xFF, (v >> 8) & 0xFF, (v >> 16) & 0xFF, (v >> 24) & 0xFF])


DIRECT_ORIGIN = "direct-origin"

# Both ends of DT_PortalNonLocalPlayerExclusive must agree on the wire format.
CELL_COORD = bytes.fromhex("68 00 00 01 00 6A 05")
RAW_COORD = bytes.fromhex("68 04 00 00 00 6A FF")

# Each edit is (file offset, stock bytes, patched bytes).
PATCHES = [
    {
        "id": DIRECT_ORIGIN,
        "required": True,
        "file": "infra/bin/server.dll",
        "title": "Server: send full remote player coordinates",
        "why": (
            "Use the local player XY and Z send proxies and unscaled floats. "
            "Requires direct-origin on every client."
        ),
        "edits": [
            (0x33DA50, u32(0x100B8AA0), u32(0x100B87E0)),
            (0x33DA65, CELL_COORD, RAW_COORD),
            (0x33DA90, u32(0x100B8B90), u32(0x100B8840)),
            (0x33DAA5, CELL_COORD, RAW_COORD),
        ],
    },
    {
        "id": DIRECT_ORIGIN,
        "required": True,
        "file": "infra/bin/client.dll",
        "title": "Client: read full remote player coordinates",
        "why": (
            "Read XY and Z directly into network origin. Disable cell-based "
            "reconstruction only for C_INFRA_Player. Requires a matching host."
        ),
        "edits": [
            (0x1E386C, u32(0x10051F90), u32(0x100C69C0)),
            (0x1E3889, u32(0x10051FF0), u32(0x100C69B0)),
            # C_INFRA_Player vtable + 0x250, queried by the cell receive proxies.
            (0x4DFB7C, u32(0x100520E0), u32(0x1020FB20)),
        ],
    },
    {
        "id": "linear-origin",
        "required": False,
        "file": "infra/bin/client.dll",
        "title": "Client: interpolate entity positions linearly (experimental)",
        "why": (
            "C_BaseEntity registers m_iv_vecOrigin at VA 0x1003EEC1 with flags 2.\n"
            "Adding 0x10 skips the third sample at 0x1003AA6A. This affects all\n"
            "entities using that origin, leaving angle interpolation unchanged."
        ),
        "edits": [(
            0x3E2C1,
            bytes.fromhex("6A 02 8D 86 B8 04 00 00"),
            bytes.fromhex("6A 12 8D 86 B8 04 00 00"),
        )],
    },
    {
        "id": "background-fps",
        "required": False,
        "file": "bin/engine.dll",
        "title": "Engine: poll input without a 50 ms wait in the background",
        "why": (
            "For two windows on one PC. The frame loop calls the input system\n"
            "at VA 0x101E0F12 before sampling the frame time. Slot 0x84 passes\n"
            "the timeout to MsgWaitForMultipleObjects. Polling with zero keeps\n"
            "the background listen server running but can increase GPU usage."
        ),
        "edits": [(
            0x1E030A,
            bytes.fromhex("8B 90 84 00 00 00 6A 32 FF D2"),
            bytes.fromhex("8B 90 84 00 00 00 6A 00 FF D2"),
        )],
    },
    {
        "id": "maxclients",
        "required": True,
        "file": "bin/engine.dll",
        "title": "Engine: stop forcing single player on every map load",
        "why": (
            "CGameServer::InitMaxClients (VA 0x101236D0) ends with a literal\n"
            "    if ((IsHL2() || IsPortal()) && !IsDedicated()) { n = 1; min = 1; max = 1; }\n"
            "which collapses the player limit back to 1 every time a map loads.\n"
            "Turning the jne at VA 0x10123802 into jmp makes that block unreachable."
        ),
        "edits": [(0x122C02, b"\x75", b"\xEB")],
    },
    {
        "id": "phone-null",
        "required": True,
        "file": "infra/bin/server.dll",
        "title": "Server: null-check the local player in GetLocalPlayerPhone()",
        "why": (
            "The helper at VA 0x1029E0B0 resolves the local player through\n"
            "UTIL_GetLocalPlayer / UTIL_GetListenServerHost -- both of which may\n"
            "legitimately return NULL -- and then dereferences the result without\n"
            "checking.  With maxClients > 1 that path runs during level init and\n"
            "kills the map load.  The check goes into the 9 bytes of int3 padding\n"
            "in front of the function, so no shared code is touched (the stub at\n"
            "0x1017EA40 is COMDAT-folded across 49 methods -- never patch its body)."
        ),
        "edits": [
            # trampoline in the int3 padding at VA 0x1029E0A7
            (0x29D4A7,
             b"\xCC" * 9,
             b"\x85\xC0"          # test eax, eax
             b"\x74\x6A"          # je   0x1029E115   (the function's own ret)
             b"\x8B\x10"          # mov  edx, [eax]   (displaced instruction)
             b"\xEB\x2F"          # jmp  0x1029E0DE   (back to `push 0`)
             b"\xCC"),
            # divert into it, replacing `mov edx,[eax]` at VA 0x1029E0DC
            (0x29D4DC, b"\x8B\x10", b"\xEB\xC9"),
        ],
    },
    {
        "id": "localplayer",
        "required": True,
        "file": "infra/bin/server.dll",
        "title": "Server: stop UTIL_GetLocalPlayer() returning NULL in co-op",
        "why": """UTIL_GetLocalPlayer (VA 0x1023CCE0) is Valve's own helper, unchanged
since 2004:
    if ( gpGlobals->maxClients > 1 ) return NULL;
    return UTIL_PlayerByIndex( 1 );
There is no such thing as a local player on a multiplayer server, so it
refuses to guess.  INFRA calls it from 154 places -- cameras, view control,
the phone, documents, repair targets -- and most of them use the result
without checking, which is correct in a game that is only ever single
player.  Raising the player limit turns all 154 into null dereferences.
That is why the campaign maps crash where the sparse easter-egg map
survives: the crash on infra_c2_m1_reserve1 is CINFRAViewControl::Enable,
server.dll+0x2A80BE, reading [NULL+0xCC].

Turning the jle at VA 0x1023CCEC into jmp takes the single-player path
always, so the helper goes on returning player 1 -- on a listen server,
the host.  Every one of those systems then acts on the host instead of
falling over, which is the behaviour to want first: INFRA's own systems
stay alive.  Teaching them to serve both players is a later, per-system
job.

This is the cause phone-null was a symptom of; that patch guarded one of
the 154 call sites.  It stays, because the dedicated-server branch of that
helper returns NULL for a different reason.""",
        "edits": [(0x23C0EC, b"\x7E", b"\xEB")],
    },
    {
        "id": "viewcontrol-null",
        "required": True,
        "file": "infra/bin/server.dll",
        "title": "Server: survive a view control that runs before anyone has spawned",
        "why": """CINFRAViewControl::Enable (VA 0x102A8080) asks UTIL_GetLocalPlayer for
the player and uses the answer straight away:
    call UTIL_GetLocalPlayer
    mov  esi, eax
    test byte ptr [esi+0xCC], 2        <- server.dll+0x2A80BE
In single player that is safe.  In co-op the map's entities are activated
before anyone has connected, so edict 1 holds no entity yet and the helper
returns NULL through its own early-out -- the localplayer patch cannot
conjure a player that does not exist.  This is what crashes
infra_c2_m1_reserve1 while it is still loading.

The guard goes into int3 padding at VA 0x102A4FB6: test esi against itself,
and on NULL jump straight to the function's epilogue at 0x102A84EF, which
pops edi/esi/ebx and returns.  The view control simply does not run that
frame.  Nothing shared is touched -- never patch the body of a short
function here, the stub at 0x1017EA40 is COMDAT-folded across 49 methods.""",
        "edits": [
            # the guard, written into the padding
            (0x2A43B6,
             b"\xCC" * 20,
             b"\x85\xF6"                    # test esi, esi
             b"\x0F\x84\x31\x35\x00\x00"    # je   0x102A84EF  (epilogue)
             b"\xF6\x86\xCC\x00\x00\x00\x02"  # displaced original test
             b"\xE9\xFB\x30\x00\x00"),      # jmp  0x102A80C5  (back)
            # divert into it
            (0x2A74BE,
             b"\xF6\x86\xCC\x00\x00\x00\x02",
             b"\xE9\xF3\xCE\xFF\xFF\x90\x90"),
        ],
    },
    {
        "id": "splitscreen-max",
        "required": False,
        "file": "infra/bin/server.dll",
        "title": "Server: report support for 2 split-screen players",
        "why": (
            "ss_connect refuses while the engine's split-screen limit is 1.  That\n"
            "limit comes from CServerGameClients vtable slot 18 (+0x48), which\n"
            "INFRA points at the shared `mov eax,1 / ret` stub.  A private copy is\n"
            "written into int3 padding and only this one slot is repointed.\n"
            "NOT needed for networked co-op -- split-screen still crashes later in\n"
            "client.dll at 0x10172320, reading an uninitialised split-screen slot."
        ),
        "edits": [
            (0x880, b"\xCC" * 6, b"\xB8\x02\x00\x00\x00\xC3"),      # mov eax,2 ; ret
            (0x5478D4, u32(0x1017EA40), u32(0x10001480)),           # vtable slot 18
        ],
    },
    {
        "id": "unlag-cmd",
        "required": False,
        "file": "infra/bin/server.dll",
        "title": "Server: make sv_unlag reachable from the console",
        "why": """Lag compensation is on: sv_unlag is registered at VA 0x104C4170 with a
default of "1".  It is also registered with FCVAR_DEVELOPMENTONLY (2),
which release builds turn into FCVAR_UNREGISTERED, so the console answers
"Unknown command" and there is no way to turn it off.  Same trick Loiste
used on ss_connect.

Why we want the lever: lag compensation rewinds the other players' bodies
into their past positions while a client's commands are processed, and
puts them back afterwards.  A remote body that is thrown sideways and
snaps back WHILE IT WALKS, and behaves perfectly while it stands still,
is what that looks like when the rewound position reaches the wire -- a
standing player has nothing to rewind.  INFRA never ran this code for
real players, so it is a prime suspect and worth being able to switch.

Clearing the flag byte only makes the convar visible; it changes no
behaviour on its own.""",
        "edits": [(0x4C3576, b"\x02", b"\x00")],
    },
    {
        "id": "transmit-cmd",
        "required": False,
        "file": "infra/bin/server.dll",
        "title": "Server: make sv_force_transmit_ents reachable from the console",
        "why": """"Will transmit all entities to client, regardless of PVS conditions" --
registered at VA 0x104C0530 with flags 0x4002, that is FCVAR_CHEAT plus
FCVAR_DEVELOPMENTONLY, and the second one makes release builds drop the
convar entirely.  Clearing that bit leaves it a cheat, so sv_cheats 1 and
it works.

What it is for: the other player's body flickers in and out, and while it
walks it is thrown sideways and snaps back, while a standing body is
perfectly steady.  Both fit one cause -- the server deciding, wrongly and
repeatedly, that the other player is not visible.  Every time the entity
stops being sent the client throws away its interpolation history, and
the next update arrives as a jump.  A body that stands still does not
cross the boundaries that trigger it.

If forcing transmission settles both, the cause is found.  It is also a
usable answer in itself: two players on a LAN can afford to be sent
everything.""",
        "edits": [(0x4BF936, b"\x02", b"\x00")],
    },
    {
        "id": "interp-cmd",
        "required": False,
        "file": "bin/engine.dll",
        "title": "Engine: make cl_interpolate reachable from the console",
        "why": """"Interpolate entities on the client." is registered at VA 0x10308530 with
flags 0x202 -- FCVAR_USERINFO plus FCVAR_DEVELOPMENTONLY, and the second
one is what release builds turn into FCVAR_UNREGISTERED.  client.dll
registers a second ConVar of the same name, also 0x202; the engine's is
the parent, so clearing the flag there is enough to reach both.

It is the switch for the one experiment that separates the two halves of
the movement bug.  The server's own numbers are clean -- 394 units of
walking in a straight line deviate sideways by 0.019 units -- so whatever
throws a remote body around is on the client, and interpolation is the
only thing there that touches the position between packets.  Turn it off:
if the body starts stepping instead of swinging, the interpolator is the
mechanism, and the Portal 2 branch's cell-encoded origin (m_cellX/Y/Z
plus an offset within the cell) is the obvious thing for it to get wrong
as a player crosses a cell boundary.""",
        "edits": [(0x307936, b"\x02", b"\x00")],
    },
    {
        "id": "ss-connect-cmd",
        "required": False,
        "file": "bin/engine.dll",
        "title": "Engine: make ss_connect reachable from the console",
        "why": (
            "ss_connect is registered with FCVAR_DEVELOPMENTONLY (2), which release\n"
            "builds turn into FCVAR_UNREGISTERED -- so the command does not exist.\n"
            "ss_map next to it uses FCVAR_RELEASE and is reachable.  Clearing the\n"
            "flag byte is enough.  Split-screen only."
        ),
        "edits": [(0x3108E3, b"\x02", b"\x00")],
    },
]
