# Cordless

Rust libraries for sending video and audio to AirPlay receivers (Apple TV, AirPlay TVs, Macs)
from Linux and Windows.

| Crate | Description | Linux | Windows |
|---|---|---|---|
| [`cordless`](crates/cordless) | Shows a screen, a window or own pictures on a receiver. Uses the crates below | yes | yes |
| [`cordless-send`](crates/cordless-send) | Discovery, pairing, H.264 and PCM streaming | yes | yes |
| [`cordless-encode`](crates/cordless-encode) | Hardware H.264 encoding | yes | yes |
| [`cordless-gpu`](crates/cordless-gpu) | Pictures in graphics memory, shared by the crates | yes | yes |
| [`cordless-sound`](crates/cordless-sound) | PCM conversion to 44.1 kHz stereo | yes | yes |
| [`cordless-storage`](crates/cordless-storage) | Storage of saved data: directory, memory or custom | yes | yes |
| [`cordless-source`](crates/cordless-source) | Pictures and sound of virtual or existing screens and speakers | yes | yes |
| `cordless-play` | URL playback on the receiver | planned | planned |

[`apps/desktop`](apps/desktop) is an application built with them: it shows a second screen, this
screen or one window on a receiver. [`packaging`](packaging) contains its Windows installer and its
Nix package.

The API is unstable.

## Requirements

- Rust 1.85, 1.89 for `cordless-source`, or 1.92 for `cordless-encode`, `cordless` and `apps/desktop`
- `cordless-encode` on Linux: GStreamer 1.24 or later with the plugins from `gst-plugins-bad`, and a GPU with
  VA-API or NVENC H.264 encoding
- `cordless-encode` on Windows: Windows 10 1709 or later, and a GPU driver with an H.264 encoder
- `cordless-source` on Linux: PipeWire, and its headers and libclang to build. Screens also need a
  desktop portal with ScreenCast, and virtual screens a desktop that supports them, e.g. GNOME
- `cordless-source` on Windows: the driver of
  [Synchronous Audio Router](https://github.com/eiz/SynchronousAudioRouter) 0.14 for
  speakers and [SudoVDA](https://github.com/SudoMaker/SudoVDA) for screens, Windows 10 2004 or later

- `apps/desktop`: Qt 6.8 or later, on Windows with Qt SVG
- `apps/desktop` on Windows installs missing drivers from the folder `drivers` next to it, which its installer adds:
  `speaker.msi` is the installer of Synchronous Audio Router, and `screen` contains `SudoVDA.inf`,
  `SudoVDA.dll`, `sudovda.cat`, `sudovda.cer` and [`nefconc.exe`](https://github.com/nefarius/nefcon)
- `apps/desktop` with the feature `fake` simulates missing drivers if `CORDLESS_DRIVERS=missing` is set

`nix develop` provides everything except the drivers.

## Installation

On NixOS, with the path of this repository in `configuration.nix`:

```nix
environment.systemPackages = [ (pkgs.callPackage /path/to/cordless/packaging/nix/package.nix { }) ];
```

In a flake, with this repository as the input `cordless`, add `cordless.overlays.default` to
`nixpkgs.overlays` and use `pkgs.cordless`. Both build it with the Nixpkgs of the configuration, so
that it shares its dependencies. `nix run` in this folder uses the Nixpkgs of this repository instead.

On Windows, `packaging/windows/build.ps1` builds an installer, see [Development](#development).

## Examples

```sh
# List receivers
cargo run --release -p cordless-send --example list

# Encode and send a test pattern
cargo run --release -p cordless-encode --example slides -- "Living Room"

# Play a video file (requires ffmpeg)
cargo run --release -p cordless-encode --example play -- video.mkv "Living Room"

# Add a screen and a speaker to the computer and send them
cargo run --release -p cordless --example tv -- "Living Room"
```

- [`cast.rs`](crates/cordless-send/examples/cast.rs): send H.264 from another encoder
- [`slides.rs`](crates/cordless-encode/examples/slides.rs): send raw frames
- [`play.rs`](crates/cordless-encode/examples/play.rs): send the video and sound of a file
- [`speaker.rs`](crates/cordless-source/examples/speaker.rs): add a speaker to the system, or listen to
  the existing one
- [`screen.rs`](crates/cordless-source/examples/screen.rs): record a virtual screen, an existing
  screen or a window
- [`tv.rs`](crates/cordless/examples/tv.rs): use a receiver as an extra screen and speaker, or show a
  screen or a window on it
- [`pictures.rs`](crates/cordless/examples/pictures.rs): show pictures that the program makes

## Development

```sh
cargo fmt --check
cargo clippy --workspace --all-targets
cargo test --workspace
cargo test -p cordless-encode -- --ignored    # requires a hardware encoder
cargo test -p cordless-source -- --ignored    # requires PipeWire or the Windows driver
```

The application is a separate workspace, so that the libraries do not require Qt:

```sh
cd apps/desktop && cargo run --release
cd apps/desktop && cargo run --release --features fake    # with simulated receivers in the list
```

On Windows, `packaging/windows/build.ps1` builds the installer with the drivers. It requires
[Inno Setup](https://jrsoftware.org/isinfo.php) 6.7, and the path of Qt's `qmake.exe` in `QMAKE`. The
installer accepts `/VERYSILENT`, and its uninstaller also `/REMOVEDRIVERS`.

Without a receiver, `cargo fake-tv` starts a simulated one on this computer and prints its address,
which the examples accept instead of a name. It saves the received video and sound to
`target/fake-tv`, and prints how late pictures arrived. `cargo fake-tv 192.168.1.2` listens on that
address of this computer, for senders on others. It does not check everything that a real receiver
does.

The design is described in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## License

GPL-3.0-or-later. Third-party code is listed in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
