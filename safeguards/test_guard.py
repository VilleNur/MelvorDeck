import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import guard as g


class Tests(unittest.TestCase):
    def setUp(self):
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.home = Path(td.name)
        self.saves = self.home / g.SAVES.relative_to(Path.home())
        self.folder = self.home / g.BACKUPS.relative_to(Path.home())
        self.active = self.saves / "123/saves/a.sav"
        self.active.parent.mkdir(parents=True)
        self.active.write_bytes(b"character")
        self.bak = self.saves / "123/save_backups/old.bak"
        self.bak.parent.mkdir()
        self.bak.write_bytes(b"previous save")
        (self.saves / "123/userSettings.json").write_bytes(b"excluded")

    def backup(self):
        return g.backup(self.saves, self.folder)

    def zips(self):
        return sorted(self.folder.glob("melvor-*.zip"))

    def launch(self):
        """The script as Steam runs it, with stand-ins for the game and the notification."""
        for name, line in {
            "game": 'echo "$(umask) $(ls "$HOME/.local/state/melvordeck/backups" | wc -l) $*"; exit 7',
            "notify-send": 'echo "$*" >> "$HOME/told"',
        }.items():
            (self.home / name).write_text(f"#!/bin/sh\n{line}\n")
            (self.home / name).chmod(0o700)
        env = dict(os.environ, HOME=str(self.home), PATH=f"{self.home}:{os.environ['PATH']}")
        command = [sys.executable, "-I", "-B", g.__file__, str(self.home / "game"), "two words", "--test"]
        r = subprocess.run(command, env=env, capture_output=True, text=True, umask=0o022)
        told = self.home / "told"
        return r.returncode, r.stdout.strip(), told.read_text() if told.exists() else ""

    def test_copies_then_starts_the_game(self):
        self.assertEqual(self.launch(), (7, "0022 1 two words --test", ""))
        with zipfile.ZipFile(self.zips()[0]) as z:
            self.assertEqual(sorted(z.namelist()), ["123/save_backups/old.bak", "123/saves/a.sav", "snapshot.json"])
            self.assertEqual(z.read("123/saves/a.sav"), b"character")
        self.assertEqual(self.zips()[0].stat().st_mode & 0o777, 0o600)

    def test_starts_and_warns_without_a_copy(self):
        self.active.unlink()
        code, out, told = self.launch()
        self.assertEqual((code, out), (7, "0022 0 two words --test"))
        self.assertIn("no saves found", told)

    def test_an_empty_save_pushes_out_no_good_copy(self):
        for _ in range(g.KEEP):
            self.backup()
        before = self.zips()
        self.active.write_bytes(b"")
        with self.assertRaises(ValueError):
            self.backup()
        self.assertEqual(self.zips(), before)

    def test_a_bad_copy_is_dropped(self):
        for _ in range(g.KEEP):
            self.backup()
        before = sorted(self.folder.iterdir())
        with patch("guard.verify", side_effect=ValueError("bad")), self.assertRaises(ValueError):
            self.backup()
        self.assertEqual(sorted(self.folder.iterdir()), before)

    def test_verify_notices_a_difference(self):
        with self.assertRaises(ValueError):
            g.verify(self.backup(), {"123/saves/a.sav": "0"})

    def test_keeps_the_newest_and_other_files(self):
        self.folder.mkdir(parents=True)
        other = self.folder / "unrelated.zip"
        other.write_bytes(b"mine")
        for i in range(g.KEEP + 4):
            self.active.write_bytes(b"%d" % i)
            self.backup()
        self.assertEqual(len(self.zips()), g.KEEP)
        with zipfile.ZipFile(self.zips()[0]) as z:
            self.assertEqual(z.read("123/saves/a.sav"), b"4")
        self.assertEqual(other.read_bytes(), b"mine")


if __name__ == "__main__":
    unittest.main()
