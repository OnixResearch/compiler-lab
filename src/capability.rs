//! Versioned capability discovery for external schedulers and users.
//!
//! The matrix keeps three different facts apart.
//! Compiled support comes from the dispatch and admission code.
//! Host tool presence comes from a PATH lookup on this machine.
//! Evidence from an actual verification run stays absent here.
//! This command never runs a lane, benchmark, or proof.

use crate::{lab, reduce};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand, ValueEnum};
use compiler_lab::validation::Checks;
use serde::Serialize;
use std::{collections::BTreeMap, fs, path::PathBuf};

pub(crate) const SCHEMA: u32 = 1;

const SCOPE: &str = concat!(
    "Compiled support is declared from the dispatch and admission code. ",
    "Host tool presence is a PATH lookup on this machine. ",
    "A present tool was not exercised. ",
    "No entry carries evidence from a verification run."
);

const UNVERIFIED: &str = "This command declared the entry from its dispatch and admission code. It did not run the entry.";

const NO_REFERENCE: &str = concat!(
    "No verified reference backend exists for this lane in reduce.rs. ",
    "Reduction needs one exact passing reference and one verified failing target."
);

#[derive(Args)]
pub struct Options {
    /// Write capabilities.json in this new output directory.
    #[arg(long)]
    pub out: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum OperationState {
    Supported,
    Unsupported,
}

#[derive(Debug, Serialize)]
struct Operation {
    operation: &'static str,
    state: OperationState,
    reason: &'static str,
}

#[derive(Debug, Serialize)]
struct Host {
    state: &'static str,
    detail: String,
    exercised: bool,
}

#[derive(Debug, Serialize)]
struct Dependency {
    id: &'static str,
    program: Option<&'static str>,
    purpose: &'static str,
    shared: bool,
    host: Host,
}

#[derive(Debug, Serialize)]
struct Selector {
    lane: &'static str,
    includes: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
struct Evidence {
    state: &'static str,
    detail: &'static str,
}

#[derive(Debug, Serialize)]
struct Backend {
    id: &'static str,
    lane: &'static str,
    tools: Vec<&'static str>,
    case_features: Vec<&'static str>,
    contract: &'static str,
    modes: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    compilation_profiles: Vec<&'static str>,
    reference_backends: Vec<String>,
    benchmark_families: Vec<&'static str>,
    operations: Vec<Operation>,
    evidence: Evidence,
}

#[derive(Debug, Serialize)]
struct BenchmarkFamily {
    id: &'static str,
    lanes: Vec<&'static str>,
    targets: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct BenchmarkFamilyFact {
    id: &'static str,
    lanes: &'static [&'static str],
    targets: &'static str,
}

#[derive(Debug, Serialize)]
struct Profile {
    id: &'static str,
    purpose: &'static str,
    tools: Vec<&'static str>,
    prerequisites: Vec<&'static str>,
    host_constraints: Vec<&'static str>,
    unsupported_case_features: Vec<&'static str>,
    restrictions: Vec<&'static str>,
    evidence: Evidence,
}

#[derive(Debug, Serialize)]
struct Matrix {
    schema: u32,
    lab_version: &'static str,
    scope: &'static str,
    tool_dependencies: Vec<Dependency>,
    selectors: Vec<Selector>,
    backends: Vec<Backend>,
    benchmark_families: Vec<BenchmarkFamily>,
    profiles: Vec<Profile>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    disabled_profiles: Vec<DisabledProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disabled_wasm_mode: Option<DisabledProfile>,
}

#[derive(Debug, Serialize)]
struct DisabledProfile {
    id: &'static str,
    required_feature: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct DependencyFact {
    id: &'static str,
    program: Option<&'static str>,
    purpose: &'static str,
}

const DEPENDENCIES: &[DependencyFact] = &[
    DependencyFact {
        id: "rustup",
        program: Some("rustup"),
        purpose: "Resolve the pinned Rust toolchain, rustc, and cargo.",
    },
    DependencyFact {
        id: "rustc",
        program: Some("rustc"),
        purpose: "Compile Rust for the Rust lane and Rust-producing checks.",
    },
    DependencyFact {
        id: "cargo",
        program: Some("cargo"),
        purpose: "Build Rust crates for several validation profiles.",
    },
    DependencyFact {
        id: "readelf",
        program: Some("readelf"),
        purpose: "Cross-check retained ELF headers and dynamic dependencies with GNU readelf.",
    },
    DependencyFact {
        id: "cargo-bisect-rustc",
        program: Some("cargo-bisect-rustc"),
        purpose: "Bisect a toolchain revision for the regression check.",
    },
    DependencyFact {
        id: "cc",
        program: Some("cc"),
        purpose: "Compile generated C for C, Bend, Lean, and Verilog work.",
    },
    DependencyFact {
        id: "wasm2c",
        program: Some("wasm2c"),
        purpose: "Translate exact Wasm modules to C for the wasm2c lane.",
    },
    DependencyFact {
        id: "cxx",
        program: Some("c++"),
        purpose: "Compile generated C++ for C++, Verilog, and Datalog work.",
    },
    DependencyFact {
        id: "zig",
        program: Some("zig"),
        purpose: "Compile the Zig lane and the Zig C-family drivers.",
    },
    DependencyFact {
        id: "go",
        program: Some("go"),
        purpose: "Compile the Go lane.",
    },
    DependencyFact {
        id: "javac",
        program: Some("javac"),
        purpose: "Compile the Java and Kotlin lanes.",
    },
    DependencyFact {
        id: "java",
        program: Some("java"),
        purpose: "Run Java and Kotlin bytecode.",
    },
    DependencyFact {
        id: "ocamlopt",
        program: Some("ocamlopt"),
        purpose: "Compile OCaml and extracted Rocq or F* programs.",
    },
    DependencyFact {
        id: "ocamlfind",
        program: Some("ocamlfind"),
        purpose: "Resolve OCaml packages for extraction lanes.",
    },
    DependencyFact {
        id: "ghc",
        program: Some("ghc"),
        purpose: "Compile the Haskell lane.",
    },
    DependencyFact {
        id: "node",
        program: Some("node"),
        purpose: "Run the JavaScript lane.",
    },
    DependencyFact {
        id: "swiftc",
        program: Some("swiftc"),
        purpose: "Compile the Swift lane.",
    },
    DependencyFact {
        id: "kotlinc",
        program: Some("kotlinc"),
        purpose: "Compile the Kotlin lane.",
    },
    DependencyFact {
        id: "bend",
        program: Some("bend"),
        purpose: "Type check and extract C for the Bend lane.",
    },
    DependencyFact {
        id: "coqc",
        program: Some("coqc"),
        purpose: "Check Rocq sources and extract OCaml.",
    },
    DependencyFact {
        id: "fstar",
        program: Some("fstar.exe"),
        purpose: "Verify F* sources and extract OCaml.",
    },
    DependencyFact {
        id: "lean",
        program: Some("lean"),
        purpose: "Check Lean sources and kernels.",
    },
    DependencyFact {
        id: "lake",
        program: Some("lake"),
        purpose: "Build Lean projects for several lanes and proofs.",
    },
    DependencyFact {
        id: "leanc",
        program: Some("leanc"),
        purpose: "Compile native Lean output.",
    },
    DependencyFact {
        id: "iverilog",
        program: Some("iverilog"),
        purpose: "Compile the Verilog lane module and testbench.",
    },
    DependencyFact {
        id: "vvp",
        program: Some("vvp"),
        purpose: "Run Icarus Verilog output.",
    },
    DependencyFact {
        id: "yosys",
        program: Some("yosys"),
        purpose: "Prove combinational equivalence over every input valuation.",
    },
    DependencyFact {
        id: "verilator",
        program: Some("verilator"),
        purpose: "Translate and compile the Verilog lane.",
    },
    DependencyFact {
        id: "souffle",
        program: Some("souffle"),
        purpose: "Interpret and compile the Datalog lane.",
    },
    DependencyFact {
        id: "swipl",
        program: Some("swipl"),
        purpose: "Run the SWI-Prolog lane.",
    },
    DependencyFact {
        id: "scryer-prolog",
        program: Some("scryer-prolog"),
        purpose: "Run the Scryer Prolog lane.",
    },
    DependencyFact {
        id: "tpl",
        program: Some("tpl"),
        purpose: "Run the Trealla Prolog lane.",
    },
    DependencyFact {
        id: "csc",
        program: Some("csc"),
        purpose: "Compile the CHICKEN lane.",
    },
    DependencyFact {
        id: "csi",
        program: Some("csi"),
        purpose: "Interpret the CHICKEN lane.",
    },
    DependencyFact {
        id: "python3",
        program: Some("python3"),
        purpose: "Run pinned Python drivers for proof and conformance work.",
    },
    DependencyFact {
        id: "git",
        program: Some("git"),
        purpose: "Read pinned checkouts for corpus and conformance work.",
    },
    DependencyFact {
        id: "cp",
        program: Some("cp"),
        purpose: "Copy conformance inputs.",
    },
    DependencyFact {
        id: "llvm-filecheck",
        program: None,
        purpose: "Check LLVM output. A run supplies --llvm-filecheck.",
    },
    DependencyFact {
        id: "llvm-config",
        program: None,
        purpose: "Report LLVM identity. A run supplies --llvm-config.",
    },
    DependencyFact {
        id: "lldb",
        program: Some("lldb"),
        purpose: "Inspect breakpoints and frames. A run supplies --debugger.",
    },
    DependencyFact {
        id: "charon",
        program: Some("charon"),
        purpose: "Produce LLBC snapshots and pipeline inputs.",
    },
    DependencyFact {
        id: "eurydice",
        program: Some("eurydice"),
        purpose: "Produce pipeline translation inputs.",
    },
    DependencyFact {
        id: "aeneas",
        program: Some("aeneas"),
        purpose: "Run the Aeneas pipeline stage.",
    },
    DependencyFact {
        id: "verus",
        program: Some("verus"),
        purpose: "Run Verus checks and produce VIR snapshots.",
    },
    DependencyFact {
        id: "scylla",
        program: Some("scylla"),
        purpose: "Record tool identity for the tools check.",
    },
    DependencyFact {
        id: "z3",
        program: Some("z3"),
        purpose: "Record solver identity for the tools check.",
    },
    DependencyFact {
        id: "uv",
        program: Some("uv"),
        purpose: "Run the repair harness environment.",
    },
    DependencyFact {
        id: "lynette",
        program: Some("lynette"),
        purpose: "Check repaired candidates.",
    },
    DependencyFact {
        id: "bash",
        program: Some("bash"),
        purpose: "Run sandboxed repair checker commands.",
    },
    DependencyFact {
        id: "patch",
        program: Some("patch"),
        purpose: "Apply candidates inside the repair sandbox.",
    },
    DependencyFact {
        id: "kani",
        program: Some("kani"),
        purpose: "Run bounded symbolic checks.",
    },
    DependencyFact {
        id: "kani-compiler",
        program: Some("kani-compiler"),
        purpose: "Record a Kani bundle identity.",
    },
    DependencyFact {
        id: "cbmc",
        program: Some("cbmc"),
        purpose: "Record a Kani bundle identity.",
    },
    DependencyFact {
        id: "goto-cc",
        program: Some("goto-cc"),
        purpose: "Record a Kani bundle identity.",
    },
    DependencyFact {
        id: "goto-instrument",
        program: Some("goto-instrument"),
        purpose: "Record a Kani bundle identity.",
    },
    DependencyFact {
        id: "clang",
        program: Some("clang"),
        purpose: "Produce LLVM translation inputs and link pinned native artifacts.",
    },
    DependencyFact {
        id: "alive-tv",
        program: Some("alive-tv"),
        purpose: "Check a C LLVM translation or an LLVM module relation.",
    },
    DependencyFact {
        id: "opt",
        program: Some("opt"),
        purpose: "Run a frozen LLVM optimization pipeline.",
    },
    DependencyFact {
        id: "llc",
        program: Some("llc"),
        purpose: "Generate native code from exact LLVM modules.",
    },
    DependencyFact {
        id: "rust-alive-tv",
        program: Some("rust-alive-tv"),
        purpose: "Check a Rust LLVM translation.",
    },
    DependencyFact {
        id: "docker",
        program: None,
        purpose: "Run the pinned binary checker image. A run supplies --runtime.",
    },
    DependencyFact {
        id: "ssh",
        program: Some("ssh"),
        purpose: "Run a target remotely over SSH.",
    },
    DependencyFact {
        id: "scp",
        program: Some("scp"),
        purpose: "Copy target files over SSH.",
    },
    DependencyFact {
        id: "nix",
        program: Some("nix"),
        purpose: "Prepare pinned proof closures.",
    },
    DependencyFact {
        id: "nix-store",
        program: Some("nix-store"),
        purpose: "Query a pinned proof closure.",
    },
    DependencyFact {
        id: "nix-instantiate",
        program: Some("nix-instantiate"),
        purpose: "Instantiate a pinned proof closure.",
    },
    DependencyFact {
        id: "relax-host",
        program: None,
        purpose: "Run the pinned Makepad Relax compiler and JIT. A run supplies --host from `nix build .#relax-host`.",
    },
];

#[derive(Debug, Clone, Copy)]
struct BackendFact {
    id: &'static str,
    lane: &'static str,
    tools: &'static [&'static str],
    modes: &'static [&'static str],
    reduction: Option<&'static str>,
    benchmark: bool,
    benchmark_families: &'static [&'static str],
}

const CASE_FEATURES: &[&str] = &[
    "scalar", "branch", "loop", "switch", "memory", "buffers", "schema-2",
];

const BACKENDS: &[BackendFact] = &[
    BackendFact {
        id: "clif",
        lane: "clif",
        tools: &[],
        modes: &[
            "clif-interpreter",
            "clif-none",
            "clif-speed",
            "clif-speed_and_size",
            "clif-checked-none",
            "clif-checked-speed",
            "clif-checked-speed_and_size",
        ],
        reduction: Some("clif-interpreter"),
        benchmark: true,
        benchmark_families: &["clif"],
    },
    BackendFact {
        id: "rust",
        lane: "rust",
        tools: &["rustup"],
        modes: &[
            "rustc-O0",
            "rustc-O2",
            "daemon-O0",
            "cg-clif-O0",
            "cg-clif-O2",
            "cg-gcc-O0",
            "cg-gcc-O2",
        ],
        reduction: Some("rustc-O0"),
        benchmark: true,
        benchmark_families: &["rust"],
    },
    BackendFact {
        id: "c",
        lane: "c",
        tools: &["cc"],
        modes: &["c-O0", "c-O2", "c-driver-O0", "c-driver-O2"],
        reduction: Some("c-o0"),
        benchmark: true,
        benchmark_families: &["c"],
    },
    BackendFact {
        id: "cpp",
        lane: "cpp",
        tools: &["cxx"],
        modes: &["cpp-O0", "cpp-O2", "cpp-driver-O0", "cpp-driver-O2"],
        reduction: Some("cpp-o0"),
        benchmark: true,
        benchmark_families: &["cpp"],
    },
    BackendFact {
        id: "zig",
        lane: "zig",
        tools: &["zig"],
        modes: &["zig-Debug", "zig-ReleaseSafe"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "go",
        lane: "go",
        tools: &["go"],
        modes: &["go-debug", "go-release"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "java",
        lane: "java",
        tools: &["javac", "java"],
        modes: &["java-interpreted", "java-default"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "swift",
        lane: "swift",
        tools: &["swiftc"],
        modes: &["swift-Onone", "swift-O"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "kotlin",
        lane: "kotlin",
        tools: &["kotlinc", "java"],
        modes: &["kotlin-no-optimize", "kotlin-default"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "ocaml",
        lane: "ocaml",
        tools: &["ocamlopt"],
        modes: &["ocaml-classic", "ocaml-O3"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "haskell",
        lane: "haskell",
        tools: &["ghc"],
        modes: &["haskell-O0", "haskell-O2"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "javascript",
        lane: "javascript",
        tools: &["node"],
        modes: &["javascript-node"],
        reduction: None,
        benchmark: true,
        benchmark_families: &["source"],
    },
    BackendFact {
        id: "bend",
        lane: "bend",
        tools: &["bend", "cc"],
        modes: &[
            "bend-typecheck",
            "bend-extract-c",
            "bend-native-c-O0",
            "bend-native-c-O2",
        ],
        reduction: None,
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "rocq",
        lane: "rocq",
        tools: &["coqc", "ocamlopt", "ocamlfind"],
        modes: &[
            "rocq-check",
            "rocq-extract-ocaml",
            "rocq-native-ocaml-classic",
            "rocq-native-ocaml-O3",
        ],
        reduction: None,
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "fstar",
        lane: "fstar",
        tools: &["fstar", "ocamlopt", "ocamlfind"],
        modes: &[
            "fstar-check",
            "fstar-extract-ocaml",
            "fstar-native-ocaml-classic",
            "fstar-native-ocaml-O3",
        ],
        reduction: None,
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "lean",
        lane: "lean",
        tools: &["lean", "lake", "leanc", "cc"],
        modes: &[
            "lean-kernel",
            "lean-interp",
            "lean-native-O0",
            "lean-native-O2",
        ],
        reduction: None,
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "verilog",
        lane: "verilog",
        tools: &["iverilog", "vvp", "verilator", "cxx"],
        modes: &[
            "verilog-icarus",
            "verilog-verilator-O0",
            "verilog-verilator-O3",
        ],
        reduction: Some("verilog-simulators"),
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "datalog",
        lane: "datalog",
        tools: &["souffle", "cxx"],
        modes: &["datalog-interpreted", "datalog-compiled"],
        reduction: None,
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "chicken",
        lane: "chicken",
        tools: &["csc", "csi"],
        modes: &[
            "chicken-csi",
            "chicken-O0",
            "chicken-O3",
            "chicken-O3-fixnum",
        ],
        reduction: None,
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "prolog",
        lane: "prolog",
        tools: &["swipl", "scryer-prolog", "tpl"],
        modes: &[
            "prolog-swi",
            "prolog-swi-O",
            "prolog-scryer",
            "prolog-trealla",
        ],
        reduction: None,
        benchmark: false,
        benchmark_families: &[],
    },
    BackendFact {
        id: "wasm",
        lane: "wasm",
        tools: &[],
        modes: &["wasm-cranelift", "wasm-winch", "wasm-spacewasm"],
        reduction: Some("wasm-cranelift"),
        benchmark: true,
        benchmark_families: &["wasm"],
    },
];

const SELECTORS: &[(&str, &[&str])] = &[
    ("both", &["clif", "rust"]),
    ("native", &["rust", "c", "cpp", "zig"]),
    (
        "all",
        &[
            "clif",
            "rust",
            "c",
            "cpp",
            "zig",
            "go",
            "java",
            "swift",
            "kotlin",
            "ocaml",
            "haskell",
            "javascript",
            "bend",
            "rocq",
            "fstar",
            "lean",
            "verilog",
            "datalog",
            "chicken",
            "prolog",
            "wasm",
        ],
    ),
];

const BENCHMARK_FAMILIES: &[BenchmarkFamilyFact] = &[
    BenchmarkFamilyFact {
        id: "rust",
        lanes: &["rust"],
        targets: "rustc-O0 and rustc-O2. Optional ra-jit and rustd candidates accept O0 only.",
    },
    BenchmarkFamilyFact {
        id: "c",
        lanes: &["c"],
        targets: "c-O0 and c-O2. The compiler matrix adds clang, gcc, tcc, and zig-cc.",
    },
    BenchmarkFamilyFact {
        id: "cpp",
        lanes: &["cpp"],
        targets: "cpp-O0 and cpp-O2. The compiler matrix adds clang++, g++, and zig-cpp.",
    },
    BenchmarkFamilyFact {
        id: "source",
        lanes: &[
            "swift",
            "kotlin",
            "go",
            "java",
            "zig",
            "ocaml",
            "haskell",
            "javascript",
        ],
        targets: "Source execution at the non-optimized mode. Each language adds its optimized mode except JavaScript.",
    },
    BenchmarkFamilyFact {
        id: "clif",
        lanes: &["clif"],
        targets: "Ordinary clif-none, clif-speed, and clif-speed_and_size. Checked names use clif-checked- with the same modes. Evidence capture adds measurement instrumentation.",
    },
    BenchmarkFamilyFact {
        id: "wasm",
        lanes: &["wasm"],
        targets: "wasm-cranelift and wasm-winch.",
    },
];

#[derive(Debug, Clone, Copy)]
struct ProfileFact {
    id: &'static str,
    purpose: &'static str,
    tools: &'static [&'static str],
    prerequisites: &'static [&'static str],
    host_constraints: &'static [&'static str],
    unsupported_case_features: &'static [&'static str],
    restrictions: &'static [&'static str],
}

const PROFILES: &[ProfileFact] = &[
    ProfileFact {
        id: "elf-facts",
        purpose: "Export bounded ELF facts and reviewed queries over an explicit input inventory.",
        tools: &["readelf"],
        prerequisites: &[
            "An elf-facts-v1 inventory or a complete retained report.",
            "GNU readelf 2.46 for independent header and dependency checks.",
        ],
        host_constraints: &["Unix process groups for bounded parser processes."],
        unsupported_case_features: &["Non-UTF-8 ELF names", "Sectionless dynamic ELF"],
        restrictions: &[
            "Input ELF files never execute and dependencies never resolve through ambient search paths.",
            "Provider rows are name matches, not observed loader bindings or ABI acceptance.",
            "The diagnostic profile has no admitted isolated loader runner.",
            "Incomplete facts, changed identities, and exhausted limits cannot pass.",
        ],
    },
    ProfileFact {
        id: "clif-checker",
        purpose: "Check native CLIF compilation, pressure and spill work, damaged allocations, and retained replay.",
        tools: &[],
        prerequisites: &[
            "The current compiler-lab executable.",
            "Ordinary and checked profiles at none, speed, and speed_and_size.",
        ],
        host_constraints: &["A supported host with native JIT execution."],
        unsupported_case_features: &[],
        restrictions: &[
            "The allocation checker checks virtual-register dataflow, not the complete compiler or final machine code.",
            "A disabled checker or a check that did not execute cannot pass.",
            "A checker pass cannot suppress a semantic mismatch.",
        ],
    },
    ProfileFact {
        id: "revisions",
        purpose: "Compare clean and retained compiler states across source edits.",
        tools: &["rustup", "cargo"],
        prerequisites: &[
            "A retained revision sequence with schema 1.",
            "Isolated daemon binaries under --daemon-tools.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &["Unknown internal options, features, and attributes report unsupported."],
    },
    ProfileFact {
        id: "cache-protocol",
        purpose: "Check cache publication models and recorded revision events.",
        tools: &[],
        prerequisites: &["A Stateright cache model with 2 through 3 actors and keys."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[],
    },
    ProfileFact {
        id: "mir",
        purpose: "Check MIR with the selected compiler and validation flags.",
        tools: &["rustup"],
        prerequisites: &[
            "The selected compiler and validation flags.",
            "A source edition from 2015 through 2024.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[],
    },
    ProfileFact {
        id: "conformance",
        purpose: "Execute Rust semantic fixtures or a pinned upstream suite.",
        tools: &[
            "rustup",
            "python3",
            "cp",
            "git",
            "llvm-filecheck",
            "llvm-config",
        ],
        prerequisites: &[
            "A clean Rust checkout at a full 40-character revision.",
            "A bootstrap configuration.",
            "A run supplies the LLVM FileCheck and llvm-config paths.",
        ],
        host_constraints: &[
            "A clean Rust checkout and a bootstrap configuration exist on the host.",
        ],
        unsupported_case_features: &[],
        restrictions: &[
            "An unwind requirement without panic-unwind support reports unsupported.",
            "A daemon Cranelift backend without the O2 unwind contract reports unsupported.",
            "An ignored test reports unsupported.",
        ],
    },
    ProfileFact {
        id: "regression",
        purpose: "Export and reproduce a saved compiler failure.",
        tools: &["rustup", "cargo-bisect-rustc"],
        prerequisites: &[
            "A saved failure bundle and its source.",
            "--source for the failure-kind predicate.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &["An absent cargo-bisect-rustc reports unavailable."],
    },
    ProfileFact {
        id: "corpus",
        purpose: "Compare check, build, and test results for pinned projects.",
        tools: &["git"],
        prerequisites: &["A manifest with schema 1 and pinned hashes."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[
            "A missing native dependency reports unavailable.",
            "An unsupported project feature reports unsupported.",
            "Resource and harness failures stay distinct.",
        ],
    },
    ProfileFact {
        id: "debugger",
        purpose: "Inspect actual breakpoints, local values, and stack frames.",
        tools: &["lldb"],
        prerequisites: &[
            "LLDB with the Python SB API.",
            "A run supplies --debugger and the target.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[
            "A failed version probe reports unavailable.",
            "Absent SB API observations report unsupported.",
        ],
    },
    ProfileFact {
        id: "source-fuzz",
        purpose: "Compile mutations of an explicit Rust source corpus.",
        tools: &["rustup"],
        prerequisites: &[
            "A manifest with schema 1.",
            "An edition from 2015 through 2024 and crate type bin, lib, or rlib.",
            "Attached flags only.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &["The campaign compiles only. Programs do not execute."],
    },
    ProfileFact {
        id: "process-net",
        purpose: "Check a finite process network against a compiled net and bounded channels.",
        tools: &[],
        prerequisites: &[
            "The embedded two-process, two-channel program or a retained program.",
            "A state limit for the finite search.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["A state search above --max-states"],
        restrictions: &[
            "The first fixture covers two processes and capacity one or two.",
            "The result is not a general translation theorem.",
            "A deadlock witness is a finite reachable state.",
        ],
    },
    ProfileFact {
        id: "incremental",
        purpose: "Measure repeated small-edit incremental builds across frontend job counts.",
        tools: &[],
        prerequisites: &[
            "A nightly compiler with --jobs-frontend.",
            "A generated case and a clean project per arm.",
            "Cargo incremental enabled in the dev profile.",
            "An optional prepared path dependency.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["A stable compiler", "A repeated job count"],
        restrictions: &[
            "The timing covers one crate and comment-only edits.",
            "The no-edit control must stay fresh.",
            "The prepared dependency must compile once.",
            "Per-unit peak memory is not process-tree RSS.",
            "A pass is not a whole-workspace speedup claim.",
        ],
    },
    ProfileFact {
        id: "mca",
        purpose: "Record llvm-mca estimates for one retained assembly block.",
        tools: &[],
        prerequisites: &[
            "A pinned llvm-mca 21.1.8 executable.",
            "The aarch64-apple-darwin triple and a listed CPU model.",
            "A Rust source with a no_mangle straight-line function.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["A branch or call in the block", "An unlisted CPU model"],
        restrictions: &[
            "The estimate covers one block under one CPU model.",
            "The return instruction ignores program counter updates.",
            "The estimate is not observed runtime or a semantic admission.",
        ],
    },
    ProfileFact {
        id: "self-profile",
        purpose: "Attach retained rustc self-profiles to a generated case.",
        tools: &[],
        prerequisites: &[
            "A nightly compiler with -Zself-profile.",
            "A pinned Measureme summarize executable.",
            "A generated case from 3 through 256 operations.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["A stable compiler", "A missing pinned reader"],
        restrictions: &[
            "The diagnostic compile is not the scored benchmark row.",
            "Self time is exclusive time from the reader.",
            "A changed profile, summary, reader, or toolchain is incomparable.",
        ],
    },
    ProfileFact {
        id: "guard-memory",
        purpose: "Check guarded-load hoisting against a frozen finite cache observer.",
        tools: &[],
        prerequisites: &[
            "The embedded guard-memory-v1 artifacts or supplied artifacts.",
            "A cache model with a guard-false probe sequence.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[
            "A public data or probe array",
            "A domain above --max-states",
        ],
        restrictions: &[
            "A pass is a finite regression result, not a compiler or hardware claim.",
            "A changed model or artifact digest is incomparable.",
        ],
    },
    ProfileFact {
        id: "matrix",
        purpose: "Run selected checks for several Rust backends.",
        tools: &["rustup"],
        prerequisites: &["All three GCC options for the cg-gcc backend."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[],
    },
    ProfileFact {
        id: "wasm2c",
        purpose: "Cross-check exact Wasm modules through wasm2c and native C.",
        tools: &["wasm2c", "cc"],
        prerequisites: &["The pinned WABT wasm2c build and runtime sources exist."],
        host_constraints: &[],
        unsupported_case_features: &["Tables, imports, and non-scalar trap profiles are deferred."],
        restrictions: &["The lance covers exact scalar and bounded-buffer modules."],
    },
    ProfileFact {
        id: "adapter-conformance",
        purpose: "Check adapter conformance fixtures against the retained manifest.",
        tools: &[],
        prerequisites: &["The conformance manifest and fixtures exist."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &["A missing or changed fixture is a non-success."],
    },
    ProfileFact {
        id: "repair-semantics",
        purpose: "Check repair-semantics workers against the frozen policy and cases.",
        tools: &[],
        prerequisites: &["The repair-semantics policy and fixtures exist."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &["The check does not prove arbitrary repair correctness."],
    },
    ProfileFact {
        id: "pipeline",
        purpose: "Compare the Charon and Eurydice pipeline with rustc and replay or reduce retained stage failures.",
        tools: &["charon", "eurydice", "aeneas", "lake", "cc"],
        prerequisites: &[
            "--aeneas requires --aeneas-project and --aeneas-lake.",
            "--recheck and --reduce need a retained pipeline report.",
            "--reduce needs a Charon crash or a C execution disagreement.",
        ],
        host_constraints: &["The selected pipeline checkouts exist on the host."],
        unsupported_case_features: &[],
        restrictions: &[
            "An absent pipeline tool reports unavailable.",
            "Only Charon crashes and C execution disagreements have stage reducers.",
            "Reduced source mappings remain tool supplied and unverified.",
        ],
    },
    ProfileFact {
        id: "snapshots",
        purpose: "Capture or compare versioned MIR snapshots.",
        tools: &["charon", "verus"],
        prerequisites: &[
            "A producer choice of mir, charon, or verus.",
            "A versioned snapshot schema.",
        ],
        host_constraints: &["The selected producer checkouts exist on the host."],
        unsupported_case_features: &[],
        restrictions: &["An absent producer binary reports unavailable."],
    },
    ProfileFact {
        id: "tools",
        purpose: "Record identities for the external compiler and proof tools.",
        tools: &[
            "charon", "eurydice", "aeneas", "scylla", "verus", "lean", "lake", "z3",
        ],
        prerequisites: &["The selected checkout paths exist."],
        host_constraints: &["The selected tool checkouts exist on the host."],
        unsupported_case_features: &[],
        restrictions: &["An unavailable tool reports unavailable."],
    },
    ProfileFact {
        id: "ecosystem",
        purpose: "Drive Verus and Vermilion external runners.",
        tools: &["python3", "cargo", "verus"],
        prerequisites: &[
            "A Vermilion root and spec project.",
            "The external runner script.",
        ],
        host_constraints: &["The Vermilion checkout and its Python environment exist on the host."],
        unsupported_case_features: &[],
        restrictions: &["An unavailable runner reports unavailable."],
    },
    ProfileFact {
        id: "provenance",
        purpose: "Attribute front-end drift across two toolchain cells.",
        tools: &["verus", "charon", "cargo"],
        prerequisites: &["VIR and LLBC fingerprints before and after the change."],
        host_constraints: &[
            "Both toolchain cells and their checkout fingerprints exist on the host.",
        ],
        unsupported_case_features: &[],
        restrictions: &["A failed tool probe reports unavailable."],
    },
    ProfileFact {
        id: "oracle-matrix",
        purpose: "Ask runtime, Verus, and Lean about each generated mutant.",
        tools: &["cargo", "rustup", "rustc"],
        prerequisites: &[
            "A spec project and Vermilion root unless --replay runs.",
            "A witness with --replay.",
        ],
        host_constraints: &["The spec project and Vermilion checkout exist on the host."],
        unsupported_case_features: &[],
        restrictions: &["Outcomes report as named unsupported or unavailable classes."],
    },
    ProfileFact {
        id: "repair",
        purpose: "Run external proof repair and recheck each candidate.",
        tools: &["uv", "rustup", "lake", "lynette", "bash", "patch"],
        prerequisites: &[
            "A frozen repair contract and harness.",
            "The --originals manifest.",
            "Installed repair sandbox policies.",
        ],
        host_constraints: &["The repair sandbox policies are installed on the host."],
        unsupported_case_features: &[],
        restrictions: &[
            "The frozen contract stays protected unless --allow-implementation-repair runs.",
        ],
    },
    ProfileFact {
        id: "repair-protocol",
        purpose: "Check repair acceptance models, verifier event traces, and the production admission refinement.",
        tools: &[],
        prerequisites: &["The production admission core and a Stateright repair acceptance model."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[],
    },
    ProfileFact {
        id: "build-system",
        purpose: "Compare optional Rust build systems with direct Cargo products.",
        tools: &[],
        prerequisites: &[
            "Setup schema 1 with absolute tool paths.",
            "An adapter, profile, and source.",
        ],
        host_constraints: &["Mantle requires x86_64 Linux."],
        unsupported_case_features: &[],
        restrictions: &["Mantle reports unavailable off x86_64 Linux."],
    },
    ProfileFact {
        id: "statement-audit",
        purpose: "Audit frozen Lean statements with isolated SemantEq checks.",
        tools: &[],
        prerequisites: &[
            "A frozen manifest with schema isolated-shadow-v1.",
            "Lean 4.30 pins from setup.json and an installed sandbox.",
        ],
        host_constraints: &["The host supplies the pinned Lean 4.30 tools and the repair sandbox."],
        unsupported_case_features: &[],
        restrictions: &["A generated Lean 4.33 case and the repair corpus report unsupported."],
    },
    ProfileFact {
        id: "assembly-proof",
        purpose: "Check final AArch64 bytes with a fresh HOL kernel.",
        tools: &["nix"],
        prerequisites: &[
            "--proofs-root.",
            "Setup schema 2 with pinned nixpkgs, HOL, and s2n sources.",
        ],
        host_constraints: &["The scripted artifact targets AArch64."],
        unsupported_case_features: &["schema-2"],
        restrictions: &[
            "The loop theorem covers only AArch64 without buffers.",
            "Buffer claims and each contract admission stay separate.",
        ],
    },
    ProfileFact {
        id: "verus-artifact",
        purpose: "Connect a checked Verus function to exact rustc bytes and HOL proofs.",
        tools: &["rustup", "verus"],
        prerequisites: &[
            "A pinned Verus version and commit with libexec/verus/version.json.",
            "An AArch64 host target.",
        ],
        host_constraints: &["The host target is AArch64."],
        unsupported_case_features: &["schema-2"],
        restrictions: &[
            "Scalar arguments only.",
            "The contract predicate must use one of three fixed forms.",
        ],
    },
    ProfileFact {
        id: "riscv-proof",
        purpose: "Check exact RISC-V bytes with the pinned Sail Lean model.",
        tools: &["python3", "nix"],
        prerequisites: &[
            "--proofs-root or --case.",
            "A pinned Sail proof library in the Nix store.",
        ],
        host_constraints: &["The pinned Sail proof library comes from the Nix store."],
        unsupported_case_features: &["buffers", "contracts", "schema-2"],
        restrictions: &[
            "General branches and loops lack a proof.",
            "Four-byte instructions and the final RISC-V return bound the claim.",
        ],
    },
    ProfileFact {
        id: "wasm-proof",
        purpose: "Check exact Core Wasm bytes with the pinned WasmCert model.",
        tools: &["python3", "nix", "nix-store", "nix-instantiate"],
        prerequisites: &["--proofs-root.", "A pinned WasmCert closure."],
        host_constraints: &["The pinned WasmCert proof closure comes from Nix."],
        unsupported_case_features: &["buffers", "contracts", "memory", "schema-2"],
        restrictions: &[
            "An absent proof closure reports unavailable.",
            "A loop step reports unsupported, because its replay grows past the budget.",
            "A switch with a label span below 256 reports unsupported.",
            "A case with two branch or switch steps reports unsupported.",
        ],
    },
    ProfileFact {
        id: "llvm-pair",
        purpose: "Admit caller-supplied LLVM IR pairs under one versioned relation.",
        tools: &[],
        prerequisites: &["The request names both modules and one relation."],
        host_constraints: &[],
        unsupported_case_features: &["loops", "memory", "externals", "bitcode"],
        restrictions: &[
            "A body with a branch, a phi, or a memory access reports unsupported.",
            "An unpermitted external call reports unsupported.",
            "A bitcode module reports unsupported, because the profile reads textual IR.",
            "An admitted pair stays unsupported, because this host has no independent pair checker.",
        ],
    },
    ProfileFact {
        id: "mm0-certificate",
        purpose: "Check caller-frozen MM0 certificates with the pinned parser-enabled mm0-c.",
        tools: &["nix", "nix-store", "nix-instantiate"],
        prerequisites: &[
            "--request or --replay.",
            "--tools-root with the canonical closure from nix/setup-mm0-certificate.py.",
        ],
        host_constraints: &["The profile pins checker binary digests for x86_64-linux only."],
        unsupported_case_features: &[],
        restrictions: &[
            "Only ngraph-ir/0 ngraph-i64/0 graphs with input, const, i64.add, i64.mul, and i64.xor nodes.",
            "ngraph-cert/0 FoldAddConstants and ngraph-cert/3 CancelSharedXor certificates.",
            "An accepted certificate is model-level evidence and grants no Lean or deployment authority.",
        ],
    },
    ProfileFact {
        id: "llvm-translation",
        purpose: "Compare exact rustc and C LLVM optimization inputs.",
        tools: &["clang", "alive-tv", "rust-alive-tv"],
        prerequisites: &["Producer and checker LLVM major versions match."],
        host_constraints: &["The producer and checker share one LLVM major version."],
        unsupported_case_features: &[],
        restrictions: &[
            "A nonconcrete u64 ABI entry reports unsupported.",
            "A producer and checker LLVM major mismatch reports unsupported.",
            "An absent masked shift reports unsupported.",
        ],
    },
    ProfileFact {
        id: "optimization-pilot",
        purpose: "Run a retained graph and LLVM optimization pilot with separate claim edges.",
        tools: &["alive-tv", "opt", "llc", "clang"],
        prerequisites: &[
            "A frozen optimization-pilot-v1 contract.",
            "A producer bundle with graphs, a certificate, and emitted modules.",
            "Alive2 and LLVM tools that report the contract's exact LLVM release.",
        ],
        host_constraints: &["The frozen target must run natively on the host."],
        unsupported_case_features: &["guards", "facts", "f32-graphs", "chained-certificates"],
        restrictions: &[
            "Graphs outside Input, Const, and wrapping Add, Sub, Mul, and Xor report unsupported.",
            "A certificate rule other than fold-add-constants or cancel-shared-xor reports unsupported.",
            "An absent checker leaves the LLVM relation unknown, so no candidate becomes eligible.",
            "Native results are concrete observations. Identical machine code is no runtime improvement.",
        ],
    },
    ProfileFact {
        id: "binary-proof",
        purpose: "Check a pinned static RISC-V binary with the upstream Rocq kernel.",
        tools: &["python3", "docker"],
        prerequisites: &[
            "--fetch or --proofs-root.",
            "The pinned checker image and 132-byte ELF.",
        ],
        host_constraints: &["The pinned checker runs in a container runtime."],
        unsupported_case_features: &[],
        restrictions: &[
            "Candidate bytes must match the pinned binary.",
            "An absent Python 3 or runtime reports unavailable.",
        ],
    },
    ProfileFact {
        id: "lifecycle",
        purpose: "Check process lifecycle models and event traces with native Rust.",
        tools: &[],
        prerequisites: &["A finite process model and trace schema 1."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[],
    },
    ProfileFact {
        id: "isolation",
        purpose: "Check filesystem and network isolation with native Rust probes.",
        tools: &[],
        prerequisites: &["Installed repair sandbox policies."],
        host_constraints: &["The repair sandbox policies are installed on the host."],
        unsupported_case_features: &[],
        restrictions: &[],
    },
    ProfileFact {
        id: "kani",
        purpose: "Check bounded symbolic properties with a pinned Kani verifier.",
        tools: &[
            "kani",
            "kani-compiler",
            "cbmc",
            "goto-cc",
            "goto-instrument",
            "rustup",
        ],
        prerequisites: &["An authenticated Kani release bundle and toolchain pin."],
        host_constraints: &["The host supports the pinned Kani verifier."],
        unsupported_case_features: &[],
        restrictions: &[
            "64-bit integers, edition 2021, 4 steps, a loop limit of 4, 32 switch arms, and 16 buffer words bound the claim.",
            "An unsupported host reports unsupported.",
        ],
    },
    ProfileFact {
        id: "terrane",
        purpose: "Compare pinned Terrane arithmetic and record fresh local proofs.",
        tools: &["rustup", "verus"],
        prerequisites: &["Setup schema 1 with absolute paths and a pinned rustc commit."],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[],
    },
    ProfileFact {
        id: "memory",
        purpose: "Check memory validity before native compiler comparisons.",
        tools: &["rustup"],
        prerequisites: &[
            "A date-pinned nightly toolchain.",
            "Matching detector, reference, and candidate hosts.",
        ],
        host_constraints: &["The detector, reference, and candidate hosts match."],
        unsupported_case_features: &[],
        restrictions: &[
            "A host mismatch reports unsupported.",
            "An ASAN host without support reports unsupported.",
        ],
    },
    ProfileFact {
        id: "relibc",
        purpose: "Compare host libc and static relibc with bounded C checks.",
        tools: &["cc"],
        prerequisites: &[
            "An authenticated static sysroot manifest and its files.",
            "A native x86_64 or AArch64 Linux host.",
        ],
        host_constraints: &["The host is native x86_64 or AArch64 Linux."],
        unsupported_case_features: &[],
        restrictions: &["An absent native target reports unsupported."],
    },
    ProfileFact {
        id: "relax",
        purpose: "Compare scalar cases under a pinned Relax host with the evaluator and rustc.",
        tools: &["relax-host", "rustup"],
        prerequisites: &[
            "The pinned host package and its identity manifest.",
            "A native x86_64 Linux host.",
        ],
        host_constraints: &["The host is native x86_64 Linux."],
        unsupported_case_features: &["buffers", "contracts"],
        restrictions: &[
            "An execution counts only with Relax's runtime marker, this run's nonce, and the driver's compile summary.",
            "The interpreter profile reports unsupported where the host refuses it.",
            "Runs report requested tiers; the driver reports no per-function tier.",
            "Failure reduction is unsupported; a failure keeps its complete retained subject.",
        ],
    },
    ProfileFact {
        id: "relax-live",
        purpose: "Run bounded live-update scenarios under a pinned Relax host against Noble's corpus.",
        tools: &["relax-host", "rustup"],
        prerequisites: &[
            "The pinned host package and its identity manifest.",
            "Noble's live-update corpus, schema noble-live-update-corpus/v1.",
            "A native x86_64 Linux host.",
        ],
        host_constraints: &["The host is native x86_64 Linux."],
        unsupported_case_features: &[],
        restrictions: &[
            "A frozen Relax profile governs every classification.",
            "Noble's ownership scenario reports unsupported, without a run.",
            "Timing and memory samples are bounded observations, not benchmarks.",
        ],
    },
    ProfileFact {
        id: "json-schema",
        purpose: "Compare generated Rust deserialization with an independent JSON Schema validator.",
        tools: &[],
        prerequisites: &[
            "The typify and jsonschema crates pinned in Cargo.lock.",
            "A Rust toolchain and a temporary Cargo project.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["Full JSON Schema compliance"],
        restrictions: &[
            "The corpus is finite and recorded.",
            "A known typify limit stays recorded as a mismatch.",
        ],
    },
    ProfileFact {
        id: "sql-rust",
        purpose: "Compare generated query Rust rows with SQLite.",
        tools: &[],
        prerequisites: &[
            "A SQLite command and a Rust toolchain.",
            "One fixed table and query.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["Arbitrary SQL"],
        restrictions: &["Injected SQL starts a new comparison."],
    },
    ProfileFact {
        id: "hermetic-llvm",
        purpose: "Compare host and pinned clang IR, objects, links, and output on three C cases.",
        tools: &["clang"],
        prerequisites: &[
            "A pinned LLVM root with opt, llc, and llvm-link.",
            "A raw clang driver for the pinned toolchain.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["Bazel hermetic builds"],
        restrictions: &[
            "The lane checks build reproducibility, not compiler correctness.",
            "Executable bytes stay recorded without an equality claim.",
        ],
    },
    ProfileFact {
        id: "jvm",
        purpose: "Compare the native Rust reference with the pinned JVM codegen backend.",
        tools: &["java", "cargo"],
        prerequisites: &[
            "A built rustc_codegen_jvm checkout and cargo-jvm.",
            "The backend nightly with rustc-dev.",
        ],
        host_constraints: &["A completed cargo jvm setup."],
        unsupported_case_features: &["Unsupported backend features"],
        restrictions: &[
            "The lane stays default-off.",
            "A mismatch marks the case unverified.",
        ],
    },
    ProfileFact {
        id: "target",
        purpose: "Compile and execute an explicit target through a named runner.",
        tools: &["cc", "ssh", "scp"],
        prerequisites: &[
            "A target sysroot, linker, and runner.",
            "An isolated SSH endpoint for remote runs.",
        ],
        host_constraints: &["A remote run uses the selected SSH endpoint."],
        unsupported_case_features: &[],
        restrictions: &[
            "The mode and target matrix bounds each run.",
            "A Wasm fixture needs Wasmtime.",
        ],
    },
    ProfileFact {
        id: "vein-equiv",
        purpose: "Independently audit a Vein Lean 4 equivalence certificate and optional Kani harness.",
        tools: &["lean"],
        prerequisites: &[
            "A Vein EquivCerts.lean certificate file via --cert.",
            "A Lean 4 executable on PATH, $HOME/.elan/bin/lean, or --lean-bin.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[
            "Certificates containing sorry, admit, axiom, unsafe, implemented_by, extern, or native_decide fail closed.",
            "Every declared theorem must depend strictly on propext, Classical.choice, and Quot.sound.",
            "When --kani-harness is given without kani on PATH, rustc checks syntax and fails if --require-kani is set.",
        ],
    },
    ProfileFact {
        id: "rtl-equivalence",
        purpose: "Check external combinational RTL against a frozen signed-scale contract.",
        tools: &["yosys", "iverilog", "vvp"],
        prerequisites: &[
            "A reference RTL closure and one or more candidate closures.",
            "A Yosys equivalence route with an Icarus simulation cross-check.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["buffered-rtl", "sequential-rtl", "contracts"],
        restrictions: &[
            "The initial fragment supports one 64-bit signed right shift.",
            "The result is not a Lean or HOL kernel proof.",
        ],
    },
    ProfileFact {
        id: "rtl-synthesis",
        purpose: "Synthesize admitted combinational RTL and retain comparable measurements.",
        tools: &["yosys", "iverilog", "vvp"],
        prerequisites: &[
            "A reference RTL closure and one or more candidate closures.",
            "The Yosys simulation models for internal cells.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[
            "buffered-rtl",
            "sequential-rtl",
            "timing-constraints",
            "fpga-part",
        ],
        restrictions: &[
            "The initial fragment supports one 64-bit signed right shift.",
            "Generic cell and wire counts are measurements. Mapped site use, routed timing, and power remain unsupported.",
        ],
    },
    ProfileFact {
        id: "rtl-comparison",
        purpose: "Compare admitted synthesis measurements under one comparability key.",
        tools: &[],
        prerequisites: &[
            "One admitted baseline synthesis bundle.",
            "One or more admitted candidate synthesis bundles.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[
            "mapped-site-use",
            "routed-timing",
            "power-estimate",
            "cross-device-ranking",
        ],
        restrictions: &[
            "Generic cell and wire counts are synthesis estimates at one implementation stage.",
            "A changed contract, cell model, module, parameter set, target, or stage prevents the comparison.",
        ],
    },
    ProfileFact {
        id: "semantic-coverage",
        purpose: "Search for concrete inputs that execute each generated-program location.",
        tools: &[],
        prerequisites: &[
            "A case program with schema 1.",
            "A positive witness-search evaluation budget.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["unreachability-proof", "solver-backed-search"],
        restrictions: &[
            "A location without a witness stays unresolved. This profile proves no unreachability.",
            "The search enumerates boundaries and targeted mutations. It runs no solver.",
        ],
    },
    ProfileFact {
        id: "hardware",
        purpose: "Validate versioned hardware contracts and supplied evidence receipts.",
        tools: &[],
        prerequisites: &[
            "A hardware manifest with schema 1.",
            "An evidence receipt for admission.",
        ],
        host_constraints: &[],
        unsupported_case_features: &[],
        restrictions: &[
            "The command does not execute a simulator, solver, checker, or device.",
            "A supplied device identity is not remote attestation.",
        ],
    },
    ProfileFact {
        id: "rtl-protocol",
        purpose: "Check single-clock ready/valid and FIFO transition contracts at a finite bound.",
        tools: &["yosys"],
        prerequisites: &[
            "A versioned transition contract with a declared bound.",
            "Candidate RTL and a formal harness that exposes each property.",
        ],
        host_constraints: &[],
        unsupported_case_features: &["sequential-rtl", "multi-clock", "induction"],
        restrictions: &[
            "The result is one bounded SAT check, not an unbounded or kernel proof.",
            "The initial design state is arbitrary and the harness monitors start at zero.",
        ],
    },
];

/// Return whether one lane selector includes one concrete backend.
fn lane_includes(lane: lab::Lane, id: &str) -> bool {
    match id {
        "clif" => lane.includes_clif(),
        "rust" => lane.includes_rust(),
        "c" => lane.includes_c(),
        "cpp" => lane.includes_cpp(),
        "zig" => lane.includes_zig(),
        "go" => lane.includes_go(),
        "java" => lane.includes_java(),
        "swift" => lane.includes_swift(),
        "kotlin" => lane.includes_kotlin(),
        "ocaml" => lane.includes_ocaml(),
        "haskell" => lane.includes_haskell(),
        "javascript" => lane.includes_javascript(),
        "bend" => lane.includes_bend(),
        "rocq" => lane.includes_rocq(),
        "fstar" => lane.includes_fstar(),
        "lean" => lane.includes_lean(),
        "verilog" => lane.includes_verilog(),
        "datalog" => lane.includes_datalog(),
        "chicken" => lane.includes_chicken(),
        "prolog" => lane.includes_prolog(),
        "wasm" => lane.includes_wasm(),
        _ => false,
    }
}

fn host(fact: &DependencyFact, users: usize) -> Dependency {
    let (state, detail) = match fact.program {
        Some(program) => match compiler_lab::validation::find_tool(program) {
            Ok(path) => (
                "present",
                format!("The host holds the tool at {}.", path.display()),
            ),
            Err(error) => ("absent", absent_detail(program, &format!("{error:#}"))),
        },
        None => (
            "not_probed",
            "A run supplies this program or path explicitly.".to_owned(),
        ),
    };
    Dependency {
        id: fact.id,
        program: fact.program,
        purpose: fact.purpose,
        shared: users > 1,
        host: Host {
            state,
            detail,
            exercised: false,
        },
    }
}

fn operation(operation: &'static str, state: OperationState, reason: &'static str) -> Operation {
    Operation {
        operation,
        state,
        reason,
    }
}

fn backend(fact: &BackendFact) -> Backend {
    let references = fact
        .reduction
        .map(|_| reduce::reference_names(lane_by_id(fact.id), false))
        .unwrap_or_default();
    let (reduction_state, reduction_reason) = if fact.reduction.is_some() {
        (
            OperationState::Supported,
            "reduce.rs selects a verified reference for this lane.",
        )
    } else {
        (OperationState::Unsupported, NO_REFERENCE)
    };
    let (benchmark_state, benchmark_reason) = if fact.benchmark {
        (
            OperationState::Supported,
            "benchmark.rs builds at least one target for this lane.",
        )
    } else {
        (
            OperationState::Unsupported,
            "The benchmark command builds no target for this lane.",
        )
    };
    let operations = vec![
        operation(
            "campaign_execution",
            OperationState::Supported,
            if fact.id == "clif" {
                "Ordinary and checked profiles retain normal semantic comparisons. Checked modes also retain actual allocation-checker evidence."
            } else {
                "The campaign dispatch includes this lane."
            },
        ),
        operation(
            "replay_execution",
            OperationState::Supported,
            if fact.id == "clif" {
                "Replay repeats the saved profile and checks retained CLIF, compiler, settings, target, and code identity."
            } else {
                "Replay repeats the saved lane configuration."
            },
        ),
        operation("reduction", reduction_state, reduction_reason),
        operation("benchmark", benchmark_state, benchmark_reason),
    ];
    Backend {
        id: fact.id,
        lane: fact.lane,
        tools: fact.tools.to_vec(),
        case_features: CASE_FEATURES.to_vec(),
        contract: "accepted_ignored",
        modes: fact
            .modes
            .iter()
            .copied()
            .filter(|mode| *mode != "wasm-spacewasm" || cfg!(feature = "spacewasm"))
            .collect(),
        compilation_profiles: if fact.id == "clif" {
            vec!["ordinary", "checked"]
        } else {
            Vec::new()
        },
        reference_backends: references,
        benchmark_families: fact.benchmark_families.to_vec(),
        operations,
        evidence: Evidence {
            state: "unverified",
            detail: UNVERIFIED,
        },
    }
}

fn lane_by_id(id: &str) -> lab::Lane {
    match id {
        "clif" => lab::Lane::Clif,
        "rust" => lab::Lane::Rust,
        "c" => lab::Lane::C,
        "cpp" => lab::Lane::Cpp,
        "zig" => lab::Lane::Zig,
        "go" => lab::Lane::Go,
        "java" => lab::Lane::Java,
        "swift" => lab::Lane::Swift,
        "kotlin" => lab::Lane::Kotlin,
        "ocaml" => lab::Lane::Ocaml,
        "haskell" => lab::Lane::Haskell,
        "javascript" => lab::Lane::Javascript,
        "bend" => lab::Lane::Bend,
        "rocq" => lab::Lane::Rocq,
        "fstar" => lab::Lane::Fstar,
        "lean" => lab::Lane::Lean,
        "verilog" => lab::Lane::Verilog,
        "datalog" => lab::Lane::Datalog,
        "chicken" => lab::Lane::Chicken,
        "prolog" => lab::Lane::Prolog,
        "wasm" => lab::Lane::Wasm,
        _ => lab::Lane::Clif,
    }
}

/// Return the dispatch subcommand names of the validation checks.
fn validation_subcommands() -> Vec<String> {
    let command = Checks::augment_subcommands(clap::Command::new("validate"));
    command
        .get_subcommands()
        .map(|sub| sub.get_name().to_owned())
        .collect()
}

fn matrix() -> Matrix {
    let mut users: BTreeMap<&'static str, usize> = BTreeMap::new();
    for fact in BACKENDS {
        for tool in fact.tools {
            *users.entry(tool).or_default() += 1;
        }
    }
    for fact in PROFILES {
        for tool in fact.tools {
            *users.entry(tool).or_default() += 1;
        }
    }
    Matrix {
        schema: SCHEMA,
        lab_version: env!("CARGO_PKG_VERSION"),
        scope: SCOPE,
        tool_dependencies: DEPENDENCIES
            .iter()
            .map(|fact| host(fact, users.get(fact.id).copied().unwrap_or(0)))
            .collect(),
        selectors: SELECTORS
            .iter()
            .map(|(lane, includes)| Selector {
                lane,
                includes: includes.to_vec(),
            })
            .collect(),
        backends: BACKENDS.iter().map(backend).collect(),
        benchmark_families: BENCHMARK_FAMILIES
            .iter()
            .map(|family| BenchmarkFamily {
                id: family.id,
                lanes: family.lanes.to_vec(),
                targets: family.targets,
            })
            .collect(),
        profiles: PROFILES
            .iter()
            .filter(|fact| {
                !compiler_lab::validation::DISABLED_CHECKS
                    .iter()
                    .any(|(id, _)| *id == fact.id)
            })
            .map(|fact| Profile {
                id: fact.id,
                purpose: fact.purpose,
                tools: fact.tools.to_vec(),
                prerequisites: fact.prerequisites.to_vec(),
                host_constraints: fact.host_constraints.to_vec(),
                unsupported_case_features: fact.unsupported_case_features.to_vec(),
                restrictions: fact.restrictions.to_vec(),
                evidence: Evidence {
                    state: "unverified",
                    detail: UNVERIFIED,
                },
            })
            .collect(),
        disabled_profiles: compiler_lab::validation::DISABLED_CHECKS
            .iter()
            .map(|&(id, required_feature)| DisabledProfile {
                id,
                required_feature,
            })
            .collect(),
        disabled_wasm_mode: (!cfg!(feature = "spacewasm")).then_some(DisabledProfile {
            id: "wasm-spacewasm",
            required_feature: "spacewasm",
        }),
    }
}

/// Reject a stale inventory before it reaches any consumer.
fn verify(matrix: &Matrix) -> Result<()> {
    let selectors: Vec<&str> = SELECTORS.iter().map(|(lane, _)| *lane).collect();
    let mut lanes: Vec<String> = lab::Lane::value_variants()
        .iter()
        .map(|lane| lane.to_possible_value().unwrap().get_name().to_owned())
        .filter(|name| !selectors.contains(&name.as_str()))
        .collect();
    lanes.sort();
    let mut backends: Vec<String> = matrix
        .backends
        .iter()
        .map(|backend| backend.id.to_owned())
        .collect();
    backends.sort();
    ensure!(
        backends == lanes,
        "The capability backend table and the lane dispatch differ"
    );
    let mut profiles: Vec<String> = matrix
        .profiles
        .iter()
        .map(|profile| profile.id.to_owned())
        .collect();
    profiles.sort();
    let mut checks = validation_subcommands();
    checks.sort();
    ensure!(
        profiles == checks,
        "The capability profile table and the validation dispatch differ: \
         profiles {profiles:?} and checks {checks:?}"
    );
    let declared: Vec<&str> = DEPENDENCIES.iter().map(|fact| fact.id).collect();
    for tool in matrix
        .backends
        .iter()
        .flat_map(|backend| backend.tools.iter())
        .chain(
            matrix
                .profiles
                .iter()
                .flat_map(|profile| profile.tools.iter()),
        )
    {
        ensure!(
            declared.contains(tool),
            "The capability table references an undeclared tool"
        );
    }
    for selector in &matrix.selectors {
        let lane = lab::Lane::value_variants()
            .iter()
            .copied()
            .find(|value| value.to_possible_value().unwrap().get_name() == selector.lane)
            .with_context(|| format!("The selector {} is not a lane", selector.lane))?;
        for backend in &matrix.backends {
            ensure!(
                selector.includes.contains(&backend.id) == lane_includes(lane, backend.id),
                "The selector {} disagrees with the lane dispatch on {}",
                selector.lane,
                backend.id
            );
        }
    }
    Ok(())
}

pub fn run(options: Options) -> Result<bool> {
    let matrix = matrix();
    verify(&matrix)?;
    let bytes = serde_json::to_vec_pretty(&matrix)?;
    if let Some(out) = &options.out {
        ensure!(
            !out.exists(),
            "The output path already exists at {}, so the command needs another path",
            out.display()
        );
        fs::create_dir_all(out)
            .with_context(|| format!("The output directory is not usable at {}", out.display()))?;
        let path = out.join("capabilities.json");
        fs::write(&path, &bytes)
            .with_context(|| format!("Write the capabilities file at {}", path.display()))?;
    }
    let mut stdout = std::io::stdout().lock();
    std::io::Write::write_all(&mut stdout, &bytes)?;
    std::io::Write::write_all(&mut stdout, b"\n")?;
    Ok(true)
}

/// The matrix names the probe error without the lane prefix.
fn absent_detail(program: &str, error: &str) -> String {
    let prefix = format!("The tool {program} is unavailable. ");
    error.strip_prefix(&prefix).unwrap_or(error).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::benchmark;
    use compiler_lab::evaluator::Step;
    use compiler_lab::validation::wasm_proof;

    fn concrete_lanes() -> Vec<String> {
        let selectors: Vec<&str> = SELECTORS.iter().map(|(lane, _)| *lane).collect();
        <lab::Lane as clap::ValueEnum>::value_variants()
            .iter()
            .map(|lane| {
                clap::ValueEnum::to_possible_value(lane)
                    .unwrap()
                    .get_name()
                    .to_owned()
            })
            .filter(|name| !selectors.contains(&name.as_str()))
            .collect()
    }

    /// Every concrete lane has exactly one backend entry.
    #[test]
    fn the_backend_table_lists_every_concrete_lane() {
        let mut expected = concrete_lanes();
        expected.sort();
        let mut actual: Vec<String> = BACKENDS.iter().map(|fact| fact.id.to_owned()).collect();
        actual.sort();
        assert_eq!(actual, expected, "The capability backend table drifted");
        let matrix = matrix();
        for backend in &matrix.backends {
            assert!(
                matches!(backend.lane, "clif" | "rust" | "wasm") || backend.id == backend.lane,
                "{} names its lane as {}",
                backend.id,
                backend.lane
            );
        }
    }

    /// Every selector lists exactly the backends that its dispatch predicate includes.
    #[test]
    fn the_selector_table_matches_lane_inclusion() {
        for (lane, declared) in SELECTORS {
            let lane = <lab::Lane as clap::ValueEnum>::value_variants()
                .iter()
                .copied()
                .find(|value| {
                    clap::ValueEnum::to_possible_value(value)
                        .unwrap()
                        .get_name()
                        == *lane
                })
                .expect("The selector lane exists");
            for fact in BACKENDS {
                assert_eq!(
                    declared.contains(&fact.id),
                    lane_includes(lane, fact.id),
                    "The {lane:?} selector disagrees on {}",
                    fact.id
                );
            }
        }
    }

    /// Reduction support and references come from the reduce dispatch.
    #[test]
    fn the_reduction_table_matches_the_reference_selection() {
        for fact in BACKENDS {
            let references = reduce::reference_names(lane_by_id(fact.id), false);
            assert_eq!(
                fact.reduction.is_some(),
                !references.is_empty(),
                "{} disagrees with the reduce reference selection",
                fact.id
            );
            if let Some(reference) = fact.reduction {
                assert_eq!(
                    references,
                    vec![reference.to_owned()],
                    "{} names a different reference",
                    fact.id
                );
            }
        }
    }

    /// Benchmark support and families come from the benchmark target selection.
    #[test]
    fn the_benchmark_table_matches_the_target_selection() {
        for fact in BACKENDS {
            let targets = benchmark::capability_targets(lane_by_id(fact.id));
            let mut actual: Vec<&str> = targets.iter().map(|(family, _)| *family).collect();
            actual.sort_unstable();
            actual.dedup();
            assert_eq!(
                fact.benchmark,
                !actual.is_empty(),
                "{} disagrees with the benchmark target selection",
                fact.id
            );
            assert_eq!(
                fact.benchmark_families, actual,
                "{} names different benchmark families",
                fact.id
            );
            assert!(
                targets.iter().all(|(_, name)| !name.is_empty()),
                "{} produced an unnamed target",
                fact.id
            );
        }
    }

    /// Every validation subcommand has one profile entry and no entry is stale.
    #[test]
    fn the_profile_table_lists_every_validation_subcommand() {
        let mut expected = validation_subcommands();
        expected.extend(
            compiler_lab::validation::DISABLED_CHECKS
                .iter()
                .map(|(name, _)| (*name).to_owned()),
        );
        expected.sort();
        let mut actual: Vec<String> = PROFILES.iter().map(|fact| fact.id.to_owned()).collect();
        actual.sort();
        assert_eq!(actual, expected, "The capability profile table drifted");
    }

    /// Every referenced tool exists once in the dependency table.
    #[test]
    fn every_referenced_tool_dependency_exists() {
        let mut unique = std::collections::BTreeSet::new();
        for fact in DEPENDENCIES {
            assert!(unique.insert(fact.id), "The dependency {} repeats", fact.id);
        }
        let ids: Vec<&str> = DEPENDENCIES.iter().map(|fact| fact.id).collect();
        for tool in BACKENDS
            .iter()
            .flat_map(|fact| fact.tools.iter())
            .chain(PROFILES.iter().flat_map(|fact| fact.tools.iter()))
        {
            assert!(ids.contains(tool), "The tool {tool} is not declared");
            assert!(
                DEPENDENCIES.iter().any(|fact| fact.id == *tool),
                "The tool {tool} is absent"
            );
        }
    }

    /// The shared flag names each dependency with more than one user.
    #[test]
    fn the_shared_tool_flag_matches_the_users() {
        let matrix = matrix();
        for dependency in &matrix.tool_dependencies {
            let users = BACKENDS
                .iter()
                .filter(|fact| fact.tools.contains(&dependency.id))
                .count()
                + PROFILES
                    .iter()
                    .filter(|fact| fact.tools.contains(&dependency.id))
                    .count();
            assert_eq!(
                dependency.shared,
                users > 1,
                "The shared flag for {} disagrees with {users} users",
                dependency.id
            );
        }
    }

    /// The Wasm proof restriction comes from its admission function.
    #[test]
    fn the_wasm_proof_restriction_matches_its_admission() {
        let profile = PROFILES
            .iter()
            .find(|fact| fact.id == "wasm-proof")
            .expect("The Wasm proof profile exists");
        assert_eq!(
            profile.unsupported_case_features,
            ["buffers", "contracts", "memory", "schema-2"]
        );
        let mut observed = compiler_lab::case::generate(1, 8);
        observed.schema = compiler_lab::case::OBSERVED_SCHEMA;
        assert_eq!(
            wasm_proof::unsupported_case_detail(&observed),
            Some(wasm_proof::UNSUPPORTED_SCHEMA_DETAIL),
            "A case schema 2 case must stay refused"
        );
        let mut base = compiler_lab::case::generate(1, 8);
        let loop_index = base
            .steps
            .iter()
            .position(|step| matches!(step, Step::Loop { .. }))
            .expect("A generated case holds a loop step");
        let loop_step = base.steps[loop_index].clone();
        assert_eq!(
            wasm_proof::unsupported_case_detail(&base),
            Some(wasm_proof::UNSUPPORTED_LOOP_DETAIL),
            "A loop case must stay refused"
        );
        base.steps.remove(loop_index);
        let first_branch = base
            .steps
            .iter()
            .position(|step| matches!(step, Step::Branch { .. }))
            .expect("A generated case holds a branch step");
        let branch_step = base.steps[first_branch].clone();
        let two_splits = base.clone();
        assert_eq!(
            wasm_proof::unsupported_case_detail(&two_splits),
            Some(wasm_proof::UNSUPPORTED_SPLIT_DETAIL),
            "Two branch steps must stay refused"
        );
        base.steps
            .retain(|step| !matches!(step, Step::Branch { .. }));
        base.steps.insert(0, branch_step);
        assert!(
            wasm_proof::unsupported_case_detail(&base).is_none(),
            "A scalar case must stay admitted"
        );
        let mut buffers = base.clone();
        let mut contract = base.clone();
        let mut memory = base.clone();
        let mut scalar_only = base.clone();
        scalar_only
            .steps
            .retain(|step| matches!(step, Step::Scalar { .. }));
        let mut dense = scalar_only.clone();
        let mut sparse = scalar_only.clone();
        buffers.buffers = Some(compiler_lab::case::Buffers {
            input: vec![0],
            output_len: 1,
        });
        contract.contract = Some(compiler_lab::case_contract::Contract {
            precondition: "\\x y:int64. T".to_owned(),
            predicate: "\\x y:int64. T".to_owned(),
            proof: Vec::new(),
        });
        memory.steps.push(Step::Load { index: 0 });
        dense.steps.push(Step::Switch {
            cases: vec![(0, compiler_lab::integer::Op::Add, 0)],
            default: (compiler_lab::integer::Op::Add, 0),
        });
        sparse.steps.push(Step::Switch {
            cases: vec![
                (0, compiler_lab::integer::Op::Add, 0),
                (300, compiler_lab::integer::Op::Add, 0),
            ],
            default: (compiler_lab::integer::Op::Add, 0),
        });
        for case in [buffers, contract, memory] {
            assert_eq!(
                wasm_proof::unsupported_case_detail(&case),
                Some(wasm_proof::UNSUPPORTED_CASE_DETAIL),
                "The admission and the inventory disagree"
            );
        }
        assert_eq!(
            wasm_proof::unsupported_case_detail(&dense),
            Some(wasm_proof::UNSUPPORTED_SWITCH_DETAIL),
            "A branch-table switch must stay refused"
        );
        assert!(
            wasm_proof::unsupported_case_detail(&sparse).is_none(),
            "An equality-chain switch must stay admitted"
        );
        let mut switch_with_branch = sparse.clone();
        switch_with_branch.steps.push(Step::branch(
            compiler_lab::evaluator::Condition::Equal,
            0,
            compiler_lab::integer::Op::Add,
            compiler_lab::integer::Op::Sub,
            0,
        ));
        assert_eq!(
            wasm_proof::unsupported_case_detail(&switch_with_branch),
            Some(wasm_proof::UNSUPPORTED_SPLIT_DETAIL),
            "A switch with a second split must stay refused"
        );
        let mut switch_with_loop = sparse.clone();
        switch_with_loop.steps.push(loop_step);
        assert_eq!(
            wasm_proof::unsupported_case_detail(&switch_with_loop),
            Some(wasm_proof::UNSUPPORTED_LOOP_DETAIL),
            "A switch with a loop step must stay refused"
        );
    }

    /// The matrix keeps compiled support, host presence, and run evidence apart.
    #[test]
    fn compiled_host_and_evidence_facts_stay_distinct() {
        let matrix = matrix();
        for dependency in &matrix.tool_dependencies {
            assert!(!dependency.host.exercised, "A PATH lookup exercised a tool");
            assert!(
                ["present", "absent", "not_probed"].contains(&dependency.host.state),
                "The host state {} is unknown",
                dependency.host.state
            );
        }
        for backend in &matrix.backends {
            assert_eq!(backend.evidence.state, "unverified");
            for operation in &backend.operations {
                assert!(
                    !operation.reason.is_empty(),
                    "{} lacks a reason",
                    backend.id
                );
                if matches!(operation.state, OperationState::Unsupported) {
                    assert!(
                        !matches!(
                            operation.operation,
                            "campaign_execution" | "replay_execution"
                        ),
                        "{} claims to support {}",
                        backend.id,
                        operation.operation
                    );
                }
            }
        }
        assert_eq!(matrix.schema, SCHEMA);
    }

    /// A resolved case type keeps its owned value in a temporary.
    #[test]
    fn the_matrix_serializes_with_one_schema_version() {
        let value = serde_json::to_value(matrix()).expect("The matrix serializes");
        assert_eq!(value["schema"], SCHEMA);
        assert_eq!(value["backends"].as_array().unwrap().len(), BACKENDS.len());
        assert_eq!(
            value["profiles"].as_array().unwrap().len(),
            validation_subcommands().len()
        );
    }
}
