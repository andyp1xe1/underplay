# Cordless

Shows video and sound on AirPlay receivers: Apple TVs, TVs with AirPlay and Macs.
For Linux and Windows. The design is in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

| Package | Job | Status |
|---|---|---|
| [`cordless-send`](crates/cordless-send) | Finds receivers, connects, sends H.264 and sound | Works, early |
| [`cordless-encode`](crates/cordless-encode) | Turns pictures into H.264 on the graphics chip | Linux works, early; Windows not started |
| `cordless-capture` | Captures screens, windows and sound | Not started |
| `cordless-play` | Lets the TV play a video file itself | Not started |

## Try it

```sh
nix develop
cargo test
cargo test -p cordless-encode -- --ignored      # encodes on this computer's graphics chip
cargo run --release --example cast              # lists receivers on the network
cargo run --release -p cordless-encode --example slides -- "Living Room"
```

[`examples/cast.rs`](crates/cordless-send/examples/cast.rs) shows how to send
H.264 made elsewhere, and [`examples/slides.rs`](crates/cordless-encode/examples/slides.rs) how to
send plain pictures.

## License

GPL-3.0-or-later. Much of the hard part was worked out by others: see
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
