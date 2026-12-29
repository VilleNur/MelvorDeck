#!/usr/bin/env bash
# install.sh against a made-up home folder, with a stand-in for OpenDeck. Needs build/.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/.."
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
name=data_MelvorModLoader_linuxbsd_x86_64
export HOME="$t/home" XDG_CONFIG_HOME="$t/home/.config" PATH="$t/bin:$PATH"
unset GAME_DIR
game="$HOME/.local/share/Steam/steamapps/common/Melvor Idle 2" old="$HOME/.local/share/melvordeck/game"
plugin="$XDG_CONFIG_HOME/opendeck/plugins/dev.deckplugins.melvor2.sdPlugin"
mkdir -p "$t/bin" "$game" "$old/$name" "$old/mods/MelvorDeck" "$plugin"
printf '#!/bin/sh\necho "$@" >> "%s/deck"\n' "$t" >"$t/bin/opendeck"
printf '#!/bin/sh\nexit 0\n' >"$t/bin/pgrep"
# The real game may be open during the tests: only programs in the made-up home folder count.
cat >"$t/bin/readlink" <<X
#!/bin/sh
[ "\$1" != -f ] || exec $(command -v readlink) "\$@"
p=\$($(command -v readlink) "\$@") && case \$p in "$t"/*) echo "\$p" ;; *) exit 1 ;; esac
X
chmod +x "$t"/bin/*
loader() { mkdir -p "$1/$name"; echo dll >"$1/$name/MelvorModLoader.dll"; echo "\"MelvorModLoader/$2\"" >"$1/$name/MelvorModLoader.deps.json"; echo 'project/assembly_name="MelvorModLoader"' >"$1/override.cfg"; }
echo game >"$game/MelvorIdle2.x86_64"
echo gone >"$plugin/old-file"
echo '{"k":1}' >"$old/mods/hotkeys.json"
run() { ./install.sh --no-build "$@" >"$t/out" 2>&1; }
ok() { echo "OK   $1"; }
bad() { echo "FAILED: $1" >&2; cat "$t/out" >&2; exit 1; }

! run && grep -q -- --loader "$t/out" && [[ ! -e $game/mods ]] || bad "stops without a loader"
ok "stops without a loader"
loader "$old" 0.3.2
run --dry-run && [[ ! -e $game/mods && ! -e $game/override.cfg && -e $plugin/old-file ]] || bad "a dry run changes nothing"
ok "a dry run changes nothing"
run || bad "first install"
cmp build/MelvorDeck/MelvorDeck.dll "$game/mods/MelvorDeck/MelvorDeck.dll" && diff -r "build/${plugin##*/}" "$plugin" &&
	cmp safeguards/guard.py "$HOME/.local/share/melvordeck/guard.py" && [[ -x $HOME/.local/share/melvordeck/guard.py ]] &&
	grep -q 0.3.2 "$game/$name/MelvorModLoader.deps.json" && grep -q k "$game/mods/hotkeys.json" &&
	[[ $(cat "$game/MelvorIdle2.x86_64") == game && -e $old/override.cfg ]] && grep -q "reload-plugin ${plugin##*/}" "$t/deck" || bad "first install"
ok "first install takes the loader and key choices from the old copy"
echo '{"mine":1}' >"$game/mods/hotkeys.json"
loader "$t/newer" 0.4.0; touch "$game/$name/left-over"
(cd "$t/newer" && bsdtar --format zip -cf "$t/loader.zip" .)
run --loader "$t/loader.zip" && grep -q 0.4.0 "$game/$name/MelvorModLoader.deps.json" && [[ ! -e $game/$name/left-over ]] &&
	grep -q mine "$game/mods/hotkeys.json" || bad "loader update from a zip"
ok "loader update from a zip keeps the mods' settings"
run && grep -q 0.4.0 "$game/$name/MelvorModLoader.deps.json" && ! grep -q "mod loader" "$t/out" || bad "a normal update leaves the loader alone"
ok "a normal update leaves the loader alone"
echo other >"$game/override.cfg"
! run && [[ $(cat "$game/override.cfg") == other ]] || bad "somebody else's override.cfg is kept"
ok "somebody else's override.cfg is kept"
loader "$game" 0.4.0; rm "$game/MelvorIdle2.x86_64"; cp "$(command -v sleep)" "$game/MelvorIdle2.x86_64"
"$game/MelvorIdle2.x86_64" 20 & pid=$!
sleep 0.2; code=0; run || code=$?; kill $pid; wait $pid 2>/dev/null || true
((code)) && grep -q "close Melvor" "$t/out" || bad "stops while the game runs"
ok "stops while the game runs"
