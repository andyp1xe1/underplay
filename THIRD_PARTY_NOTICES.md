# Third-party notices

Cordless is GPL-3.0-or-later ([`LICENSE`](LICENSE)). It contains code from these projects.

## tvpipe

- <https://github.com/mitsuhiko/tvpipe>, commit `22111c0007e4241d7426b7c9e0e54f9859df8c0f` (2026-11-26)
- Apache-2.0: [`LICENSES/Apache-2.0-tvpipe.txt`](LICENSES/Apache-2.0-tvpipe.txt)
- In `crates/cordless-send/src/tvpipe/`, with test data in `crates/cordless-send/tests/`.
  What was taken and changed: [`README.md`](crates/cordless-send/src/tvpipe/README.md) there.
- tvpipe credits pyatv (MIT) for AirPlay pairing and feature flags.

## tvpipe-fairplay, from doubletake

- In `vendor/tvpipe-fairplay/`. A Rust port, made for tvpipe, of the FairPlay SAP code in
  <https://github.com/omarroth/doubletake>. Only its `Cargo.toml` was changed.
- LGPL-3.0-or-later, with one file under Apache-2.0. The license texts are in that folder.

## doubletake

- <https://github.com/omarroth/doubletake>, LGPL-3.0-or-later (the text is in `vendor/tvpipe-fairplay/`)
- `crates/cordless-encode/src/gstreamer.rs` follows its hardware encoder settings.
