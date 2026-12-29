# MelvorDeck

> ## 🤖 Made with AI
> **The code, tests, texts and icon here were written by AI assistants**, mostly Gemini by Google and Claude by Anthropic. Ville decided what to make and tried it on a Stream Deck+.
>
> Don't assume that a person has checked every line. Look through the code before you run it, and expect mistakes. The mod and the plugin have no AI in them and send nothing to one.

A key and dial for a Stream Deck with [OpenDeck](https://github.com/nekename/OpenDeck) on Linux, showing what is going on in Melvor Idle 2: when supplies run out, the next level, farming and wine, ranching and money, and banners for pets, new items, a full bank and similar.

![Three keys with two timers, three timers and a pet banner, and the dial's strip with a warning](docs/keys.png)

*Pictures from the test program, with made-up numbers.*

This is a hobby project, tested on one computer: Arch Linux (CachyOS) with a Stream Deck+. It is not connected to Games by Malcs, Jagex, the mod loader's author, Elgato or OpenDeck. Bug reports are welcome, code contributions are not: see [CONTRIBUTING.md](CONTRIBUTING.md).

It has two parts:

- **The mod** (`bridge/`, C#) runs in the game and writes the current numbers once a second to `$XDG_RUNTIME_DIR/melvor-deck-v1.json`. It only reads the game: it changes no items, money, settings or saves. Its own settings are in a JSON file next to it.
- **The plugin** (`src/`, Rust) reads that file and draws the key or dial. It sends nothing to the game and doesn't use the network.

## Needs

- Melvor Idle 2, the native Linux version from Steam. Tested with version 0.11.9. The game is in alpha, so an update can break the mod.
- [Melvor Mod Loader](https://github.com/falorfrozen-cmd/MelvorModLoader) by falorfrozen, version 0.3.2. It is a separate project with its own licence and is **not included here**: get it from its author. Thanks to falorfrozen for the loader and its guide for modders.
- [OpenDeck](https://github.com/nekename/OpenDeck). Tested with 2.14.
- For building: Rust (tested with 1.101), the .NET 10 SDK (Arch: `dotnet-sdk-10.0`, as plain `dotnet-sdk` is a newer version), Python 3.11 or newer and `bsdtar`. Node.js is only for the tests of the settings page.

## Installing

1. Get this and the other plugins next to each other. This one uses their `sdk` folder, so the name `opendeck-plugins` matters. The other plugins needn't be installed.

   ```bash
   git clone https://github.com/VilleNur/Ville-opendeck-plugins.git opendeck-plugins
   git clone https://github.com/VilleNur/MelvorDeck.git
   ```
2. Get the mod loader. For Linux you build its zip yourself, as its [README](https://github.com/falorfrozen-cmd/MelvorModLoader#linux) says under *Packaging the Linux zip*.
3. Close the game and install:

   ```bash
   cd MelvorDeck
   ./install.sh --loader /path/to/MelvorModLoader-linux-x86_64.zip
   ```

   This builds and tests everything, then puts the loader and the mod in the game's folder and the plugin in OpenDeck. `--dry-run` only shows what it would do. Later, `git pull` in both folders and `./install.sh` are enough. If the action isn't in OpenDeck's list, restart OpenDeck.
4. For save backups, set the game's launch options in Steam to `<your home folder>/.local/share/melvordeck/guard.py %command%`. Each start then copies the saves to a zip in `~/.local/state/melvordeck/backups` and keeps the last 30. If that fails you get a notification, and the game starts anyway.

To play without mods, move `override.cfg` out of the game's folder. To remove everything, delete `override.cfg`, `data_MelvorModLoader_linuxbsd_x86_64` and `mods` there, clear the launch options, and remove the plugin in OpenDeck. The save backups and the last readings stay in `~/.local/state/melvordeck` until you delete them.

**Getting a save back:** close the game, and keep a copy of the current saves. Unpack a zip from before the problem somewhere else, and copy the character's file to `~/.local/share/Games By Malcs/Melvor Idle 2/steam/<account>/saves`.

## Using it

Drag **Melvor Idle 2 Monitor > Unified Monitor** onto a key or dial.

| | Key | Dial |
|---|---|---|
| Clear a banner or warning | tap | tap the strip |
| See the later timers for 15 seconds | tap | tap the strip |
| Clear them all | hold for half a second | press |
| Start Melvor when it is closed | hold for half a second | touch and hold the strip |

What is listed, the number of rows, warnings, banners and sounds are in the key's settings in OpenDeck. In the game, the **Mods** menu has a MelvorDeck window with the mod's own settings and a test banner.

It shows the soonest timers and leaves out those with more than 12 hours to go. With fewer timers the rows get bigger. When only one is left, the time below it is the next one, however far away. An activity stops when its first material runs out, so only that one is shown. It goes on without its potion, so potions aren't shown either. Levels are off too; if you turn them on, one that your supplies don't last to stays hidden. Only crops you harvest by hand have a timer. Empty plots, animals that want petting and enclosures that need maintenance aren't mentioned unless you turn that on. All of this can be changed in the key's settings.

Timers can also show when they finish (21:40) instead of the time left. Holding the key starts Melvor through Steam, and can be turned off.

**When you close the game,** the timers go on, also after a restart of OpenDeck or the computer, because Melvor makes up for the time you were away. So the key tells when it needs you again. Urgent warnings, banners and sounds come only while the game is open. **Limit** is how long the game makes progress while it is closed (24 hours, or more with upgrades). After that it says **Full** and the timers stand still.

- **Offline**: nothing known yet, or the game hasn't been open for a week. If it says this while you play, the mod didn't start (see `MelvorModLoader.log` in the game folder).
- **Menu**: no character has been open yet. Otherwise the last timers go on until you open one. **Learning**: not enough actions seen yet for an estimate.
- Times are estimates from recent use. Luck, a full bank or a change of activity changes them.

## Building

`./build.sh`, which `install.sh` runs, builds both parts into `build/` and runs all tests. It installs nothing. The game and the mod loader must be there, because the mod is built against their files.

`GAME_DIR`, `LOADER_DIR` and `DOTNET_ROOT` point it to other places. For the reasons behind things, see [REBUILD.md](REBUILD.md).

## Licence

[MIT](LICENSE), for what is in this repository. The game and the mod loader have their own licences and are not part of it.
