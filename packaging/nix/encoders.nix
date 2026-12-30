# The hardware encoders of gst-plugins-bad, without the dependencies of its other plugins.
{ stdenv, autoPatchelfHook, removeReferencesTo, gst_all_1, libva, libdrm, libgudev, glib }:

let
  inherit (gst_all_1) gstreamer gst-plugins-base gst-plugins-bad;
in
stdenv.mkDerivation {
  pname = "underplay-encoders";
  inherit (gst-plugins-bad) version;

  dontUnpack = true;
  nativeBuildInputs = [ autoPatchelfHook removeReferencesTo ];
  buildInputs = [ gstreamer gst-plugins-base libva libdrm libgudev glib stdenv.cc.cc.lib ];

  installPhase = ''
    mkdir -p $out/lib/gstreamer-1.0
    cp ${gst-plugins-bad}/lib/gstreamer-1.0/libgst{va,nvcodec,videoparsersbad}.so $out/lib/gstreamer-1.0
    cp ${gst-plugins-bad}/lib/libgst{codecs,codecparsers,cuda,va}-1.0.so.0 $out/lib
    chmod -R u+w $out
    find $out -name '*.so*' -exec patchelf --remove-rpath {} + \
      -exec remove-references-to -t ${gst-plugins-bad} {} +
  '';

  disallowedReferences = [ gst-plugins-bad ];
  inherit (gst-plugins-bad) meta;
}
