{ pkgs }:
let
  inherit (pkgs) lib;
  pins = builtins.fromJSON (builtins.readFile ../src/validation/relibc/pins.json);
  target = pkgs.stdenv.hostPlatform.rust.rustcTarget;
  toolchain =
    pkgs.rust-bin.nightly.${lib.removePrefix "nightly-" pins.runtime_channel}.minimal.override
      {
        extensions = [ "rust-src" ];
      };
  rustPlatform = pkgs.makeRustPlatform {
    cargo = toolchain;
    rustc = toolchain;
  };
  archive = pkgs.fetchurl {
    url = pins.source_url;
    sha256 = pins.source_sha256;
  };
  allocatorArchive = pkgs.fetchurl {
    url = pins.allocator_url;
    sha256 = pins.allocator_sha256;
  };
  source =
    pkgs.runCommand "relibc-source-${pins.source_revision}"
      {
        nativeBuildInputs = [
          pkgs.gnutar
          pkgs.gzip
        ];
      }
      ''
        mkdir "$out"
        tar -xzf ${archive} --strip-components=1 -C "$out"
        tar -xzf ${allocatorArchive} --strip-components=1 -C "$out/dlmalloc-rs"
      '';
  librarySource = "${toolchain}/lib/rustlib/src/rust/library";
  vendorPython = pkgs.python3.withPackages (packages: [ packages.tomli-w ]);
  cargoDeps = rustPlatform.fetchCargoVendor {
    name = "relibc-${pins.source_revision}-${pins.runtime_channel}-cargo-deps";
    src = source;
    nativeBuildInputs = [ vendorPython ];
    hash = "sha256-W0Hh1RwAizk4ZMSr5HlLORqcBS5HNClVu0u6yVgAUJQ=";
    preBuild = ''
      python ${./relibc-build.py} vendor-lock \
        --output Cargo.acquisition.lock Cargo.lock ${librarySource}/Cargo.lock
      mv Cargo.acquisition.lock Cargo.lock
    '';
  };
  sysroot =
    assert lib.assertMsg (
      pkgs.stdenv.hostPlatform.isLinux
      && pkgs.stdenv.buildPlatform.config == pkgs.stdenv.hostPlatform.config
      && builtins.elem target [
        "x86_64-unknown-linux-gnu"
        "aarch64-unknown-linux-gnu"
      ]
    ) "The relibc sysroot needs a native x86_64 or aarch64 Linux builder.";
    pkgs.stdenv.mkDerivation {
      pname = "compiler-lab-relibc-sysroot";
      version = pins.source_revision;
      src = source;
      nativeBuildInputs = [
        toolchain
        pkgs.rust-cbindgen
        pkgs.python3
        pkgs.gitMinimal
        pkgs.gnumake
        pkgs.binutils
        pkgs.gawk
        pkgs.gnused
        pkgs.findutils
      ];
      strictDeps = true;
      hardeningDisable = [ "all" ];
      dontConfigure = true;
      doCheck = false;
      # Artifact hashes must describe the installed bytes after every package phase.
      dontFixup = true;
      enableParallelBuilding = false;
      buildPhase = ''
        runHook preBuild
        export HOME="$TMPDIR/home"
        export CARGO_HOME="$TMPDIR/cargo-home"
        export CARGO_NET_OFFLINE=true
        export CARGO_TARGET_DIR="$PWD/target"
        mkdir -p "$HOME" "$CARGO_HOME"
        substitute ${cargoDeps}/.cargo/config.toml "$CARGO_HOME/config.toml" \
          --subst-var-by vendor ${cargoDeps}
        patchShebangs renamesyms.sh stripcore.sh
        build="$CARGO_TARGET_DIR/${target}"
        # Use upstream rules for the archive, startup objects, and generated headers.
        # Do not select `libs`, which also builds the dynamic loader.
        make -j1 \
          TARGET=${target} BUILD="$build" PROFILE=release USE_RUST_LIBM=1 \
          CARGO=${toolchain}/bin/cargo \
          CARGOFLAGS="-Z build-std=core,alloc,compiler_builtins --frozen --target=${target}" \
          CC=${pkgs.stdenv.cc}/bin/cc \
          LD=${pkgs.stdenv.cc.bintools}/bin/ld \
          AR=${pkgs.stdenv.cc.bintools}/bin/ar \
          NM=${pkgs.stdenv.cc.bintools}/bin/nm \
          OBJCOPY=${pkgs.stdenv.cc.bintools}/bin/objcopy \
          headers "$build/release/libc.a" \
          "$build/release/crt0.o" "$build/release/crti.o" "$build/release/crtn.o"
        cmp Cargo.lock ${source}/Cargo.lock
        runHook postBuild
      '';
      installPhase = ''
        runHook preInstall
        build="$CARGO_TARGET_DIR/${target}"
        mkdir -p "$out/include" "$out/lib" "$out/share/licenses/relibc/dlmalloc"
        cp -R "$build/include/." "$out/include/"
        for artifact in libc.a crt0.o crti.o crtn.o; do
          cp "$build/release/$artifact" "$out/lib/$artifact"
        done
        cp LICENSE "$out/share/licenses/relibc/"
        cp dlmalloc-rs/LICENSE-MIT dlmalloc-rs/LICENSE-APACHE "$out/share/licenses/relibc/dlmalloc/"
        python ${./relibc-build.py} identity \
          --pins ${../src/validation/relibc/pins.json} --target ${target} --sysroot "$out"
        runHook postInstall
      '';
      meta = {
        description = "Pinned native Linux static relibc sysroot";
        license = lib.licenses.mit;
        platforms = [
          "x86_64-linux"
          "aarch64-linux"
        ];
      };
    };
in
{
  inherit sysroot toolchain;
}
