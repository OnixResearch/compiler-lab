{
  git,
  lib,
  makeRustPlatform,
  runtimeShell,
  toolchain,
}:
let
  manifest = lib.importTOML ../Cargo.toml;
  rustPlatform = makeRustPlatform {
    cargo = toolchain;
    rustc = toolchain;
  };
in
rustPlatform.buildRustPackage {
  pname = manifest.package.name;
  version = manifest.package.version;
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../rust-toolchain.toml
      ../src
      ../tests
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = [ git ];
  doCheck = true;

  postPatch = ''
    substituteInPlace src/process.rs src/validation/tla/scenarios.rs \
      --replace-fail 'Command::new("/bin/sh")' 'Command::new("${runtimeShell}")'
  '';

  meta = {
    inherit (manifest.package) description;
    mainProgram = "compiler-lab";
    license = [
      lib.licenses.mit
      lib.licenses.asl20
    ];
    platforms = [
      "aarch64-darwin"
      "x86_64-darwin"
      "aarch64-linux"
      "x86_64-linux"
    ];
  };
}
