# Underplay

Underplay sends the screen and sound of a Linux or Windows computer to AirPlay receivers, such as Apple
TV, smart TVs with AirPlay, and Macs. This repository contains a desktop application and the Rust
libraries it is built with.

The application can add the receiver as a second screen, mirror a screen, or show one window. The
libraries do the same for other programs, and can also send frames that a program renders itself.

> [!WARNING]
> The library API is unstable.

## Install the application

### Requirements

- a GPU that encodes H.264. On Linux, GStreamer uses it with VA-API or NVENC
- Windows 10 version 2004 or later on x64, or Linux with PipeWire, GStreamer 1.24 or later with
  `gst-plugins-bad`, and a desktop portal with ScreenCast
- for a second screen on Linux, a desktop that supports virtual screens, for example GNOME

### NixOS

Add this repository to your flake inputs as `underplay`, then add the package to your configuration.

```nix
nixpkgs.overlays = [ underplay.overlays.default ];
environment.systemPackages = [ pkgs.underplay ];
```

Without flakes, use `pkgs.callPackage /path/to/underplay/packaging/nix/package.nix { }`.

### Windows

The installer includes the drivers for virtual screens and speakers. Building it requires Rust, Visual
Studio with C++, Qt 6.8 or later with Qt SVG, and [Inno Setup](https://jrsoftware.org/isinfo.php) 6.7.

```powershell
$env:QMAKE = "C:\Qt\6.8.0\msvc2022_64\bin\qmake.exe"
packaging\windows\build.ps1
```

### Other Linux distributions

Build the application from source. This also requires:

- Rust 1.92 and Qt 6.8 or later
- the headers of PipeWire and GStreamer, and libclang

```sh
cd apps/desktop && cargo run --release
```

## Use the libraries

Most programs need only the [`underplay`](crates/underplay) crate.

```rust
let receiver = find("Living Room", Duration::from_secs(10), &CancellationToken::new())?;
let storage = Arc::new(Directory::for_app("my-app").ok_or("no configuration directory")?);
let options = Options { storage, ..Options::default() }; // keeps the pairing
let (tv, steps) = show(&receiver, Source::Virtual, options)?;
for step in steps {
    // Step::Code asks for a PIN or password. Step::Ended contains the reason, etc.
}
```

The [crate documentation](crates/underplay/src/lib.rs) has a complete example. These commands list the
receivers in your network and show a virtual screen on one of them.

```sh
cargo run --release -p underplay-send --example list
cargo run --release -p underplay --example tv -- "Living Room"
```

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) describes the other crates and how to develop Underplay.

## License

GPL-3.0-or-later. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for third-party code.
