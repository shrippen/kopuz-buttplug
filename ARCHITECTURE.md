# Architecture

How this repository is meant to be built. Where the code differs today is listed under
"Known deviations". Change this file in the PR that changes the structure.

## What it does

For people who play music with kopuz and own buttplug.io devices: the plugin connects to
Intiface Central and drives each device along the loudness, the bass or the beat of the
music. It shows live controls per device in kopuz and stops the devices when the music
pauses.

## Building blocks

| Path | Its one task |
|---|---|
| `kopuz-plugin.toml` | The manifest: the one address the plugin may reach, what it listens to, the address field. |
| `src/lib.rs` | The entry kopuz calls (open, check, audio, playback, tick, panel, control change) and the adapter that makes kopuz's network connection usable as a plain byte stream. |
| `src/engine.rs` | The plugin's logic: feeds the music in, keeps a session open, reopens it with a growing pause after an error, carries out what a control asks for. Defines `Connect`, how a connection is opened. |
| `src/follow.rs` | Turns what the music sounds like into one strength from 0 to 1 per thing to follow, and a strength into a device step. Holds what came lately, for devices with a delay. |
| `src/prefs.rs` | What the person set: the plugin-wide and per-device values, and what the engine must do after a change. kopuz stores and replays them. |
| `src/panel.rs` | What kopuz draws: the plugin's own section and one per device model, or per model and name for devices named in Intiface, from the settings and the device state. |
| `src/session.rs` | One live connection to Intiface: handshake, device list, pings, and commands that go out only when a device's step changed. Holds the device state. |
| `src/protocol.rs` | The Buttplug v3 messages: builds the ones sent, reads the ones received. |
| `src/ws.rs` | A WebSocket client over any byte stream (`Link`) and the address it connects to. Knows frames and the handshake, and nothing of Buttplug or kopuz. |
| `src/testkit.rs` | Test only: an Intiface server over TCP (for the one test of the real connection) and over memory, the devices it lists, and the streams and engine the tests run on. Used by the tests of `engine.rs`, `session.rs`, `protocol.rs` and `ws.rs`. |
| `src/engine/tests.rs`, `src/session/tests.rs` | Test only: the tests of `engine.rs` and `session.rs`. |
| `src/engine/safety.rs` | Test only: whatever happens, no device passes its limit and none keeps running. |
| `scripts/`, `tools/` | Release helpers and the structure check. Not part of the plugin. |

## Layers

```text
            kopuz calls: open, check, audio, playback, panel, control change
                         |
 entry      src/lib.rs  --- the only block that touches kopuz's network ---> kopuz
                         |
 logic      engine.rs
               |             |              |
 parts      panel.rs  ->  prefs.rs       session.rs
               |                            |            |
               +------ device state --------+            |
                                            |            |
 wire                                    protocol.rs   ws.rs
 ------------------------------------------------------------------
 leaf       follow.rs   (read by lib, engine, panel, prefs, session; uses nothing)
```

- A block calls only blocks below it. `lib.rs` also names `ws.rs` (the stream it adapts)
  and `follow.rs` (the music it hands on). `protocol.rs`, `ws.rs` and `follow.rs` use no
  other block of the plugin.
- The seam to the host is the connection: `ws.rs` works on any byte stream (`Link`),
  `engine.rs` on any way to open one (`Connect`). Only `lib.rs` names kopuz's network
  type. Everything below `lib.rs` runs natively in tests, against a scripted stream or a
  local socket.
- `lib.rs` holds no logic: it translates kopuz's calls into engine calls and back.
- Only `session.rs` sends to a device, and only through `protocol.rs` and `ws.rs`.
  `engine.rs` decides what each device is asked to do; `session.rs` decides when a command
  actually goes out.
- `panel.rs` and `prefs.rs` never touch the connection. `panel.rs` reads the device state,
  it does not change it.
- The SDK's data types (sections, controls, errors) may be used anywhere in `src/`. Logging
  (`warn!`) is the one host call allowed outside `lib.rs`; native builds drop it. Time is
  the standard clock, read in `session.rs` and `engine.rs`.
- kopuz holds only abstract mechanics (a byte stream, audio levels, drawing controls,
  keeping their values). Anything about devices is decided here, never proposed as host
  logic.
- The plugin keeps no store of its own.

## Where new things go

| Change | Touch |
|---|---|
| A new Buttplug message or kind of device | `src/protocol.rs` (message), `src/session.rs` (when it is sent) |
| A new thing to follow (e.g. treble) | `src/follow.rs`; `src/lib.rs` if it needs another value from kopuz's audio |
| A new control in the panel | `src/prefs.rs` (value, what follows a change), `src/panel.rs` (how it is shown), `src/engine.rs` if it triggers an action |
| How a device moves (steps, strokes, timing gaps) | `src/session.rs` |
| Connecting, reconnecting, backoff, status | `src/engine.rs`; the status text in `src/panel.rs` |
| A setting needed before connecting | `kopuz-plugin.toml` (field), `src/lib.rs` (read at open) |
| React to another playback event | `src/lib.rs` (pass it on), `src/engine.rs` (what happens) |
| A WebSocket feature | `src/ws.rs` only |
| Use another host API | `src/lib.rs` (adapter), a trait beside `Connect` if logic needs it, the permission in `kopuz-plugin.toml` |

## Known deviations

- `src/ws.rs` carries Intiface Central's default port for an address without one, the one
  thing in it that is about Intiface.
