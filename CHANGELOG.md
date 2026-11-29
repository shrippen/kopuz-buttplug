# Changelog

## 0.1.1 — 2026-11-29

A failed test of a device no longer leaves a broken connection open, and
the plugin builds against kopuz's own master.

### Fixed

- When a device's test button hits a dropped connection, the plugin now
  reconnects as it does for the music, instead of failing once more on
  the next command.

### Note

- Internal clean-up from the code audit; nothing else changes in use.
## 0.1.0 — 2026-11-29

First release as a community plugin, out of the kopuz repository.

### New

- Drives buttplug.io devices through Intiface Central, following the
  loudness, the bass or the beat of the music.
- Each device gets its own section: on or off, strength limit, what it
  follows, a test button and its live level.
- Active, overall strength and what to follow, also from the player.
- Devices stop when playback pauses or stops.

### Note

- Needs a kopuz build with live controls for integration plugins; they are
  on their way into kopuz.
