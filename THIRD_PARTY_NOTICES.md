# Third-party notices

Cordless is licensed under GPL-3.0-or-later ([`LICENSE`](LICENSE)) and contains code from the
following projects.

## tvpipe

- Source: <https://github.com/mitsuhiko/tvpipe>, commit
  `22111c0007e4241d7426b7c9e0e54f9859df8c0f` (2026-11-26)
- License: Apache-2.0, [`LICENSES/Apache-2.0-tvpipe.txt`](LICENSES/Apache-2.0-tvpipe.txt)
- Copied to `crates/cordless-send/src/tvpipe/`, with test data in `crates/cordless-send/tests/`.
  Changes: [`README.md`](crates/cordless-send/src/tvpipe/README.md)
- Adapted in `crates/cordless-send/src/airplay/`, `crates/cordless-send/src/wire/` and
  `crates/cordless-send/src/system/crypto/srp.rs`
- tvpipe credits pyatv (MIT) for AirPlay pairing and feature flags

## tvpipe-fairplay

- Source: tvpipe, as above. Rust port of the FairPlay SAP code in doubletake
- License: LGPL-3.0-or-later, one file Apache-2.0. License texts are in the directory
- Copied to `vendor/tvpipe-fairplay/`. Only `Cargo.toml` was changed

## doubletake

- Source: <https://github.com/omarroth/doubletake>
- License: LGPL-3.0-or-later, text in `vendor/tvpipe-fairplay/`
- Encoder settings adapted in `crates/cordless-encode/src/gstreamer.rs`
