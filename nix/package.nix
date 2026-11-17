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
      ../LICENSE-MIT
      ../LICENSE-APACHE
      ../rust-toolchain.toml
      ../src
      ../tests
      # These files enter the binary through include_str!, so the source needs them.
      ../nix/setup-riscv-proof.py
      ../nix/riscv-proof-current
      ../nix/wasm-proof.nix
      ../nix/mm0-certificate.nix
    ];
  };
  cargoLock = {
    # <!-- ste-disable-next-line semicolon -->
    lockFile = ../Cargo.lock;
    # <!-- ste-disable-next-line semicolon -->
    outputHashes."spacewasm-0.0.0" = "sha256-BSa7C0BKCuoDDKnMm4W247YEYGV0oh1rTyZkRcVS8BI=";
    # <!-- ste-disable-next-line semicolon -->
  };
  nativeBuildInputs = [ git ];
  # A binary test needs compilers that the build sandbox does not carry, such as java and node.
  # The library tests need no external tool, so the package still runs those.
  checkPhase = ''
    cargo test --locked --offline --lib
  '';

  postPatch = ''
    substituteInPlace src/process.rs \
      --replace-fail 'Command::new("/bin/sh")' 'Command::new("${runtimeShell}")'
  '';

  postInstall = ''
    install -d "$out/share/licenses/${manifest.package.name}"
    install -m 644 LICENSE-MIT LICENSE-APACHE "$out/share/licenses/${manifest.package.name}/"
    # <!-- ste-disable-next-line semicolon -->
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
