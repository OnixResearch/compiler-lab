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
    pkgs.tlaplus
  ];

  shellHook = ''
    # Use Nix library paths, not host library paths.
    unset LIBRARY_PATH
    export CARGO_HOME="''${COMPILER_LAB_STATE:-$PWD/.devenv/state}/cargo"
    export RUSTUP_HOME="''${COMPILER_LAB_STATE:-$PWD/.devenv/state}/rustup"
    export RUSTUP_TOOLCHAIN=${lib.escapeShellArg version}
    export RUSTUP_AUTO_INSTALL=0
    export RUSTC_WRAPPER=""
    export RUSTC_WORKSPACE_WRAPPER=""
    export CARGO_BUILD_RUSTC_WRAPPER=""
    export CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER=""
    export COMPILER_LAB_TLA_JAVA="${pkgs.jre8}/bin/java"
    export COMPILER_LAB_TLA2TOOLS="${pkgs.tlaplus}/share/java/tla2tools.jar"
    export PATH="${pkgs.rustup}/bin:${toolchain}/bin:$PATH:$PWD/.tools/bin"
    mkdir -p "$CARGO_HOME" "$RUSTUP_HOME/toolchains"
    ln -sfn ${toolchain} "$RUSTUP_HOME/toolchains/${version}-${target}"
    if [ ! -f "$RUSTUP_HOME/settings.toml" ]; then
      printf 'version = "12"\n\n[overrides]\n' > "$RUSTUP_HOME/settings.toml"
    fi
  '';
}
