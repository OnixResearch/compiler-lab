{ pkgs, toolchain }:
let
  inherit (pkgs) lib;
  pins = builtins.fromJSON (builtins.readFile ../src/validation/relax/pins.json);
  target = pkgs.stdenv.hostPlatform.rust.rustcTarget;
  rustPlatform = pkgs.makeRustPlatform {
    cargo = toolchain;
    rustc = toolchain;
  };
  # The Relax library has no registry dependencies: every lock entry is a path package.
  source = pkgs.fetchFromGitHub {
    owner = "makepad";
    repo = "relax";
    rev = pins.source_revision;
    hash = pins.source_hash;
  };
  # The host lives beside the library, so its path dependency names the pinned tree.
  combined = pkgs.runCommand "compiler-lab-relax-host-source-${pins.source_revision}" { } ''
    cp -R ${source} "$out"
    chmod -R u+w "$out"
    cp -R ${./relax-host} "$out/compiler-lab-host"
  '';
  host =
    assert lib.assertMsg (
      pins.bootstrap_channel == (lib.importTOML ../rust-toolchain.toml).toolchain.channel
    ) "The Relax host pin must name the project toolchain channel.";
    assert lib.assertMsg (
      target == "x86_64-unknown-linux-gnu"
    ) "The Relax host is set up and checked on native x86_64 Linux only.";
    rustPlatform.buildRustPackage {
      pname = "compiler-lab-relax-host";
      version = pins.source_revision;
      src = combined;
      cargoRoot = "compiler-lab-host";
      buildAndTestSubdir = "compiler-lab-host";
      cargoLock.lockFile = ./relax-host/Cargo.lock;
      nativeBuildInputs = [ pkgs.python3 ];
      # Relax's HTTP client uses the system TLS library.
      buildInputs = [ pkgs.openssl ];
      doCheck = false;
      # The identity hashes the executable after strip and patchelf.
      postFixup = ''
        mkdir -p "$out/share/licenses/compiler-lab-relax"
        cp ${source}/LICENSE "$out/share/licenses/compiler-lab-relax/LICENSE"
        cp ${source}/libs/relax/compiler/std/CREDITS.md \
          "$out/share/licenses/compiler-lab-relax/std-CREDITS.md"
        python ${./relax-build.py} identity \
          --pins ${../src/validation/relax/pins.json} --source ${source} \
          --host-source ${./relax-host} --rustc ${toolchain}/bin/rustc \
          --target ${target} --out "$out"
      '';
      meta = {
        description = "Process host for the pinned Makepad Relax compiler and JIT";
        license = lib.licenses.mit;
        mainProgram = "compiler-lab-relax-host";
        platforms = [ "x86_64-linux" ];
      };
    };
in
{
  inherit host source;
}
