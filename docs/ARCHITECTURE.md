# Architecture

## Crates

```
 application, or
 ┌──────────┐ frames ┌──────────┐ H.264 ┌──────────┐
 │  source  │ ─────► │  encode  │ ────► │          │
 │ (create, │        └──────────┘ ◄──── │   send   │ ──► receiver
 │ capture) │ sound  ┌──────────┐  PCM  │          │
 │          │ ─────► │  sound   │ ────► │          │
 └──────────┘        └──────────┘       └──────────┘
```

The application passes the data on, including the keyframe and bitrate requests from `send` to
`encode`. The crates do not depend on each other, except `send` on `storage`.

| Crate | Input | Depends on | Status |
|---|---|---|---|
| `cordless-send` | H.264, 44.1 kHz stereo PCM | `storage` | Linux, Windows |
| `cordless-encode` | BGRA or RGBA frames | | Linux, Windows |
| `cordless-sound` | PCM | | Linux, Windows |
| `cordless-storage` | Bytes | | Linux, Windows |
| `cordless-source` | New or existing screens, windows and sound | | Speakers: Linux, Windows |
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
- Letterboxing runs on the CPU. The AMD VA-API scaler leaves borders uninitialized.
- The last frame is repeated every 200 ms when the input is static.
- Frames are copied through system memory. GPU buffer input is planned.

## cordless-source

Only `create::speaker` exists. The rest is planned.

Pictures and sound for applications that do not have their own. An application that draws its own
pictures passes them to `encode` and does not need this crate.

| | Create: the receiver is an extra output | Capture: a copy of an existing output |
|---|---|---|
| Functions | `create::screen`, `create::speaker` | `capture::screen`, `capture::window`, `capture::sound` |
| Contents | Only what the user puts there | Everything visible or audible, including notifications |
| Size | Set by the application | Set by the screen or window |
| Computer's speakers | Silent | Keep playing |

Creating is preferred. Capturing is for systems where it is not possible.

| Function | Linux | Windows |
|---|---|---|
| `create::screen` | Desktop portal, virtual source. The compositor draws the screen and delivers its frames | SudoVDA. The driver discards the frames, so the new screen is captured |
| `create::speaker` | PipeWire sink. No driver | Synchronous Audio Router. The driver delivers the sound in shared memory |
| `capture::screen`, `capture::window` | Desktop portal, PipeWire | Windows.Graphics.Capture |
| `capture::sound` | PipeWire | WASAPI loopback |

- All functions return the same types, so an application can use whichever works.
- Pictures and sound work without each other.
- A created speaker disappears when the process ends or crashes, and the system selects the previous
  one. SudoVDA removes a screen 3 s after the last request from any process, so a screen can remain
  after a crash while Apollo runs. It must be removed at the next start.
- Windows selects a new speaker by itself, Linux does not.
- Speakers deliver 44.1 kHz stereo. On Windows, this process is the clock of the speaker and reads
  one period of 10 ms at a time. The audio engine refills a period when it is read, so periods are
  never read in quick succession; after a late wake-up the schedule moves instead.
- Windows mirrors the desktop to a new screen until it is told to extend it.
- Both Windows drivers need an administrator to install them. The audio driver is signed by
  Microsoft and requires Windows 10 version 2004. SudoVDA has its own certificate.
- The portal shows a dialog for screens and windows. A `CancellationToken` closes it.
- Windows reduces the capture rate to 3-4 fps while the display is asleep, so capturing must keep
  it awake.

## cordless-play (planned)

Serves a media file over HTTP and instructs the receiver to play it. The file is not
re-encoded. Codec support depends on the receiver.

## Code rules

Mistakes are made impossible where types, ownership and scopes can do it:

- Each value is stored once, and each resource has one owner that releases it.
- Parameters accept only valid values, e.g. samples as left and right pairs and times as `Instant`.
- Functions return what happened, e.g. `Sent::Dropped`. Refused settings are errors or warnings.

Enforced by `cargo clippy` and `cargo test`:

- Clippy `all`, `missing_docs`, `unreachable_pub` and `unused` are errors. `unwrap` is not
  allowed outside tests. `unsafe` is allowed only in the
  Windows backends. Lint levels are in the workspace `Cargo.toml`.
- Clock, thread, sleep, file, environment and random number functions are disallowed in
  `clippy.toml`. Exceptions are marked with `allow` at the function or module.
- Doc comments are allowed on public items and crate roots only. Other comments are allowed only
  as file headers and directly above constants. Checked by `tools/comments`.

`vendor/` is exempt.
