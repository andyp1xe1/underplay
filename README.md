# Cordless

Rust libraries for sending video and audio to AirPlay receivers (Apple TV, AirPlay TVs, Macs)
from Linux and Windows.

| Crate | Description | Linux | Windows |
|---|---|---|---|
| [`cordless-send`](crates/cordless-send) | Discovery, pairing, H.264 and PCM streaming | yes | yes |
| [`cordless-encode`](crates/cordless-encode) | Hardware H.264 encoding | yes | yes |
| [`cordless-sound`](crates/cordless-sound) | PCM conversion to 44.1 kHz stereo | yes | yes |
| [`cordless-storage`](crates/cordless-storage) | Storage of saved data: directory, memory or custom | yes | yes |
| `cordless-source` | Extra screens and speakers, screen and sound capture | planned | planned |
| `cordless-play` | URL playback on the receiver | planned | planned |

The API is unstable.

## Requirements

- Rust 1.85
- `cordless-encode` on Linux: GStreamer with the plugins from `gst-plugins-bad`, and a GPU with
  VA-API or NVENC H.264 encoding
- `cordless-encode` on Windows: Windows 10 1709 or later, and a GPU driver with an H.264 encoder

`nix develop` provides everything except the GPU driver.

## Examples

```sh
# List receivers
cargo run --release -p cordless-send --example cast

# Encode and send a test pattern
cargo run --release -p cordless-encode --example slides -- "Living Room"

# Play a video file (requires ffmpeg)
cargo run --release -p cordless-encode --example play -- video.mkv "Living Room"
```

- [`cast.rs`](crates/cordless-send/examples/cast.rs): send H.264 from another encoder
- [`slides.rs`](crates/cordless-encode/examples/slides.rs): send raw frames
- [`play.rs`](crates/cordless-encode/examples/play.rs): send the video and sound of a file

## Development

```sh
cargo fmt --check
cargo clippy --workspace --all-targets
cargo test --workspace
cargo test -p cordless-encode -- --ignored    # requires a hardware encoder
```

The design is described in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## License

GPL-3.0-or-later. Third-party code is listed in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
