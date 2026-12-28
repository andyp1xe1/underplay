{
  description = "Cordless - show video and sound on AirPlay receivers";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs = { nixpkgs, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          # ffmpeg only makes test video.
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer ffmpeg ];
        };
      });
    };
}
