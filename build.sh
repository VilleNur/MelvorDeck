#!/usr/bin/env bash
# Build and test the mod and the plugin into build/. Installs nothing.
# Needs: Rust, a .NET 10 SDK (Arch: dotnet-sdk-10.0), the game, the mod loader's Linux build,
# and opendeck-plugins next to this folder.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
fail() { echo "build.sh: $*" >&2; exit 1; }

# DOTNET_ROOT may point to a portable SDK instead of the system's.
dotnet=${DOTNET_ROOT:+$DOTNET_ROOT/dotnet}
dotnet=${dotnet:-dotnet}
command -v "$dotnet" >/dev/null || fail "$dotnet not found"
"$dotnet" --list-sdks | grep -q '^10\.' || fail "no .NET 10 SDK. On Arch or CachyOS: sudo pacman -S dotnet-sdk-10.0"
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1

game=${GAME_DIR:-"$HOME/.local/share/Steam/steamapps/common/Melvor Idle 2"}
data="$game/data_GamesByMalcs.Melvor2_linuxbsd_x86_64"
loader=${LOADER_DIR:-"$game/data_MelvorModLoader_linuxbsd_x86_64"}
[[ -f "$data/GamesByMalcs.Melvor2.dll" ]] || fail "the Linux version of the game isn't in '$game' (set GAME_DIR)"
[[ -f "$loader/MelvorModLoader.dll" ]] || fail "no mod loader in '$loader' (set LOADER_DIR)"
[[ -d ../opendeck-plugins/sdk ]] || fail "opendeck-plugins isn't next to this folder"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mod_side() {
	"$dotnet" build bridge -c Release -p:GameDir="$game" -p:LoaderDir="$loader"
	"$dotnet" build tests -c Release
	"$dotnet" tests/bin/Release/net10.0/Tests.dll "$work/files" "$data" "$loader" "$PWD/bridge/bin/Release/net10.0/MelvorDeck.dll"
	python3 -B safeguards/test_guard.py
}
plugin_side() {
	cargo test --release --locked
	cargo build --release --locked
	if command -v node >/dev/null; then
		node tests/settings_page.js dev.deckplugins.melvor2.sdPlugin/pi/monitor.html
	else
		echo "SKIPPED: settings page tests, which need node"
	fi
}
# The two have nothing in common, so they run side by side.
(set -e; mod_side) >"$work/mod.log" 2>&1 & mod=$!
(set -e; plugin_side) >"$work/plugin.log" 2>&1 & plugin=$!
ok=1
wait "$mod" || ok=0
wait "$plugin" || ok=0
cat "$work/mod.log" "$work/plugin.log"
((ok)) || fail "failed, see above"

plugin_dir=dev.deckplugins.melvor2.sdPlugin
rm -rf "build/$plugin_dir" build/MelvorDeck
mkdir -p build
cp -r "$plugin_dir" build/
install -Dm755 target/release/opendeck-melvor2 "build/$plugin_dir/x86_64-unknown-linux-gnu/bin/opendeck-melvor2"
install -Dm644 bridge/bin/Release/net10.0/MelvorDeck.dll build/MelvorDeck/MelvorDeck.dll
tests/install_test.sh
echo "Built build/$plugin_dir and build/MelvorDeck/MelvorDeck.dll"
