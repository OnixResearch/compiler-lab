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
    haskell = pkgs.ghc;
    nodejs = pkgs.nodejs;
    gcc = pkgs.gcc;
    clang = pkgs.llvmPackages.clang;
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
