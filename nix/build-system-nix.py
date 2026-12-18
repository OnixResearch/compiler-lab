"""Acquire pinned Nix inputs and the common Rust compiler."""

import json
import os
from pathlib import Path
import platform
import shutil
import subprocess


PINS = Path(__file__).resolve().parents[1] / "src/validation/build_system/nix-pins.json"


def setup(args, root):
    root = Path(root).resolve()
    state = root / "nix"
    state.mkdir(parents=True, exist_ok=True)
    pins = json.loads(PINS.read_text())
    if pins["schema"] != 1 or args.toolchain != pins["rust"]:
        raise RuntimeError("Nix setup needs the pinned Rust version " + pins["rust"])
    if args.target is None:
        machines = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64"}
        systems = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu"}
        try:
            args.target = machines[platform.machine()] + "-" + systems[platform.system()]
        except KeyError:
            raise RuntimeError("The Nix campaign supports native Linux and Darwin hosts only")
    bootstrap = shutil.which("nix")
    if not bootstrap:
        raise RuntimeError("Nix setup needs an installed Nix executable and a usable local store")
    records = []
    environment = os.environ.copy()
    environment["NIX_PATH"] = ""
    environment["NIX_USER_CONF_FILES"] = "/dev/null"
    environment["NIX_REMOTE"] = "daemon"

    def command(argv):
        result = subprocess.run([str(x) for x in argv], env=environment,
                                text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        records.append({"argv": [str(x) for x in argv], "status": result.returncode,
                        "stdout": result.stdout, "stderr": result.stderr})
        (state / "commands.json").write_text(json.dumps(records, indent=2) + "\n")
        if result.returncode:
            raise RuntimeError("Nix setup failed. See " + str(state / "commands.json"))
        return result.stdout

    sources = {}
    identities = {"nix-bootstrap": command([bootstrap, "--version"]).strip()}
    selected = {"nixpkgs", "rust-overlay"} | (set(args.adapters) & {"crane", "crate2nix", "naersk"})
    for name in sorted(selected):
        pin = pins["sources"][name]
        url = "github:{}/{}/{}".format(pin["owner"], pin["repo"], pin["rev"])
        if "narHash" in pin:
            from urllib.parse import quote
            url += "?narHash=" + quote(pin["narHash"], safe="")
        data = json.loads(command([bootstrap, "--extra-experimental-features", "nix-command flakes",
                                   "flake", "prefetch", "--json", url]))
        path = data["storePath"]
        if "narHash" in pin and data["hash"] != pin["narHash"]:
            raise RuntimeError("Nix source hash differs for " + name)
        sources[name] = path
        identities[name] = json.dumps({"rev": pin["rev"], "narHash": data["hash"]}, sort_keys=True)
    q = json.dumps
    native = bool(set(args.adapters) & {"buck2", "bazel", "bazel-rules-rs"})
    buck = "buck2" in args.adapters
    optional = {}
    if native:
        optional.update({
            "native-runtime": '''pkgs.buildEnv {
              name = "compiler-lab-native-test-runtime";
              paths = [ pkgs.bash pkgs.coreutils pkgs.gnused pkgs.gnugrep
                        pkgs.findutils pkgs.file pkgs.zip pkgs.unixtools.ps pkgs.git ];
              pathsToLink = [ "/bin" ];
            }''',
            "native-cc": "pkgs.stdenv.cc",
            "native-cc-bintools": "pkgs.stdenv.cc.bintools",
        })
    if buck:
        optional.update({
            "native-clang": "pkgs.llvmPackages.clang",
            "native-lld": "pkgs.llvmPackages.lld",
            "native-llvm": "pkgs.llvmPackages.llvm",
            "native-bintools": "pkgs.llvmPackages.bintools",
        })
    optional_expression = "\n".join(f"{name} = {value};" for name, value in optional.items())
    expression = '''let
      pkgs = import (builtins.toPath %s) {
        overlays = [ (import (builtins.toPath %s)) ];
        config = {};
      };
      compiler = pkgs.rust-bin.stable.%s.minimal.override {
        targets = [ %s ];
      };
    in { toolchain = compiler; nix = pkgs.nix; shell = pkgs.bash; %s %s }
    ''' % (q(sources["nixpkgs"]), q(sources["rust-overlay"]), q(pins["rust"]), q(args.target),
           ('crate2nix = pkgs.callPackage (builtins.toPath ' + q(sources["crate2nix"]) + ') { cargo = compiler; };')
           if "crate2nix" in selected else "", optional_expression)
    path = state / "setup.nix"
    path.write_text(expression)
    tools = {}
    for attr in ["toolchain", "nix", "shell"] + (["crate2nix"] if "crate2nix" in selected else []) + list(optional):
        data = json.loads(command([bootstrap, "--extra-experimental-features", "nix-command flakes",
                                   "build", "--json", "--out-link", state / attr, "--file", path, attr]))
        if not isinstance(data, list) or len(data) != 1:
            raise RuntimeError("Nix setup returned an unsupported build report")
        output = Path(data[0]["outputs"]["out"])
        if attr in optional:
            tools[attr] = str(output)
        else:
            name = "nix-toolchain" if attr == "toolchain" else "nix-shell" if attr == "shell" else attr
            executable = "bash" if attr == "shell" else attr
            tools[name] = str(output if attr == "toolchain" else output / "bin" / executable)
        if attr == "toolchain":
            identities["rustc"] = command([output / "bin/rustc", "-vV"])
            identities["cargo"] = command([output / "bin/cargo", "-Vv"])
    compiler_root = Path(tools["nix-toolchain"])
    identities["nix"] = command([tools["nix"], "--version"]).strip()
    identities["nix-shell"] = command([tools["nix-shell"], "--version"]).splitlines()[0]
    identities["nix-store-dir"] = command([tools["nix"], "--extra-experimental-features",
                                           "nix-command", "eval", "--raw", "--expr", "builtins.storeDir"]).strip()
    if identities["nix-store-dir"] != "/nix/store":
        raise RuntimeError("This campaign needs the standard /nix/store with owned GC roots")
    if "crate2nix" in tools:
        identities["crate2nix-executable"] = command([tools["crate2nix"], "--version"]).strip()
    return {"sources": sources, "tools": tools, "identities": identities,
            "toolchain": str(compiler_root)}
