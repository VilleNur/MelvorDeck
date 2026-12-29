#!/usr/bin/env bash
# Build everything and install it for the current user: the mod loader and the mod into the
# game's folder, the save backup script, and the plugin into OpenDeck.
#   ./install.sh                  build and install; the game must be closed
#   ./install.sh --loader PATH    also install this mod loader (its Linux zip, or that unpacked)
#   ./install.sh --dry-run        build, then only say what would be installed
#   ./install.sh --no-build       use what is in build/
# The game's own files and the saves are never changed.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
fail() { echo "install.sh: $*" >&2; exit 1; }

dry=0 build=1 given=""
while (($#)); do
	case $1 in
		--dry-run) dry=1 ;;
		--no-build) build=0 ;;
		--loader) given=${2:?--loader needs a path}; shift ;;
		*) sed -n '2,8s/^# \?//p' "$0"; exit 2 ;;
	esac
	shift
done

game=${GAME_DIR:-"$HOME/.local/share/Steam/steamapps/common/Melvor Idle 2"}
name=data_MelvorModLoader_linuxbsd_x86_64
launch="$HOME/.local/share/melvordeck/guard.py"
before="$HOME/.local/share/melvordeck/game" # the modded copy of the game that was used until 0.7
plugins="${XDG_CONFIG_HOME:-$HOME/.config}/opendeck/plugins"
id=dev.deckplugins.melvor2.sdPlugin

[[ -f $game/MelvorIdle2.x86_64 ]] || fail "the Linux version of the game isn't in '$game' (set GAME_DIR)"
if [[ -f $game/override.cfg ]] && ! grep -q '"MelvorModLoader"' "$game/override.cfg"; then
	fail "'$game/override.cfg' is something else than the mod loader's: look at it first"
fi
running() { for p in /proc/[0-9]*/exe; do [[ $(readlink "$p" 2>/dev/null) != */MelvorIdle2.x86_64 ]] || return 0; done; return 1; }
((dry)) || ! running || fail "close Melvor Idle 2 first"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# --- Which loader ---
loader=""
if [[ -f $given ]]; then
	mkdir "$work/loader"
	bsdtar -xf "$given" -C "$work/loader"
	loader=$work/loader
elif [[ -n $given ]]; then
	loader=$(readlink -f "$given")
elif [[ ! -f $game/$name/MelvorModLoader.dll || ! -f $game/override.cfg ]]; then
	loader=$before
fi
if [[ -n $loader ]]; then
	[[ -f $loader/$name/MelvorModLoader.dll && -f $loader/override.cfg ]] ||
		fail "no mod loader in '${given:-$game}'. Get it from https://github.com/falorfrozen-cmd/MelvorModLoader and use --loader"
fi

if ((build)); then LOADER_DIR="${loader:-$game}/$name" GAME_DIR="$game" ./build.sh; fi
[[ -f build/MelvorDeck/MelvorDeck.dll && -d build/$id ]] || fail "nothing in build/"

version() { grep -oPm1 '"MelvorModLoader/\K[0-9.]+' "$1/$name/MelvorModLoader.deps.json"; }
echo
if ((dry)); then echo "Without --dry-run this would install:"; else echo "Installing:"; fi
[[ -z $loader ]] || echo "  mod loader $(version "$loader")  -> $game"
echo "  mod  -> $game/mods/MelvorDeck"
echo "  save backups  -> $launch"
echo "  plugin  -> $plugins/$id"
((!dry)) || exit 0

# --- Install ---
# New folders are put together next to the old ones, so that replacing one is only a rename.
swap() { # new folder, place
	rm -rf "$2.new"
	cp -r "$1" "$2.new"
	rm -rf "$2"
	mv -T "$2.new" "$2"
}
if [[ -n $loader ]]; then
	swap "$loader/$name" "$game/$name"
	install -m644 "$loader/override.cfg" "$game/override.cfg"
fi
install -Dm644 build/MelvorDeck/MelvorDeck.dll "$game/mods/MelvorDeck/MelvorDeck.dll"
for f in hotkeys.json MelvorDeck/settings.json; do
	if [[ -f $before/mods/$f && ! -e $game/mods/$f ]]; then install -m644 "$before/mods/$f" "$game/mods/$f"; fi
done
install -Dm755 safeguards/guard.py "$launch"
mkdir -p "$plugins"
swap "build/$id" "$plugins/$id"

if pgrep -x opendeck >/dev/null; then
	status=0
	timeout 6 opendeck --reload-plugin "$id" >/dev/null 2>&1 || status=$?
	# 124: passed on, but the command didn't end by itself.
	if ((status != 0 && status != 124)); then echo "OpenDeck didn't load the plugin (error $status): restart OpenDeck." >&2; fi
fi
if ! grep -qsF "$launch %command%" "$HOME"/.local/share/Steam/userdata/*/config/localconfig.vdf; then
	echo "For save backups, put this in the game's launch options in Steam:"
	echo "  $launch %command%"
fi
echo "Done."
