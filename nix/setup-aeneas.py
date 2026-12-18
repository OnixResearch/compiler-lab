#!/usr/bin/env python3
"""Prepare pinned public tools and the Aeneas Lean library.

Run: python3 nix/setup-aeneas.py
This command uses only local execution and public downloads.
The command does not change global toolchains or remove caches.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parent.parent
AENEAS = "ab34bd28458a08c150b7cbf1873e59af74588138"
EURYDICE = "6c729efe0e80e67749dfc21739eadc87d1d87ddf"
LEAN = "leanprover/lean4:v4.35.0"
FLAKE = r'''
# <!-- ste-disable semicolon sentence-length paragraph-length contraction verb-perfect -->
{
  inputs = {
    aeneas.url = "github:AeneasVerif/aeneas/@AENEAS@";
    eurydice = {
      url = "github:AeneasVerif/eurydice/@EURYDICE@";
      inputs.charon.follows = "aeneas/charon";
      inputs.nixpkgs.follows = "aeneas/nixpkgs";
    };
  };
  outputs = { aeneas, eurydice, ... }:
    let
      systems = [ "aarch64-darwin" "x86_64-darwin" "aarch64-linux" "x86_64-linux" ];
      eachSystem = aeneas.inputs.nixpkgs.lib.genAttrs systems;
    in {
      packages = eachSystem (system:
        let
          pkgs = import aeneas.inputs.nixpkgs { inherit system; };
          ap = aeneas.packages.${system};
          ep = eurydice.packages.${system};
          charonSource = aeneas.inputs.charon;
          charonPkgs = import charonSource.inputs.nixpkgs {
            inherit system;
            overlays = [ (import charonSource.inputs.rust-overlay) ];
          };
          rust = charonSource.packages.${system}.rustToolchain.override {
            targets = [ charonPkgs.stdenv.hostPlatform.rust.rustcTarget ];
          };
          hostCrane = (charonSource.inputs.crane.mkLib charonPkgs).overrideToolchain rust;
          hostUnwrapped = (charonPkgs.callPackage "${charonSource}/nix/charon.nix" {
            rustToolchain = rust;
            craneLib = hostCrane;
            charonCommit = charonSource.rev;
            minirustSrc = charonSource.inputs.minirust-src;
            miriSysroots = null;
          }).overrideAttrs (_: {
            checkPhase = ''
              mkdir -p src/bin/generate-asts/generated
              export DYLD_FALLBACK_LIBRARY_PATH="${rust}/lib"
              CHARON_TOOLCHAIN_IS_IN_PATH=1 IN_CI=1 target/release/generate-asts
              mkdir -p $out/generated-asts
              cp src/bin/generate-asts/generated/*.ml $out/generated-asts
            '';
          });
          hostCharon = pkgs.runCommand "compiler-lab-charon-host" {
            nativeBuildInputs = [ pkgs.makeWrapper ]
              ++ pkgs.lib.optionals pkgs.stdenv.isDarwin [ pkgs.cctools ];
          } ''
            cp -r ${hostUnwrapped} $out
            chmod -R u+w $out
            wrapProgram $out/bin/charon \
              --set CHARON_TOOLCHAIN_IS_IN_PATH 1 \
              --prefix LD_LIBRARY_PATH : "${rust}/lib" \
              --prefix PATH : "${rust}/bin"
            ${pkgs.lib.optionalString pkgs.stdenv.isDarwin ''
              install_name_tool -add_rpath "${rust}/lib" "$out/bin/charon-driver"
            ''}
          '';
          hostCharonMl = ap.charon-ml.override { charon = hostCharon; };
          hostAeneas = ap.aeneas.override {
            charon = hostCharon;
            charon-ml = hostCharonMl;
          };
          hostEurydice = ep.default.override {
            charon = hostCharon;
            charon-ml = hostCharonMl;
            craneLib = hostCrane;
          };
          kernelAeneas = hostAeneas.overrideAttrs (old: {
            postPatch = (old.postPatch or "") + ''
              substituteInPlace extract/ExtractBase.ml \
                --replace-fail 'Some "partial_fixpoint")' \
                  'if !Config.use_fuel then None else Some "partial_fixpoint")'
              substituteInPlace Main.ml \
                --replace-fail $'(* We don\x27t support fuel for the Lean backend *)\n            check_not !use_fuel\n              "The Lean backend doesn\x27t support the -use-fuel option";' \
                  '(* Explicit fuel controls structural Lean recursion. *)'
              substituteInPlace Main.ml \
                --replace-fail '(m.options.preset = Some Aeneas)' \
                  '(m.options.preset = Some Aeneas || (m.options.preset = Some Eurydice && m.options.ops_to_function_calls && m.options.index_to_function_calls && m.options.hide_marker_traits && m.options.remove_unused_self_clauses && m.options.remove_adt_clauses && m.options.deallocate_all_locals && m.options.no_gen_tuple_structs))'
              substituteInPlace pure/PureUtils.ml \
                --replace-fail $'| Coq ->\n      (* Generate an expression:\n         {[\n           match fuel0 with' \
                  $'| Coq | Lean ->\n      (* Generate an expression:\n         {[\n           match fuel0 with' \
                --replace-fail $'| Lean | HOL4 ->\n      (* We should have checked the command line arguments before *)' \
                  $'| HOL4 ->\n      (* The argument check excludes HOL4. *)' \
                --replace-fail 'mk_result_fail_texpr_with_error_id span error_out_of_fuel_id body.ty' \
                  'mk_result_fail_texpr_with_error_id span (if Config.backend () = Lean then error_failure_id else error_out_of_fuel_id) (if Config.backend () = Lean then unwrap_result_ty span body.ty else body.ty)'
              substituteInPlace extract/ExtractBase.ml \
                --replace-fail '(TError, error_failure_id, "panic");' \
                  '(TError, error_failure_id, "panic"); (TFuel, fuel_zero_id, "Nat.zero"); (TFuel, fuel_succ_id, "Nat.succ");'
            '';
          });
        in {
          default = pkgs.runCommand "compiler-lab-aeneas-tools" {} ''
            mkdir -p $out/bin $out/share
            ln -s ${kernelAeneas}/bin/aeneas $out/bin/aeneas
            ln -s ${hostCharon}/bin/charon $out/bin/charon
            ln -s ${hostEurydice}/bin/eurydice $out/bin/eurydice
            ln -s ${pkgs.elan}/bin/elan $out/bin/elan
            ln -s ${rust} $out/share/rust-toolchain
            ln -s ${aeneas}/backends/lean $out/share/aeneas-lean
            ln -s ${eurydice} $out/share/eurydice-source
          '';
        });
    };
}
# <!-- ste-enable semicolon sentence-length paragraph-length contraction verb-perfect -->
'''


def run(args, cwd, env, capture=False):
    return subprocess.run(
        [str(arg) for arg in args], cwd=cwd, env=env, check=True,
        text=True, stdout=subprocess.PIPE if capture else None,
    )


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def mathlib_imports(library):
    pattern = re.compile(
        r"^\s*(?:(?:public|private|meta)\s+)*import\s+(?:all\s+)?"
        r"(Mathlib(?:\.[A-Za-z0-9_']+)*)",
        re.MULTILINE,
    )
    files = [library / "Aeneas.lean", library / "AeneasMeta.lean"]
    for root in [library / "Aeneas", library / "AeneasMeta"]:
        files.extend(root.rglob("*.lean"))
    imports = set()
    for source in files:
        imports.update(pattern.findall(source.read_text()))
    if not imports:
        raise RuntimeError("The Aeneas library has no Mathlib import roots")
    return sorted(imports)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / ".tools/aeneas-issue44")
    args = parser.parse_args()
    state = args.out.resolve()
    state.mkdir(parents=True, exist_ok=True)
    flake = state / "source"
    flake.mkdir(exist_ok=True)
    (flake / "flake.nix").write_text(
        FLAKE.replace("@AENEAS@", AENEAS).replace("@EURYDICE@", EURYDICE)
    )
    env = os.environ.copy()
    env["ELAN_HOME"] = str(state / "elan")
    env["CHARON_TOOLCHAIN_IS_IN_PATH"] = "1"
    env["MATHLIB_NO_CACHE_ON_UPDATE"] = "1"
    env["MATHLIB_CACHE_DIR"] = str(state / "mathlib-cache")
    run(["nix", "build", "path:" + str(flake), "--out-link", state / "tools"], ROOT, env)
    tools = (state / "tools").resolve()
    env["PATH"] = str(tools / "bin") + os.pathsep + env.get("PATH", "")
    elan = tools / "bin/elan"
    run([elan, "toolchain", "install", LEAN], state, env)
    library = state / "library"
    if not library.exists():
        shutil.copytree(tools / "share/aeneas-lean", library, symlinks=True)
        library.chmod(library.stat().st_mode | 0o200)
        for directory, dirs, files in os.walk(library):
            for name in dirs + files:
                item = Path(directory) / name
                if not item.is_symlink():
                    item.chmod(item.stat().st_mode | 0o200)
    lake = state / "elan/toolchains/leanprover--lean4---v4.35.0/bin/lake"
    imports = mathlib_imports(library)
    (state / "mathlib-imports.json").write_text(json.dumps(imports, indent=2) + "\n")
    run([lake, "exe", "cache", "get", *imports], library, env)
    run([lake, "build", "Aeneas"], library, env)
    if sha256(library / "lake-manifest.json") != sha256(tools / "share/aeneas-lean/lake-manifest.json"):
        raise RuntimeError("The Aeneas library dependency pins changed")
    glue = tools / "share/eurydice-source/include/eurydice_glue.h"
    if not glue.is_file():
        raise RuntimeError("The pinned Eurydice source has no glue header")
    identity = {
        "schema": 1, "aeneas_revision": AENEAS, "eurydice_revision": EURYDICE,
        "aeneas_fuel_patch": "Use structural recursion instead of partial_fixpoint for explicit fuel",
        "aeneas_fuel_exhaustion": "Lean returns Error.panic when explicit fuel reaches zero",
        "aeneas_shared_llbc": "Accept the Eurydice preset only with all additional Aeneas flags",
        "lean_toolchain": LEAN, "aeneas": str(tools / "bin/aeneas"),
        "charon": str(tools / "bin/charon"), "eurydice": str(tools / "bin/eurydice"),
        "aeneas_project": str(library), "aeneas_lake": str(lake), "glue_header": str(glue),
        "rust_bin": str(tools / "share/rust-toolchain/bin"),
        "sha256": {name: sha256(tools / "bin" / name) for name in ["aeneas", "charon", "eurydice"]},
        "flake_lock_sha256": sha256(flake / "flake.lock"),
        "setup_flake_sha256": sha256(flake / "flake.nix"),
        "lake_manifest_sha256": sha256(library / "lake-manifest.json"),
        "mathlib_cache_roots": imports,
        "rust_targets": "host-only",
    }
    (state / "setup.json").write_text(json.dumps(identity, indent=2) + "\n")
    print(json.dumps(identity, indent=2))


if __name__ == "__main__":
    main()
