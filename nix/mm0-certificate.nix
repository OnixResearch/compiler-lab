# Build the pinned parser-enabled mm0-c checker and its negative NO_PARSER control.
# The checker command records only the pinned flags, because Nix hardening is disabled.
# The untrusted mm0-rs producer is a separate output for fixtures and cost measurements.
# GNU time from the same nixpkgs measures each checker run.
{
  system ? builtins.currentSystem,
  nixpkgsSource ? null,
}:
let
  pins = builtins.fromJSON (builtins.readFile ../src/validation/mm0_certificate/pins.json);
  pkgs =
    import
      (
        if nixpkgsSource != null then
          nixpkgsSource
        else
          builtins.fetchTarball {
            url = "https://github.com/NixOS/nixpkgs/archive/${pins.nixpkgs.revision}.tar.gz";
            sha256 = pins.nixpkgs.nar_hash;
          }
      )
      {
        inherit system;
      };
  source = pkgs.fetchFromGitHub {
    owner = "digama0";
    repo = "mm0";
    rev = pins.mm0.revision;
    hash = pins.mm0.source_nar_hash;
  };
  checkerFlags = pkgs.lib.escapeShellArgs pins.checker.flags;
  negativeFlags = pkgs.lib.escapeShellArgs (
    pins.negative_checker.flags ++ map (name: "-D" + name) pins.negative_checker.defines
  );
  # This derivation reads no recorded binary digest, so a digest update cannot rebuild it.
  checker = pkgs.stdenv.mkDerivation {
    pname = "mm0-c";
    version = builtins.substring 0 12 pins.mm0.revision;
    src = source;
    hardeningDisable = [ "all" ];
    NIX_NO_SELF_RPATH = true;
    dontConfigure = true;
    # The installed executables are the exact compiler outputs.
    dontStrip = true;
    dontPatchELF = true;
    buildPhase = ''
      runHook preBuild
      cd mm0-c
      # NIX_DEBUG makes the compiler wrapper print each final command line.
      NIX_DEBUG=1 $CC ${checkerFlags} main.c -o mm0-c 2> build-checker.log
      NIX_DEBUG=1 $CC ${negativeFlags} main.c -o mm0-c-no-parser 2> build-negative.log
      cd ..
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p "$out/bin" "$out/libexec" "$out/share/compiler-lab"
      install -m 0555 mm0-c/mm0-c "$out/bin/mm0-c"
      install -m 0555 mm0-c/mm0-c-no-parser "$out/libexec/mm0-c-no-parser"
      install -m 0444 mm0-c/build-checker.log mm0-c/build-negative.log "$out/share/compiler-lab/"
      $CC --version | head -n 1 > "$out/share/compiler-lab/compiler-version.txt"
      command -v "$CC" > "$out/share/compiler-lab/compiler-path.txt"
      runHook postInstall
    '';
  };
  # Admission never runs this producer. Only fixture generation and cost measurement use it.
  producer = pkgs.rustPlatform.buildRustPackage {
    pname = "mm0-rs";
    version = builtins.substring 0 12 pins.mm0.revision;
    src = source;
    sourceRoot = "${source.name}/mm0-rs";
    cargoHash = pins.producer.cargo_vendor_hash;
    buildNoDefaultFeatures = true;
    doCheck = false;
  };
in
pkgs.runCommand "compiler-lab-mm0-certificate-tools"
  {
    passthru = {
      inherit checker producer source;
    };
  }
  ''
    mkdir -p "$out/bin" "$out/libexec" "$out/share/compiler-lab" "$out/share/mm0/examples"
    cp ${checker}/bin/mm0-c "$out/bin/mm0-c"
    cp ${checker}/libexec/mm0-c-no-parser "$out/libexec/mm0-c-no-parser"
    cp ${pkgs.time}/bin/time "$out/libexec/time"
    cp ${checker}/share/compiler-lab/* "$out/share/compiler-lab/"
    cp ${source}/examples/peano.mm0 ${source}/examples/peano_hex.mm0 "$out/share/mm0/examples/"
    cp ${source}/mm0-c/mmb.md "$out/share/mm0/mmb.md"
    cp ${../src/validation/mm0_certificate/pins.json} "$out/share/compiler-lab/pins.json"
    echo ${checker} > "$out/share/compiler-lab/checker-derivation-output.txt"
    echo ${source} > "$out/share/compiler-lab/source.txt"
  ''
