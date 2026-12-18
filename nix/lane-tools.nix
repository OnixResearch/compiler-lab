# Every lane tool that the pinned nixpkgs provides, as separate GC roots.
#
# A run reads a tool from PATH. If nix garbage-collects that path, the run stops.
# One out-link per tool pins its whole closure, and each package keeps its own `bin` layout.
# A joined derivation would drop `java` and `javac`, since the darwin jdk `bin` is a directory symlink.
# The Lean toolchain arrives through elan, so this file does not list it.
{
  pkgs,
}:
let
  environment = import ./dev-environment.nix { inherit pkgs; };
  verilog = import ./verilog.nix { inherit pkgs; };
  souffle = import ./souffle.nix { inherit pkgs; };
  prolog = import ./prolog.nix { inherit pkgs; };
  chicken = import ./chicken.nix { inherit pkgs; };
  bend = import ./bend.nix { inherit pkgs; };
in
rec {
  named = {
    rust = environment.toolchain;
    swift = pkgs.swift;
    kotlin = pkgs.kotlin;
    jdk = pkgs.jdk;
    zig = pkgs.zig_0_14;
    go = pkgs.go;
    ocaml = pkgs.ocaml;
    ocamlfind = pkgs.ocamlPackages.findlib;
    zarith = pkgs.ocamlPackages.zarith;
    rocq = pkgs.coq;
    rocq-stdlib = pkgs.coqPackages.stdlib;
    fstar = pkgs.fstar;
    extraction-env =
      pkgs.runCommand "lane-extraction-env"
        {
          nativeBuildInputs = [
            named.ocaml
            named.ocamlfind
            named.zarith
            named.fstar
            named.rocq
            named.rocq-stdlib
          ];
        }
        ''
          mkdir -p "$out"
          {
            printf 'export OCAMLPATH=%q\n' "''${OCAMLPATH:?}"
            printf 'export CAML_LD_LIBRARY_PATH=%q\n' "$CAML_LD_LIBRARY_PATH"
            # The Nix hook supplies COQPATH. Rocq 9 reads ROCQPATH.
            printf 'export ROCQPATH=%q\n' "''${COQPATH:?}"
          } > "$out/env.sh"
        '';
    haskell = pkgs.ghc;
    nodejs = pkgs.nodejs;
    gcc = pkgs.gcc;
    clang = pkgs.llvmPackages.clang;
    llvm = pkgs.llvm;
    llvm-dev = pkgs.llvmPackages.llvm.dev;
    # The coverage lane resolves llvm-profdata and llvm-cov from llvm-config --bindir.
    # The dev output alone has llvm-config, so one merged out-link joins both bins
    # and the wrapped llvm-config reports the merged bindir.
    llvm-merged = pkgs.runCommand "llvm-merged" { } ''
      mkdir -p $out/bin
      for file in ${pkgs.llvm}/bin/*; do
        ln -s "$file" "$out/bin/$(basename "$file")"
      done
      for file in ${pkgs.llvmPackages.llvm.dev}/bin/*; do
        ln -sf "$file" "$out/bin/$(basename "$file")"
      done
      rm $out/bin/llvm-config
      cat > $out/bin/llvm-config <<'WRAPPER'
      #!${pkgs.bash}/bin/bash
      if [ "''${1:-}" = "--bindir" ]; then
        dirname "$(readlink -f "$0")"
        exit 0
      fi
      exec ${pkgs.llvmPackages.llvm.dev}/bin/llvm-config "$@"
      WRAPPER
      chmod +x $out/bin/llvm-config
    '';
    cmake = pkgs.cmake;
    ninja = pkgs.ninja;
    lldb = pkgs.lldb;
    bend = bend;
    iverilog = verilog.iverilog;
    verilator = verilog.verilator;
    yosys = verilog.yosys;
    # <!-- ste-disable-next-line semicolon -->
    sv2v = verilog.sv2v;
    souffle = souffle.souffle;
    swipl = prolog.swipl;
    scryer-prolog = prolog.scryer;
    trealla = prolog.trealla;
    chicken = chicken.chicken;
    make = pkgs.gnumake;
    python3 = pkgs.python3;
  }
  // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isDarwin {
    # Verilator and CHICKEN need Apple cctools to link and to rewrite install names.
    cctools = pkgs.darwin.cctools;
  };
  tools = builtins.attrValues named;
}
