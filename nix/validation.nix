{ pkgs }:
let
  channel = "nightly-2026-10-19";
  target = pkgs.stdenv.hostPlatform.rust.rustcTarget;
  toolchain = pkgs.rust-bin.nightly."2026-10-19".minimal.override {
    extensions = [
      "rust-src"
      "miri"
      "rustc-codegen-cranelift-preview"
    ];
    targets = [ "wasm32-unknown-unknown" ];
  };
in
{
  inherit toolchain channel;
  packages = [
    toolchain
    pkgs.python3
    pkgs.cargo-bisect-rustc
  ];
  setup = ''
    mkdir -p "$RUSTUP_HOME/toolchains"
    ln -sfn ${toolchain} "$RUSTUP_HOME/toolchains/${channel}-${target}"
    export COMPILER_LAB_VALIDATION_TOOLCHAIN=${channel}
    export PATH="${pkgs.rustup}/bin:${toolchain}/bin:$PATH"
    ${
      if pkgs.stdenv.hostPlatform.isDarwin then
        ''
          # Bootstrap sets DYLD_LIBRARY_PATH to the stage0 compiler libraries.
          # The host C compiler must load its own LLVM libraries.
          export PATH="/usr/bin:$PATH"
        ''
      else
        ""
    }
  '';
}
