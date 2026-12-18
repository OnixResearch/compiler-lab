pub const EXPRESSION: &str = r#"
let
  pkgs = (builtins.getFlake "github:NixOS/nixpkgs/f205b5574fd0cb7da5b702a2da51507b7f4fdd1b").legacyPackages.${builtins.currentSystem};
  hol = pkgs.fetchurl {
    url = "https://codeload.github.com/jrh13/hol-light/tar.gz/d30e8239887b2348a063f82232a864de1cc2df15";
    hash = "sha256-WIUEOM9AtgZi14kRtE4ez0BsDgDv1xpxP7zpAgUx/6Q=";
  };
  model = pkgs.fetchurl {
    url = if pkgs.stdenv.hostPlatform.isAarch64 then
      "https://codeload.github.com/awslabs/s2n-bignum/tar.gz/5e2c9de8192c93396847692f7626d8d8ecee958c"
    else "https://codeload.github.com/awslabs/s2n-bignum/tar.gz/330672965f9ee29eaa27df14c484806d7b8ef0bc";
    hash = if pkgs.stdenv.hostPlatform.isAarch64 then
      "sha256-i8lPYiG8qAJ2Rfs7/F2UNxUURfGvmb17xvUKxnJ9NiU="
    else "sha256-ZPEAPhhIFJgi6cu7H2Ap4PnrqdOCg/x98xfXLwjjm10=";
  };
in pkgs.stdenv.mkDerivation {
  pname = "compiler-lab-aarch64-kernel";
  version = if pkgs.stdenv.hostPlatform.isAarch64 then
    "d30e8239-5e2c9de8-1" else "d30e8239-33067296-2";
  dontUnpack = true;
  strictDeps = true;
  dontStrip = true;
  nativeBuildInputs = [ pkgs.bash pkgs.ocaml pkgs.ocamlPackages.findlib pkgs.ocamlPackages.camlp5 ];
  buildInputs = [
    pkgs.ocamlPackages.findlib
    pkgs.ocamlPackages.camlp5
    pkgs.ocamlPackages.zarith
    pkgs.ocamlPackages.camlp-streams
  ];
  dontConfigure = true;
  dontBuild = true;
  installPhase = ''
    runHook preInstall
    mkdir -p "$out/hol" "$out/model" "$out/bin" "$out/empty-home"
    tar -xzf ${hol} --strip-components=1 -C "$out/hol"
    tar -xzf ${model} --strip-components=1 -C "$out/model"
    patchShebangs --build "$out/hol"
    make -C "$out/hol" HOLLIGHT_USE_MODULE=0
    cat > "$out/bin/kernel" <<EOF
#!${pkgs.runtimeShell}
cd '$out/model'
exec ${pkgs.coreutils}/bin/env -i \\
  HOME='$out/empty-home' \\
  PATH='${pkgs.lib.makeBinPath [ pkgs.bash pkgs.coreutils pkgs.ocaml pkgs.ocamlPackages.findlib pkgs.ocamlPackages.camlp5 ]}' \\
  OCAMLPATH='$OCAMLPATH' \\
  CAML_LD_LIBRARY_PATH="''${CAML_LD_LIBRARY_PATH-}" \\
  HOLLIGHT_DIR='$out/hol' \\
  COMPILER_LAB_CERTIFICATE="\$1" \\
  '$out/hol/ocaml-hol' -init '$out/hol/hol.ml' -I '$out/hol' \\
  -I '${pkgs.ocamlPackages.findlib}/lib/ocaml/${pkgs.ocaml.version}/site-lib' \\
  -noprompt -nopromptcont <<'HOL_INPUT'
if Toploop.use_file Format.std_formatter (Sys.getenv "COMPILER_LAB_CERTIFICATE") then exit 0 else exit 2;;
HOL_INPUT
EOF
    chmod +x "$out/bin/kernel"
    runHook postInstall
  '';
}
"#;
