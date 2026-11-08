{ pkgs }:
let
  pins = builtins.fromJSON (builtins.readFile ../src/validation/terrane/pins.json);
  archive = pkgs.fetchurl {
    url = pins.source_url;
    sha256 = pins.source_sha256;
  };
  # Authenticate the archive before Nix imports the upstream package.
  source =
    pkgs.runCommand "terrane-source-${pins.source_revision}"
      {
        nativeBuildInputs = [
          pkgs.gnutar
          pkgs.gzip
        ];
      }
      ''
        mkdir "$out"
        tar -xzf ${archive} --strip-components=1 -C "$out"
      '';
  rust = pkgs.symlinkJoin {
    name = "terrane-runtime-${pins.runtime_channel}";
    paths = [
      pkgs.rust-bin.nightly.${pkgs.lib.removePrefix "nightly-" pins.runtime_channel}.minimal
      pkgs.stdenv.cc
    ]
    ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
      pkgs.clang
      pkgs.mold
    ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    postBuild = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
      wrapProgram "$out/bin/cargo" --prefix LIBRARY_PATH : "${pkgs.libiconv}/lib"
      wrapProgram "$out/bin/rustc" --prefix LIBRARY_PATH : "${pkgs.libiconv}/lib"
    '';
  };
  # Fetch the package expression on its own, so evaluation needs no built source tree.
  verusNix = pkgs.fetchurl {
    url = pins.verus_nix_url;
    sha256 = pins.verus_nix_sha256;
  };
  verus = pkgs.callPackage verusNix {
    rustToolchain = pkgs.rust-bin.stable."1.99.1".default;
  };
in
{
  inherit rust source verus;
}
