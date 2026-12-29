#!/usr/bin/python3 -I
"""Steam launch option for Melvor Idle 2: copy the saves, then start the game.

In the game's launch options: <path to this file> %command%
The game always starts. If the saves can't be copied, a notification says so.
"""
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import zipfile

SAVES = Path.home() / ".local/share/Games By Malcs/Melvor Idle 2/steam"
BACKUPS = Path.home() / ".local/state/melvordeck/backups"
OURS = re.compile(r"melvor-\d{8}T\d{12}Z-[a-f0-9]{12}\.zip")
KEEP = 30


def read_saves(root):
    """The characters and the game's own backups of them. Settings and anything else stay out."""
    found = {}
    for folder in ("saves", "save_backups"):
        for path in sorted(root.glob(f"*/{folder}/*")):
            if path.parts[-3].isdecimal() and path.suffix.lower() in (".sav", ".bak") and path.is_file():
                found[str(path.relative_to(root))] = path.read_bytes()
    active = [data for name, data in found.items() if "/saves/" in name and name.lower().endswith(".sav")]
    if not active:
        raise ValueError("no saves found")
    if not all(active):
        raise ValueError("a save is empty")
    return found


def digests(saves):
    return {name: hashlib.sha256(data).hexdigest() for name, data in saves.items()}


def verify(path, expected):
    with zipfile.ZipFile(path) as z:
        if digests({n: z.read(n) for n in z.namelist() if n != "snapshot.json"}) != expected:
            raise ValueError("the copy differs from the saves")


def backup(saves=SAVES, folder=BACKUPS):
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    data = read_saves(saves)
    hashes = digests(data)
    when = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    dest = folder / f"melvor-{when}-{os.urandom(6).hex()}.zip"
    with tempfile.NamedTemporaryFile(dir=folder, delete=False, suffix=".part") as f:
        temp = Path(f.name)
    try:
        with zipfile.ZipFile(temp, "w") as z:
            for name, content in data.items():
                z.writestr(name, content)
            z.writestr("snapshot.json", json.dumps({"utc": when, "files": hashes}, sort_keys=True))
        verify(temp, hashes)
        with temp.open("rb") as f:
            os.fsync(f.fileno())
        temp.replace(dest)
    finally:
        temp.unlink(missing_ok=True)
    # Old copies go only once the new one is in place.
    for old in sorted(p for p in folder.iterdir() if OURS.fullmatch(p.name))[:-KEEP]:
        old.unlink()
    return dest


def warn(text):
    print("MelvorDeck:", text, file=sys.stderr)
    try:
        subprocess.run(["notify-send", "-a", "MelvorDeck", "-u", "critical", "Melvor saves were not copied", text], timeout=3, check=False)
    except (OSError, subprocess.TimeoutExpired):
        pass


def main(command):
    try:
        backup()
    except Exception as e:
        warn(f"The game starts anyway. Reason: {e or type(e).__name__}")
    if command:
        os.execvp(command[0], command)


if __name__ == "__main__":
    main(sys.argv[1:])
