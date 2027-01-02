# MelvorDeck

**[Melvor Idle 2](https://store.steampowered.com/app/3218350/) timers on an Elgato Stream Deck, for [OpenDeck](https://github.com/nekename/OpenDeck) on Linux.** One key or dial shows what runs out or gets ready next, also while the game is closed, so you know when the game needs you again. Tested on CachyOS (Arch-based, KDE Plasma 6) with a Stream Deck+.

![A key with one timer and the next one's time below, the later timers after a tap, a pet banner, and a dial with a warning](docs/keys.png)

*Drawn by the test program with made-up numbers. Timers over 12 hours, as in this picture, are normally hidden; the limit is a setting.*

> 🤖 **Made with AI.** The code, tests, texts and icon were written by AI assistants (ChatGPT, Gemini and Claude). Ville decided what to make and tried it out. Look through the code before you run it.

## What it shows

- **Timers:** supplies of the current activity, crops you harvest by hand, wine, ranch food and ranch money. Optional: next level, potions, unplanted plots, petting and enclosure repairs.
- **Warnings** with a red border when something is about to run out, and **banners** for new pets, new items, a full bank and similar. Banners about problems go away by themselves when the problem is solved in the game, and an item's banner when you click, equip or drag the item. If you set a stop condition in the game, the key shows the time until that, with a small flag, when it comes before the materials run out, and "DONE!" when it is reached. "NOT ENOUGH" says right at the start that a material won't last that long. New items can be limited to the ones you find, without those you cook, smith or craft. Sounds are optional. These come only while the game is open.
- **Limit:** when the game stops making progress because it has been closed too long.

Times are estimates from your recent use, and for stop conditions from the game's own numbers, so luck or a change of activity moves them.

## What is included

| Folder | What |
|---|---|
| `bridge/` | The mod (C#) for [Melvor Mod Loader](https://github.com/falorfrozen-cmd/MelvorModLoader). Writes the current numbers to a file once a second. It only reads the game and never changes items, money or saves |
| `src/`, `dev.deckplugins.melvor2.sdPlugin/` | The OpenDeck plugin (Rust) and its settings page. Reads that file and draws the key. Uses no network |
| `safeguards/` | Optional, from source only: a script that copies your saves to a zip at each start of the game and keeps the last 30 |
| `build.sh`, `install.sh`, `package.py`, `tests/` | Building, installing, making the downloads and testing |

**Not included:** the game, the mod loader, or any of their files. The loader is falorfrozen's own project with its own licence.

## Installing

You need the native Linux version of Melvor Idle 2 from Steam (tested with 0.11.9), OpenDeck (tested with 2.14), and Git, Python 3 and the .NET 10 SDK for building the mod loader, which has no ready-made Linux version.

1. Build the loader's zip ([its instructions](https://github.com/falorfrozen-cmd/MelvorModLoader#packaging-the-linux-zip); tested with 0.3.2):

   ```bash
   git clone https://github.com/falorfrozen-cmd/MelvorModLoader.git
   bash MelvorModLoader/Dev/package-linux.sh "$HOME/.local/share/Steam/steamapps/common/Melvor Idle 2" "$PWD/MelvorModLoader-linux-x86_64.zip"
   ```
2. Download the mod and the plugin from [Releases](https://github.com/VilleNur/MelvorDeck/releases/latest).
3. Close the game. Extract the loader's zip and `MelvorDeck-mod-….zip` into the game's folder.
4. In OpenDeck's plugin window, install `MelvorDeck-plugin-….zip` from file.
5. Drag **Melvor Idle 2 Monitor > Timers** onto a key or dial. If it isn't in the list, restart OpenDeck.

**Updating:** steps 2 to 4 with the new files, without the loader's zip.

### From source

This also sets up the save backups. It needs Rust, Python 3.11 or newer and `bsdtar` too. Do step 1 above, then in the same folder, with the game closed:

```bash
git clone https://github.com/VilleNur/MelvorDeck.git
cd MelvorDeck
./install.sh --loader ../MelvorModLoader-linux-x86_64.zip
```

For the save backups, set the game's launch options in Steam to the line it prints. If Steam keeps the game somewhere else, set `GAME_DIR` to its folder. `--dry-run` builds and only says what it would install. To update, `git pull` and run `./install.sh`.

**Removing:** delete `override.cfg`, `data_MelvorModLoader_linuxbsd_x86_64` and `mods` from the game's folder (this removes the loader and all its mods), clear the launch options if you set them, and remove the plugin in OpenDeck. Backups and the last timers stay in `~/.local/state/melvordeck`.

## Using it

| | Key | Dial |
|---|---|---|
| Later timers for 15 seconds, or clear a banner or warning | tap | tap the strip |
| Clear all banners and warnings | hold | press, or hold the strip |
| Start Melvor when it is closed | hold | hold the strip |

"Wheat+" means that wheat and at least one other crop are ready. Under **Farming** in the key's settings you choose which types of crops come first and which are ignored, and see what grows in each.

Timers over 12 hours away are left out of the normal list. That limit, the rows, warnings, banners and sounds are in the key's settings in OpenDeck. The mod has a few settings of its own in the game's **Mods** menu. Its window also shows its version, and says when a game update has broken something.

**The key says**
- **Offline:** no timers known. If the game is open, the mod didn't start: see `MelvorModLoader.log` in the game's folder.
- **Learning:** too few actions seen for an estimate.
- **Idle:** nothing is being done.
- **Paused:** the game's tracker is paused, so there is nothing to estimate from. The activity itself goes on.
- **Full:** the game has been closed too long and makes no more progress.

**Getting a save back** from the save backups: close the game and copy the current saves somewhere safe. Then take the character's file from a zip in `~/.local/state/melvordeck/backups` and put it in `~/.local/share/Games By Malcs/Melvor Idle 2/steam/<account>/saves`.

## About

A hobby project, tested on one computer. The game is in alpha, so an update can break the mod. Bug reports are welcome, code contributions are not: see [CONTRIBUTING.md](CONTRIBUTING.md). Design decisions are in [REBUILD.md](REBUILD.md).

Not connected to Games by Malcs, Jagex, falorfrozen, Elgato or OpenDeck. [MIT licence](LICENSE), for what is in this repository.
