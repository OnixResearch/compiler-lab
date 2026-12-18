# Keep the source, kernel, libraries, and decoder in one Nix closure.
{
  system ? builtins.currentSystem,
  nixpkgsSource ? null,
}:
let
  # <!-- ste-disable-next-line semicolon sentence-length -->
  pins = builtins.fromJSON (builtins.readFile ../src/validation/wasm_proof/pins.json);
  pkgs =
    import
      (
        if nixpkgsSource != null then
          nixpkgsSource
        else
          builtins.fetchTarball {
            # <!-- ste-disable-next-line semicolon sentence-length -->
            url = "https://github.com/NixOS/nixpkgs/archive/${pins.nixpkgs.revision}.tar.gz";
            # <!-- ste-disable-next-line semicolon sentence-length -->
            sha256 = pins.nixpkgs.nar_hash;
          }
      )
      {
        # <!-- ste-disable-next-line semicolon -->
        inherit system;
        # CompCert source is public. This lane needs its numeric libraries.
        # <!-- ste-disable-next-line semicolon sentence-length -->
        config.allowUnfreePredicate = package: (package.pname or "") == "compcert";
        # <!-- ste-disable-next-line semicolon -->
      };
  wasmcert = pkgs.coqPackages.wasmcert.overrideAttrs (_: {
    # <!-- ste-disable-next-line semicolon sentence-length -->
    version = "2.2.1-${builtins.substring 0 12 pins.wasmcert.revision}";
    src = pkgs.fetchurl {
      # <!-- ste-disable-next-line semicolon -->
      name = "wasmcert-source.tar.gz";
      # <!-- ste-disable-next-line semicolon sentence-length -->
      url = pins.wasmcert.archive_url;
      # <!-- ste-disable-next-line semicolon sentence-length -->
      hash = pins.wasmcert.archive_sha256;
      # <!-- ste-disable-next-line semicolon sentence-length -->
    };
    # <!-- ste-disable-next-line semicolon sentence-length -->
    doCheck = false;
    # <!-- ste-disable-next-line semicolon sentence-length -->
  });
  # <!-- ste-disable-next-line semicolon -->
  kernel = pkgs.coq.withPackages (_: [
    wasmcert
    pkgs.coqPackages.compcert.lib
  ]);
in
pkgs.runCommand "compiler-lab-wasm-proof-tools"
  {
    # <!-- ste-disable-next-line semicolon sentence-length -->
    nativeBuildInputs = [ pkgs.makeWrapper ];
    # <!-- ste-disable-next-line semicolon sentence-length -->
    passthru = { inherit wasmcert kernel; };
  }
  ''
    mkdir -p "$out/bin" "$out/share/compiler-lab"
    makeWrapper ${kernel}/bin/coqc "$out/bin/coqc"
    makeWrapper ${kernel}/bin/coqchk "$out/bin/coqchk"
    ln -s ${wasmcert} "$out/wasmcert"
    ln -s ${kernel} "$out/kernel"
    cp ${../src/validation/wasm_proof/pins.json} "$out/share/compiler-lab/pins.json"
  ''
