# Architecture

## Crates

```mermaid
flowchart LR
    source["cordless-source<br>screens, windows, speakers"]
    program["Your program"]
    encode["cordless-encode"]
    sound["cordless-sound"]
    send["cordless-send"]
    receiver(["Receiver"])

    source -->|pictures| encode
    program -->|pictures| encode
    program -->|PCM| sound
    encode -->|H.264| send
    source -->|44.1 kHz stereo| send
    sound -->|44.1 kHz stereo| send
    send -.->|keyframes, bitrate| encode
    send -->|AirPlay| receiver
```

| Crate | Purpose | Uses |
|---|---|---|
| `cordless` | Shows one source at a time on a receiver | `source`, `encode`, `send`, `storage` |
| `cordless-source` | Virtual and existing screens, windows and speakers | `gpu` |
| `cordless-encode` | H.264 encoding on the graphics chip | `gpu` |
| `cordless-send` | Discovery, pairing and streaming | `storage` |
| `cordless-sound` | Conversion of PCM to 44.1 kHz stereo | |
| `cordless-gpu` | Type of a picture in graphics memory | |
| `cordless-storage` | Saves pairings and permissions, in a directory or elsewhere | |

`source`, `encode` and `send` do not know each other. A program can replace any of them, and
`cordless` is one way to join them.

Out of scope: software encoding, HEVC, Chromecast, and several receivers in one session.

## cordless

- There is no connection without a source. A source ends when it is replaced, or with the show.
- The old source continues until the user has chosen the new one. A virtual screen is the exception:
  it ends first, because the desktop would offer it as a choice, and returns if the user cancels.
- The virtual speaker stays for the whole connection, whatever is shown.

`plan.rs` decides and `show.rs` acts. Every order of events is therefore tested without a screen.

## cordless-source

A virtual screen or speaker contains only what the user puts there. An existing one is copied with
everything on it, including notifications.

| | Linux | Windows |
|---|---|---|
| Virtual screen | Desktop portal | SudoVDA driver, captured with Windows.Graphics.Capture |
| Existing screen, window | Desktop portal | Windows.Graphics.Capture |
| Virtual speaker | PipeWire | Synchronous Audio Router driver |
| Existing speaker | PipeWire | WASAPI process loopback |

Pictures stay in graphics memory. The encoder is opened first and says which memory it reads. The
system lends each picture and gets it back when it is dropped, so a program that is too slow skips
pictures instead of queueing them.

## cordless-encode

Linux uses GStreamer with VA-API or NVENC, Windows uses Media Foundation. Each is a `Backend`, which
encodes one picture at a time on the encoder's thread. The rest is shared: scaling rules, frame rate,
keyframes and restarts.

- An encoder must encode three pictures before it is chosen, because drivers list some that fail.
- A new picture replaces one that still waits. The last one is always encoded, and repeated every
  200 ms while nothing changes.

## cordless-send

Each layer uses only those below it.

| Layer | Contents |
|---|---|
| Crate root | Public API: receivers, connecting, sessions |
| `engine` | Connections, timers, tasks |
| `airplay` | Pairing, keys, setup, streams, differences between receivers |
| `wire` | RTSP, binary plist, TLV8, DNS, H.264 |
| `system` | Cryptography, random numbers |

`airplay` and `wire` have no I/O, clock or random numbers. They take bytes, the time and a random
source, and return bytes and the next deadline. Only `engine` waits. Tests replace its network and
clock, so a session of minutes runs at once and always gives the same bytes.

A session is one thread with these tasks. When one ends, the session reconnects or ends.

| Task | Waits for |
|---|---|
| Input | Video and sound of the program, bitrate measurement |
| Video, sound | Queued packets |
| Video connection | The receiver closing it |
| Feedback | A timer of 2 s, which also keeps the clocks in step |
| Retransmission | Requests for lost sound |

`connect` returns `Session`, `Video` and `Sound`, which can move to different threads. Each has its own
channel, so that late video never delays sound.

HAP pairing derives the key of the video, and the key of the sound is sent over the encrypted
connection. Older receivers use the legacy pairing with AES. FairPlay runs if the receiver offers it.

## Applications

`apps` contains the programs, each in its own folder and language, and `packaging` their packages.
Programs use crates, never each other. A part that a second program needs becomes a crate.

| `apps/desktop` | Purpose |
|---|---|
| `src/control` | What the application does, without Qt. `state` is a pure state machine |
| `src/window.rs` | Connects `control` to the interface |
| `src/platform` | Everything that differs between systems, including the tray |
| `qml` | The interface. `Style` has the colours, `Tap` the look of buttons |

## Behaviour of other software

The reasons for code that looks unnecessary:

| Software | Behaviour | Our answer |
|---|---|---|
| macOS receiver | Refuses with status 400 after 15 s without an answer | Reported as not accepted |
| Firewalls | Allow mDNS, but drop answers to other ports | Queries are sent from port 5353 too |
| Intel encoder, Windows | Ignores a new bitrate while encoding | It is emptied and configured again |
| AMD scaler, VA-API | Draws borders in green | Borders are drawn before the conversion |
| NVENC, Linux | Our backend cannot give it graphics memory yet | Pictures are copied to it |
| GNOME, window | Sends the window inside a picture of the whole screen | The picture is cut to the window |
| GNOME, window | Sends nothing if only the pointer moves | Open: the pointer lags |
| GNOME, stopped by the user | The stream only pauses | The portal is watched too |
| Windows, new screen | Mirrors the desktop to it | It is told to extend |
| Windows, display asleep | Captures 3 to 4 pictures per second | The display is kept awake |
| SudoVDA | Keeps a screen while any program uses the driver | Open: after a crash, one can remain while Apollo runs |
| Synchronous Audio Router | Takes its clock from the program | Sound is read in periods of 10 ms, never early |

## Working on it

`nix develop` provides everything for Linux. The libraries and the application are separate
workspaces, so that the libraries do not require Qt.

```sh
cargo fmt --check
cargo clippy --workspace --all-targets
cargo test --workspace
cargo test --workspace -- --ignored    # requires an encoder, and PipeWire or the Windows drivers
```

No TV is needed:

- `cargo fake-tv` is a simulated receiver, and saves what it receives to `target/fake-tv`. The examples
  accept the address it prints. With an address of this computer as an argument, others can reach it.
- `cargo run --features fake` in `apps/desktop` adds simulated receivers to the list, and
  `CORDLESS_DRIVERS=missing` simulates missing drivers.

Rules, checked by Clippy and the tests:

- Mistakes are made impossible with types, ownership and scopes before they are checked for.
- Clock, files, environment, threads and random numbers are used only at the edges.
- `unwrap` is for tests, and `unsafe` for calls to the system.
- Comments document public items, files and constants. `tools/comments` checks them.
