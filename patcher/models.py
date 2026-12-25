"""Player model selection and installation from local VPK archives."""

import os
import sys
from pathlib import Path

from patcher.install import commit
from tools.vpk import VPK, open_all

MODEL_FILES = [
    "infra/models/player/chell/player.mdl",
    "infra/models/player/chell/player.vvd",
    "infra/models/player/chell/player.dx90.vtx",
    "infra/models/player/chell/player.phy",
]

# CINFRA_Player asks for this path -- a Portal 2 leftover that INFRA never
# shipped, so the engine substitutes models/error.mdl.  Dropping loose files
# here overrides the VPK and is how the player gets a body at all.  It is also
# how we swap in a different body: VScript cannot precache, so SetModel from a
# script is not an option.
PLAYER_MODEL_DIR = "infra/models/player/chell"
PLAYER_MODEL_PARTS = ["mdl", "vvd", "dx90.vtx", "phy"]

# Bodies worth trying.  The character meshes carry no sequences of their own;
# they pull them from models/characters/male_animations.mdl, of whose 63
# sequences exactly two are bound to activities -- ACT_IDLE and ACT_WALK.
# The MP animation state ignores these. infra_player is the stock first-person
# rig: 6 sequences, no locomotion at all, but it does have a .phy.
MODEL_CHOICES = {
    "infra_player":          "models/player/infra_player",
    "male_casual_01":        "models/characters/male_casual_01",
    "male_formal_office_01": "models/characters/male_formal_office_01",
    "steve":                 "models/characters/steve",
    "amit":                  "models/characters/amit",
    "walter":                "models/characters/walter",
    "carla":                 "models/characters/carla",
    "female_formal_01":      "models/characters/female_formal_01",
}

# Bodies borrowed from another Source game the user already owns. INFRA's own
# characters carry the NPC pose parameters (move_yaw, head_yaw, head_pitch,
# body_yaw), and the player animation state cannot drive a single one of the
# four it looks up by name -- which is why every body faces the same way
# forever. These exist to answer whether that is the whole story.
#
# Nothing here is redistributable and nothing here is copied into the repo:
# the files are read out of the donor game's own VPKs on this machine, the
# same way the INFRA bodies above are read out of INFRA's.
DONOR_MODELS = {
    "cs_urban": {
        "dir":   os.path.join("GarrysMod", "garrysmod"),
        "base":  "models/player/ct_urban",
        # The mesh reaches its animations through $includemodel, by path, so
        # the shared animation models have to land beside it.
        "extra": ["models/player/cs_player_shared.mdl",
                  "models/player/ak_anims_ct.mdl"],
        "note":  "CS:S body via Garry's Mod: carries all four pose parameters,"
                 " but no ACT_MP_* activities and no materials (expect purple)",
    },
}

# Bodies that come with this project, laid out like the infra folder.
ASSETS = Path(__file__).resolve().parent.parent / "assets"
BUNDLED_MODELS = {
    "mark": "Mark, the hero of INFRA, from Zuntti's asset pack",
}


def install_bundled(game, name):
    """Copy a body with its materials and clear what an earlier body left."""
    source = ASSETS / name
    files = {Path(game.path("infra/" + file.relative_to(source).as_posix())): file.read_bytes()
             for folder in ("models", "materials")
             for file in sorted((source / folder).rglob("*")) if file.is_file()}
    if not files:
        sys.exit("%s is missing from this copy of the project: %s" % (name, source))
    for part in PLAYER_MODEL_PARTS:
        stale = Path(game.path(PLAYER_MODEL_DIR)) / ("player." + part)
        if stale not in files and stale.exists():
            files[stale] = None
    try:
        commit(files)
    except OSError as error:
        sys.exit("could not write the model, is INFRA still running? (%s)" % error)
    print("Player model is now %s" % name)
    print("Install it on both PCs, or the other player sees something else.")
    return 0


def bundled_model(game):
    """The name of the body from this project that is installed, if one is."""
    installed = Path(game.path(PLAYER_MODEL_DIR)) / "player.mdl"
    for name in BUNDLED_MODELS:
        source = ASSETS / name / "models/player/chell/player.mdl"
        if source.is_file() and installed.is_file() and source.read_bytes() == installed.read_bytes():
            return name
    return None


def install_donor(game, name, spec):
    """Install a player body out of another Source game's VPKs.

    The mesh goes into the chell slot like any other body.  Its $includemodel
    animation files go in beside it under their own paths, because that is
    what the mesh asks for by name and the engine looks nowhere else.
    """
    common = os.path.dirname(os.path.abspath(game.root))
    root = os.path.join(common, spec["dir"])
    if not os.path.isdir(root):
        sys.exit("donor game is not installed here: %s" % root)
    vpks = [VPK(os.path.join(root, n)) for n in sorted(os.listdir(root))
            if n.endswith("_dir.vpk")]
    if not vpks:
        sys.exit("no *_dir.vpk found in %s" % root)

    def grab(path):
        for v in vpks:
            if path.lower() in v.entries:
                return v.read(path)
        return None

    out_dir = game.path(PLAYER_MODEL_DIR)
    os.makedirs(out_dir, exist_ok=True)
    for part in PLAYER_MODEL_PARTS:
        stale = os.path.join(out_dir, "player." + part)
        if os.path.isfile(stale):
            os.remove(stale)

    written = []
    for part in PLAYER_MODEL_PARTS:
        data = grab("%s.%s" % (spec["base"], part))
        if data is None:
            continue
        with open(os.path.join(out_dir, "player." + part), "wb") as fh:
            fh.write(data)
        written.append(part)
    if not written:
        sys.exit("nothing extracted for %s -- wrong path?" % spec["base"])

    # MDLCache resolves the .vvd and .vtx by the name stored INSIDE the .mdl,
    # not by the path the model was loaded from. INFRA's own characters get
    # away with the swap because their internal name still points at a real
    # INFRA file; a donor's does not, and the mesh data then fails to load:
    #     MDLCache: Failed load of .VVD data for player/ct_urban.mdl
    # So the body goes in a second time, under the path its own name asks for.
    mirrored = []
    for part in PLAYER_MODEL_PARTS:
        data = grab("%s.%s" % (spec["base"], part))
        if data is None:
            continue
        dest = game.path("infra/%s.%s" % (spec["base"], part))
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with open(dest, "wb") as fh:
            fh.write(data)
        mirrored.append(dest)

    extras = []
    for rel in spec.get("extra", []):
        data = grab(rel)
        if data is None:
            print("  WARNING: %s is missing from the donor, so the animations"
                  " will not resolve" % rel)
            continue
        dest = game.path("infra/" + rel)
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with open(dest, "wb") as fh:
            fh.write(data)
        extras.append(rel)

    print("Player model is now %s" % name)
    print("  source : %s  (%s)" % (spec["base"], spec["dir"]))
    print("  written: %s" % ", ".join("player." + p for p in written))
    for rel in extras:
        print("  beside : infra/%s" % rel)
    if mirrored:
        print("  mirror : infra/%s.* (what the model calls itself)" % spec["base"])
    print("")
    print("  %s" % spec["note"])
    print("")
    print("These files belong to the donor game and stay on this machine.")
    print("`infra_mp.py model infra_player` puts the stock body back.")
    return 0


def cmd_model(game, args):
    name = args.target
    if not name or name == "list":
        print("Player bodies available (swapped in as %s/player.*):\n" % PLAYER_MODEL_DIR)
        for k, v in MODEL_CHOICES.items():
            note = "stock first-person rig, no locomotion" if k == "infra_player" \
                   else "NPC rig, no multiplayer locomotion"
            print("  %-22s %-42s %s" % (k, v, note))
        print("")
        print("Included with this project:")
        print("")
        for k, note in BUNDLED_MODELS.items():
            print("  %-22s %s" % (k, note))
        print("")
        print("Borrowed from another game installed on this machine:")
        print("")
        for k, spec in DONOR_MODELS.items():
            print("  %-22s %-42s %s" % (k, spec["base"], spec["note"]))
        print("\n  python infra_mp.py model mark")
        print("  python infra_mp.py model infra_player     # back to stock")
        return 0
    if name in BUNDLED_MODELS:
        return install_bundled(game, name)
    if name in DONOR_MODELS:
        return install_donor(game, name, DONOR_MODELS[name])
    if name not in MODEL_CHOICES:
        sys.exit("unknown model %r -- run `infra_mp.py model list`" % name)

    base = MODEL_CHOICES[name]
    vpks = open_all(game.root)
    out_dir = game.path(PLAYER_MODEL_DIR)
    os.makedirs(out_dir, exist_ok=True)

    # Clear the slot first: leaving a stale .phy from a rig with a different
    # bone count next to a new mesh is asking for trouble on ragdoll.
    for part in PLAYER_MODEL_PARTS:
        stale = os.path.join(out_dir, "player." + part)
        if os.path.isfile(stale):
            os.remove(stale)

    written = []
    for part in PLAYER_MODEL_PARTS:
        src = "%s.%s" % (base, part)
        data = None
        for v in vpks:
            if src.lower() in v.entries:
                data = v.read(src)
                break
        if data is None:
            continue
        with open(os.path.join(out_dir, "player." + part), "wb") as fh:
            fh.write(data)
        written.append(part)

    if not written:
        sys.exit("nothing extracted for %s -- wrong path?" % base)
    print("Player model is now %s" % name)
    print("  source : %s" % base)
    print("  written: %s" % ", ".join("player." + p for p in written))
    if "phy" not in written:
        print("  note   : this body ships no .phy (no collision/ragdoll mesh).")
        print("           Movement and rendering are unaffected; the death")
        print("           ragdoll may misbehave.")
    print("\nThe engine keeps the model's internal name, which will not match the")
    print("path -- that is fine, it never looks at it.")
    return 0
