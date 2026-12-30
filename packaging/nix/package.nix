{ lib, rustPlatform, callPackage, pkg-config, qt6, gst_all_1, pipewire, libGL }:

let
  manifest = lib.importTOML ../../apps/desktop/Cargo.toml;
  # cxx-qt expects all modules of Qt in one prefix. The hook of qtbase sets QMAKE to its own.
  qt = qt6.env "qt" (with qt6; [ qtdeclarative qtsvg qtwayland ]);
  encoders = callPackage ./encoders.nix { };
  plugins = lib.makeSearchPath "lib/gstreamer-1.0" [ gst_all_1.gstreamer.out gst_all_1.gst-plugins-base encoders ];
in
rustPlatform.buildRustPackage {
  pname = "underplay";
  inherit (manifest.package) version;

  src = lib.fileset.toSource {
    root = ../../.;
    fileset = lib.fileset.unions [
      ../../Cargo.toml
      ../../LICENSE
      ../../LICENSES
      ../../THIRD_PARTY_NOTICES.md
      ../../crates
      ../../tools
      ../../apps/desktop/Cargo.toml
      ../../apps/desktop/Cargo.lock
      ../../apps/desktop/build.rs
      ../../apps/desktop/update.pub
      ../../apps/desktop/icon
      ../linux
      ../../apps/desktop/qml
      ../../apps/desktop/src
    ];
  };
  cargoRoot = "apps/desktop";
  buildAndTestSubdir = "apps/desktop";
  cargoLock.lockFile = ../../apps/desktop/Cargo.lock;

  nativeBuildInputs = [ pkg-config rustPlatform.bindgenHook qt6.wrapQtAppsHook ];
  buildInputs = [ pipewire libGL qt6.qtbase qt6.qtdeclarative qt6.qtsvg qt6.qtwayland ]
    ++ (with gst_all_1; [ gstreamer gst-plugins-base ]);

  preBuild = ''
    export QMAKE=${qt}/bin/qmake
  '';
  postInstall = ''
    install -Dm644 packaging/linux/underplay.desktop -t $out/share/applications
    install -Dm644 apps/desktop/icon/underplay.svg -t $out/share/icons/hicolor/scalable/apps
    install -Dm644 LICENSE THIRD_PARTY_NOTICES.md LICENSES/* -t $out/share/licenses/underplay
  '';
  preFixup = ''
    qtWrapperArgs+=(--prefix GST_PLUGIN_SYSTEM_PATH_1_0 : ${plugins})
  '';

  postFixup = ''
    program=$out/bin/.underplay-wrapped
    libraries=${lib.makeLibraryPath [ qt6.qtbase qt6.qtdeclarative ]}
    patchelf --set-rpath "$(patchelf --print-rpath $program | sed "s|${qt}/lib|$libraries|")" $program
  '';
  disallowedReferences = [ qt ];

  meta = {
    description = manifest.package.description;
    license = lib.licenses.gpl3Plus;
    mainProgram = "underplay";
    platforms = [ "x86_64-linux" "aarch64-linux" ];
  };
}
