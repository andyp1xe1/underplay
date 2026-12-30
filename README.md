# Underplay

Underplay sends the screen and sound of a Linux or Windows computer to AirPlay receivers, such as Apple
TV, smart TVs with AirPlay, and Macs. This repository contains a desktop application and the Rust
libraries it is built with.

The application can add the receiver as a second screen, mirror a screen, or show one window. The
libraries do the same for other programs, and can also send frames that a program renders itself.

H.264 encoding requires a GPU with a hardware encoder. The library API is unstable.

## Install the application

### NixOS

Add this repository to your flake inputs as `underplay`, then add the package to your configuration.

```nix
nixpkgs.overlays = [ underplay.overlays.default ];
environment.systemPackages = [ pkgs.underplay ];
```

Without flakes, use `pkgs.callPackage /path/to/underplay/packaging/nix/package.nix { }`.

### Windows

The installer requires Windows 10 version 2004 or later on x64. It includes the drivers for virtual
screens and speakers. Building it requires Rust, Visual Studio with C++, Qt 6.8 or later with Qt SVG,
and [Inno Setup](https://jrsoftware.org/isinfo.php) 6.7.

```powershell
$env:QMAKE = "C:\Qt\6.8.0\msvc2022_64\bin\qmake.exe"
packaging\windows\build.ps1
```

The application looks for a new version when it starts and when you open its settings. It installs one only
when you click Update.

### Other Linux distributions

Build the application from source. It requires:

- Rust 1.92 and Qt 6.8 or later
- PipeWire, including its headers, and libclang
- GStreamer 1.24 or later with `gst-plugins-bad`, and a GPU with VA-API or NVENC
- a desktop portal with ScreenCast. Only some desktops support virtual screens, for example GNOME

```sh
cd apps/desktop && cargo run --release
```

## Use the libraries

Most programs need only the [`underplay`](crates/underplay) crate.

```rust
let receiver = find("Living Room", Duration::from_secs(10), &CancellationToken::new())?;
let (tv, steps) = show(&receiver, Source::Virtual, Options::default())?;
for step in steps {
    // Step::Code asks for a PIN or password. Step::Ended contains the reason.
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
