# Third-party notices

Underplay is licensed under GPL-3.0-or-later ([`LICENSE`](LICENSE)) and contains code from the
following projects.

## tvpipe

- Source: <https://github.com/mitsuhiko/tvpipe>, commit
  `22111c0007e4241d7426b7c9e0e54f9859df8c0f` (2026-11-26)
- License: Apache-2.0, [`LICENSES/Apache-2.0-tvpipe.txt`](LICENSES/Apache-2.0-tvpipe.txt)
- Adapted in `airplay/`, `engine/`, `fake/`, `testing/`, `wire/` and `system/crypto/srp.rs` in
  `crates/underplay-send/src/`
- Test data in `crates/underplay-send/tests/`
- tvpipe credits pyatv (MIT) for AirPlay pairing and feature flags

## tvpipe-fairplay

- Source: tvpipe, as above. Rust port of the FairPlay SAP code in doubletake
- License: LGPL-3.0-or-later, [`LICENSES/LGPL-3.0.txt`](LICENSES/LGPL-3.0.txt)
- Adapted in `crates/underplay-send/src/airplay/fairplay/`, which keeps this license

## doubletake

- Source: <https://github.com/omarroth/doubletake>
- License: LGPL-3.0-or-later, as above
- Encoder settings adapted in `crates/underplay-encode/src/gstreamer.rs`

## RustPlay

- Source: <https://github.com/alvarilloo/rustplay>, commit `fc01f62` (2026-11-21)
- License: GPL-3.0-or-later
- Encoder selection and setup adapted in `crates/underplay-encode/src/windows/`
- Sound capture adapted in `crates/underplay-source/src/windows/existing_speaker.rs`

## Luch

- Source: <https://github.com/Luch-stream/luch-win>, commit `938a501` (2026-12-27)
- License: GPL-3.0-or-later
- Encoder events, driver workarounds and colour conversion adapted in
  `crates/underplay-encode/src/windows/`

## Synchronous Audio Router

- Source: <https://github.com/eiz/SynchronousAudioRouter>, version 0.14.0
- License: MIT for the driver, GPL-3.0-or-later or GPL-2.0-or-later for its programs
- `crates/underplay-source/src/windows/speaker.rs` and `ring.rs` implement the documented interface
  of the driver

## SudoVDA

- Source: <https://github.com/SudoMaker/SudoVDA>, commit `a4b09fa`
- License: MIT or CC0-1.0. The driver is based on Microsoft's IndirectDisplay sample, MS-PL
- `crates/underplay-source/src/windows/virtual_screen.rs` implements the interface of the driver
- `packaging/windows/sudovda/` contains the driver, version 1.10.9.289, unchanged from the installer of
  [Apollo](https://github.com/ClassicOldSong/Apollo) 0.4.6, and the certificate of its author
- License text: [`packaging/windows/licenses/sudovda.txt`](packaging/windows/licenses/sudovda.txt)

## Windows installer

The installer also contains the software below. It installs all license texts in the folder `licenses`
of the application. `packaging/windows/licenses.ps1` collects them during the build.

| Software | License | Text |
|---|---|---|
| Synchronous Audio Router 0.14.0, unchanged installer | As above | `synchronous-audio-router.txt`, `LICENSE.txt` |
| [nefcon](https://github.com/nefarius/nefcon) 1.12.0 | MIT | `nefcon.txt` |
| [Qt](https://www.qt.io) 6 | LGPL-3.0 | `LGPL-3.0.txt`, and `qt.txt` for the libraries it contains |
| Rust libraries | MIT, Apache-2.0, BSD-3-Clause, ISC, Zlib | `rust-libraries.txt` |
| Rust standard library | MIT or Apache-2.0 | `rust-standard-library.html` |
| Microsoft Visual C++ runtime | Terms of Visual Studio | |
