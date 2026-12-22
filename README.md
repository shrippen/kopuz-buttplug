# Buttplug

A [kopuz](https://kopuz.moe) plugin that drives
[buttplug.io](https://buttplug.io) devices through
[Intiface Central](https://intiface.com/central/), following the loudness,
the bass or the beat of the music.

- Each device gets its own section under **Settings → Connectivity**: on or
  off, its strength limit, its minimum, its delay, what it follows, and a
  test button. Its level is shown live. Devices with the same name share a section and
  its limit.
- Active, overall strength and what to follow are also offered from the
  player.
- Devices stop when playback pauses or stops, and between two tracks.

## Install

In kopuz, open **Settings → Plugins**, find **Buttplug** and install it.
Start the server in Intiface Central, then enter its address (shown there,
usually `ws://127.0.0.1:12345`) under **Settings → Connectivity**.

It needs kopuz with plugin API 0.2 and live controls for integration
plugins (`controls = true`). Until those are in a kopuz release, it is not
listed.

## Permissions

Network access only to the address you enter. It reads nothing from the
library and keeps no store: kopuz keeps each control's last value.

## Build

```sh
cargo test
cargo build --release --target wasm32-wasip2
```

To build against a kopuz checkout that is not released yet, point the SDK at
it in `.cargo/config.toml` (not committed):

```toml
[patch."https://github.com/Kopuz-org/kopuz"]
kopuz-plugin-sdk = { path = "../kopuz/daemon/plugins/sdk" }
```

## License

EUPL-1.2, like kopuz.
