"""Read a Source .mdl header: bones, sequences, included animation models.

    python tools/mdl.py models/characters/male_casual_01.mdl
    python tools/mdl.py --all-characters

Sequence names are what decides whether a model can be used as a player model:
without walk/run cycles the player just slides around in an idle pose.
"""

import argparse
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from vpk import open_all, DEFAULT_GAME_DIR


def cstr(b, off):
    end = b.index(b"\0", off)
    return b[off:end].decode("latin1")


def parse(data):
    """studiohdr_t -- only the fields we care about."""
    if data[:4] not in (b"IDST", b"IDSQ"):
        raise ValueError("not an mdl (magic %r)" % data[:4])
    ver = struct.unpack_from("<i", data, 4)[0]
    name = cstr(data, 12)
    out = {"version": ver, "name": name}

    # studiohdr_t layout (v44-49): after name[64] and length at 0x4C
    out["bone_count"] = struct.unpack_from("<i", data, 0x9C)[0]
    bone_off = struct.unpack_from("<i", data, 0xA0)[0]
    out["anim_count"] = struct.unpack_from("<i", data, 0xB4)[0]     # numlocalanim
    out["seq_count"] = struct.unpack_from("<i", data, 0xBC)[0]      # numlocalseq
    seq_off = struct.unpack_from("<i", data, 0xC0)[0]               # localseqindex
    out["hitbox_count"] = struct.unpack_from("<i", data, 0xAC)[0]

    seqs = []
    STRIDE = 212                       # mstudioseqdesc_t
    for i in range(min(out["seq_count"], 400)):
        base = seq_off + i * STRIDE
        if base + 12 > len(data):
            break
        label_rel = struct.unpack_from("<i", data, base + 4)[0]
        try:
            seqs.append(cstr(data, base + label_rel))
        except (ValueError, IndexError):
            break
    out["sequences"] = seqs

    # includemodel (shared animation .mdl files)
    inc_count = struct.unpack_from("<i", data, 0x150)[0]
    inc_off = struct.unpack_from("<i", data, 0x154)[0]
    incs = []
    for i in range(min(inc_count, 32)):
        base = inc_off + i * 8
        if base + 8 > len(data):
            break
        lbl, fn = struct.unpack_from("<ii", data, base)
        try:
            incs.append(cstr(data, base + fn))
        except (ValueError, IndexError):
            break
    out["includes"] = incs

    bones = []
    if bone_off and out["bone_count"] < 1000:
        for i in range(min(out["bone_count"], 8)):
            base = bone_off + i * 216
            if base + 4 > len(data):
                break
            try:
                bones.append(cstr(data, base + struct.unpack_from("<i", data, base)[0]))
            except (ValueError, IndexError):
                break
    out["first_bones"] = bones

    # numlocalposeparameters / localposeparamindex -- what the client's
    # animation state looks up by name.  A model that lacks the names the
    # engine asks for cannot be driven by it at all.
    pp_count = struct.unpack_from("<i", data, 0x12C)[0]
    pp_off = struct.unpack_from("<i", data, 0x130)[0]
    poses = []
    for i in range(min(pp_count, 64)):
        base = pp_off + i * 20                # mstudioposeparamdesc_t
        if base + 20 > len(data):
            break
        try:
            poses.append(cstr(data, base + struct.unpack_from("<i", data, base)[0]))
        except (ValueError, IndexError):
            break
    out["poseparams"] = poses
    return out


# CMultiPlayerAnimState (client.dll 0x101F9860) resolves exactly these four
# by name.  INFRA's own character animations use the NPC/citizen set
# (move_yaw, head_yaw, head_pitch, body_yaw) and so share only body_yaw.
MP_ANIMSTATE_POSE = ("move_x", "move_y", "body_yaw", "body_pitch")

LOCOMOTION = ("walk", "run", "crouch", "jump", "idle_all", "ladder", "swim")


def report(path, data, load=None):
    try:
        h = parse(data)
    except Exception as e:
        print("  %-52s <%s>" % (path, e))
        return
    seqs = h["sequences"]
    moving = sorted({s for s in seqs if any(k in s.lower() for k in LOCOMOTION)})
    print("  %s" % path)
    print("     v%d  bones %d  hitboxsets %d  anims %d  sequences %d  internal name %r"
          % (h["version"], h["bone_count"], h["hitbox_count"],
             h.get("anim_count", 0), len(seqs), h["name"]))
    if h["includes"]:
        print("     includes: %s" % ", ".join(h["includes"]))
    if seqs:
        shown = seqs if len(seqs) <= 14 else seqs[:14] + ["... +%d more" % (len(seqs) - 14)]
        print("     seq: %s" % ", ".join(shown))
    print("     locomotion: %s" % (", ".join(moving) if moving else "NONE"))
    poses = list(h.get("poseparams") or [])
    print("     pose params: %s" % (", ".join(poses) if poses else "NONE"))

    # A model that pulls animations in with $includemodel also inherits that
    # model's pose parameters: the engine builds one virtual model out of the
    # chain and the animation state looks the names up in that.  Judging a
    # mesh by its own header alone therefore fails it for parameters it will
    # in fact have -- which is exactly what happened to the CS:S bodies.
    inherited = []
    if load is not None:
        for inc in h["includes"]:
            data2, _ = load(inc)
            if data2 is None:
                continue
            try:
                h2 = parse(data2)
            except Exception:
                continue
            for pp in h2.get("poseparams") or []:
                if pp not in poses and pp not in inherited:
                    inherited.append(pp)
        if inherited:
            print("     inherited from includes: %s" % ", ".join(inherited))

    have = poses + inherited
    missing = [p for p in MP_ANIMSTATE_POSE if p not in have]
    if missing:
        print("     NOT drivable by CMultiPlayerAnimState -- missing %s"
              % ", ".join(missing))
    elif inherited:
        print("     drivable by CMultiPlayerAnimState, through its includes")
    else:
        print("     drivable by CMultiPlayerAnimState")
    print()


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("path", nargs="?")
    ap.add_argument("--game", default=os.environ.get("INFRA_DIR", DEFAULT_GAME_DIR))
    ap.add_argument("--all-characters", action="store_true")
    args = ap.parse_args()

    vpks = open_all(args.game)

    def load(p):
        loose = os.path.join(args.game, "infra", p.replace("/", os.sep))
        if os.path.isfile(loose):
            return open(loose, "rb").read(), " (loose file, overrides VPK)"
        for v in vpks:
            if p.lower() in v.entries:
                return v.read(p), ""
        return None, ""

    targets = [args.path] if args.path else []
    if args.all_characters or not targets:
        seen = set()
        for v in vpks:
            for e in v.entries.values():
                lp = e.path.lower()
                if lp.endswith(".mdl") and ("characters/" in lp or "player" in lp):
                    if lp not in seen:
                        seen.add(lp)
                        targets.append(e.path)
        targets.sort()

    for p in targets:
        data, note = load(p)
        if data is None:
            print("  %-52s <not found>" % p)
            continue
        report(p + note, data, load)
    return 0


if __name__ == "__main__":
    sys.exit(main())
