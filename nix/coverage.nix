{
  lib,
  stdenv,
  cargo-llvm-cov,
  package,
  toolchain,
}:
let
  host = stdenv.hostPlatform.rust.rustcTarget;
  llvmTools = "${toolchain}/lib/rustlib/${host}/bin";
  # The parity check pins this version, because source regions can differ between versions.
  expectedCargoLlvmCov = "0.8.5";
in
package.overrideAttrs (previous: {
  pname = "compiler-lab-coverage-parity";
  nativeBuildInputs = (previous.nativeBuildInputs or [ ]) ++ [ cargo-llvm-cov ];
  doCheck = false;
  dontFixup = true;

  # The package retains its pinned compiler, source fileset, and vendored Cargo inputs.
  # cargo-llvm-cov selects dependency instrumentation. Do not set global coverage flags.
  buildPhase = ''
    runHook preBuild
    set -o pipefail
    actual="$(cargo llvm-cov --version | grep -oE '[0-9]+\.[0-9]+\.[0-9]+')"
    if [ "$actual" != "${expectedCargoLlvmCov}" ]; then
      echo "cargo-llvm-cov is $actual, but the parity check pins ${expectedCargoLlvmCov}" >&2
      exit 1
    fi
    export CARGO_LLVM_COV_TARGET_DIR="$TMPDIR/coverage-target"
    export CARGO_LLVM_COV_SETUP=no
    export CARGO_PROFILE_DEV_DEBUG=0
    export CARGO_PROFILE_TEST_DEBUG=0
    export LLVM_COV="${llvmTools}/llvm-cov"
    export LLVM_PROFDATA="${llvmTools}/llvm-profdata"
    export COMPILER_LAB_COVERAGE_EVIDENCE="$TMPDIR/coverage-evidence"
    export COMPILER_LAB_COVERAGE_BINARY="$CARGO_LLVM_COV_TARGET_DIR/${host}/debug/compiler-lab"
    mkdir -p "$COMPILER_LAB_COVERAGE_EVIDENCE"
    unset RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
    unset CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER
    unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS LLVM_PROFILE_FILE

    cargo llvm-cov run --locked --offline --bin compiler-lab --target ${lib.escapeShellArg host} \
      --dep-coverage cranelift-codegen,cranelift-frontend --json --skip-functions \
      --output-path "$COMPILER_LAB_COVERAGE_EVIDENCE/build-coverage.json" -- --version \
      2>&1 | tee "$COMPILER_LAB_COVERAGE_EVIDENCE/build.log"
    cargo llvm-cov test --locked --offline --no-clean --json --skip-functions \
      --output-path "$COMPILER_LAB_COVERAGE_EVIDENCE/test-coverage.json" \
      --test coverage_parity --target ${lib.escapeShellArg host} --dep-coverage cranelift-codegen,cranelift-frontend \
      -- --ignored --exact coverage_parity --test-threads=1 \
      2>&1 | tee "$COMPILER_LAB_COVERAGE_EVIDENCE/test.log"
    runHook postBuild
  '';

  installPhase = ''
    runHook preInstall
    mkdir -p "$out/bin" "$out/evidence"
    cp "$COMPILER_LAB_COVERAGE_BINARY" "$out/bin/compiler-lab"
    cp -R "$COMPILER_LAB_COVERAGE_EVIDENCE/." "$out/evidence/"
    runHook postInstall
  '';

  meta = previous.meta // {
    description = "Exact LLVM source-entry parity for isolated workers and source fixtures";
  };
})
