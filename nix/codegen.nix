{ pkgs }:
let
  inherit (pkgs) lib;
  channel = "nightly-2026-10-19";
  target = pkgs.stdenv.hostPlatform.rust.rustcTarget;
  toolchain = pkgs.rust-bin.nightly."2026-10-19".minimal.override {
    extensions = [
      "rust-src"
      "rustc-dev"
      "rustc-codegen-cranelift-preview"
    ];
  };
  rustPlatform = pkgs.makeRustPlatform {
    cargo = toolchain;
    rustc = toolchain;
  };
  source = pkgs.fetchFromGitHub {
    owner = "rust-lang";
    repo = "rustc_codegen_gcc";
    rev = "1f95d53f7d6900a33ba488d1264bd8fca5afa093";
    hash = "sha256-Ir0G3N/MHa2oQMU0V+ujpMfMQNE9AXbgmTH+f+U/vaA=";
  };
  gccRevision = "e1c6e07b095d091177376a163da44039475e05e3";
  gccLibrary = pkgs.stdenv.mkDerivation {
    pname = "compiler-lab-libgccjit";
    version = gccRevision;
    src = pkgs.fetchurl {
      url = "https://github.com/rust-lang/gcc/releases/download/master-${gccRevision}/libgccjit${lib.optionalString pkgs.stdenv.hostPlatform.isAarch64 "-aarch64"}.so";
      sha256 =
        if pkgs.stdenv.hostPlatform.isAarch64 then
          "acf3a14b5e5a051097517a2e58181a18a80ade3f131c9f9c9e7c88f2854dc2bd"
        else
          "343bf8e5285971bcd5a3b42743d42b39d995d1b6dee0d4105b591138cba42624";
    };
    dontUnpack = true;
    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [
      pkgs.stdenv.cc.cc.lib
      pkgs.zlib
      pkgs.zstd
      pkgs.gmp
      pkgs.mpfr
      pkgs.libmpc
      pkgs.isl
    ];
    installPhase = ''
      mkdir -p "$out/lib"
      cp "$src" "$out/lib/libgccjit.so.0"
      chmod u+w "$out/lib/libgccjit.so.0"
      ln -s libgccjit.so.0 "$out/lib/libgccjit.so"
    '';
    meta.platforms = lib.platforms.linux;
  };
  gccBackend = rustPlatform.buildRustPackage {
    pname = "compiler-lab-cg-gcc";
    version = "1f95d53f7d6900a33ba488d1264bd8fca5afa093";
    src = source;
    cargoLock.lockFile = "${source}/Cargo.lock";
    cargoBuildFlags = [ "--lib" ];
    doCheck = false;
    installPhase = ''
      mkdir -p "$out/lib" "$out/share/compiler-lab"
      cp "target/${target}/release/librustc_codegen_gcc.so" "$out/lib/"
      cp rust-toolchain.toml libgccjit.version "$out/share/compiler-lab/"
      rustc -vV > "$out/share/compiler-lab/rustc-version.txt"
    '';
    meta.platforms = lib.platforms.linux;
  };
  librarySource = "${toolchain}/lib/rustlib/src/rust/library";
  gccSysroot = rustPlatform.buildRustPackage {
    pname = "compiler-lab-gcc-sysroot";
    version = channel;
    src = librarySource;
    cargoLock.lockFile = "${librarySource}/Cargo.lock";
    buildType = "debug";
    cargoBuildFlags = [
      "-Zcodegen-backend"
      "--verbose"
      "--package"
      "sysroot"
      "--no-default-features"
      "--features"
      "backtrace"
    ];
    doCheck = false;
    env = {
      CG_GCCJIT_LIBRARY_PATH = "${gccLibrary}/lib/libgccjit.so";
      CARGO_PROFILE_DEV_CODEGEN_BACKEND = "${gccBackend}/lib/librustc_codegen_gcc.so";
      CARGO_PROFILE_DEV_PANIC = "abort";
      RUSTFLAGS = "-Zcodegen-backend=${gccBackend}/lib/librustc_codegen_gcc.so -Cpanic=abort -Zpanic-abort-tests -Zforce-unstable-if-unmarked";
    };
    preBuild = ''
      mkdir -p "$out/lib/rustlib/${target}/lib"
      export RUSTFLAGS="$RUSTFLAGS --sysroot=$out"
      export LD_LIBRARY_PATH="${gccLibrary}/lib:${toolchain}/lib"
    '';
    installPhase = ''
      shopt -s nullglob
      libraries=(target/${target}/debug/build/*/*/out/lib*.{rlib,rmeta,so})
      cp "''${libraries[@]}" "$out/lib/rustlib/${target}/lib/"
    '';
    meta.platforms = lib.platforms.linux;
  };
in
{
  inherit channel target toolchain;
  setup = ''
    mkdir -p "$RUSTUP_HOME/toolchains"
    ln -sfn ${toolchain} "$RUSTUP_HOME/toolchains/${channel}-${target}"
    if [ ! -f "$RUSTUP_HOME/settings.toml" ]; then
      printf 'version = "12"\n\n[overrides]\n' > "$RUSTUP_HOME/settings.toml"
    fi
  '';
}
// lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
  inherit gccBackend gccLibrary gccSysroot;
}
