{
  description = "Differential compiler tests for Rust, CLIF, and WebAssembly";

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
          package = pkgs.callPackage ./nix/package.nix { inherit (environment) toolchain; };
        in
        {
          compiler-lab = package;
          default = package;
          codegen-toolchain = codegen.toolchain;
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          gcc-backend = codegen.gccBackend;
          gcc-library = codegen.gccLibrary;
          gcc-sysroot = codegen.gccSysroot;
        }
      );

      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.default}/bin/compiler-lab";
          meta.description = "Differential compiler tests for Rust, CLIF, and WebAssembly";
        };
      });

      devShells = forAllSystems (
        system:
        let
          pkgs = packagesFor system;
          environment = import ./nix/dev-environment.nix { inherit pkgs; };
          codegen = import ./nix/codegen.nix { inherit pkgs; };
        in
        {
          default = pkgs.mkShell {
            inherit (environment) packages shellHook;
          };
          codegen = pkgs.mkShell {
            packages = environment.packages ++ [ codegen.toolchain ];
            shellHook = environment.shellHook + codegen.setup;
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
      );

      checks = forAllSystems (
        system:
        let
          pkgs = packagesFor system;
          environment = import ./nix/dev-environment.nix { inherit pkgs; };
          codegen = import ./nix/codegen.nix { inherit pkgs; };
          package = self.packages.${system}.default;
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
                nixfmt --check ${./flake.nix} ${./devenv.nix} \
                  ${./nix/dev-environment.nix} ${./nix/package.nix} ${./nix/codegen.nix} \
                  ${./nix/coverage.nix}
                touch "$out"
              '';
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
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
        }
      );

      formatter = forAllSystems (system: (packagesFor system).nixfmt);
    };
}
