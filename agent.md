# Working rules for this repository

The rules for all shrippen repositories are in `RULES.md` (writing, code, commits, bug
fixes, repository). It is a synced copy from the rules repository; do not edit it here.
This file holds only what is particular to this repository.

## Buttplug – project knowledge

A kopuz community plugin (WASM component, `wasm32-wasip2`): an integration that listens to
`playback` and `audio`, talks to Intiface Central over a WebSocket and shows live controls.

- `src/lib.rs` – the `Integration` exports; `engine.rs` – connection, devices, what each one
  is sent; `follow.rs` – loudness, bass or beat into a strength; `panel.rs` – the sections
  and controls kopuz draws; `prefs.rs` – the controls' values (kopuz stores and replays
  them, the plugin keeps no store); `protocol.rs` – buttplug.io v3 messages; `ws.rs`,
  `session.rs` – the WebSocket over the host's `tcp`.
- `kopuz-plugin.toml` – the manifest. Labels follow kopuz's own settings: short, plain.
- Intiface takes one client at a time; a second connection is refused, and the plugin says
  so in its status line.

## Structure

Building blocks, layers (who may call whom), where new things go and known deviations are
in `ARCHITECTURE.md`, only there. Read it before new code; a change to the structure changes
the file in the same PR.

## Depends on kopuz

- `kopuz-plugin-sdk` is pinned to a commit of the fork `shrippen/kopuz`. The live controls
  (`controls`, `panel`, `act`, quick controls in the player) are proposed upstream
  (Kopuz-org/kopuz #1121–#1130). Once merged, point the SDK back at `Kopuz-org/kopuz` and
  update `Cargo.lock`.
- kopuz holds only abstract host mechanics; anything about devices belongs here.

## Checks

`pipx run tools/structure-check.py && cargo fmt --all -- --check && cargo clippy
--all-targets -- -D warnings && cargo test && cargo build --release --target
wasm32-wasip2` before each commit. CI runs the same on GitHub and reports `github / test`
to Gitea.

## Release

A tag `v<version>` (the manifest's version) builds `plugin.wasm` on GitHub and attaches it
with `kopuz-plugin.toml` and `index-entry.json`, the entry for `Kopuz-org/plugins`. The
`CHANGELOG.md` section of the version is required. Proposing the entry upstream is the
owner's call.

## Temporary files

`CARGO_TARGET_DIR=~/.cache/claude/kopuz-buttplug-target`, not `/tmp`.
