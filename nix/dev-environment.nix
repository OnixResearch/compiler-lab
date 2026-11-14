{ pkgs }:
let
  inherit (pkgs) lib;
  version = (lib.importTOML ../rust-toolchain.toml).toolchain.channel;
  target = pkgs.stdenv.hostPlatform.rust.rustcTarget;
  toolchain = pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
in
{
  inherit toolchain version;

  packages = [
    toolchain
    pkgs.rustup
    pkgs.cargo-llvm-cov
    pkgs.git
    pkgs.nixfmt
    pkgs.stdenv.cc
    pkgs.swift
    pkgs.kotlin
    pkgs.jdk
    pkgs.zig_0_14
    pkgs.go
    pkgs.ocaml
    pkgs.ocamlPackages.findlib
    pkgs.ocamlPackages.zarith
    pkgs.coq
    pkgs.coqPackages.stdlib
    pkgs.fstar
    pkgs.ghc
    pkgs.nodejs
    pkgs.python3
    pkgs.gcc
    pkgs.llvmPackages.clang
    (import ./bend.nix { inherit pkgs; })
    (import ./verilog.nix { inherit pkgs; }).iverilog
    (import ./verilog.nix { inherit pkgs; }).verilator
    (import ./verilog.nix { inherit pkgs; }).yosys
    (import ./verilog.nix { inherit pkgs; }).sv2v
    (import ./souffle.nix { inherit pkgs; }).souffle
    (import ./prolog.nix { inherit pkgs; }).swipl
    (import ./prolog.nix { inherit pkgs; }).scryer
    (import ./prolog.nix { inherit pkgs; }).trealla
    (import ./chicken.nix { inherit pkgs; }).chicken
  ]
  # <!-- ste-disable-next-line semicolon -->
  ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.tinycc ];

  shellHook = ''
    # Use Nix library paths, not host library paths.
    unset LIBRARY_PATH
    export CARGO_HOME="''${COMPILER_LAB_STATE:-$PWD/.devenv/state}/cargo"
    export RUSTUP_HOME="''${COMPILER_LAB_STATE:-$PWD/.devenv/state}/rustup"
    export RUSTUP_TOOLCHAIN=${lib.escapeShellArg version}
    export RUSTUP_AUTO_INSTALL=0
    export RUSTC_WRAPPER=""
    export RUSTC_WORKSPACE_WRAPPER=""
    # Go needs a build cache, and it locates that cache through HOME.
    # A Nix build sandbox sets HOME to the unwritable /homeless-shelter, so it needs a fallback too.
    if [ -z "''${HOME:-}" ] || [ "$HOME" = /homeless-shelter ]; then
      export HOME="''${COMPILER_LAB_STATE:-$PWD/.devenv/state}/home"
    fi
    export GOCACHE="''${GOCACHE:-''${COMPILER_LAB_STATE:-$PWD/.devenv/state}/go-build}"
    export GOPATH="''${GOPATH:-''${COMPILER_LAB_STATE:-$PWD/.devenv/state}/go}"
    mkdir -p "$HOME" "$GOCACHE" "$GOPATH"
    export CARGO_BUILD_RUSTC_WRAPPER=""
    export CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER=""
    export PATH="${pkgs.rustup}/bin:${toolchain}/bin:$PATH:$PWD/.tools/bin"
    mkdir -p "$CARGO_HOME" "$RUSTUP_HOME/toolchains"
    ln -sfn ${toolchain} "$RUSTUP_HOME/toolchains/${version}-${target}"
    if [ ! -f "$RUSTUP_HOME/settings.toml" ]; then
      printf 'version = "12"\n\n[overrides]\n' > "$RUSTUP_HOME/settings.toml"
    fi
  ''
  + lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
      export LD_LIBRARY_PATH="${pkgs.swiftPackages.Dispatch}/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    # <!-- ste-disable-next-line semicolon -->
  '';
}
