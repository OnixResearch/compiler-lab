{
  # <!-- ste-disable-next-line semicolon -->
  description = "Cross-language compiler tests.";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/f205b5574fd0cb7da5b702a2da51507b7f4fdd1b";
    rust-overlay = {
      url = "github:oxalica/rust-overlay/5424e1e6dda30b0626935d2a03a6526db4858d60";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      packagesFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = packagesFor system;
          environment = import ./nix/dev-environment.nix { inherit pkgs; };
          codegen = import ./nix/codegen.nix { inherit pkgs; };
          validation = import ./nix/validation.nix { inherit pkgs; };
          terrane = import ./nix/terrane.nix { inherit pkgs; };
          relibc = import ./nix/relibc.nix { inherit pkgs; };
          package = pkgs.callPackage ./nix/package.nix { inherit (environment) toolchain; };
        in
        {
          compiler-lab = package;
          default = package;
          codegen-toolchain = codegen.toolchain;
          validation-toolchain = validation.toolchain;
          terrane-rust = terrane.rust;
          # The Verus package imports its own Nix file from this extracted source.
          # Exposing the source lets a reader realize it, so evaluation needs no build.
          terrane-source = terrane.source;
        }
        // pkgs.lib.optionalAttrs (system != "aarch64-linux") {
          terrane-verus = terrane.verus;
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          gcc-backend = codegen.gccBackend;
          gcc-library = codegen.gccLibrary;
          gcc-sysroot = codegen.gccSysroot;
          relibc = relibc.sysroot;
        }
        // pkgs.lib.optionalAttrs (system == "x86_64-linux") {
          relax-host =
            (import ./nix/relax.nix {
              inherit pkgs;
              inherit (environment) toolchain;
            }).host;
        }
      );

      # One derivation per lane tool, so `nix build --out-link` can pin each closure.
      # This output stays outside `packages`, because flake checks need every package to be one derivation.
      laneTools = forAllSystems (
        system: (import ./nix/lane-tools.nix { pkgs = packagesFor system; }).named
      );

      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.default}/bin/compiler-lab";
          # <!-- ste-disable-next-line semicolon -->
          meta.description = "Cross-language compiler tests.";
        };
      });

      devShells = forAllSystems (
        system:
        let
          pkgs = packagesFor system;
          environment = import ./nix/dev-environment.nix { inherit pkgs; };
          codegen = import ./nix/codegen.nix { inherit pkgs; };
          validation = import ./nix/validation.nix { inherit pkgs; };
        in
        {
          default = pkgs.mkShell {
            inherit (environment) packages shellHook;
          };
          codegen = pkgs.mkShell {
            packages = environment.packages ++ [ codegen.toolchain ];
            shellHook = environment.shellHook + codegen.setup;
          };
          validation = pkgs.mkShell {
            packages = environment.packages ++ validation.packages;
            shellHook = environment.shellHook + validation.setup;
          };
          build-system = pkgs.mkShell {
            packages =
              environment.packages
              ++ [
                pkgs.python3
                pkgs.pkg-config
                pkgs.openssl
                pkgs.curl
                pkgs.b3sum
              ]
              ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.iproute2 ];
            inherit (environment) shellHook;
          };
          elf-facts = pkgs.mkShell {
            packages = environment.packages ++ [
              pkgs.binutils-unwrapped
              pkgs.lld
              pkgs.llvmPackages.clang-unwrapped
            ];
            shellHook = environment.shellHook + ''
              export ELF_FACTS_CLANG="${pkgs.llvmPackages.clang-unwrapped}/bin/clang"
              export ELF_FACTS_LLD="${pkgs.lld}/bin/ld.lld"
              export ELF_FACTS_READELF="${pkgs.binutils-unwrapped}/bin/readelf"
            '';
          };
          statement-audit = pkgs.mkShell {
            packages = environment.packages ++ import ./nix/statement-audit.nix { inherit pkgs; };
            inherit (environment) shellHook;
          };
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          gcc = pkgs.mkShell {
            packages = environment.packages ++ [ codegen.toolchain ];
            shellHook =
              environment.shellHook
              + codegen.setup
              + ''
                export COMPILER_LAB_GCC_BACKEND="${codegen.gccBackend}/lib/librustc_codegen_gcc.so"
                export COMPILER_LAB_GCC_SYSROOT="${codegen.gccSysroot}"
                export COMPILER_LAB_GCC_LIBRARY="${codegen.gccLibrary}/lib/libgccjit.so"
              '';
          };
        }
        // pkgs.lib.optionalAttrs (system == "x86_64-linux") {
          relax = pkgs.mkShell {
            inherit (environment) packages;
            shellHook = environment.shellHook + ''
              export COMPILER_LAB_RELAX_HOST="${self.packages.${system}.relax-host}/bin/compiler-lab-relax-host"
            '';
          };
        }
      );

      checks = forAllSystems (
        system:
        let
          pkgs = packagesFor system;
          environment = import ./nix/dev-environment.nix { inherit pkgs; };
          codegen = import ./nix/codegen.nix { inherit pkgs; };
          validation = import ./nix/validation.nix { inherit pkgs; };
          package = self.packages.${system}.default;
          # Every top-level nix file is a format check subject, so a new lane file joins the gate.
          laneFiles = pkgs.lib.concatStringsSep " " (
            map (name: "${./nix}/${name}") (
              builtins.attrNames (
                pkgs.lib.filterAttrs (name: type: type == "regular" && pkgs.lib.hasSuffix ".nix" name) (
                  builtins.readDir ./nix
                )
              )
            )
          );
        in
        {
          inherit package;
          coverage-parity = pkgs.callPackage ./nix/coverage.nix {
            inherit package;
            inherit (environment) toolchain;
          };
          smoke =
            pkgs.runCommand "compiler-lab-smoke"
              {
                nativeBuildInputs = [ package ];
              }
              ''
                compiler-lab run --lane clif --cases 4 --out "$out"
              '';
          wasm = pkgs.runCommand "compiler-lab-wasm-smoke" { nativeBuildInputs = [ package ]; } ''
            compiler-lab run --lane wasm --cases 4 --out "$out"
          '';
          cg-clif =
            pkgs.runCommand "compiler-lab-cg-clif-smoke"
              {
                nativeBuildInputs = [
                  package
                  pkgs.rustup
                  codegen.toolchain
                  pkgs.stdenv.cc
                ];
              }
              ''
                export CARGO_HOME="$TMPDIR/cargo"
                export RUSTUP_HOME="$TMPDIR/rustup"
                ${codegen.setup}
                if ! compiler-lab run --lane rust --rust-backend cg-clif \
                  --toolchain ${codegen.channel} --cases 2 --timeout-ms 30000 --out "$out"
                then
                  cat "$out/campaign.json"
                  exit 1
                fi
              '';
          validation =
            pkgs.runCommand "compiler-lab-validation"
              {
                nativeBuildInputs = [
                  package
                  environment.toolchain
                  validation.toolchain
                  pkgs.rustup
                  pkgs.stdenv.cc
                ];
              }
              ''
                export COMPILER_LAB_STATE="$TMPDIR/validation-state"
                ${environment.shellHook}
                ${validation.setup}
                mkdir -p "$out"
                compiler-lab validate revisions --check-lifecycle --out "$out/revisions"
                compiler-lab validate mir --toolchain ${validation.channel} \
                  --compare-executables --out "$out/mir"
                compiler-lab validate conformance --fixture aggregates \
                  --fixture cross-crate-generics --out "$out/conformance"
                compiler-lab validate corpus --out "$out/corpus"
                compiler-lab validate target --toolchain ${validation.channel} \
                  --target wasm32-unknown-unknown --mode wasmtime --out "$out/target"
              '';
          lifecycle =
            pkgs.runCommand "compiler-lab-lifecycle"
              {
                nativeBuildInputs = [ package ];
              }
              ''
                compiler-lab validate lifecycle --check-lifecycle \
                  --min-free-mib 0 --out "$out"
              '';
          repair-protocol =
            pkgs.runCommand "compiler-lab-repair-protocol"
              {
                nativeBuildInputs = [ package ];
              }
              ''
                compiler-lab validate repair-protocol --check-lifecycle \
                  --min-free-mib 0 --out "$out"
              '';
          cache-protocol =
            pkgs.runCommand "compiler-lab-cache-protocol"
              {
                nativeBuildInputs = [ package ];
              }
              ''
                compiler-lab validate cache-protocol --check-lifecycle \
                  --min-free-mib 0 --out "$out"
              '';
          format =
            pkgs.runCommand "compiler-lab-format"
              {
                nativeBuildInputs = [
                  environment.toolchain
                  pkgs.nixfmt
                ];
              }
              ''
                cargo fmt --manifest-path ${package.src}/Cargo.toml --all -- --check
                nixfmt --check ${./flake.nix} ${./devenv.nix} ${laneFiles}
                touch "$out"
              '';
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          relibc =
            pkgs.runCommand "compiler-lab-relibc-smoke"
              {
                nativeBuildInputs = [
                  package
                  pkgs.stdenv.cc
                ];
              }
              ''
                if ! compiler-lab validate relibc \
                  --sysroot ${self.packages.${system}.relibc} \
                  --cases 2 --size 24 --timeout-ms 120000 \
                  --max-storage-mib 512 --min-free-mib 0 \
                  --check-lifecycle --out "$out"
                then
                  cat "$out/report.json"
                  exit 1
                fi
              '';
          debugger =
            pkgs.runCommand "compiler-lab-debugger-smoke"
              {
                nativeBuildInputs = [
                  package
                  environment.toolchain
                  pkgs.rustup
                  pkgs.stdenv.cc
                  pkgs.lldb
                ];
              }
              ''
                export COMPILER_LAB_STATE="$TMPDIR/debugger-state"
                ${environment.shellHook}
                compiler-lab validate debugger --debugger ${pkgs.lldb}/bin/lldb --out "$out"
              '';
          cg-gcc =
            pkgs.runCommand "compiler-lab-cg-gcc-smoke"
              {
                nativeBuildInputs = [
                  package
                  pkgs.rustup
                  codegen.toolchain
                  pkgs.stdenv.cc
                ];
              }
              ''
                export CARGO_HOME="$TMPDIR/cargo"
                export RUSTUP_HOME="$TMPDIR/rustup"
                ${codegen.setup}
                if ! compiler-lab run --lane rust --rust-backend cg-gcc \
                  --toolchain ${codegen.channel} --cases 2 --timeout-ms 120000 \
                  --gcc-backend ${codegen.gccBackend}/lib/librustc_codegen_gcc.so \
                  --gcc-sysroot ${codegen.gccSysroot} \
                  --gcc-library ${codegen.gccLibrary}/lib/libgccjit.so --out "$out"
                then
                  cat "$out/campaign.json"
                  exit 1
                fi
              '';
          validation-gcc =
            pkgs.runCommand "compiler-lab-validation-gcc"
              {
                nativeBuildInputs = [
                  package
                  pkgs.rustup
                  codegen.toolchain
                  pkgs.stdenv.cc
                ];
              }
              ''
                export CARGO_HOME="$TMPDIR/cargo"
                export RUSTUP_HOME="$TMPDIR/rustup"
                ${codegen.setup}
                if ! compiler-lab validate matrix --backend cg-gcc \
                  --toolchain ${codegen.channel} --timeout-ms 120000 \
                  --gcc-backend ${codegen.gccBackend}/lib/librustc_codegen_gcc.so \
                  --gcc-sysroot ${codegen.gccSysroot} \
                  --gcc-library ${codegen.gccLibrary}/lib/libgccjit.so --out "$out"
                then
                  cat "$out/report.json"
                  exit 1
                fi
              '';
        }
      );

      formatter = forAllSystems (system: (packagesFor system).nixfmt);
    };
}
