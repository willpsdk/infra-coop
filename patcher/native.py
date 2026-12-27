"""Install the optional Rust server plugin without changing either game DLL."""

import subprocess
from pathlib import Path

from patcher import install


ROOT = Path(__file__).resolve().parents[1] / "native"
TARGET = "i686-pc-windows-msvc"
# The co-op pages of the main menu, next to the game's own screens.
PAGES = ROOT.parent / "assets" / "menu"
SCREENS = "infra/scripts/screens/"
# The walkie-talkie's models, materials and screen, by their place in the game.
WALKIE = ROOT.parent / "assets" / "walkie"
OUTFIT = ROOT.parent / "assets" / "outfit"
# Where the mod remembers which microphone the player chose.
MICROPHONE = "infra/cfg/infra_mp_microphone.txt"
VOLUMES = "infra/cfg/infra_mp_volumes.txt"
CHOSEN_OUTFIT = "infra/cfg/infra_mp_outfit.txt"
# Epic's own library, unchanged, and what it needs to know about the product.
EPIC = ROOT.parent / "assets" / "epic"
EPIC_LIBRARY = "EOSSDK-Win32-Shipping.dll"
EPIC_SETTINGS = "settings.txt"
EPIC_EXAMPLE = "settings.example.txt"


def build():
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--offline", "--target", TARGET,
         "--target-dir", "target"],
        cwd=ROOT, check=True,
    )
    return (ROOT / "target" / TARGET / "release" / "infra_mp.dll").read_bytes()


def page_files(game, remove):
    return {Path(game.path(SCREENS + page.name)): None if remove else page.read_bytes()
            for page in sorted(PAGES.glob("infra_mp_*.res"))}


def asset_files(folder, game, remove):
    return {Path(game.path("infra/" + file.relative_to(folder).as_posix())):
            None if remove else file.read_bytes()
            for file in sorted(folder.rglob("*")) if file.is_file()}


def walkie_files(game, remove):
    return asset_files(WALKIE, game, remove)


def outfit_files(game, remove):
    return asset_files(OUTFIT, game, remove)


def has_secret(settings):
    lines = (settings or b"").decode("utf-8-sig", "replace").splitlines()
    values = [line.partition("=") for line in lines if not line.lstrip().startswith("#")]
    return any(key.strip().lower() == "clientsecret" and value.strip()
               for key, _, value in values)


def epic_settings():
    """The settings with the secret stay out of the repository, the example is in it."""
    return install.read_optional(EPIC / EPIC_SETTINGS) or (EPIC / EPIC_EXAMPLE).read_bytes()


def epic_files(game, remove):
    folder = Path(game.path("infra/addons/infra_mp_epic"))
    ours = epic_settings()
    theirs = install.read_optional(folder / EPIC_SETTINGS)
    library = install.read_optional(EPIC / EPIC_LIBRARY)
    if library is None and not remove:
        print(f"Without {EPIC / EPIC_LIBRARY}, mp_net_epic will not work. See Build from source in README.md.")
        return {}
    files = {folder / EPIC_LIBRARY: None if remove else library}
    # A secret that was only filled in inside the game folder is not ours to lose.
    if theirs is None or theirs == ours or has_secret(ours) or not has_secret(theirs):
        files[folder / EPIC_SETTINGS] = None if remove else ours
    return files


def plugin_files(game, remove):
    addons = Path(game.path("infra/addons"))
    dll = addons / "infra_mp.dll"
    vdf = addons / "infra_mp.vdf"
    manifest = (ROOT / vdf.name).read_bytes()
    existing = install.read_optional(vdf)
    if existing is not None and existing.split() != manifest.split():
        raise ValueError(f"Unrecognized plugin manifest: {vdf}")
    if dll.exists() and b"INFRA Multiplayer 0.1." not in dll.read_bytes():
        raise ValueError(f"Unrecognized plugin DLL: {dll}")
    if remove:
        return {vdf: None, dll: None, **page_files(game, True), **walkie_files(game, True),
                **outfit_files(game, True), **epic_files(game, True),
                Path(game.path(MICROPHONE)): None, Path(game.path(VOLUMES)): None,
                Path(game.path(CHOSEN_OUTFIT)): None}
    return {dll: build(), vdf: manifest, **page_files(game, False),
            **walkie_files(game, False), **outfit_files(game, False),
            **epic_files(game, False)}


def installed(game):
    return all(Path(game.path("infra/addons/infra_mp." + ext)).is_file()
               for ext in ("vdf", "dll"))
