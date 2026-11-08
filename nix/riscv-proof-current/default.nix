{
  pinsFile ? ./pins.json,
}:
let
  pinSource = builtins.path {
    path = pinsFile;
    name = "compiler-lab-riscv-pins.json";
  };
  pins = builtins.fromJSON (builtins.readFile pinSource);
  source =
    owner: repo: revision:
    let
      key = "${owner}/${repo}/${revision}";
    in
    builtins.fetchTree (
      {
        type = "github";
        inherit owner repo;
        rev = revision;
      }
      // (
        if builtins.hasAttr key pins.source_nar_hashes then
          { narHash = pins.source_nar_hashes.${key}; }
        else
          { }
      )
    );
  nixpkgsSource = source "NixOS" "nixpkgs" pins.nixpkgs.revision;
  pkgs = import nixpkgsSource { };
  sailSource = source "rems-project" "sail" pins.sail.revision;
  riscvSource = source "riscv" "sail-riscv" pins.sail_riscv.revision;
  librarySource = source "rems-project" "lean-sail" pins.sail_library.revision;
  leanSource = source "leanprover" "lean4" pins.lean.revision;
  sail = pkgs.ocamlPackages.sail.overrideAttrs (_: {
    version = pins.sail.version;
    src = sailSource;
    patches = [ ];
    doCheck = false;
  });
  lean = (pkgs.lean4.override { enableMimalloc = false; }).overrideAttrs (_: {
    version = "4.29.0";
    src = leanSource // {
      tag = pins.lean.revision;
    };
    patches = [ ];
    doCheck = false;
  });
  sailLibrary = pkgs.stdenv.mkDerivation {
    pname = "compiler-lab-riscv-sail-library";
    version = pins.sail_library.revision;
    src = librarySource;
    nativeBuildInputs = [ lean ];
    dontConfigure = true;
    buildPhase = ''
      runHook preBuild
      export HOME="$TMPDIR/home"
      mkdir -p "$HOME"
      lake build
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp -R . "$out/"
      runHook postInstall
    '';
  };
  configProject = pkgs.writeTextDir "CMakeLists.txt" ''
    cmake_minimum_required(VERSION 3.20)
    project(CompilerLabRiscvConfig NONE)
    add_subdirectory(${riscvSource}/config config)
  '';
  identities = pkgs.writeText "model-identities.json" (
    builtins.toJSON {
      schema = 1;
      inherit pins;
      sources = {
        nixpkgs = toString nixpkgsSource;
        sail = toString sailSource;
        sail_riscv = toString riscvSource;
        sail_library = toString librarySource;
        lean = toString leanSource;
      };
      tools = {
        sail = toString sail;
        lean = toString lean;
        sail_library = toString sailLibrary;
        z3 = toString pkgs.z3;
        cmake = toString pkgs.cmake;
        python = toString pkgs.python3;
      };
      model = "Lean_RV64D_executable";
      root_module = "LeanRV64DExecutable";
      library_relative_path = "model/.lake/build/lib/lean";
      sail_library_lean_path = "${sailLibrary}/.lake/build/lib/lean";
      compiler_policy = "Direct Lean, one process and one worker per module, in dependency order.";
    }
  );
in
pkgs.stdenv.mkDerivation {
  pname = "compiler-lab-riscv-current-canonical";
  version = pins.sail_riscv.revision;
  src = riscvSource;
  nativeBuildInputs = [
    sail
    lean
    pkgs.cmake
    pkgs.z3
    pkgs.python3
  ];
  dontConfigure = true;
  dontStrip = true;
  buildPhase = ''
    runHook preBuild
    export HOME="$TMPDIR/home"
    mkdir -p "$HOME" "$TMPDIR/evidence"
    cmake -S ${configProject} -B "$TMPDIR/config" 2>&1 | tee "$TMPDIR/evidence/config.log"
    ${pkgs.python3}/bin/python ${./generate.py} \
      --source "$PWD" --sail ${sail}/bin/sail --library ${sailLibrary} \
      --config "$TMPDIR/config/config/rv64d_v256_e64.json" \
      --output "$TMPDIR/generated" --evidence "$TMPDIR/evidence"
    ${pkgs.python3}/bin/python ${./compile_model.py} \
      --project "$TMPDIR/generated/Lean_RV64D_executable" \
      --lean ${lean}/bin/lean --library ${sailLibrary}/.lake/build/lib/lean \
      --evidence "$TMPDIR/evidence"
    ${lean}/bin/lean --version > "$TMPDIR/evidence/lean-version.txt"
    ${sail}/bin/sail --version > "$TMPDIR/evidence/sail-version.txt"
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    mkdir -p "$out/bin" "$out/model" "$out/evidence" "$out/recipe"
    cp -R "$TMPDIR/generated/Lean_RV64D_executable/." "$out/model/"
    cp -R "$TMPDIR/evidence/." "$out/evidence/"
    cp ${pinSource} "$out/pins.json"
    cp ${pinSource} "$out/recipe/pins.json"
    cp ${identities} "$out/identities.json"
    cp "$TMPDIR/config/config/rv64d_v256_e64.json" "$out/model-config.json"
    cp ${./default.nix} "$out/recipe/default.nix"
    cp ${./generate.py} "$out/recipe/generate.py"
    cp ${./compile_model.py} "$out/recipe/compile_model.py"
    cp ${configProject}/CMakeLists.txt "$out/recipe/CMakeLists.txt"
    ln -s ${lean}/bin/lean "$out/bin/lean"
    ln -s ${sail}/bin/sail "$out/bin/sail"
    runHook postInstall
  '';
}
