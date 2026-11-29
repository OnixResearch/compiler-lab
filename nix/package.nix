{
  git,
  lib,
  makeRustPlatform,
  pkgs,
  runtimeShell,
  toolchain,
}:
let
  manifest = lib.importTOML ../Cargo.toml;
  verilog = import ./verilog.nix { inherit pkgs; };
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
      ../examples
      # Several library tests read these retained fixtures.
      ../validation/ast_grep_hdl
      ../validation/corpus
      ../validation/corpus_structural
      ../validation/lean_repl
      ../validation/lean_session
      ../validation/repair_semantics
      ../validation/semanteq_433
      ../validation/source_fuzz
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
  nativeBuildInputs = [
    git
    pkgs.ast-grep
    verilog.iverilog
    pkgs.lldb
    pkgs.python3
    verilog.verilator
    verilog.yosys
  ];
  preBuild = ''
    export HOME="$TMPDIR/home"
    export RUSTUP_HOME="$TMPDIR/rustup"
    mkdir -p "$HOME" "$RUSTUP_HOME"
  '';
  # The library tests read retained fixtures and run external checkers.
  checkPhase = ''
    export HOME="$TMPDIR/home"
    export RUSTUP_HOME="$TMPDIR/rustup"
    export SHELL=${runtimeShell}
    mkdir -p "$HOME" "$RUSTUP_HOME" .tools/bin
    ln -s ${pkgs.ast-grep}/bin/ast-grep .tools/bin/ast-grep
    ln -s ${pkgs.rustup}/bin/rustup .tools/bin/rustup
    export PATH="$PWD/.tools/bin:$PATH"
    mkdir -p "$RUSTUP_HOME/toolchains"
    ln -s ${toolchain} "$RUSTUP_HOME/toolchains/1.99.0-aarch64-apple-darwin"
    ln -s ${toolchain} "$RUSTUP_HOME/toolchains/1.99.0"
    cargo test --locked --offline --lib
  '';

  postPatch = ''
    substituteInPlace src/process.rs \
      --replace-fail 'Command::new("/bin/sh")' 'Command::new("${runtimeShell}")'
    find src -name '*.rs' -exec sed -i 's|#!/bin/sh|#!${runtimeShell}|g' {} +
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
