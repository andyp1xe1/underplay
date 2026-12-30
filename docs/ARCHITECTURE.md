# Architecture

## Crates

```
 application, or
 ┌──────────┐ frames ┌──────────┐ H.264 ┌──────────┐
 │          │ ─────► │  encode  │ ────► │          │
 │  source  │        └──────────┘ ◄──── │   send   │ ──► receiver
 │          │ sound  ┌──────────┐  PCM  │          │
 │          │ ─────► │  sound   │ ────► │          │
 └──────────┘        └──────────┘       └──────────┘
```

The application passes the data on, including the keyframe and bitrate requests from `send` to
`encode`. The crates do not depend on each other, except `send` on `storage`, and `encode` and `source` on `gpu`.

| Crate | Input | Depends on | Status |
|---|---|---|---|
| `cordless` | A source: screen, window or own pictures | all but `sound` | Linux, Windows |
| `cordless-send` | H.264, 44.1 kHz stereo PCM | `storage` | Linux, Windows |
| `cordless-encode` | BGRA or RGBA frames, or pictures in graphics memory | `gpu` | Linux, Windows |
| `cordless-gpu` | | | Types only: Linux, Windows |
| `cordless-sound` | PCM | | Linux, Windows |
| `cordless-storage` | Bytes | | Linux, Windows |
| `cordless-source` | Virtual or existing screens and speakers | `gpu` | Linux, Windows |
| `cordless-play` | Media file | `send` (discovery, pairing) | Planned |

`send` has no dependency on frames, GPUs or encoders. Applications with their own encoder use
`send` alone.

Not supported: software encoding, HEVC mirroring, Chromecast, multiple receivers per session.

## cordless-send

### Layers

Each layer depends only on the layers below it.

| Module | Contents |
|---|---|
| crate root | Public API: receiver, connect, session |
| `engine/` | Connections, timers, discovery, session flow |
| `airplay/` | Protocol: discovery, pairing, keys, setup messages, streams, device quirks, bitrate |
| `wire/` | RTSP, binary plist, TLV8, DNS, H.264 parsing |
| `system/` | Crypto, random numbers |
| `types`, `error` | Types shared by the layers above |

- `airplay/` and `wire/` are deterministic: no I/O, threads, clock or random number generator.
  Received bytes, the current time and a `Random` source are arguments. Results are bytes to
  send and the next deadline.
- `engine/` runs one thread per session with a single-threaded tokio runtime. It is the only
  module that reads the clock or waits. `airplay/sending` decides what to send and when.
- `engine/` uses the `Network` trait for connections. Tests use an in-memory network and
  tokio's paused clock, so that sessions run without waiting and give the same bytes every time.
- `system/` is the only module that uses the random number generator.
- Saved data goes through the `Storage` trait of `cordless-storage`, set in `Options`.
- `system/crypto` is the only module that uses crypto libraries.


### Threads

`connect` returns three parts. Each is used by one thread at a time and can be moved to another.

| Part | Use |
|---|---|
| `Session` | Events, including keyframe and bitrate requests to the encoder. Dropping it ends the session |
| `Video` | H.264 input |
| `Sound` | PCM input |

A `CancellationToken` cancels a search or a connection attempt, or ends a session, from any thread.
Each session has a child token, so ending one does not cancel others. A cancelled session sends
TEARDOWN. The operating system closes the connections of a killed process, and the
receiver then ends the session.

The parts reach the session thread through channels, one per part, so a full one does not affect
the others. There are no locks. The only shared state is a flag
that drops frames until the next keyframe.

### Session

These tasks run concurrently on the session thread. The first one to finish ends the session or
starts a reconnect, and the others are cancelled.

| Task | Waits for |
|---|---|
| Take input | Frames and sound from the application, keyframe requests, bitrate measurement (100 ms) |
| Write video | Queued packets, heartbeat (1 s) |
| Write sound | Queued packets, burst limit (12 packets per 5 ms) |
| Watch video connection | The receiver closing it |
| Feedback | Timer (2 s). Its response updates the receiver's clock |
| Retransmit | Requests for lost audio packets |

Event, timing and report connections are served in the background until the session ends.

### Connecting

`connect` calls `Prompts` only when the receiver requires user interaction:

| Call | Condition |
|---|---|
| `enter_code(Pin)` | The receiver confirmed that it displays a PIN |
| `enter_code(Password)` | The receiver requires a configured password |
| `awaiting_approval` | The control connection is open, with no answer for 1.5 s |

macOS answers status 400 if the user does not accept within 15 s.

### Encryption

- Pairing establishes a shared secret (HAP, or the legacy scheme on older receivers).
- HAP receivers: the video key is derived from the shared secret, and the audio key is random
  and sent over the encrypted control connection. Both streams use ChaCha20-Poly1305.
- Legacy receivers: AES.
- FairPlay SAP runs when the receiver offers it. Some legacy receivers, such as Apple TV 3,
  derive the video key from it.

### Discovery

Receivers advertise `_airplay._tcp` over mDNS. Queries are sent from an ephemeral port and from port 5353. Firewalls that allow mDNS
often drop replies to other ports.

## cordless-encode

One backend per platform:

```rust
trait Backend {
    fn name(&self) -> &str;
    fn encode(&mut self, picture: &Picture, time: Duration, keyframe: bool) -> Result<()>;
    fn set_bitrate(&mut self, kbps: u32) -> Result<()>;
}
```

- Linux: GStreamer with VA-API or NVENC.
- Windows: Media Foundation, driven by encoder events. Scaling and conversion to NV12 run on the
  GPU. GPUs are tried in order of power use, each with its own encoders.
- Intel drivers on Windows ignore bitrate changes while encoding, so the encoder is drained and
  configured again.
- A backend is opened, used and dropped on the encoder's thread.
- `start` returns `Encoder` (frames), `Control` (keyframe and bitrate requests) and `Encoded`
  (output), for up to three threads.
- The newest frame waits for the encoder behind a lock, because a newer one replaces it.
- Encoders are tested with three frames before use, because drivers can list encoders that do
  not work.
- There are two inputs. `Frame` is copied once, with borders added, and uploaded. `GpuPicture` is
  used directly. Conversion, scaling, repeating, keyframes and restarts are the same for both.
- `Encoder::gpu` describes what the encoder reads: DMA-BUF layouts on Linux, the Direct3D device on
  Windows. A restart keeps the device, because the source continues to deliver pictures for it.
- `Fit` decides which part of a picture is shown and where. The same function is used for memory,
  Linux and Windows. `GpuPicture::part` is a window inside a larger picture.
- The encoder holds a `GpuPicture` until a newer one replaces it. The source gets its memory back
  when it is dropped.
- The AMD VA-API scaler writes borders as zeros, which is green in NV12. Borders of a `GpuPicture`
  are therefore drawn in RGB first. Without borders, this step does nothing.
- NVENC on Linux does not read graphics memory yet, and converts colours on the CPU.
- The last frame is repeated every 200 ms when the input is static.
- A picture that comes too soon waits, and is replaced only by a newer one. The last picture before
  the input becomes static is therefore always encoded, even if its time is older than the one before.

## cordless-source

Pictures and sound for applications that do not have their own. An application that draws its own
pictures passes them to `encode` and does not need this crate.

`source::screen` takes a `Screen`, `source::speaker` takes a `Speaker`:

| | `Virtual`: the receiver is an extra output | `Existing`, `Screen::Window`: a copy |
|---|---|---|
| Contents | Only what the user puts there | Everything visible or audible, including notifications |
| Size | Set by the application | Set by the screen or window |
| Computer's speakers | Silent | Keep playing |

Virtual is preferred. A copy is for systems where it is not possible.

| | Linux | Windows |
|---|---|---|
| `Screen::Virtual` | Desktop portal, virtual source. The compositor draws the screen and delivers its frames | SudoVDA. The driver discards the frames, so the new screen is captured with Windows.Graphics.Capture |
| `Screen::Existing`, `Screen::Window` | Desktop portal, PipeWire | Windows.Graphics.Capture. The dialog of Windows asks for a window, or for one of several screens |
| `Speaker::Virtual` | PipeWire sink. No driver | Synchronous Audio Router. The driver delivers the sound in shared memory |
| `Speaker::Existing` | Monitor of the selected PipeWire sink | WASAPI process loopback: all programs, before the volume, whatever speaker is selected. No driver |

- Pictures and sound work without each other. The features `screen` and `speaker` leave out the
  other one and its dependencies.
- A virtual speaker disappears when the process ends or crashes, and the system selects the previous
  one. SudoVDA removes a screen 3 s after the last request from any process, so a screen can remain
  after a crash while Apollo runs. It must be removed at the next start.
- Windows selects a new speaker by itself, Linux does not.
- Speakers deliver 44.1 kHz stereo. On Windows, this process is the clock of the speaker and reads
  one period of 10 ms at a time. The audio engine refills a period when it is read, so periods are
  never read in quick succession; after a late wake-up the schedule moves instead.
- The portal shows a dialog for every kind of screen. A `CancellationToken` closes it. The
  permission can be saved and used once instead of the next dialog.
- GNOME delivers a window inside a picture of the size of the screen, with the window's rectangle
  (`VideoCrop`), which changes when the window is resized.
- GNOME sends nothing when only the pointer moves over a window. The pointer is therefore shown at its
  new place only when the window changes. To be solved with separate pointer data, drawn by us.
- If the user stops a screen in the desktop, the portal reports it and the PipeWire stream only
  pauses, so both are watched.
- Screens deliver only `GpuPicture`. `ScreenOptions::gpu` says what the encoder reads, so the encoder
  is started first. If the system has nothing that matches, opening the screen fails.
- A picture is lent by the system and returned when it is dropped. The system has few of them.
- PipeWire delivers a picture only when the screen changes. `Pictures` returns the newest one and
  skips those that arrived while the application was busy.
- Windows mirrors the desktop to a new screen until it is told to extend it.
- SudoVDA can be told which graphics card draws its screens. Choosing the encoder's card would avoid
  a copy between cards on computers with two. Not used yet.
- Both Windows drivers need an administrator to install them. The audio driver is signed by
  Microsoft and requires Windows 10 version 2004. SudoVDA has its own certificate.
- Windows reduces the capture rate to 3-4 fps while the display is asleep, so capturing must keep
  it awake.

## cordless

Joins the other crates for applications that show one thing at a time. It enforces what would
otherwise be rules for each application:

- There is no connection without a source. A source ends only when it is replaced, or with the show.
- A virtual screen ends before the desktop asks the user, which would otherwise offer it. The
  receiver shows black in the meantime. The screen returns if the user refuses.
- Other sources continue until the user has chosen. A refusal changes nothing.
- The virtual speaker exists for the whole connection, with every source.
- The video has the receiver's shape, up to 1920x1080. A fixed shape would add borders on both sides
  and the receiver those above and below.
- Sound of the application replaces the speaker's while it is used.

`plan.rs` decides and does nothing else. It turns each request and result into actions, which
`show.rs` performs, so that every order of events can be tested without a screen.

## cordless-play (planned)

Serves a media file over HTTP and instructs the receiver to play it. The file is not
re-encoded. Codec support depends on the receiver.

## Applications

`crates` contains what programs are built from, `apps` the programs, each in its own folder and
language, and `packaging` how they are distributed. Applications use crates, and never each other.

`apps/desktop` has these parts, and a test in `rules.rs` keeps them apart:

- `control` is what the application does, without Qt. `state` turns an event into the next state and
  actions, without threads or devices. The thread of `control` carries the actions out.
- `window` translates requests of the interface, and states for it. Only it and `main` use Qt.
- `platform` is everything that differs between systems, with the same functions for each. It names
  the tray, a QML file that offers the same as `Tray.qml`.
- `qml` is the interface. Colours are in `Style`, and the look of buttons in `Tap`.

A second program that needs `control` makes it a crate.

## Code rules

Mistakes are made impossible where types, ownership and scopes can do it:

- Each value is stored once, and each resource has one owner that releases it.
- Parameters accept only valid values, e.g. samples as left and right pairs and times as `Instant`.
- Functions return what happened, e.g. `Sent::Dropped`. Refused settings are errors or warnings.

Enforced by `cargo clippy` and `cargo test`:

- Clippy `all`, `missing_docs`, `unreachable_pub` and `unused` are errors. `unwrap` is not
  allowed outside tests. `unsafe` is allowed only in the
  Windows backends and where the PipeWire loop is watched on Linux. Lint levels are in the workspace `Cargo.toml`.
- Clock, thread, sleep, file, environment and random number functions are disallowed in
  `clippy.toml`. Exceptions are marked with `allow` at the function or module.
- Doc comments are allowed on public items and crate roots only. Other comments are allowed only
  as file headers and directly above constants. Checked by `tools/comments`.
