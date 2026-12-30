# Third-party notices

Cordless is licensed under GPL-3.0-or-later ([`LICENSE`](LICENSE)) and contains code from the
following projects.

## tvpipe

- Source: <https://github.com/mitsuhiko/tvpipe>, commit
  `22111c0007e4241d7426b7c9e0e54f9859df8c0f` (2026-11-26)
- License: Apache-2.0, [`LICENSES/Apache-2.0-tvpipe.txt`](LICENSES/Apache-2.0-tvpipe.txt)
- Adapted in `airplay/`, `engine/`, `fake/`, `testing/`, `wire/` and `system/crypto/srp.rs` in
  `crates/cordless-send/src/`
- Test data in `crates/cordless-send/tests/`
- tvpipe credits pyatv (MIT) for AirPlay pairing and feature flags

## tvpipe-fairplay

- Source: tvpipe, as above. Rust port of the FairPlay SAP code in doubletake
- License: LGPL-3.0-or-later, one file Apache-2.0. License texts are in the directory
- Copied to `vendor/tvpipe-fairplay/`. Only `Cargo.toml` was changed

## doubletake

- Source: <https://github.com/omarroth/doubletake>
- License: LGPL-3.0-or-later, text in `vendor/tvpipe-fairplay/`
- Encoder settings adapted in `crates/cordless-encode/src/gstreamer.rs`

## RustPlay

- Source: <https://github.com/alvarilloo/rustplay>, commit `fc01f62` (2026-11-21)
- License: GPL-3.0-or-later
- Encoder selection and setup adapted in `crates/cordless-encode/src/windows/`
- Sound capture adapted in `crates/cordless-source/src/windows/existing_speaker.rs`

## Luch

- Source: <https://github.com/Luch-stream/luch-win>, commit `938a501` (2026-12-27)
- License: GPL-3.0
- Encoder events, driver workarounds and colour conversion adapted in
  `crates/cordless-encode/src/windows/`

## Synchronous Audio Router

- Source: <https://github.com/eiz/SynchronousAudioRouter>, version 0.14.0
- License: MIT (driver and its documentation)
- `crates/cordless-source/src/windows/speaker.rs` and `ring.rs` implement the documented interface
  of the driver. The Windows installer contains the released installer of the driver

## SudoVDA

- Source: <https://github.com/SudoMaker/SudoVDA>, commit `a4b09fa`
- License: MIT or CC0-1.0
- `crates/cordless-source/src/windows/virtual_screen.rs` implements the interface of the driver
- `packaging/windows/sudovda/` contains the driver, version 1.10.9.289, unchanged from the installer of
  [Apollo](https://github.com/ClassicOldSong/Apollo) 0.4.6. It is signed with a certificate of its
  author, `sudovda.cer`

## Only in the Windows installer

- [nefcon](https://github.com/nefarius/nefcon) 1.12.0, MIT
- [Qt](https://www.qt.io) 6, LGPL-3.0 or GPL-3.0
- Microsoft Visual C++ runtime, under the terms of Visual Studio
