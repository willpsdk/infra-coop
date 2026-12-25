import tempfile
import unittest
from argparse import Namespace
from pathlib import Path
from unittest.mock import patch

import infra_mp as mp
from patcher import install, models, native


class InstallationTests(unittest.TestCase):
    def test_default_profile(self):
        args = Namespace(action="apply", only=None, all=False)
        patches = mp.selected(args)
        pair = {p["file"] for p in patches if p["id"] == mp.DIRECT_ORIGIN}
        self.assertEqual(pair, {"infra/bin/client.dll", "infra/bin/server.dll"})
        self.assertTrue(all(p["required"] for p in patches))
        args.all = True
        self.assertNotIn("linear-origin", {p["id"] for p in mp.selected(args)})

    def test_config_round_trip(self):
        for original in (None, b"", b"echo hi", b"// \xff\n", b"echo hi\r\n\r\n"):
            with self.subTest(original=original):
                installed = install.update_config(original, mp.AUTOEXEC)
                self.assertEqual(install.update_config(installed, mp.AUTOEXEC), installed)
                self.assertEqual(install.update_config(installed, None), original)

    def test_mapspawn_preserves_later_edits(self):
        original = b"// original\r\n"
        extra = b"// another mod\n"
        data = install.managed_block(original, mp.HOOK) + extra
        self.assertEqual(install.managed_block(data, None), original + extra)
        with self.assertRaises(ValueError):
            install.managed_block(original + install.BEGIN + extra, None)

    def test_locked_second_file_restores_first(self):
        with tempfile.TemporaryDirectory() as root:
            first, second = Path(root, "first"), Path(root, "second")
            first.write_bytes(b"old")
            replace = install.os.replace

            def lock_second(src, dst):
                if dst == second:
                    raise PermissionError("locked")
                replace(src, dst)

            with patch.object(install.os, "replace", lock_second):
                with self.assertRaises(PermissionError):
                    install.commit({first: b"new", second: b"new"})
            self.assertEqual(first.read_bytes(), b"old")
            self.assertEqual(list(Path(root).iterdir()), [first])

    @unittest.skipUnless((models.ASSETS / "mark/models").is_dir(), "Mark's files are not here")
    def test_bundled_model_replaces_the_old_one(self):
        with tempfile.TemporaryDirectory() as root:
            game = Namespace(path=lambda name: str(Path(root, name)))
            slot = Path(root, models.PLAYER_MODEL_DIR)
            slot.mkdir(parents=True)
            for part in ("mdl", "phy"):
                (slot / ("player." + part)).write_bytes(b"old")
            with patch("builtins.print"):
                self.assertEqual(models.install_bundled(game, "mark"), 0)
            self.assertEqual({f.name for f in slot.iterdir()},
                             {"player.mdl", "player.vvd", "player.dx90.vtx"})
            self.assertEqual((slot / "player.mdl").read_bytes()[:4], b"IDST")
            materials = Path(root, "infra/materials/models/player/mark")
            self.assertEqual(len(list(materials.iterdir())), 7)

    def test_menu_pages_come_and_go(self):
        with tempfile.TemporaryDirectory() as root:
            game = Namespace(path=lambda name: str(Path(root, name)))
            screens = Path(root, native.SCREENS)
            screens.mkdir(parents=True)
            (screens / "infra_menu_main.res").write_bytes(b"stock")
            install.commit(native.page_files(game, False))
            source = (native.ROOT / "src/patch/menu.rs").read_text("utf8")
            for page in screens.glob("infra_mp_*.res"):
                if page.name != "infra_mp_lobby.res":
                    self.assertIn(page.name, source)
            self.assertEqual(len(list(screens.iterdir())), 9)
            install.commit(native.page_files(game, True))
            self.assertEqual([f.name for f in screens.iterdir()], ["infra_menu_main.res"])

    def test_epic_settings_keep_a_filled_in_secret(self):
        example = (native.EPIC / native.EPIC_EXAMPLE).read_bytes()
        self.assertFalse(native.has_secret(example))
        with (tempfile.TemporaryDirectory() as root, tempfile.TemporaryDirectory() as source,
              patch.object(native, "EPIC", Path(source))):
            (native.EPIC / native.EPIC_EXAMPLE).write_bytes(example)
            game = Namespace(path=lambda name: str(Path(root, name)))
            folder = Path(root, "infra/addons/infra_mp_epic")
            with patch("builtins.print"):
                self.assertEqual(native.epic_files(game, False), {})
            (native.EPIC / native.EPIC_LIBRARY).write_bytes(b"library")
            install.commit(native.epic_files(game, False))
            self.assertEqual({f.name for f in folder.iterdir()},
                             {native.EPIC_LIBRARY, native.EPIC_SETTINGS})
            settings = folder / native.EPIC_SETTINGS
            shipped = settings.read_bytes()
            for key in (b"ProductId", b"SandboxId", b"DeploymentId", b"ClientId", b"ClientSecret"):
                self.assertIn(key + b" =", shipped)
            settings.write_bytes(b"ClientSecret = filled")
            install.commit(native.epic_files(game, False))
            self.assertEqual(settings.read_bytes(), b"ClientSecret = filled")
            settings.write_bytes(shipped)
            install.commit(native.epic_files(game, True))
            self.assertEqual(list(folder.iterdir()), [])

    def test_secret_detection(self):
        self.assertFalse(native.has_secret(None))
        self.assertFalse(native.has_secret(b"ClientSecret =\r\n# ClientSecret = x"))
        self.assertTrue(native.has_secret(b"\xef\xbb\xbfclientsecret=x"))
