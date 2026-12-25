#!/usr/bin/env python3
"""INFRA multiplayer patcher.

Two-player LAN co-op for INFRA build 6905. Close the game before patching.

    python infra_mp.py status
    python infra_mp.py apply          # required patches only
    python infra_mp.py apply --only background-fps  # two windows on one PC
    python infra_mp.py revert

Backups (*.bak) are written next to each binary before the first change and
are never overwritten.  Every edit is verified byte-for-byte both ways, so a
half-applied state is reported rather than silently "fixed".

Steam's file verification restores the stock binaries; re-run `apply` after.
"""

import argparse
import hashlib
import os
import sys
from pathlib import Path

from patcher import install, native
from patcher.models import MODEL_FILES, bundled_model, cmd_model
from patcher.patches import DIRECT_ORIGIN, PATCHES, STOCK_MD5

DEFAULT_GAME_DIR = os.getcwd()

AUTOEXEC_REL = "infra/cfg/autoexec.cfg"
NET_SETTINGS = [
    ("rate", "786432"),
    ("cl_updaterate", "66"),
    ("cl_cmdrate", "66"),
    ("cl_interp_ratio", "2"),
    ("cl_interp", "0.031"),
    ("cl_smooth", "1"),
]

AUTOEXEC = "\r\n".join([
    "sv_lan 1",
    "cm_is_current_community_map_coop 1",
    *(f"{name} {value}" for name, value in NET_SETTINGS),
    "cl_lagcompensation 1",
    "sv_maxupdaterate 66",
    "sv_minupdaterate 20",
    "sv_maxcmdrate 66",
    "sv_maxrate 0",
    "sv_minrate 30000",
    'alias mp_net_client "rate; cl_updaterate; cl_cmdrate; cl_interp_ratio; cl_interp"',
    'alias mp_net_server "sv_maxupdaterate; sv_minupdaterate; sv_maxcmdrate; sv_maxrate; sv_minrate"',
    'alias mp_net_status "mp_net_client; mp_net_server; cl_extrapolate; sv_alternateticks"',
]).encode("ascii")

SCRIPT_REL = "infra/scripts/vscripts/mp_coop.nut"
MAPSPAWN_REL = "infra/scripts/vscripts/mapspawn.nut"
HOOK = b'DoIncludeScript("mp_coop", null)'

OK, MISSING, BROKEN = "applied", "stock", "inconsistent"


def md5(path):
    h = hashlib.md5()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def patch_state(data, patch):
    """applied / stock / inconsistent"""
    stock = all(data[o:o + len(a)] == a for o, a, _ in patch["edits"])
    done = all(data[o:o + len(b)] == b for o, _, b in patch["edits"])
    if done:
        return OK
    if stock:
        return MISSING
    return BROKEN


class Game:
    def __init__(self, root):
        self.root = os.path.abspath(root)
        if not os.path.isdir(self.root):
            sys.exit("game directory not found: %s\nPass --game <path>." % self.root)
        for rel in STOCK_MD5:
            if not os.path.isfile(self.path(rel)):
                sys.exit("not an INFRA install (missing %s): %s" % (rel, self.root))
        self._cache = {}

    def path(self, rel):
        return os.path.join(self.root, rel.replace("/", os.sep))

    def read(self, rel):
        if rel not in self._cache:
            with open(self.path(rel), "rb") as fh:
                self._cache[rel] = bytearray(fh.read())
        return self._cache[rel]

    def backup(self, rel, original):
        backup = Path(self.path(rel) + ".bak")
        if not backup.exists():
            install.replace_file(backup, original)
        elif md5(backup) != STOCK_MD5[rel]:
            raise ValueError(f"Unexpected backup contents: {backup}")


HERE = os.path.dirname(os.path.abspath(__file__))


def support_files(game, remove):
    cfg = Path(game.path(AUTOEXEC_REL))
    script = Path(game.path(SCRIPT_REL))
    mapspawn = Path(game.path(MAPSPAWN_REL))
    current = install.read_optional(script)
    if current and b"mp_coop.nut -- INFRA multiplayer helper" not in current[:200]:
        raise ValueError(f"Unrecognized script: {script}")

    source = Path(HERE, "scripts", "mp_coop.nut")
    return {
        cfg: install.update_config(install.read_optional(cfg), None if remove else AUTOEXEC),
        mapspawn: install.managed_block(mapspawn.read_bytes(), None if remove else HOOK),
        script: None if remove else source.read_bytes(),
    }


def selected(args):
    requested = args.only or []
    if args.action == "revert":
        return [p for p in PATCHES if not requested or p["id"] in requested]
    return [
        p for p in PATCHES
        if p["required"] or p["id"] in requested or (args.all and p["id"] != "linear-origin")
    ]


def origin_pair_ready(game):
    pair = [p for p in PATCHES if p["id"] == DIRECT_ORIGIN]
    states = {patch_state(game.read(p["file"]), p) for p in pair}
    return BROKEN not in states and len(states) == 1


def checked_original(game, rel):
    # Every absolute proxy address and vtable slot depends on this exact build.
    original = game.read(rel).copy()
    for patch in PATCHES:
        if patch["file"] == rel and patch_state(original, patch) == OK:
            for off, old, _ in patch["edits"]:
                original[off:off + len(old)] = old

    if hashlib.md5(original).hexdigest() != STOCK_MD5[rel]:
        raise ValueError(f"Unexpected build or modified file: {rel}")
    return original


def cmd_status(game, args):
    print("INFRA multiplayer -- status")
    print("  game: %s\n" % game.root)

    for rel in STOCK_MD5:
        cur = md5(game.path(rel))
        stock = cur == STOCK_MD5[rel]
        bak = game.path(rel) + ".bak"
        note = "stock" if stock else "modified"
        print("  %-22s md5 %s  (%s)" % (os.path.basename(rel), cur, note))
        if os.path.exists(bak):
            bm = md5(bak)
            print("  %-22s backup %s" % ("", "ok" if bm == STOCK_MD5[rel] else "NOT STOCK: " + bm))
        else:
            print("  %-22s backup missing" % "")
    print()

    worst = 0
    if not origin_pair_ready(game):
        print("  [!] direct-origin mismatch: check both DLLs before launching.")
        worst = 2
    for p in PATCHES:
        st = patch_state(game.read(p["file"]), p)
        tag = {OK: "[x]", MISSING: "[ ]", BROKEN: "[!]"}[st]
        kind = "required" if p["required"] else "optional"
        print("  %s %-16s %-8s %s" % (tag, p["id"], kind, p["title"]))
        if st == BROKEN:
            worst = 2
        elif st == MISSING and p["required"]:
            worst = max(worst, 1)

    cfg = install.read_optional(Path(game.path(AUTOEXEC_REL))) or b""
    script = install.read_optional(Path(game.path(SCRIPT_REL)))
    mapspawn = install.read_optional(Path(game.path(MAPSPAWN_REL))) or b""
    source = Path(HERE, "scripts", "mp_coop.nut")
    for label, ready in [
        ("autoexec", AUTOEXEC in cfg and install.BEGIN in cfg),
        ("vscript", HOOK in mapspawn and script == source.read_bytes()),
    ]:
        print(f"  [{'x' if ready else ' '}] {label:16} required")
        if not ready:
            worst = max(worst, 1)

    plugin = native.installed(game)
    print(f"  [{'x' if plugin else ' '}] native           optional Rust server plugin")
    missing_model = [f for f in MODEL_FILES if not os.path.isfile(game.path(f))]
    have = [f for f in MODEL_FILES if os.path.isfile(game.path(f))]
    size = os.path.getsize(game.path(MODEL_FILES[0])) if have else 0
    body = (bundled_model(game)
            or "infra_player (stock rig, no walk)" if 0 < size < 100000
            else "character mesh (static in co-op)" if size else "-")
    print("  %s %-16s %-8s player model: %s"
          % ("[x]" if have else "[ ]", "player-model", "optional", body))
    if not have:
        print("      none installed -- the second player will render as ERROR,")
        print("      because CINFRA_Player asks for a model INFRA never shipped.")
        print("      Fix it with: python infra_mp.py model mark")
    elif missing_model == [f for f in MODEL_FILES if f.endswith(".phy")]:
        # Character meshes carry no .phy at all; that is expected, not a fault.
        print("      no .phy (normal for a character mesh): the death ragdoll")
        print("      may misbehave, movement and rendering are unaffected.")
    elif missing_model:
        print("      incomplete: missing %s"
              % ", ".join(os.path.basename(f) for f in missing_model))

    if worst == 2:
        print("\n  [!] inconsistent state: restore the .bak files and re-apply.")
    return worst


def patch_binary(game, rel, patches, remove):
    original = checked_original(game, rel)
    data = game.read(rel).copy()
    for patch in patches:
        if patch["file"] != rel:
            continue
        for off, old, new in patch["edits"]:
            data[off:off + len(old)] = old if remove else new

    if data != game.read(rel):
        game.backup(rel, original)
    return data


def cmd_native(game, args):
    import subprocess

    if args.target not in ("install", "remove"):
        sys.exit("Use native install or native remove.")
    remove = args.target == "remove"
    try:
        if not remove:
            for rel in STOCK_MD5:
                checked_original(game, rel)
        changes = native.plugin_files(game, remove)
        install.commit(changes)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"Native plugin: {error}")
    print(f"Native plugin {args.target} complete. Restart INFRA.")
    return 0


def cmd_patch(game, args):
    remove = args.action == "revert"
    patches = selected(args)
    changes = {}
    try:
        for rel in dict.fromkeys(p["file"] for p in patches):
            changes[Path(game.path(rel))] = patch_binary(game, rel, patches, remove)

        if not (remove and args.only):
            changes.update(support_files(game, remove))
        if remove and not args.only and native.installed(game):
            changes.update(native.plugin_files(game, True))
        install.commit(changes)
    except (OSError, ValueError) as error:
        sys.exit(f"Could not {args.action}: {error}")

    print(f"INFRA multiplayer -- {args.action} complete in {game.root}")
    for patch in patches:
        print(f"  {patch['id']:16} {patch['file']}")
    if not remove:
        print("Use the same direct-origin mode on both PCs.")
    elif not args.only:
        print("Player models were left in place.")
    return 0


def lan_ip():
    import socket
    try:
        return socket.gethostbyname(socket.gethostname())
    except OSError:
        return None


def cmd_client(game, args):
    """Launch a second INFRA process on this machine as a network client."""
    import subprocess

    exe = game.path("infra.exe")
    if not os.path.isfile(exe):
        sys.exit("infra.exe not found in %s" % game.root)

    if not origin_pair_ready(game):
        sys.exit("Mismatched coordinate patches. Close INFRA and run apply.")

    env = dict(os.environ)
    # launcher.dll (VA 0x10002A30) lets a second instance past the
    # hl2_singleton_mutex only when VPROJECT is set AND -allowmultiple is
    # passed.  Either one alone still gets "Only one instance of the game
    # can be running at one time."
    env["VPROJECT"] = game.path("infra")

    cmd = [exe, "-allowmultiple", "-insecure", "-console", "-novid",
           "-windowed", "-w", str(args.width), "-h", str(args.height)]
    if args.debug:
        cmd += ["+con_logfile", "client2.log"]
    # The networking settings have to come in on the command line. autoexec.cfg
    # runs first and config.cfg -- which carries the archived single-player
    # values -- runs after it and wins: a client started without these reports
    # cl_updaterate 20, twenty snapshots a second for a body that is walking.
    # Command line assignments are stuffed last, so these are what survives.
    for cvar, value in NET_SETTINGS:
        cmd += ["+" + cvar, value]
    subprocess.Popen(cmd, cwd=game.root, env=env, close_fds=True)

    ip = args.host or lan_ip()
    addr = "%s:%d" % (ip, args.port) if ip else "<this machine's LAN IP>:%d" % args.port

    print("Second INFRA instance launched.")
    if args.debug:
        print("  log: %s\n" % game.path("infra/client2.log"))
    print("In its console, run this TWICE:\n")
    print("    connect %s" % addr)
    print("    connect %s\n" % addr)
    print("Why twice: INFRA always hosts a background-map server for the main")
    print("menu.  The first connect tears that server down, and the resulting")
    print("disconnect cancels the attempt before it reaches SIGNONSTATE_CHALLENGE.")
    print("The background map is not restarted, so the second connect gets through.")
    print("")
    print("The host needs the same values, and Steam launch options are the")
    print("only place config.cfg cannot overwrite them:")
    print("")
    debug = "-dev -condebug " if args.debug else ""
    print("    -console -insecure " + debug +
          " ".join("+%s %s" % kv for kv in NET_SETTINGS))
    print("\nDo not use a loopback address -- and make sure the host already has a map up.")
    print("Success looks like `Connecting to %s ...` in the log." % addr)
    return 0


def main():
    ap = argparse.ArgumentParser(
        description="Unlock two-player co-op in INFRA.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog="Close INFRA before apply/revert -- a running game locks its DLLs.")
    ap.add_argument("action",
                    choices=["status", "apply", "revert", "explain", "client", "model", "native"])
    ap.add_argument("target", nargs="?",
                    help="model name or list, or native install/remove")
    ap.add_argument("--game", default=os.environ.get("INFRA_DIR", DEFAULT_GAME_DIR),
                    help="INFRA install directory")
    ap.add_argument("--all", action="store_true",
                    help="include diagnostic and split-screen patches (except linear-origin)")
    ap.add_argument("--debug", action="store_true", help="enable client logging")
    ap.add_argument("--only", action="append", metavar="ID",
                    choices=sorted({p["id"] for p in PATCHES}),
                    help="include a patch on apply, or revert just it (repeatable)")
    ap.add_argument("--host", help="host address for `client` (default: this machine's LAN IP)")
    ap.add_argument("--port", type=int, default=27015, help="host port for `client`")
    ap.add_argument("--width", type=int, default=1280, help="window width for `client`")
    ap.add_argument("--height", type=int, default=720, help="window height for `client`")
    args = ap.parse_args()

    if args.action == "explain":
        for p in PATCHES:
            print("== %s (%s) -- %s" % (p["id"], "required" if p["required"] else "optional", p["file"]))
            print("   %s\n" % p["title"])
            print("   " + p["why"].replace("\n", "\n   "))
            print("   edits: " + ", ".join("0x%X (%d bytes)" % (o, len(b)) for o, _, b in p["edits"]))
            print()
        return 0

    game = Game(args.game)
    actions = {"status": cmd_status, "apply": cmd_patch, "revert": cmd_patch,
               "client": cmd_client, "model": cmd_model, "native": cmd_native}
    return actions[args.action](game, args)


if __name__ == "__main__":
    sys.exit(main())
