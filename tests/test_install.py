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
            self.assertEqual(len(list(materials.iterdir())), 15)
            # The badge of each player, which the native part draws.
            model = (slot / "player.mdl").read_bytes()
            source = (native.ROOT / "src/patch/badge.rs").read_text("utf8")
            for badge in ("mark_badge_%d" % slot for slot in (1, 2, 3, 4)):
                self.assertIn(badge.encode() + b"\0", model)
                self.assertIn('c"models/player/mark/%s"' % badge, source)
                self.assertIn(badge, (materials / (badge + ".vmt")).read_text("utf8"))
                self.assertTrue((materials / (badge + ".vtf")).is_file())

    def test_menu_pages_come_and_go(self):
        with tempfile.TemporaryDirectory() as root:
            game = Namespace(path=lambda name: str(Path(root, name)))
            screens = Path(root, native.SCREENS)
            screens.mkdir(parents=True)
            (screens / "infra_menu_main.res").write_bytes(b"stock")
            install.commit(native.page_files(game, False))
            source = "".join((native.ROOT / "src/patch" / name).read_text("utf8")
                             for name in ("menu.rs", "radio/screen.rs"))
            for page in screens.glob("infra_mp_*.res"):
                if page.name != "infra_mp_lobby.res":
                    self.assertIn(page.name, source)
            self.assertEqual(len(list(screens.iterdir())), 15)
            install.commit(native.page_files(game, True))
            self.assertEqual([f.name for f in screens.iterdir()], ["infra_menu_main.res"])

    def test_the_walkie_talkie_comes_and_goes(self):
        with tempfile.TemporaryDirectory() as root:
            game = Namespace(path=lambda name: str(Path(root, name)))
            models = Path(root, "infra/models/weapons")
            install.commit(native.walkie_files(game, False))
            source = "".join((native.ROOT / "src/patch" / name).read_text("utf8")
                             for name in ("radio.rs", "held.rs"))
            shown = sorted(models.glob("*.mdl"))
            self.assertEqual(len(shown), 3)
            for model in shown:
                self.assertIn("models/weapons/" + model.name, source)
            self.assertIn(native.MICROPHONE.rpartition("/")[2],
                          (native.ROOT / "src/patch/talk/choice.rs").read_text("utf8"))
            install.commit(native.walkie_files(game, True))
            self.assertEqual([f for f in Path(root).rglob("*") if f.is_file()], [])

    def test_the_outfits_come_and_go(self):
        with tempfile.TemporaryDirectory() as root:
            game = Namespace(path=lambda name: str(Path(root, name)))
            install.commit(native.outfit_files(game, False))
            source = (native.ROOT / "src/patch/outfit/looks.rs").read_text("utf8")
            models = sorted(Path(root, "infra/models/infra_mp").glob("*.mdl"))
            self.assertEqual(len(models), 9)
            for model in models:
                self.assertIn("models/infra_mp/" + model.name, source)
                for end in (".vvd", ".dx90.vtx"):
                    self.assertTrue(model.with_suffix(end).is_file())
            pictures = Path(root, "infra/materials/vgui/infra_mp")
            self.assertEqual(len(list(pictures.glob("*.vtf"))), 120)
            for picture in pictures.glob("*.vmt"):
                self.assertIn("vgui/infra_mp/" + picture.stem, picture.read_text("utf8"))
                self.assertTrue(picture.with_suffix(".vtf").is_file())
            self.assertIn(native.CHOSEN_OUTFIT.rpartition("/")[2],
                          (native.ROOT / "src/patch/outfit.rs").read_text("utf8"))
            install.commit(native.outfit_files(game, True))
            self.assertEqual([f for f in Path(root).rglob("*") if f.is_file()], [])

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
