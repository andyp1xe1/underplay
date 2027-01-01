# Architecture

## Crates

`underplay` is the facade. It opens the source, starts the encoder, connects to the receiver and passes
the data between them. The desktop application uses only this crate.

`underplay-source`, `underplay-encode` and `underplay-send` do the work. They do not depend on each other,
so a program can use one without the others. For example, a program with its own encoder needs only
`underplay-send`.

```mermaid
flowchart LR
    program["Your program"]
    receiver(["AirPlay receiver"])

    subgraph facade["underplay (facade)"]
        source["underplay-source<br>capture"]
        encode["underplay-encode<br>H.264 encoding"]
        send["underplay-send<br>AirPlay"]
        source -->|frames| encode
        source -->|PCM| send
        encode -->|H.264| send
        send -.->|keyframe and bitrate requests| encode
    end

    program -->|"show(), change()"| facade
    program -.->|own frames, optional| encode
    program -.->|own PCM, optional| send
    send -->|video, audio| receiver
```

| Crate               | Contents                                                                  | Depends on                            |
| ------------------- | ------------------------------------------------------------------------- | ------------------------------------- |
| `underplay`         | Facade                                                                    | `source`, `encode`, `send`            |
| `underplay-source`  | Capture of virtual and existing screens, windows and speakers             | `gpu`                                 |
| `underplay-encode`  | Hardware H.264 encoding                                                   | `gpu`                                 |
| `underplay-send`    | Receiver discovery, pairing, streaming                                    | `storage`                             |
| `underplay-gpu`     | `GpuPicture`, a frame in GPU memory                                       |                                       |
| `underplay-storage` | `Storage` trait for pairings and portal permissions                       |                                       |
| `underplay-sound`   | PCM conversion to 44.1 kHz stereo, for programs that send their own audio |                                       |

Underplay does not support software encoding, HEVC, Chromecast, or multiple receivers per session.

## underplay

`show` returns `Tv`, which controls the session, and `Steps`, an iterator over its progress. A session
always has a source. `Tv::change` replaces it without reconnecting.

- The current source keeps running while the user selects the next one in the system dialog. If the user
  cancels, nothing changes.
- A virtual screen closes before that dialog opens, because the dialog would list it. The receiver shows
  black until the user selects a source. If the user cancels, the virtual screen opens again.
- The speaker stays open for the whole session, unless `Tv::set_speaker` replaces it. The old one closes
  after the new one is open.
- `Tv::set_pointer` applies at once when `supported` includes `Capability::LivePointer` (Windows).
  The Linux portal accepts the pointer mode only when a capture starts, so it applies to the next
  source.

`plan.rs` is a state machine that returns actions, and `show.rs` executes them. The tests run the state
machine without a screen or encoder.

## underplay-source

A virtual screen or speaker is an additional output device. An existing screen or speaker is captured
in full, including notifications.

| Source                               | Linux                        | Windows                                  |
| ------------------------------------ | ---------------------------- | ---------------------------------------- |
| `Screen::Virtual`                    | Desktop portal, PipeWire     | SudoVDA driver, Windows.Graphics.Capture |
| `Screen::Existing`, `Screen::Window` | Desktop portal, PipeWire     | Windows.Graphics.Capture                 |
| `Speaker::Virtual`                   | PipeWire sink                | Synchronous Audio Router driver          |
| `Speaker::Existing`                  | Monitor of the PipeWire sink | WASAPI process loopback                  |

Screens deliver frames in GPU memory. The encoder starts first, because `ScreenOptions` needs the memory
layouts or the Direct3D device that it accepts. Dropping a `GpuPicture` returns its buffer to the system.
`Pictures` returns the newest frame and drops older ones.

`supported` returns the capabilities of this computer (`Capability::VirtualScreen`,
`Capability::VirtualSpeaker`, `Capability::LivePointer`). On Windows, it looks for the drivers and
always includes `LivePointer`. On Linux, it asks the desktop portal for its source types and connects
to PipeWire.

## underplay-encode

`start` returns `Encoder` for input, `Encoded` for output, and `Control` for bitrate and keyframe
requests. The three can be used on different threads.

The `Backend` trait has one implementation per platform, GStreamer on Linux and Media Foundation on
Windows. Frame pacing, scaling rules, keyframes and restarts are shared.

- `start` encodes three test frames with each encoder and selects the first that succeeds. Some drivers
  list encoders that do not work.
- If the encoder is busy, a new frame replaces the waiting one. The last frame is always encoded.
- If the input does not change, the last frame is encoded again every 200 ms.

## underplay-send

`find`, `discover` and `watch` search for receivers. `connect` returns an iterator over the steps of the
connection, such as a request for a PIN. The last step contains `Session`, `Video` and `Sound`, which can
be used on different threads.

A module depends only on the modules below it in this table.

| Module     | Contents                                                           |
| ---------- | ------------------------------------------------------------------ |
| Crate root | Public API                                                         |
| `engine`   | Sockets, timers, session tasks                                     |
| `airplay`  | Pairing, encryption keys, setup messages, streams, receiver quirks |
| `wire`     | RTSP, binary plist, TLV8, DNS, H.264 parsing                       |
| `system`   | Cryptography, random number generator                              |

`airplay` and `wire` perform no I/O and do not read the clock. Their functions take received bytes and
the current time, and return bytes to send and the next deadline. The tests run `engine` with an
in-memory network and a paused clock, which makes them deterministic.

Each session has one thread with a tokio runtime. It runs these tasks. If one of them stops, the session
reconnects or ends.

| Task                                    | Trigger                              |
| --------------------------------------- | ------------------------------------ |
| Input                                   | Frames and PCM from the program      |
| Video and audio output                  | Queued packets                       |
| Feedback request, clock synchronization | Every 2 s                            |
| Audio retransmission                    | Request from the receiver            |
| Connection monitoring                   | Receiver closes the video connection |

Video and audio have separate channels to this thread, so a full video channel does not block audio.

Receivers with HAP pairing use ChaCha20-Poly1305. Older receivers use legacy pairing and AES. FairPlay
setup runs if the receiver announces it.

## Applications

Each application has its own folder in `apps`. Applications do not depend on each other. Code that two
applications need belongs in a crate. `packaging` contains the Nix package, the Windows installer and
the release script.

| Path in `apps/desktop` | Contents                                                                    |
| ---------------------- | --------------------------------------------------------------------------- |
| `src/control`          | Application logic without Qt. `state.rs` is a state machine                 |
| `src/window.rs`        | Bridge between `control` and QML                                            |
| `src/platform`         | All code that differs between Linux and Windows                             |
| `src/logs.rs`          | Log file                                                                    |
| `qml`                  | User interface. `Style.qml` defines the colors, `Tap.qml` the button states |

`src/rules.rs` tests these boundaries.

### Log

The libraries write messages with the `log` crate. The application saves those of its own and of the
libraries in `log.txt`, in the folder of its settings: `~/.config/underplay` or `%APPDATA%\underplay`. At
1 MB, the file replaces `log.old.txt`. `UNDERPLAY_LOG=debug` adds the protocol. Messages can contain the
names and addresses of receivers, but never codes or keys. The application does not send the log anywhere.

### Updates

On Windows, the application updates itself from the releases of the GitHub repository in
`apps/desktop/Cargo.toml`. Packages for Linux are updated by the system.

1. The application downloads the signature of the latest installer. The signature contains the version.
2. After the user clicks Update, it downloads the installer of that version.
3. It checks the signature with the key in `apps/desktop/src/control/updates/key.pub`, and that the
   signature names this file and version.
4. It runs the installer, which replaces the application and opens it again.

Installed copies accept only this key and this address, so changing either requires a release that is
signed with the old key at the old address.

### Releases

1. Set the version in `apps/desktop/Cargo.toml`, then push a tag with the same version, for example
   `v0.1.0`. GitHub builds the installer and creates a draft.
2. Run `packaging/release.sh v0.1.0`. It signs the installer with
   [minisign](https://jedisct1.github.io/minisign/) and uploads the signature.
3. Test the installer, then publish the draft.

The secret key is not on GitHub, so nobody can send an update with access to the repository alone.

## Platform workarounds

| Platform                 | Problem                                                | Workaround                                                             |
| ------------------------ | ------------------------------------------------------ | ---------------------------------------------------------------------- |
| Firewalls                | Many allow mDNS only on port 5353                      | Discovery also sends queries from port 5353                            |
| Windows, Intel encoder   | Ignores bitrate changes while encoding                 | Drain and reconfigure the encoder                                      |
| Linux, AMD scaler        | Fills borders with zeros, which is green in NV12       | Draw borders in RGB before the conversion                              |
| Linux, NVENC             | The backend does not accept GPU memory yet             | Copy frames through system memory                                      |
| GNOME                    | Delivers a window inside a frame of the screen's size  | Crop to the rectangle in `VideoCrop`                                   |
| GNOME                    | Sends no frame if only the pointer moves over a window | None. The pointer lags                                                 |
| GNOME                    | Pauses the stream if the user stops sharing            | Monitor the portal session                                             |
| Windows                  | Mirrors the desktop to a new screen                    | Set the display topology to extended                                   |
| Windows                  | Captures 3 to 4 fps while the display sleeps           | Keep the display awake                                                 |
| SudoVDA                  | Keeps screens open while any program uses the driver   | None. After a crash, a screen can remain if something like Apollo runs |
| Synchronous Audio Router | Uses the program as audio clock                        | Read one 10 ms period at a time, never early                           |

## Development

`nix develop` provides all dependencies on Linux. The libraries and the desktop application are separate
Cargo workspaces, so building the libraries does not require Qt. Run these commands in both.

```sh
cargo fmt --check
cargo clippy --all-targets
cargo test
```

`packaging/check.sh` runs all checks that need no special hardware. GitHub runs it on Linux and Windows
for every push. On `main`, it also builds the Nix package and the installer. To also run it before each
push, and a quick part of it before each commit, enable the Git hooks:

```sh
git config core.hooksPath .githooks
```

`cargo test -- --ignored` runs the tests that need a hardware encoder, PipeWire or the Windows drivers.

You can test without a receiver:

- `cargo fake-tv` starts a simulated receiver, prints its address and saves the received video and audio
  in `target/fake-tv`. The examples accept the address as receiver name. `cargo fake-tv <address>` listens
  on a network address of this computer.
- `cargo run --features fake` in `apps/desktop` adds simulated receivers to the list. Set
  `UNDERPLAY_DRIVERS=missing` to simulate missing drivers, and `UNDERPLAY_UPDATE=ready` or `none` to
  simulate updates.

Clippy and the tests enforce these rules:

- Only modules marked with `allow` use the clock, files, environment, threads or random numbers.
- `unwrap` is allowed only in tests. `unsafe` is allowed only in platform code.
- Only public items, file headers and constants have comments. `tools/comments` checks this.
