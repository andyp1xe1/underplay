# Cordless

Shows a computer on a TV over Wi-Fi, from Linux and Windows. It works with receivers that support
AirPlay: Apple TV, many smart TVs, and Macs.

- **An application**: use the TV as a second screen, or show your screen or one window on it, with
  sound.
- **Rust libraries**: add the same to your own program, or send it pictures that the program draws.

Video is encoded by the graphics chip, and there is no software fallback. The API is not stable yet.

## Install the application

### NixOS

Add this repository to the inputs of your flake as `cordless`, then:

```nix
nixpkgs.overlays = [ cordless.overlays.default ];
environment.systemPackages = [ pkgs.cordless ];
```

Without flakes, use `pkgs.callPackage /path/to/cordless/packaging/nix/package.nix { }`.

### Windows

Requires Windows 10 version 2004 or later. Build the installer with
[Inno Setup](https://jrsoftware.org/isinfo.php) 6.7 and Qt, and run it:

```powershell
$env:QMAKE = "C:\Qt\6.8.0\msvc2022_64\bin\qmake.exe"
packaging\windows\build.ps1
```

It also installs the two drivers that add a screen and a speaker to Windows.

### Other Linux distributions

Requires Rust 1.92, Qt 6.8, PipeWire, GStreamer 1.24 with `gst-plugins-bad`, and a graphics chip
that encodes H.264 with VA-API or NVENC. A second screen also requires a desktop that supports virtual
screens, such as GNOME.

```sh
cd apps/desktop && cargo run --release
```

## Use the libraries

```rust
let receiver = find("Living Room", Duration::from_secs(10), &CancellationToken::new())?;
let (tv, steps) = show(&receiver, Source::Virtual, Options::default())?;
for step in steps {
    // Asks for a code, reports what is shown, and why it ended.
}
```

The documentation of [`cordless`](crates/cordless/src/lib.rs) has the complete example. To try it
with your TV:

```sh
cargo run --release -p cordless-send --example list
cargo run --release -p cordless --example tv -- "Living Room"
```

Each part is also a library of its own, for example to send video that your program already encodes.
[Architecture](docs/ARCHITECTURE.md) describes the parts, how they work together, and how to work on
them.

## License

GPL-3.0-or-later. [Third-party notices](THIRD_PARTY_NOTICES.md) lists the code of other projects.
