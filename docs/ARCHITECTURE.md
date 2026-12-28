# Cordless: architecture

Status: `cordless-send` and the Linux half of `cordless-encode` are built; the rest is a plan. The name is a placeholder.

Small Rust packages that show video and sound on an AirPlay receiver (Apple TV, AirPlay TV,
Mac): `cordless-send`, `cordless-encode`, `cordless-capture` and, later, `cordless-play`. They live in one repo, and apps combine the ones they
need. Two apps use them:

- **FreeShow** sends the slides it already draws.
- **A Qt app** shares a screen, a window, a virtual second screen or a video file.

Linux (Wayland) and Windows.

## Overview

```
 ┌──────────┐ frames ┌──────────┐ H.264 ┌──────────┐
 │ capture  │ ─────► │  encode  │ ────► │   send   │ ──► TV
 │ optional │        │ optional │ ◄──── │ required │
 └──────────┘        └──────────┘       └──────────┘
                 new keyframe, new bitrate
```

| App | Uses |
|---|---|
| Has its own encoder | send |
| FreeShow | encode + send |
| Qt app | capture + encode + send, and play for video files |

`send` accepts only H.264 and uncompressed sound. It knows nothing about frames,
graphics chips or the operating system.

## API (shape inspired by tvpipe)

One rule: each piece is told where its output goes when it is created.

Required things are normal arguments (receiver, session, window). Optional things go in
an `Options` struct with defaults, left out of the examples below:

- `send`: where pairings are stored
- `encode`: highest bitrate, frame rate
- `capture`: show the mouse cursor

```
// send
send.discover(time)                       -> receivers on the network
send.find(name, time)                     -> one of them, as soon as it answers
session = send.connect(receiver, options, prompts)
session.video_format()                    -> largest size, frame rate, starting bitrate
session.send_h264(picture, time)          -> queued or dropped, never waits
session.send_sound(samples, time)
session.next_event(wait)                  -> for the app
session.next_request(wait)                -> for whoever encodes
session.stop()

prompts:  awaiting_approval(), enter_code(pin | password)
events:   Live, Reconnecting, Stopped(reason)
requests: Keyframe, Bitrate(kbps)

// encode
encoder = encode.start(session)      -> reads the format and the session's requests
encoder.push(frame, time)

// capture
capture.start(screen | window | virtual_screen, encoder)
capture.start_sound(session)
```

FreeShow:

```
session = send.connect(tv, options, prompts)
encoder = encode.start(session)
encoder.push(frame, time)            // for every frame
session.send_sound(sound, time)
```

To show something else, an app starts sending something else. The connection stays.

**Apps with their own encoder** call `send_h264` and read the
session's requests themselves. The H.264 must not contain B-frames. Ignoring the requests
still works, but recovery is slower and weak Wi-Fi is handled worse.

Receivers need a steady stream. When the picture stands still, whoever feeds the session
repeats it, at least five times a second; `encode` will do that by itself.

**Connecting asks the person only for what the receiver wants:**

- `enter_code(pin)`: only after the receiver confirmed that it is showing a PIN.
- `enter_code(password)`: it has a password and shows nothing.
- `awaiting_approval`: it took the connection but has been silent for 1.5 seconds. It is
  probably asking someone to accept, but may just be slow, so the message is conditional:
  "If the TV or Mac asks, choose Accept". Macs give up after 15 seconds.

**Frames** can be in ordinary memory or shared on the graphics chip. Memory is simpler
but costs about 250 MB/s per copy at 1080p30, so sharing is the goal for FreeShow.

Rust is the real API. A C header (Qt) and a Node module (FreeShow) are thin wrappers.

## Inside the packages

Findings from tests on real computers (December 2026):

- **Searching** also uses port 5353, like the system does. Asking only from another port,
  as tvpipe does, finds nothing behind a normal Linux firewall.
- **Capturing** has to keep the screen awake. With it asleep, Windows delivered 3 to 4
  pictures a second instead of over 20.
- **Encoding** has to try each graphics chip until one works. A laptop can have two, and
  the first may have no usable encoder. Each is made to encode a few pictures before use.
- **Black borders** for other shapes (4:3 slides) are added while copying the picture.
  AMD's scaler leaves them green.

Only `encode` needs an internal interface, because it has one encoder per system:

```rust
trait Backend {
    fn encode(&mut self, picture: &Picture, time: Duration, keyframe: bool) -> Result<()>;
    fn set_bitrate(&mut self, kbps: u32);
}
```

| Package | Part | Linux | Windows | Starting point |
|---|---|---|---|---|
| send | AirPlay | shared | shared | AirPlay code copied from tvpipe; doubletake for TV-specific fixes |
| encode | H.264 | GStreamer | Media Foundation | doubletake; RustPlay `encoder.rs`, checked against Luch |
| capture | Screen, window | portal + PipeWire | Windows.Graphics.Capture | doubletake |
| capture | Virtual screen | portal | Virtual Display Driver | doubletake PR #81 |
| capture | Sound | PipeWire | WASAPI | doubletake; WinPlay |

## Video files: `cordless-play`

Video files do not go through `send`. The app offers the original file on the local
network, gives the TV a link, and the TV plays it with its own player.

```
player = play.open(receiver, file)
player.pause() / resume() / seek(time) / stop()
```

- Nothing is encoded, so it is light on the laptop. HEVC works if the TV's player supports it.
- Mirroring is a poor fit for files: many contain B-frames, which tvpipe refuses to send unchanged.
- A file the TV cannot play gives a clear message. Conversion may come later.
- It shares receiver search and pairing with `send`. Starting point: Luch, then pyatv.
- FreeShow does not need it. Its background videos are part of the slides it draws.

## Encryption and FairPlay

These are two separate things.

- **Encryption: always on.** Pairing (the PIN) gives both sides a shared secret. The video
  key is derived from it; sound uses a random key sent over the encrypted connection. Both
  use ChaCha20-Poly1305.
- **FairPlay: used whenever the receiver offers it, skipped otherwise.** Older receivers
  (such as Apple TV 3) derive the video key from it, so they need it. With newer ones the
  video key comes from pairing, and tvpipe's author streamed to an Apple TV 4K without
  FairPlay, but that is one device. Using it when offered is what doubletake does and what
  tvpipe's spec recommends.

The FairPlay code is doubletake's work, in tvpipe's Rust version. It is reverse-engineered
from Apple's system, which is a legal gray area that crediting does not remove.

## Copied, not imported

tvpipe is not a dependency. We copy the parts we need into `cordless-send` and maintain
them ourselves, recording the exact commit they came from.

- **Taken:** the AirPlay sender (about 8,000 lines without tests), the helpers it needs
  (about 11,000 as they stand, to be trimmed), its tests and fake receiver, the FairPlay
  crate, and the bitrate control logic.
- **Not taken:** games, command line, browser parts, Chromecast, CPU encoders, tunnels.
- **Written by us:** the public API, connecting, the session (queueing, bitrate,
  reconnecting) and sound conversion.

## Left out on purpose

- CPU encoding. No working hardware encoder means a clear error.
- Browser-based capture, Chromecast, several receivers at once.
- HEVC in `send` and `encode`. Playing HEVC files is covered by `play`.

## License and credits

All packages are GPL-3.0-or-later. We may copy or translate code from the projects
below, as long as we credit it. FreeShow (GPL-3.0) can use all of it; closed-source apps cannot.

| Project | License | Used for |
|---|---|---|
| tvpipe | Apache-2.0; its FairPlay crate LGPL-3.0-or-later | AirPlay sending, API shape |
| doubletake | LGPL-3.0-or-later | TV-specific fixes, Linux capture and encoder settings, FairPlay |
| WinPlay | GPL-3.0-or-later | Windows capture and sound |
| RustPlay, Luch | GPL-3.0-or-later | Windows encoder; playing files on the TV (Luch) |
| pyatv | MIT | Reference for pairing and playing files |

For every borrowed part:

- the file header names the project, its license and the original file, and says we changed it
- existing copyright notices stay
- `THIRD_PARTY_NOTICES.md` lists it, with the license text included

## Build order

1. `send`: done, apart from longer tests on real receivers.
2. `encode` on Linux: done with AMD. NVIDIA is written but untested, Intel should work
   like AMD. Frames are still copied through memory.
3. `encode` on Windows. FreeShow then works on both systems.
4. `capture`: screen, window and sound. Then the Qt app.
5. `capture`: virtual screen.
6. `play`: video files.

## Open questions

- `send` has only been tried with one Mac. Apple TVs and the real TVs come next.
- How reliably does Luch's way of playing files work on real TVs? pyatv's fixes for current
  Apple TVs are not merged yet.
- GNOME may create the virtual screen at 1x1 (reported on GNOME 51).
- The Windows encoder needs testing on Intel, AMD and NVIDIA laptops.
