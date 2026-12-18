{ pinsFile, proofsDir }:
let
  pinSource = builtins.path {
    path = pinsFile;
    name = "compiler-lab-riscv-pins.json";
  };
  pins = builtins.fromJSON (builtins.readFile pinSource);
  key = "NixOS/nixpkgs/${pins.nixpkgs.revision}";
  pkgs = import (builtins.fetchTree {
    type = "github";
    owner = "NixOS";
    repo = "nixpkgs";
    rev = pins.nixpkgs.revision;
    narHash = pins.source_nar_hashes.${key};
  }) { };
  model = import ./default.nix { inherit pinsFile; };
  proofs = builtins.path {
    path = proofsDir;
    name = "compiler-lab-riscv-current-proofs";
    filter = path: type: builtins.baseNameOf path != ".lake";
  };
in
pkgs.stdenv.mkDerivation {
  pname = "compiler-lab-riscv-current-proof-library";
  version = pins.sail_riscv.revision;
  src = proofs;
  nativeBuildInputs = [ pkgs.python3 ];
  dontConfigure = true;
  dontStrip = true;
  buildPhase = ''
    runHook preBuild
    ${pkgs.python3}/bin/python ${./proof_library.py} --model ${model} --source "$PWD" --out "$out"
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    mkdir -p "$out/recipe"
    cp ${./proof-library.nix} "$out/recipe/proof-library.nix"
    cp ${./proof_library.py} "$out/recipe/proof_library.py"
    cp -R ${model}/recipe/. "$out/recipe/"
    runHook postInstall
  '';
}
