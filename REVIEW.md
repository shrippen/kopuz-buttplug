# Review guide

Every PR is reviewed before it is merged (skill `pr-review`): by a new Claude agent of the
type `reviewer`, or `reviewer-leicht` for short text changes, and PR-Agent on `/review`.
The reviewer gets the PR's intent, its diff, the repository and this file. The owner does
not read code; this review is the second reader.

## What failure looks like here

- **A device keeps running:** after pause, stop, a lost connection, the plugin turned off
  or a setting that turns it off.
- **Too strong:** a strength past the device's limit or the overall strength.
- **Out of step:** the level lags the music, or a quiet stretch still pulses.
- **Settings lost:** a control whose value kopuz no longer replays after a restart, or a
  key renamed so a stored value no longer matches.
- **It asks for more:** a new permission in `kopuz-plugin.toml` without saying why.

## What to check in particular

- A bug fix comes with a test that failed before it.
- Labels: short and plain, as kopuz's own settings.
- Nothing here that kopuz should hold instead, and nothing in kopuz that this plugin should.

## Skip

- `RULES.md` and `tools/structure-check.py` (synced copies).

## How to report

- Every finding names file and line and what goes wrong. No guess without evidence.
- Each finding gets one label: **Wichtig** (one of the failures above, or a broken rule),
  **Kleinigkeit** (worth fixing, does not block) or **Bestand** (was there before).
