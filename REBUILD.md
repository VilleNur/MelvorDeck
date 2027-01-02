# MelvorDeck: rebuilding and decisions

**Goal:** Melvor Idle 2 on the Stream Deck, without ever changing the game or its saves.

## Where things are

| What | Where |
|---|---|
| Mod loader and our mod | the game's Steam folder: `override.cfg`, `data_MelvorModLoader_linuxbsd_x86_64`, `mods/MelvorDeck` |
| Save backup script (`safeguards/guard.py`), set in Steam's launch options as `<path> %command%` | `~/.local/share/melvordeck/guard.py` |
| Save backups (30) | `~/.local/state/melvordeck/backups` |
| Last readings, for the timers while the game is closed | `~/.local/state/melvordeck/last-reading.json` |
| Plugin | `~/.config/opendeck/plugins/dev.deckplugins.melvor2.sdPlugin` |

## Updating

- **Our mod or plugin:** `./install.sh` with the game closed.
- **Downloads:** `./package.py` builds the mod's and the plugin's zip into `dist/`. It publishes nothing, and stops when something isn't committed or a file holds a path of this computer.
- **After a game update:** nothing, if the key still works. If not, `MelvorModLoader.log` in the game's folder says what failed; `./build.sh` checks the mod against the new game.
- **The loader:** it publishes no Linux builds, so build one from its source with its `Dev/package-linux.sh "<game folder>" <output.zip>`, then `./install.sh --loader <output.zip>`.
- **The game doesn't start:** move `override.cfg` out of the game's folder. That is the game without mods.

## Decisions

| Decision | Why |
|---|---|
| Own project, not part of `opendeck-plugins` | It has a C# half that needs the game and somebody else's loader. `opendeck-plugins` is public and builds on its own |
| The core (`deck-sdk`) comes from the public `Ville-opendeck-plugins`, in one exact version (since 2026-12-30) | One copy to keep, and nobody has to clone that repository too. For a newer one, change `rev` in `Cargo.toml` and run `cargo update deck-sdk`. To try one that isn't published, add `--config 'patch."https://github.com/VilleNur/Ville-opendeck-plugins".deck-sdk.path="../opendeck-plugins/sdk"'` to the cargo command, and don't commit the `Cargo.lock` from it |
| The mod loader is never changed or included | Another developer's project, whose licence doesn't allow passing it on |
| .NET SDK from the system, `dotnet-sdk-10.0` | The game and loader use .NET 10; plain `dotnet-sdk` is 11 |
| No fingerprints of the game's files, no separate copy of the game, no lockout after a crash (0.8) | They guarded saves the mod never writes to. Every game update turned the mod off with no working way to turn it on again, and Steam's Stop button could too. The loader is made for the game's folder and changes none of its files |
| The save backup stays, and only warns when it fails | The loader is other people's code in the game, and Melvor is in alpha. A failed copy is no reason not to play |
| The script is still called `guard.py` in the same place | Steam's launch options already point to it |
| With the game closed the timers go on, unmarked, and without warnings or sounds (0.9) | The point is to know when the game needs attention again. Asked for this way: urgent things only while the game is open |
| The plugin keeps the last readings, not the mod | The mod's file is gone when the game closes, and the plugin also sees a crash |
| Closed timers stop at the game's own limit (`offlineMax`) | The game makes no progress after it |
| The overview hides timers over 12 hours (15 until 0.13), and petting and maintenance are off (0.10) | Asked for: they need no attention now. A row set to Always or a warning is shown anyway, and so is the soonest timer when nothing is within the limit |
| One timer for an activity's materials, the first to run out (0.10) | Everything stops then |
| Potions are off (0.10) | The activity goes on without them. The mod marks worn items that a Herblore recipe makes, since items aren't marked as potions. Potions used up as ingredients still count |
| Levels are off (0.10) | Asked for. When on, a level that comes after the first material runs out is hidden, unless pinned |
| Holding the key starts the game, the dial's knob doesn't (0.10) | The knob is pressed by accident too easily. It goes through Steam, so the save backup still runs. Not again within 30 seconds, while the game loads |
| Finish times only for timers under 24 hours (0.10) | A time of day alone doesn't tell which day |
| Farming follows only crops to harvest by hand (0.11) | Auto-harvest does the rest, and trees that give bonuses are never harvested. Before, a closed game could say "1+ ready" when nothing was |
| Crops that are ready share one row, "Wheat+" for more than one kind (0.16) | Asked for. Separate rows would push the other timers off the key. A tap lists the growing ones |
| Priority goes by the game's type of crop: High, Normal, Low or Ignore (0.16) | Asked for. A higher one is shown before a sooner one, but not when it is beyond the hour limit. Ignored types give no warnings and no empty plots. The names in the settings are `farm` + the game's `LocalId` of the type |
| Banners about problems go when the problem does (0.16) | Asked for. Stopped: something is being done. Bank full: a free slot, which is what the game itself checks. Rebuy fail: more of that animal than at the lowest, or auto-buy is off; having the money isn't enough, as the game tries only once. Constellation: another one or none is studied |
| An item's banner goes when the item is selected or dragged in the bank, or equipped (0.18) | Asked for: it has then been noticed. Selling starts with selecting. The amount going down doesn't count, since activities use items up, and sorting has an action of its own. If one of these events breaks, a tap still works, so there is no other check |
| New items: all, only found ones, or off (0.18) | Asked for a filter by skill. One menu instead of a checkbox for each skill. An item counts as made when the skill being used is a making skill and the item's tag says that skill makes it: a fifth of the items can be both made and found. Not known counts as found. The mod sends the skill, the plugin filters |
| The game's stop condition ends the activity's timer (0.19) | Asked for: the key counted to the end of the iron ore, not to the 600 bars. All six choices in the seven skills that have them. The first of material and limit is shown, and what lasts until the limit gives no warning. The speed comes from the game's own numbers (`LimitAhead`), see the next row. "DONE!" goes with the problems, since the game stops without a word. Seen in play on 2026-12-31: "DONE!" in Smithing, and the time in Crafting. The other skills and choices are made from the game's code |
| The time to a stop condition is calculated, and measuring only checks it (0.19.2) | Asked for: measuring (`Pace`) needs four finished steps, up to a minute for slow recipes, and the key showed the time of the materials meanwhile, which was taken for the limit's. The game knows how long an action takes and what it makes, costs and teaches, so the time is there at once. Steps, skipped steps, doubling, preserving, failed cooking and the ten bottles of a brew are in it. The measured speed wins when it clearly differs after two minutes, and is used alone where the numbers don't tell (currencies gained or owned, alternative rewards). Until a time is known the key shows "…" for the limit and leaves the materials out. Made from the game's code; seen working in play on 2027-01-02, but not every skill and choice |
| A stop condition has a flag and a colour of its own (0.20) | It had the green of the crops, so "Iron Bar 20:00" and "Wheat 30:00" looked alike. In narrow rows the flag takes the place of the bar, so the name loses no letters |
| "NOT ENOUGH" when a material won't last until the stop condition (0.20) | Both are known at the start: the actions still needed (`ActionsLeft`) and the stock. Once for each condition. Where luck decides too, only a lack of more than 5% counts. The game takes the materials at the end of an action, so the whole stock counts. Tools that wear out are not in the recipe's cost and not counted. Made from the game's code. 0.20.1 worked in play on 2027-01-02, though not every case was tried |
| What a warning is about always has a row (0.20) | The border was red without a reason when sooner timers filled the key, or when the timer was set to Never but its warning was on. The row that can wait longest makes room. A cleared warning needs no row |
| A warned row has the chosen warning colour (0.20) | Only the border had it |
| "Idle" has a row while the game is open (0.20) | After "STOPPED!" was tapped away, or when the activity ended while the game was closed, nothing said that nothing was being done. It is no warning. Not when the activity's timer is set to Never |
| "STOPPED!" names the material (0.20) | The game only says "Lack of resources available.", also when the product doesn't fit in the bank. The mod looks at the costs of what was last made: nothing missing means no bank space. Made from the game's code. 0.20.1 worked in play on 2027-01-02, though not every case was tried |
| Each connection to the game's events, and each kind of event log entry, fails on its own (0.20) | One that is gone after a game update would have taken all banners with it, also "STOPPED!" and "DONE!" |
| The stop condition's time isn't shown while the game's tracker is paused | Offered and left out on 2027-01-02. The key says "Paused" |
| The colours and option names of the other deck plugins (0.20.1) | Asked for, as in `opendeck-plugins`: Mint `#6bdcca`, Sky `#60bfff`, Lilac `#c2a2ff`, Amber `#ffbf56`, White `#f4f7ff`, and Timer's Green `#54e6a1` and Pink `#ff8fc7`. Red `#ff5e68` and Orange `#ff983e` are those of Weather's warnings: the old orange was too close to Amber. Coral and Magenta are this plugin's own. Saved old colours are read as the new ones (`shared_colour`, and the same list in the page). "Off", "Flash" and "colour" are the others' words. Their frame and font choices stay out, see 0.13 |
| "Stopped" has no time limit, other banners an hour (0.16) | Nothing else on the key says that nothing is being done |
| Problems are shown before news (0.16) | A new item hid that the activity had stopped |
| A cleared supply warning counts for its skill only (0.16) | It kept the next skill's warning away for a minute |
| The options stay in OpenDeck, not in the mod's window (0.17) | Moving those about the game was considered and turned down: they could then be changed only while the game is open, all keys would share them, and the loader offers no ready-made options, so each control is built by hand and can't be tested without the game. The mod's window has only what the mod itself does |
| The settings page goes by topic: timer, warning and extras of one thing together, then looks and sound (0.17) | They were in separate sections. The names of the settings are the same as before |
| The page shows what grows in each type of crop (0.17) | "Mill farm" alone doesn't tell what it is. The page asks with `crops` when it opens and when Farming is unfolded, and the plugin answers from the last readings, also with the game closed |
| "Send every" is gone, always once a second (0.17) | Slower only made the key lag |
| The mod's window says what can't be read, and shows its version (0.17) | A reading that broke in a game update only disappeared from the key, and the reason was only in the log. The mod and the plugin are separate downloads. A banner event that failed is listed until the game restarts, as there is no telling when it works again |
| Money keeps the last income for up to 3 minutes after a change of activity (0.11) | The tracker starts from nothing then, and no income looked like running out of GP |
| Each kind of reading fails on its own (0.11) | A game update that breaks one shouldn't blank the key. The loader's log names it |
| Banner events only pass on to another method, through `Faults.Event` (0.15.1) | The game raises them in the middle of its own work. After a game update, a method that uses something that is gone fails before its first line, so its own `try` is too late. Errors are logged once |
| Alert style "No sign" still sounds (0.11) | The sound has its own switch |
| The timer list is the only view (0.12) | The other views (supplies, level, farming, ranching) repeated it and nobody used them. Changing, ordering and cycling views went too. A tap now clears the warning instead |
| Of several materials only the first to run out, without an option (0.12) | The activity stops then, so the others say nothing |
| A crop that got ready while the game was closed says "Wheat, Ready" (0.14.2) | "1+ ready" wasn't understood |
| A single timer has the time of the next one below it (0.15) | "Next up" said nothing. There are always two timers to see |
| With nothing to clear, a tap shows the timers that come after those on the key, without the hour limit, for 15 seconds (0.14) | To check before bedtime what comes next. No option for it |
| Few options with short names (0.13) | Asked for. Icon, bigger text and hiding levels out of reach are always on; font, frame, blink time, dot and tinted background are gone. Banners for mastery ranks and Slayer tasks are off by default |
| Help in the game window is text below the row, not a tooltip (0.13) | The game draws tooltips without a background and on one line |
| Banners are known by number and time | Numbers start again with every game start |
| Food use comes from the recipe (`Recipe.Eats`) | The game's feeding uses that, not the modified value in `Stats` |
| Bank full and failed purchases come from the event log's moves too | The game joins repeats to the old entry, so a second one was missed |

## What went wrong before

- Snapshots written just after the plugin read the clock counted as from the future: the key flashed "Offline".
- Dismissed banners came back after a page switch, and alarms sounded again with each small change in the estimate.
- Sounds left zombie processes, and a waiting banner made the plugin wake 100 times a second.
- Swapped ammo went on as "Out", because the game's tracker still counts its use. `IsPutAway` leaves it out when the weapon has other ammo or needs none (0.16; made from the game's code, not yet seen in play).
- With the game closed, all timers that have ended are at 0. What came first is told by when they ended (`ends`), not by the time left (0.19).
- `Snapshot.Publish` has its own list of what goes into the file, and in 0.19.0 the stop condition wasn't on it, so the key never got its time. A test now compares the list with `Payload` (0.19.1).
- An emptied number in the settings was saved as 0, which turned that warning off.
- The old launch script passed its strict file permissions (umask) on to the game.

## Testing

`./build.sh` runs everything but the pictures. For those, with fakedeck from `opendeck-plugins` (`cargo build --release` in `tools/fakedeck`):

```bash
d=$(mktemp -d); mkdir "$d/out"; python3 tests/feed.py "$d" 8 & XDG_STATE_HOME=$d XDG_RUNTIME_DIR=$d ../opendeck-plugins/target/release/fakedeck build/dev.deckplugins.melvor2.sdPlugin tests/monitor.script "$d/out"; echo "$d/out"
```

Look for: two to four rows that don't touch, the banner on the key and the dial, the banner gone after the tap and still gone after waking, and the timers still there at the end, when the feed has stopped. `XDG_STATE_HOME` keeps the made-up readings out of your own.
