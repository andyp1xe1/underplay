{
  description = "AirPlay sender libraries and application";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs = { nixpkgs, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      overlays.default = final: _: { underplay = final.callPackage ./packaging/nix/package.nix { }; };
      packages = forAllSystems (pkgs: { default = pkgs.callPackage ./packaging/nix/package.nix { }; });

      devShells = forAllSystems (pkgs: {
        default = let qt = pkgs.qt6.env "qt" (with pkgs.qt6; [ qtdeclarative qtsvg qtwayland ]); in pkgs.mkShell {
          # Debug builds of the C++ code warn about it.
          hardeningDisable = [ "fortify" ];
          nativeBuildInputs = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer pkg-config rustPlatform.bindgenHook ];
          buildInputs = with pkgs.gst_all_1; [ gstreamer gst-plugins-base gst-plugins-bad pkgs.pipewire pkgs.libGL qt ];
          packages = [ pkgs.ffmpeg pkgs.gst_all_1.gstreamer.bin ];
        };
      });
    };
}
