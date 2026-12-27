"""Build the zip that players install: python -m tools.package"""

import datetime
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from patcher import native  # noqa: E402

TEXT = {".bat", ".cmd", ".ps1", ".txt"}
NOTICES = "ThirdPartySoftwareNotice.txt"


def game_files():
    """Every file for the game, by its place in the infra folder."""
    files = {
        "addons/infra_mp.dll": native.build(),
        "addons/infra_mp.vdf": (native.ROOT / "infra_mp.vdf").read_bytes(),
    }
    for page in native.PAGES.glob("infra_mp_*.res"):
        files["scripts/screens/" + page.name] = page.read_bytes()
    for name in (native.EPIC_LIBRARY, native.EPIC_SETTINGS):
        files["addons/infra_mp_epic/" + name] = (native.EPIC / name).read_bytes()
    for name in ("mark", "walkie", "outfit"):
        source = ROOT / "assets" / name
        for folder in ("models", "materials", "scripts"):
            for file in (source / folder).rglob("*"):
                if file.is_file():
                    files[file.relative_to(source).as_posix()] = file.read_bytes()
    return files


def package(version=None):
    needed = [native.EPIC / native.EPIC_LIBRARY, native.EPIC / native.EPIC_SETTINGS,
              native.EPIC / NOTICES, ROOT / "assets/mark/models/player/chell/player.mdl"]
    missing = [str(path.relative_to(ROOT)) for path in needed if not path.is_file()]
    if missing:
        sys.exit("Missing: " + ", ".join(missing) + '\nSee Build from source in README.md.')
    if not native.has_secret(native.epic_settings()):
        sys.exit("ClientSecret is not filled in in assets/epic/settings.txt")
    own = ROOT / "packaging"
    files = {"files/infra/" + name: data for name, data in game_files().items()}
    files["files/setup.ps1"] = (own / "setup.ps1").read_bytes()
    files["files/Epic notices.txt"] = (native.EPIC / NOTICES).read_bytes()
    files["Install.cmd"] = (own / "Install.cmd").read_bytes()
    files["Uninstall.cmd"] = (own / "Uninstall.cmd").read_bytes()
    files["Second INFRA.bat"] = (own / "Second INFRA.bat").read_bytes()
    files["READ ME FIRST.txt"] = (own / "README.txt").read_bytes()

    name = f"INFRA-Co-op-{version or datetime.date.today()}"
    target = ROOT / "dist" / (name + ".zip")
    target.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as output:
        for path, data in sorted(files.items()):
            if Path(path).suffix in TEXT:
                data = data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")
            output.writestr(f"{name}/{path}", data)
    print(f"{target} ({target.stat().st_size / 1e6:.1f} MB, {len(files)} files)")
    return target


if __name__ == "__main__":
    package(*sys.argv[1:2])
