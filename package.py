#!/usr/bin/env python3
"""Build the two downloads into dist/: the mod and the OpenDeck plugin. Publishes nothing.

Stops if something isn't committed, a test fails, or a file holds a path of this computer
or isn't on the list below.
"""
import json, os, re, subprocess, sys, tomllib, zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
ID = "dev.deckplugins.melvor2.sdPlugin"
BIN = "x86_64-unknown-linux-gnu/bin/opendeck-melvor2"
GLIBC = (2, 39)  # Ubuntu 24.04, Debian 13, Fedora 40

MOD_README = """MelvorDeck {version}: the game mod
https://github.com/VilleNur/MelvorDeck

Sends Melvor Idle 2's timers to a Stream Deck. It only reads the game and never
changes items, money or saves. To see the timers you need the MelvorDeck plugin in
OpenDeck, on Linux.

Needs
  Melvor Idle 2, the native Linux version (tested with 0.11.9)
  Melvor Mod Loader by falorfrozen (tested with 0.3.2), not included:
  https://github.com/falorfrozen-cmd/MelvorModLoader

Tested only on CachyOS (Arch-based Linux).

Install   Close the game and extract this zip into the game's folder.
Settings  In the game: Mods > MelvorDeck.
Remove    Delete the folder mods/MelvorDeck.

Made with AI assistants. MIT licence, see LICENSE.txt.
Not connected to Games by Malcs, Jagex or the mod loader's author.
"""


def fail(text):
    sys.exit(f"package.py: {text}")


def run(*cmd, **kw):
    return subprocess.run(cmd, cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE, **kw).stdout


def versions():
    found = {
        tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"],
        json.loads((ROOT / ID / "manifest.json").read_text())["Version"],
        re.search(r"<Version>(.*)</Version>", (ROOT / "bridge/MelvorDeck.csproj").read_text())[1],
    }
    if len(found) != 1:
        fail(f"different versions: {sorted(found)}")
    return found.pop()


def licences():
    """The licence texts of the libraries that end up in the plugin."""
    tree = run("cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    packages = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked"))["packages"]
    out = ["The plugin contains these Rust libraries, each under its own licence.\n"]
    for p in sorted(packages, key=lambda p: p["name"]):
        if (p["name"], "v" + p["version"]) not in used or p["source"] is None or p["name"] == "deck-sdk":
            continue  # not in the plugin, or our own
        files = sorted(f for f in Path(p["manifest_path"]).parent.iterdir()
                       if f.is_file() and re.match(r"(licen[cs]e|copying|copyright|notice|unlicense)", f.name, re.I))
        # Where there is a choice, MIT.
        mit = [f for f in files if "mit" in f.name.lower()]
        if "MIT" in p["license"] and " AND " not in p["license"] and mit:
            files = mit
        if not files:
            fail(f"no licence text for {p['name']}")
        out.append(f"{'=' * 78}\n{p['name']} {p['version']}  ({p['license']})\n{p['repository'] or ''}\n{'=' * 78}\n")
        out += [f.read_text(errors="replace").strip() + "\n" for f in files]
    return "\n".join(out)


def rust_licence():
    sysroot = Path(run("rustc", "--print", "sysroot").strip())
    for f in (sysroot / "share/doc/rust/COPYRIGHT-library.html", Path("/usr/share/licenses/rust/COPYRIGHT-library.html.rustc")):
        if f.is_file():
            return f.read_bytes()
    fail("no licence text for Rust's standard library")


def check(name, data):
    """No path of this computer, also not in the two-byte text of a .NET file."""
    for word in {str(Path.home()), str(ROOT.parent), "/home/"}:
        if word.encode() in data or word.encode("utf-16-le") in data:
            fail(f"{name} contains '{word}'")


def pack(target, files, allowed):
    if set(files) != set(allowed):
        fail(f"{target.name}: unexpected files {sorted(set(files) ^ set(allowed))}")
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name, data in sorted(files.items()):
            data = data.encode() if isinstance(data, str) else data
            check(name, data)
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3
            info.external_attr = (0o100755 if name.endswith(BIN) else 0o100644) << 16
            z.writestr(info, data)


def main():
    if run("git", "status", "--porcelain"):
        fail("commit first, so that the downloads match a commit")
    version = versions()
    flags = [f"--remap-path-prefix={Path.home()}=/user", f"--remap-path-prefix={ROOT.parent}=/src"]
    env = os.environ | {"CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)}
    log = subprocess.run(["./build.sh"], cwd=ROOT, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if log.returncode:
        fail("build.sh failed:\n" + log.stdout)

    plugin = ROOT / "build" / ID
    needs = re.findall(r"GLIBC_(\d+)\.(\d+)", run("objdump", "-T", str(plugin / BIN)))
    newest = max(tuple(map(int, n)) for n in needs)
    if newest > GLIBC:
        fail(f"the plugin needs glibc {newest}")

    licence = (ROOT / "LICENSE").read_text()
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    mod = "mods/MelvorDeck/"
    pack(dist / f"MelvorDeck-mod-{version}.zip", {
        mod + "MelvorDeck.dll": (ROOT / "build/MelvorDeck/MelvorDeck.dll").read_bytes(),
        mod + "README.txt": MOD_README.format(version=version),
        mod + "LICENSE.txt": licence,
    }, [mod + "MelvorDeck.dll", mod + "README.txt", mod + "LICENSE.txt"])
    files = {f"{ID}/{f.relative_to(plugin)}": f.read_bytes() for f in plugin.rglob("*") if f.is_file()}
    files |= {f"{ID}/LICENSE.txt": licence, f"{ID}/THIRD-PARTY.txt": licences(), f"{ID}/THIRD-PARTY-rust.html": rust_licence()}
    ours = [f for f in run("git", "ls-files", ID).splitlines()]
    pack(dist / f"MelvorDeck-plugin-{version}.zip", files,
         ours + [f"{ID}/{n}" for n in (BIN, "LICENSE.txt", "THIRD-PARTY.txt", "THIRD-PARTY-rust.html")])
    for f in sorted(dist.glob(f"*-{version}.zip")):
        print(f"{f.relative_to(ROOT)}  {f.stat().st_size / 1000:.0f} kB  sha256 {run('sha256sum', str(f)).split()[0]}")


main()
