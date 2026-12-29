# Security

**Found a security problem?** Please don't open an issue. Use [*Report a vulnerability*](../../security/advisories/new), which only the owner can read.

This is a one-person hobby project, so an answer may take a week or two. There is no reward.

**Supported versions:** only the newest version on the `main` branch gets fixes.

**What counts:** for example, something that makes the plugin run a program or read a file it shouldn't, or that makes the mod or the backup script change or lose saves. The mod runs inside the game and the plugin runs as you; neither is in a sandbox. Someone who already controls your user account can do all they could. Problems in the mod loader belong to [its own project](https://github.com/falorfrozen-cmd/MelvorModLoader).

The Rust libraries are checked for known holes every Monday (`.github/workflows/audit.yml`).
