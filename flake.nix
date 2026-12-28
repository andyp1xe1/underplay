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
          nativeBuildInputs = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer pkg-config ];
          # -bad has the VA-API and NVIDIA encoders.
          buildInputs = with pkgs.gst_all_1; [ gstreamer gst-plugins-base gst-plugins-bad ];
          # ffmpeg only makes and checks test video.
          packages = [ pkgs.ffmpeg pkgs.gst_all_1.gstreamer.bin ];
        };
      });
    };
}
