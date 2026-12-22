# Changelog

## Unreleased

### New

- Each device with a motor has a minimum, for motors that do not start at
  low strengths: quiet music runs between it and the strength limit,
  silence stays off. It is 0 until set. The limit, the overall strength
  times the device's own, wins over a higher minimum.
- Motors that only take rotation commands (RotateCmd) are driven, always
  clockwise. Before, a device with no other motor was listed as not
  supported yet; where one also vibrates, only the vibrator ran.
- A device with a name given in Intiface Central has a section of its own,
  so two of one model can be set apart. Until something is set there, what
  was set for its model holds.
- Each device has a delay of up to 500 ms, for sound that comes later than
  the movement, as over Bluetooth headphones. It is 0 until set.

### Changed

- When Intiface Central does not answer, the status line, the buttons and
  the check of the address say the same.
- Devices with the same name share one section, as nothing reliable tells
  them apart. What was set for each before carries over: the lowest limit
  holds for all of them, and one that was off turns the section off. Of what
  they followed, one choice is kept.

### Fixed

- A device keeps its strength limit and stays off when a second device of
  the same name connects.
- A device with few steps no longer rounds up past its limit. One whose
  first step is already stronger than the limit stays still, and its test
  button says so. A device that is only on or off therefore needs the
  overall strength and its own at 100 %; before, 50 % was enough.
- A device no longer starts again after a pause from music kopuz still had
  queued, and it stops when the music ends without a pause, as between two
  tracks. Testing one device can therefore stop the others for a moment.
- A device Intiface reports an error for is stopped and left alone for two
  seconds.
- A stroker switched from the beat to the loudness or the bass moves to the
  new level at once, even when that equals the last stroke's length.

## 0.1.1 — 2026-11-29

A failed test of a device no longer leaves a broken connection open.

### Fixed

- When a device's test button hits a dropped connection, the plugin now
  reconnects as it does for the music, instead of failing once more on
  the next command.

### Note

- Needs a kopuz nightly from 2026-11-30 on: it builds against kopuz's
  master, where the live controls it uses are now merged.
- Internal clean-up from the code audit; nothing else changes in use.

[Compare v0.1.0...v0.1.1](https://github.com/shrippen/kopuz-buttplug/compare/v0.1.0...v0.1.1)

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
