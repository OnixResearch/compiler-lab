// System-link build for the z3-sys bindings.
//
// This patched copy keeps the crate identity and Rust API of z3-sys 0.8.1, but
// it does not compile the vendored Z3 4.12.1 source. The caller supplies the Z3
// header and library with Z3_SYS_Z3_HEADER, LIBRARY_PATH, and Z3_SYS_Z3_LIB.

use std::env;

fn main() {
    let header = env::var("Z3_SYS_Z3_HEADER")
        .expect("set Z3_SYS_Z3_HEADER to the z3.h of the system Z3");
    println!("cargo:rerun-if-env-changed=Z3_SYS_Z3_HEADER");

    let out_path = std::path::PathBuf::from(env::var("OUT_DIR").unwrap());
    for name in [
        "ast_kind",
        "ast_print_mode",
        "decl_kind",
        "error_code",
        "goal_prec",
        "param_kind",
        "parameter_kind",
        "sort_kind",
        "symbol_kind",
    ] {
        let mut enum_bindings = bindgen::Builder::default()
            .header(&header)
            .parse_callbacks(Box::new(bindgen::CargoCallbacks))
            .generate_comments(false)
            .rustified_enum(format!("Z3_{}", name))
            .allowlist_type(format!("Z3_{}", name));
        if env::var("TARGET").unwrap() == "wasm32-unknown-emscripten" {
            enum_bindings = enum_bindings.clang_arg(format!(
                "--sysroot={}/upstream/emscripten/cache/sysroot",
                env::var("EMSDK").expect("$EMSDK env var missing. Is emscripten installed?")
            ));
        }
        enum_bindings
            .generate()
            .expect("Unable to generate bindings")
            .write_to_file(out_path.join(format!("{}.rs", name)))
            .expect("Couldn't write bindings!");
    }

    for path in env::var("LIBRARY_PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|path| !path.is_empty())
    {
        println!("cargo:rustc-link-search=native={}", path);
    }
    let library = env::var("Z3_SYS_Z3_LIB").unwrap_or_else(|_| "z3".to_string());
    println!("cargo:rustc-link-lib=dylib={}", library);
    println!("cargo:rustc-link-lib=dylib=c++");
}
