"""Pinned Buck2 and Bazel setup, plus build-file generation without child processes."""

import ast
import base64
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import struct
import sys
import urllib.request

PINS_PATH = Path(__file__).resolve().parents[1] / "src/validation/build_system/buck-bazel-pins.json"


def download(url, destination, digest):
    destination = Path(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    temporary = destination.with_suffix(".download")
    with urllib.request.urlopen(url) as source, temporary.open("wb") as output:
        shutil.copyfileobj(source, output)
    actual = hashlib.sha256(temporary.read_bytes()).hexdigest()
    if actual != digest:
        temporary.unlink()
        raise RuntimeError(f"Pinned SHA256 mismatch for {url}: {actual}")
    temporary.replace(destination)


def native_build_id(path):
    """Read bounded ELF notes or a thin Mach-O LC_UUID, without loading the binary."""
    with Path(path).open("rb") as stream:
        length = os.fstat(stream.fileno()).st_size

        def read_at(offset, size):
            if offset < 0 or size < 0 or size > 1024 * 1024 or offset + size > length:
                raise RuntimeError("Native object range is invalid or exceeds 1 MiB")
            stream.seek(offset)
            data = stream.read(size)
            if len(data) != size:
                raise RuntimeError("Native object is truncated")
            return data

        magic = read_at(0, 4)
        if magic == b"\x7fELF":
            ident = read_at(0, 16)
            if ident[4] not in (1, 2) or ident[5] not in (1, 2):
                raise RuntimeError("Unsupported ELF class or byte order")
            wide = ident[4] == 2
            endian = "<" if ident[5] == 1 else ">"
            header = read_at(0, 64 if wide else 52)

            def number(data, offset, kind):
                return struct.unpack_from(endian + kind, data, offset)[0]

            phoff = number(header, 32 if wide else 28, "Q" if wide else "I")
            shoff = number(header, 40 if wide else 32, "Q" if wide else "I")
            phsize, phnum, shsize, shnum = struct.unpack_from(endian + "HHHH", header, 54 if wide else 42)
            notes = set()
            for offset, size, count, minimum, section in [
                (phoff, phsize, phnum, 56 if wide else 32, False),
                (shoff, shsize, shnum, 64 if wide else 40, True),
            ]:
                if not count:
                    continue
                if size < minimum:
                    raise RuntimeError("Native object table entry is truncated")
                table = read_at(offset, size * count)
                for index in range(count):
                    entry = table[index * size:(index + 1) * size]
                    if number(entry, 4 if section else 0, "I") != (7 if section else 4):
                        continue
                    start = number(entry, (24 if wide else 16) if section else (8 if wide else 4), "Q" if wide else "I")
                    size_offset = (32 if wide else 20) if section else (32 if wide else 16)
                    notes.add((start, number(entry, size_offset, "Q" if wide else "I")))
            if sum(size for _, size in notes) > 1024 * 1024:
                raise RuntimeError("Native object notes exceed 1 MiB")
            identities = set()
            for offset, size in notes:
                data = read_at(offset, size)
                cursor = 0
                while cursor < len(data):
                    if len(data) - cursor < 12:
                        if any(data[cursor:]):
                            raise RuntimeError("Native object note is truncated")
                        break
                    namesize, descsize, kind = struct.unpack_from(endian + "III", data, cursor)
                    name_start = cursor + 12
                    desc_start = name_start + ((namesize + 3) & ~3)
                    end = desc_start + ((descsize + 3) & ~3)
                    if end > len(data):
                        raise RuntimeError("Native object note exceeds its bounds")
                    if kind == 3 and data[name_start:name_start + namesize] == b"GNU\0":
                        if not 0 < descsize <= 256:
                            raise RuntimeError("Native object build ID has an invalid length")
                        identities.add(data[desc_start:desc_start + descsize].hex())
                    cursor = end
            if len(identities) != 1:
                raise RuntimeError("Native object needs one unambiguous GNU build ID")
            return identities.pop()
        formats = {
            b"\xce\xfa\xed\xfe": ("<", 28),
            b"\xcf\xfa\xed\xfe": ("<", 32),
            b"\xfe\xed\xfa\xce": (">", 28),
            b"\xfe\xed\xfa\xcf": (">", 32),
        }
        if magic not in formats:
            raise RuntimeError("Native build ID needs ELF or thin Mach-O")
        endian, header_size = formats[magic]
        header = read_at(0, header_size)
        count, size = struct.unpack_from(endian + "II", header, 16)
        commands = read_at(header_size, size)
        if count > size // 8:
            raise RuntimeError("Native object load-command count exceeds its bounds")
        cursor = 0
        identities = []
        for _ in range(count):
            if cursor + 8 > len(commands):
                raise RuntimeError("Native object load command is truncated")
            kind, command_size = struct.unpack_from(endian + "II", commands, cursor)
            if command_size < 8 or cursor + command_size > len(commands):
                raise RuntimeError("Native object load command exceeds its bounds")
            if kind == 0x1B:
                if command_size != 24:
                    raise RuntimeError("Native object UUID command has an invalid length")
                identities.append(commands[cursor + 8:cursor + 24].hex())
            cursor += command_size
        if cursor != len(commands) or len(identities) != 1:
            raise RuntimeError("Native object needs exactly one Mach-O UUID")
        return identities[0]


def buck2_runtime_identity(version, revision, executable_blake3, build_id=None):
    text = version.removesuffix("\n")
    if text == f"buck2 {revision}":
        return "source-revision", revision
    dated = re.fullmatch(r"buck2 [0-9]{4}-[0-9]{2}-[0-9]{2}-([0-9a-f]{40})", text)
    if dated and dated.group(1) == revision:
        return "source-revision", revision
    match = re.fullmatch(r"buck2 ([0-9a-f]+) <(exe-hash|build-id)>", text)
    if not match:
        raise RuntimeError("The Buck2 executable has an unsupported version form")
    value, kind = match.groups()
    expected = executable_blake3 if kind == "exe-hash" else build_id
    if expected is None or value != expected:
        raise RuntimeError(f"The Buck2 {kind} does not match the native executable")
    return kind, value


def buck2_release_binding(metadata, pin, asset_name, asset_digest):
    if metadata.get("tag_name") != pin["release"] or metadata.get("target_commitish") != pin["revision"]:
        raise RuntimeError("The Buck2 release metadata does not match the pinned source identity")
    assets = [asset for asset in metadata.get("assets", []) if asset.get("name") == asset_name]
    if len(assets) != 1 or assets[0].get("digest") != f"sha256:{asset_digest}":
        raise RuntimeError("The Buck2 release asset metadata does not match its pinned SHA256")


def setup(args, root):
    selected = set(args.adapters) & {"buck2", "bazel", "bazel-rules-rs"}
    result = {"sources": {}, "tools": {}, "identities": {}}
    if not selected:
        return result
    pins = json.loads(PINS_PATH.read_text())
    if args.toolchain != pins["rust"]:
        raise RuntimeError(f"Buck2 and Bazel need Rust {pins['rust']}")
    root = Path(root).resolve()
    compiler = Path(args.compiler_root).resolve()
    rustc = compiler / "bin/rustc"
    cargo = compiler / "bin/cargo"
    identity = subprocess.check_output([str(rustc), "-vV"], text=True)
    if f"release: {pins['rust']}\n" not in identity:
        raise RuntimeError("The compiler root does not match the pinned Rust release")
    host = next(line.removeprefix("host: ") for line in identity.splitlines() if line.startswith("host: "))
    if args.target != host:
        raise RuntimeError("Buck2 and Bazel currently support native Linux and Darwin targets only")
    python = shutil.which("python3")
    if not python:
        raise RuntimeError("Python 3 is absent")
    result["tools"]["buck-bazel-python"] = str(Path(python).resolve())
    result["tools"]["buck-bazel-generator"] = str(Path(__file__).resolve())
    result["identities"]["buck-bazel-rustc"] = identity
    result["identities"]["buck-bazel-host"] = host
    result["identities"]["buck-bazel-pins-sha256"] = hashlib.sha256(PINS_PATH.read_bytes()).hexdigest()
    declared = args.declared_tools
    runtime = Path(declared["native-runtime"])
    native_tools = {
        "buck-bazel-runtime-env": runtime / "bin/env",
        "buck-bazel-shell": Path(declared["nix-shell"]),
        "buck-bazel-cc": Path(declared["native-cc"]) / "bin/cc",
        "buck-bazel-cc-linker": Path(declared["native-cc-bintools"]) / "bin/ld",
    }
    runtime_commands = ["bash", "env", "mkdir", "dirname", "ln", "date", "sleep", "cat",
                        "sort", "stat", "rm", "whoami", "sed", "grep", "find", "file", "zip", "ps", "git"]
    for name in runtime_commands:
        executable = runtime / "bin" / name
        if not executable.is_file() or not os.access(executable, os.X_OK):
            raise RuntimeError(f"The pinned Bazel test runtime lacks {name}: {executable}")
    if "buck2" in selected:
        clang = Path(declared["native-clang"]) / "bin"
        bintools = Path(declared["native-bintools"]) / "bin"
        native_tools.update({
            "buck-bazel-c-compiler": clang / "clang",
            "buck-bazel-cxx": clang / "clang++",
            "buck-bazel-linker": clang / "clang++",
            "buck-bazel-archiver": bintools / "ar",
            "buck-bazel-cxx-utilities": bintools / "nm",
            "buck-bazel-llvm-link": Path(declared["native-llvm"]) / "bin/llvm-link",
            "buck-bazel-lld": Path(declared["native-lld"]) / "bin/ld.lld",
        })
        for name in ["nm", "objcopy", "objdump", "ranlib", "strip"]:
            executable = bintools / name
            if not executable.is_file() or not os.access(executable, os.X_OK):
                raise RuntimeError(f"The pinned Buck2 binary utilities lack {name}: {executable}")
    for name, executable in native_tools.items():
        if not executable.is_absolute() or not executable.is_file() or not os.access(executable, os.X_OK):
            raise RuntimeError(f"The pinned native tool is absent: {name}: {executable}")
        # Keep invocation names such as clang++: resolving a symlink can change driver mode.
        result["tools"][name] = str(executable)
    result["identities"]["buck-bazel-test-runtime"] = json.dumps({
        "root": str(runtime), "shell": declared["nix-shell"],
        "commands": runtime_commands, "source": "declared pinned Nixpkgs packages",
    }, sort_keys=True)
    result["identities"]["buck-bazel-cc-linker"] = str(native_tools["buck-bazel-cc-linker"])
    if "buck2" in selected:
        cxx = {name: str(path) for name, path in native_tools.items()
               if name not in {"buck-bazel-runtime-env", "buck-bazel-shell", "buck-bazel-cc"}}
        cxx["compiler-type"] = "clang"
        cxx["linker-version"] = subprocess.check_output([str(native_tools["buck-bazel-lld"]), "--version"], text=True)
        cxx["compiler-version"] = subprocess.check_output([str(native_tools["buck-bazel-cxx"]), "--version"], text=True)
        result["identities"]["buck-bazel-cxx-toolchain"] = json.dumps(cxx, sort_keys=True)
    if platform.system() == "Linux":
        isolation = shutil.which("unshare")
        if not isolation:
            raise RuntimeError("Offline validation needs util-linux unshare and enabled user namespaces")
        ip = shutil.which("ip")
        if not ip:
            raise RuntimeError("Offline validation needs iproute2 for namespace-local loopback")
        result["tools"]["buck-bazel-ip"] = str(Path(ip).resolve())
        result["tools"]["buck-bazel-network-isolation"] = str(Path(isolation).resolve())
        result["identities"]["buck-bazel-network-policy"] = "unshare --user --map-root-user --net, loopback only"
    elif platform.system() == "Darwin":
        isolation = Path("/usr/bin/sandbox-exec")
        if not isolation.is_file():
            raise RuntimeError("Offline validation needs /usr/bin/sandbox-exec")
        result["tools"]["buck-bazel-network-isolation"] = str(isolation)
        result["identities"]["buck-bazel-network-policy"] = "sandbox-exec deny network except local Unix sockets"
    else:
        raise RuntimeError("Buck2 and Bazel support Linux and Darwin only")
    binary = root / "bin"
    binary.mkdir(parents=True, exist_ok=True)
    if "buck2" in selected:
        zstd = shutil.which("zstd")
        git = shutil.which("git")
        b3sum = shutil.which("b3sum")
        if not zstd or not git or not b3sum:
            raise RuntimeError("Buck2 setup needs zstd, git, and b3sum")
        pin = pins["buck2"]
        # The builder's static Linux runtime does not change the compiler target.
        asset_host = host.replace("-unknown-linux-gnu", "-unknown-linux-musl")
        if asset_host not in pin["assets"]:
            raise RuntimeError(f"No pinned Buck2 executable for {host}")
        asset_name = f"buck2-{asset_host}.zst"
        archive = root / "downloads" / asset_name
        metadata_url = f"https://api.github.com/repos/facebook/buck2/releases/tags/{pin['release']}"
        metadata_path = root / "downloads" / "buck2-release.json"
        metadata_path.parent.mkdir(parents=True, exist_ok=True)
        with urllib.request.urlopen(metadata_url) as response:
            metadata_bytes = response.read(1024 * 1024 + 1)
        if len(metadata_bytes) > 1024 * 1024:
            raise RuntimeError("Buck2 release metadata exceeds 1 MiB")
        metadata_path.write_bytes(metadata_bytes)
        buck2_release_binding(json.loads(metadata_bytes), pin, asset_name, pin["assets"][asset_host])
        download(f"https://github.com/facebook/buck2/releases/download/{pin['release']}/{asset_name}", archive, pin["assets"][asset_host])
        executable = binary / "buck2"
        subprocess.run([zstd, "-d", "-f", str(archive), "-o", str(executable)], check=True)
        executable.chmod(0o755)
        completed = subprocess.run([str(executable), "--version"], text=True, capture_output=True)
        (root / "downloads" / "buck2-version.stdout").write_text(completed.stdout)
        (root / "downloads" / "buck2-version.stderr").write_text(completed.stderr)
        completed.check_returncode()
        version = completed.stdout
        digest = subprocess.check_output([b3sum, "--no-names", str(executable)], text=True).strip()
        if not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise RuntimeError("b3sum returned an unsupported executable digest")
        build_id = native_build_id(executable) if version.rstrip("\n").endswith(" <build-id>") else None
        kind, runtime_value = buck2_runtime_identity(version, pin["revision"], digest, build_id)
        result["tools"]["buck2-b3sum"] = str(Path(b3sum).resolve())
        result["identities"].update({
            "buck2-asset": asset_host,
            "buck2-asset-name": asset_name,
            "buck2-asset-sha256": pin["assets"][asset_host],
            "buck2-source-revision": pin["revision"],
            "buck2-source-binding": "upstream release metadata; not independently proven by the executable digest",
            "buck2-release-metadata-url": metadata_url,
            "buck2-release-metadata-path": str(metadata_path),
            "buck2-release-metadata-sha256": hashlib.sha256(metadata_bytes).hexdigest(),
            "buck2-runtime-kind": kind,
            "buck2-runtime-value": runtime_value,
            "buck2-executable-blake3": digest,
        })
        prelude = root / "sources" / "buck2-prelude"
        if not prelude.exists():
            prelude.mkdir(parents=True)
            subprocess.run([git, "init", str(prelude)], check=True)
            subprocess.run([git, "-C", str(prelude), "fetch", "--depth=1", "https://github.com/facebook/buck2-prelude", pin["prelude"]], check=True)
            subprocess.run([git, "-C", str(prelude), "checkout", "--detach", "FETCH_HEAD"], check=True)
        actual = subprocess.check_output([git, "-C", str(prelude), "rev-parse", "HEAD"], text=True).strip()
        if actual != pin["prelude"]:
            raise RuntimeError("The Buck2 prelude revision does not match its pin")
        reindeer = pins["reindeer"]
        bootstrap = root / "bootstrap" / "reindeer"
        bootstrap.mkdir(parents=True, exist_ok=True)
        environment = dict(os.environ, RUSTC=str(rustc), CARGO_TARGET_DIR=str(bootstrap / "target"), CARGO_HOME=str(bootstrap / "cargo-home"))
        native_cc = args.declared_tools.get("native-cc")
        if native_cc:
            # The dev shell target variables name gcc, which lacks the macOS SDK paths.
            for key in list(environment):
                if key.startswith(("CC_", "CXX_")):
                    del environment[key]
            environment["CC"] = str(Path(native_cc) / "bin/cc")
            environment["CXX"] = str(Path(native_cc) / "bin/c++")
        subprocess.run([str(cargo), "install", "--locked", "--git", reindeer["repository"], "--rev", reindeer["revision"], "--root", str(bootstrap), "reindeer"], env=environment, check=True)
        result["tools"].update({"buck2": str(binary / "buck2"), "reindeer": str(bootstrap / "bin/reindeer")})
        result["sources"]["buck2-prelude"] = str(prelude)
        result["identities"].update({"buck2": version, "buck2-prelude": pin["prelude"], "reindeer": reindeer["revision"], "reindeer-bootstrap-compiler": identity})
    if "bazel" in selected or "bazel-rules-rs" in selected:
        pin = pins["bazel"]
        system = "darwin" if "apple" in host else "linux"
        architecture = "arm64" if host.startswith("aarch64") else "x86_64"
        asset = f"{system}-{architecture}"
        download(f"https://github.com/bazelbuild/bazel/releases/download/{pin['version']}/bazel-{pin['version']}-{asset}", binary / "bazel", pin["assets"][asset])
        (binary / "bazel").chmod(0o755)
        result["tools"]["bazel"] = str(binary / "bazel")
        result["identities"]["bazel"] = pin["version"]
        if "bazel" in selected:
            rules = pins["rules_rust"]
            download(f"https://github.com/bazelbuild/rules_rust/releases/download/{rules['version']}/cargo-bazel-{host}", binary / "cargo-bazel", rules["cargo_bazel"][host])
            (binary / "cargo-bazel").chmod(0o755)
            result["tools"]["cargo-bazel"] = str(binary / "cargo-bazel")
            result["identities"].update({"rules-rust": rules["version"], "cargo-bazel": rules["cargo_bazel"][host]})
        if "bazel-rules-rs" in selected:
            builder = Path(__file__).with_name("build-process-wrapper.py")
            wrapper = binary / "process-wrapper"
            subprocess.run([python, str(builder), "--out", str(wrapper), "--cargo", str(cargo)], check=True)
            result["tools"]["process-wrapper"] = str(wrapper)
            result["identities"]["rules-rs"] = pins["rules_rs"]["version"]
            result["identities"]["rules-rs-revision"] = pins["rules_rs"]["revision"]
            result["identities"]["process-wrapper-sha256"] = hashlib.sha256(wrapper.read_bytes()).hexdigest()
    return result


def put(root, name, text):
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def quoted(value):
    return json.dumps(value)


def bazel_target_sources(package, target):
    """Use real Rust files below the declared target root, including custom paths."""
    package_root = Path(package["manifest_path"]).parent
    crate_root = Path(target["src_path"])
    if not crate_root.is_file():
        raise RuntimeError(f"Declared Rust source is absent: {crate_root}")
    sources = [crate_root.relative_to(package_root).as_posix()]
    for directory, children, files in os.walk(crate_root.parent):
        directory = Path(directory)
        children[:] = [
            name for name in children
            if not (
                directory == package_root
                and (name in {".git", ".tools", "target", "buck-out", "vendor"} or name.startswith("bazel-"))
            )
            and not (directory / name / "Cargo.toml").is_file()
        ]
        sources.extend(
            (directory / name).relative_to(package_root).as_posix()
            for name in files if name.endswith(".rs")
        )
    return sorted(set(sources))


def generate(setup_path, request_path, metadata_path, work_path):
    configuration = json.loads(Path(setup_path).read_text())
    request = json.loads(Path(request_path).read_text())
    metadata = json.loads(Path(metadata_path).read_text())
    root = Path(work_path).resolve()
    pins = json.loads(PINS_PATH.read_text())
    members = set(metadata["workspace_members"])
    packages = [p for p in metadata["packages"] if p["id"] in members]
    original = Path(metadata["workspace_root"])
    compiler = Path(configuration["toolchain"])
    target = request["target"]
    host = configuration["identities"]["buck-bazel-host"]
    features = {n["id"]: n["features"] for n in metadata["resolve"]["nodes"]}
    if request["adapter"] == "bazel-rules-rs":
        for package in packages:
            if package["name"] == "compiler-lab":
                features[package["id"]] = [
                    feature for feature in features[package["id"]] if feature != "spacewasm"
                ]
    if request["adapter"] in {"bazel", "bazel-rules-rs"}:
        generate_bazel(
            root, original, packages, features, request, compiler, host, pins,
            rules_rs=request["adapter"] == "bazel-rules-rs", configuration=configuration,
        )
    elif request["adapter"] == "buck2":
        native_packages = json.loads(Path(metadata_path).with_name("cargo-native-packages.json").read_text())
        generate_buck(root, original, packages, metadata, request, configuration, compiler, pins, native_packages)
    else:
        raise RuntimeError("The build adapter is not Buck2 or Bazel")
    put(root, "lab-generation.json", json.dumps({"schema": 1, "target": target, "profile": request["profile"], "features": request["features"], "members": sorted(members)}, indent=2))


def generate_bazel(root, original, packages, features, request, compiler, host, pins, rules_rs=False, configuration=None):
    manifests = []
    binary_labels = []
    test_labels = []
    build_labels = []
    libraries = {}
    for p in packages:
        relative = Path(p["manifest_path"]).parent.relative_to(original).as_posix()
        relative = "" if relative == "." else relative
        for t in p["targets"]:
            if "lib" in t["kind"] or "proc-macro" in t["kind"]:
                libraries[p["name"]] = f"//{relative}:lib"
    for p in packages:
        relative_path = Path(p["manifest_path"]).parent.relative_to(original)
        relative = relative_path.as_posix()
        relative = "" if relative == "." else relative
        manifests.append(f"//{relative}:Cargo.toml")
        lines = ['load("@rules_rust//rust:defs.bzl", "rust_library", "rust_binary", "rust_test", "rust_proc_macro")', 'load("@rules_rust//cargo:defs.bzl", "cargo_build_script")', 'load("@crates//:defs.bzl", "aliases", "all_crate_deps")', 'package(default_visibility = ["//visibility:public"])', 'exports_files(["Cargo.toml"])']
        normal_local = [libraries[d["name"]] for d in p["dependencies"] if d.get("path") and d["kind"] is None]
        dev_local = [libraries[d["name"]] for d in p["dependencies"] if d.get("path") and d["kind"] == "dev"]
        build_script = next((t for t in p["targets"] if "custom-build" in t["kind"]), None)
        if build_script:
            script_root = Path(build_script["src_path"]).relative_to(Path(p["manifest_path"]).parent).as_posix()
            lines.append(f'cargo_build_script(name = "build_script", srcs = {quoted(bazel_target_sources(p, build_script))}, crate_root = {quoted(script_root)}, edition = {quoted(p["edition"])}, crate_features = {quoted(features[p["id"]])}, deps = all_crate_deps(build = True), proc_macro_deps = all_crate_deps(build_proc_macro = True), build_script_env = {{"CARGO_PKG_NAME": {quoted(p["name"])}, "CARGO_PKG_VERSION": {quoted(p["version"])}}})')
        for t in p["targets"]:
            kind = t["kind"]
            if not any(k in kind for k in ["lib", "bin", "proc-macro", "test"]):
                continue
            is_lib = "lib" in kind or "proc-macro" in kind
            is_test = "test" in kind
            name = "lib" if is_lib else ("integration_" if is_test else "bin_") + t["name"].replace("-", "_")
            rule = "rust_proc_macro" if "proc-macro" in kind else "rust_library" if is_lib else "rust_test" if is_test else "rust_binary"
            crate_root = Path(t["src_path"]).relative_to(Path(p["manifest_path"]).parent).as_posix()
            deps = normal_local + ([":build_script"] if build_script else [])
            if not is_lib and p["name"] in libraries:
                deps.append(":lib")
            environment = {f"CARGO_PKG_{k.upper()}": str(p.get(k) or "") for k in ["name", "version", "description", "homepage", "repository"]}
            environment["CARGO_MANIFEST_DIR"] = str(root / relative_path)
            binary_data = []
            if is_test:
                deps += dev_local
                for binary in p["targets"]:
                    if "bin" in binary["kind"]:
                        binary_label = ":bin_" + binary["name"].replace("-", "_")
                        binary_data.append(binary_label)
                        environment["CARGO_BIN_EXE_" + binary["name"]] = "./$(rootpath " + binary_label + ")"
            dev_flags = ", normal_dev = True" if is_test else ""
            proc_dev_flags = ", proc_macro_dev = True" if is_test else ""
            common = f'srcs = {quoted(bazel_target_sources(p, t))}, crate_root = {quoted(crate_root)}, crate_name = {quoted(t["name"].replace("-", "_"))}, edition = {quoted(t["edition"])}, crate_features = {quoted(features[p["id"]])}, rustc_env = {quoted(environment)}, compile_data = glob(["**"], exclude = ["bazel-*/**", "vendor/**"]) + {quoted(binary_data)}, data = {quoted(binary_data)}, aliases = aliases(normal = True, proc_macro = True{dev_flags}{proc_dev_flags}), deps = all_crate_deps(normal = True{dev_flags}) + {quoted(deps)}, proc_macro_deps = all_crate_deps(proc_macro = True{proc_dev_flags})'
            lines.append(f'{rule}(name = {quoted(name)}, {common})')
            label = f"//{relative}:{name}"
            build_labels.append(label)
            if is_test:
                test_labels.append(label)
            elif t.get("test", False):
                test_name = "test_" + name
                lines.append(f'rust_test(name = {quoted(test_name)}, crate = {quoted(":" + name)}, deps = all_crate_deps(normal_dev = True) + {quoted(dev_local)}, proc_macro_deps = all_crate_deps(proc_macro_dev = True), aliases = aliases(normal_dev = True, proc_macro_dev = True))')
                test_labels.append(f"//{relative}:{test_name}")
            if "bin" in kind:
                binary_labels.append(label)
        put(root, str(relative_path / "BUILD.bazel"), "\n\n".join(lines) + "\n")
    if "//:Cargo.toml" not in manifests:
        manifests.insert(0, "//:Cargo.toml")
    compiler_patterns = ["lib/*.dylib" if "apple" in host else "lib/*.so*"]
    codegen = f"lib/rustlib/{host}/codegen-backends"
    if any(path.is_file() for path in (compiler / codegen).rglob("*")):
        compiler_patterns.append(codegen + "/**")
    wrapper = ', process_wrapper = "@//:process_wrapper"' if rules_rs else ""
    put(root, "rust-toolchain.BUILD.bazel", f'''load("@rules_rust//rust:rust_toolchain.bzl", "rust_toolchain")
load("@rules_rust//rust:rust_stdlib_filegroup.bzl", "rust_stdlib_filegroup")
package(default_visibility = ["//visibility:public"])
exports_files(["bin/rustc", "bin/rustdoc", "bin/cargo", "BUILD.bazel"])
filegroup(name = "compiler_lib", srcs = glob({quoted(compiler_patterns)}))
rust_stdlib_filegroup(name = "stdlib", srcs = glob(["lib/rustlib/{request['target']}/lib/**"]))
rust_toolchain(name = "rust", rustc = "bin/rustc", rust_doc = "bin/rustdoc", cargo = "bin/cargo", rustc_lib = ":compiler_lib", rust_std = ":stdlib", exec_triple = "{host}", target_triple = "{request['target']}", binary_ext = "", staticlib_ext = ".a", dylib_ext = "{'.dylib' if 'apple' in host else '.so'}", stdlib_linkflags = []{wrapper})
toolchain(name = "registered", toolchain = ":rust", toolchain_type = "@rules_rust//rust:toolchain_type")
''')
    root_build = root / "BUILD.bazel"
    if not any(Path(p["manifest_path"]).parent == original for p in packages):
        extra = "" if rules_rs else ', "cargo-bazel-lock.json"'
        put(root, "BUILD.bazel", f'exports_files(["Cargo.toml", "Cargo.lock"{extra}, "rust-toolchain.BUILD.bazel"])\n')
    else:
        with root_build.open("a") as output:
            extra = "" if rules_rs else ', "cargo-bazel-lock.json"'
            output.write(f'\nexports_files(["Cargo.lock"{extra}, "rust-toolchain.BUILD.bazel"])\n')
    if rules_rs:
        shutil.copyfile(configuration["tools"]["process-wrapper"], root / "process_wrapper_bin")
        (root / "process_wrapper_bin").chmod(0o755)
        with (root / "BUILD.bazel").open("a") as output:
            output.write('\nfilegroup(name = "process_wrapper", srcs = ["process_wrapper_bin"], visibility = ["//visibility:public"])\n')
    if not rules_rs and not (root / "cargo-bazel-lock.json").exists():
        put(root, "cargo-bazel-lock.json", "")
    if rules_rs:
        for build_file in root.rglob("BUILD.bazel"):
            text = build_file.read_text()
            text = re.sub(r"aliases\([^)]*\)", "aliases()", text)
            text = re.sub(
                r"proc_macro_deps = all_crate_deps\([^)]*\)",
                "proc_macro_deps = []",
                text,
            )
            text = re.sub(
                r"all_crate_deps\(([^)]*)\)",
                lambda match: "all_crate_deps(" + (match.group(1) + ", " if match.group(1) else "") + "cargo_only = True)",
                text,
            )
            if 'rust_library(name = "lib"' in text and build_file.parent != root:
                package_name = build_file.parent.name
                text += f'\nalias(name = "{package_name}", actual = ":lib", visibility = ["//visibility:public"])\n'
            build_file.write_text(text)
    if rules_rs:
        cargo_toml = (root / "Cargo.toml").read_text()
        cargo_toml = re.sub(r"(?m)^spacewasm(?:_util)?\s*=.*\n", "", cargo_toml)
        cargo_toml = re.sub(
            r'(?m)^default\s*=\s*\["spacewasm"\]\s*\n', "default = []\n", cargo_toml
        )
        put(root, "Cargo.toml", cargo_toml)
        cargo_lock = (root / "Cargo.lock").read_text()
        cargo_lock = re.sub(
            r'\[\[package\]\]\nname = "spacewasm(?:_util)?"\n.*?\n\n',
            "",
            cargo_lock,
            flags=re.S,
        )
        cargo_lock = re.sub(r'(?m)^\s*"spacewasm(?:_util)?",\n', "", cargo_lock)
        put(root, "Cargo.lock", cargo_lock)
    if rules_rs:
        pin = pins["rules_rs"]
        integrity = base64.b64encode(bytes.fromhex(pin["archive_sha256"])).decode()
        triples = sorted({request["target"], host})
        put(root, "MODULE.bazel", f'''module(name = "compiler_lab_validation")
bazel_dep(name = "rules_rs", version = "{pin['version']}")
archive_override(module_name = "rules_rs", urls = [{quoted(pin['archive_url'])}], integrity = "sha256-{integrity}", strip_prefix = "rules_rs-{pin['version']}")
rules_rust = use_extension("@rules_rs//rs:rules_rust.bzl", "rules_rust")
use_repo(rules_rust, "rules_rust")
new_local_repository = use_repo_rule("@bazel_tools//tools/build_defs/repo:local.bzl", "new_local_repository")
new_local_repository(name = "lab_rust", path = {quoted(str(compiler))}, build_file = "//:rust-toolchain.BUILD.bazel")
register_toolchains("@lab_rust//:registered")
crate = use_extension("@rules_rs//rs:extensions.bzl", "crate")
crate.from_cargo(name = "crates", cargo_lock = "//:Cargo.lock", cargo_toml = "//:Cargo.toml", platform_triples = {quoted(triples)})
use_repo(crate, "crates")
''')
    else:
        put(root, "MODULE.bazel", f'''module(name = "compiler_lab_validation")
bazel_dep(name = "rules_rust", version = "{pins['rules_rust']['version']}")
archive_override(module_name = "rules_rust", urls = ["https://github.com/bazelbuild/rules_rust/releases/download/{pins['rules_rust']['version']}/rules_rust-{pins['rules_rust']['version']}.tar.gz"], integrity = "sha256-{base64.b64encode(bytes.fromhex(pins['rules_rust']['archive_sha256'])).decode()}")
new_local_repository = use_repo_rule("@bazel_tools//tools/build_defs/repo:local.bzl", "new_local_repository")
new_local_repository(name = "lab_rust", path = {quoted(str(compiler))}, build_file = "//:rust-toolchain.BUILD.bazel")
register_toolchains("@lab_rust//:registered")
crate = use_extension("@rules_rust//crate_universe:extensions.bzl", "crate")
crate.from_cargo(name = "crates", cargo_lockfile = "//:Cargo.lock", lockfile = "//:cargo-bazel-lock.json", manifests = {quoted(manifests)}, host_tools = "@lab_rust//:BUILD.bazel", supported_platform_triples = [{quoted(request['target'])}], isolated = False, skip_cargo_lockfile_overwrite = True)
use_repo(crate, "crates")
''')
    put(root, "lab-targets.json", json.dumps({"build": build_labels, "test": test_labels, "binary": binary_labels}, indent=2))


def bind_buck_libraries(work):
    """Bind binary self-dependencies to library targets actually emitted by Reindeer."""
    root = Path(work)
    path = root / "BUCK"
    data = path.read_bytes()
    put(root, "lab-reindeer-original.BUCK", data.decode())
    tree = ast.parse(data.decode(), filename=str(path))
    bindings = json.loads((root / "lab-library-bindings.json").read_text())
    library_roots = {binding["library_root"] for binding in bindings}
    binary_roots = {binding["binary_root"] for binding in bindings}
    libraries = {}
    binaries = {}
    for statement in tree.body:
        if not isinstance(statement, ast.Expr) or not isinstance(statement.value, ast.Call):
            continue
        call = statement.value
        if not isinstance(call.func, ast.Name) or call.func.id not in {"lab_rust_library", "lab_rust_binary"}:
            continue
        keywords = {item.arg: item.value for item in call.keywords}
        if "crate_root" not in keywords:
            continue
        crate_root = ast.literal_eval(keywords["crate_root"])
        is_library = call.func.id == "lab_rust_library"
        if crate_root not in (library_roots if is_library else binary_roots):
            continue
        target = ast.literal_eval(keywords["name"])
        rules = libraries if is_library else binaries
        if crate_root in rules:
            raise RuntimeError(f"Reindeer emitted ambiguous targets for {crate_root}")
        rules[crate_root] = (target, keywords)
    offsets = [0]
    for line in data.splitlines(keepends=True):
        offsets.append(offsets[-1] + len(line))
    replacements = []
    receipts = []
    for binding in bindings:
        binary = binaries.get(binding["binary_root"])
        library = libraries.get(binding["library_root"])
        if binary is None or library is None:
            raise RuntimeError(f"Reindeer omitted a declared binary/library binding: {binding}")
        name, keywords = binary
        suffix = "-" + binding["binary_name"]
        if not name.endswith(suffix) or "deps" not in keywords:
            raise RuntimeError(f"Unsupported Reindeer binary dependency form: {name}")
        original = ":" + name[:-len(suffix)]
        actual = ":" + library[0]
        labels = [node for node in ast.walk(keywords["deps"])
                  if isinstance(node, ast.Constant) and isinstance(node.value, str)]
        matches = [node for node in labels if node.value == original]
        if not matches and not any(node.value == actual for node in labels):
            raise RuntimeError(f"Reindeer binary {name} omits its own library dependency")
        if original != actual:
            for node in matches:
                start = offsets[node.lineno - 1] + node.col_offset
                end = offsets[node.end_lineno - 1] + node.end_col_offset
                replacements.append((start, end, quoted(actual).encode()))
        receipts.append({**binding, "binary_target": name, "library_target": library[0],
                         "original_dependency": original, "bound_dependency": actual,
                         "replacements": len(matches) if original != actual else 0})
    for start, end, replacement in sorted(replacements, reverse=True):
        data = data[:start] + replacement + data[end:]
    path.write_bytes(data)
    put(root, "lab-library-bindings-result.json", json.dumps({"schema": 1, "bindings": receipts}, indent=2))


def generate_buck(root, original, packages, metadata, request, configuration, compiler, pins, native_packages):
    prelude = "prelude"
    put(root, ".buckroot", "")
    put(root, ".buckconfig", f'''[cells]
  root = .
  prelude = {prelude}
  toolchains = toolchains
  none = none
[cell_aliases]
  config = prelude
  ovr_config = prelude
  fbcode = none
  fbsource = none
  fbcode_macros = none
  buck = none
[parser]
  target_platform_detector_spec = target:root//...->prelude//platforms:default
[build]
  execution_platforms = prelude//platforms:default
''')
    optimization = "3" if request["profile"] == "release" else "0"
    put(root, "toolchains/BUCK", f'''load("@prelude//toolchains:rust.bzl", "system_rust_toolchain")
load("@prelude//toolchains:cxx.bzl", "system_cxx_toolchain")
load("@prelude//toolchains:python.bzl", "system_python_bootstrap_toolchain")
load("@prelude//toolchains:genrule.bzl", "system_genrule_toolchain")
load("@prelude//tests:test_toolchain.bzl", "noop_test_toolchain")
load("@prelude//toolchains:remote_test_execution.bzl", "remote_test_execution_toolchain")
system_rust_toolchain(name = "rust", default_edition = "2024", nightly_features = False, rustc_target_triple = {quoted(request['target'])}, rustc_flags = ["-Copt-level={optimization}", "-Cdebuginfo={'0' if optimization == '3' else '2'}"], visibility = ["PUBLIC"])
system_cxx_toolchain(name = "cxx", compiler = {quoted(configuration['tools']['buck-bazel-c-compiler'])}, cxx_compiler = {quoted(configuration['tools']['buck-bazel-cxx'])}, linker = {quoted(configuration['tools']['buck-bazel-linker'])}, archiver = {quoted(configuration['tools']['buck-bazel-archiver'])}, compiler_type = "clang", visibility = ["PUBLIC"])
system_python_bootstrap_toolchain(name = "python_bootstrap", visibility = ["PUBLIC"])
system_genrule_toolchain(name = "genrule", visibility = ["PUBLIC"])
noop_test_toolchain(name = "test", visibility = ["PUBLIC"])
remote_test_execution_toolchain(name = "remote_test_execution", profiles = {{}}, default_profile = None, default_run_as_bundle = False, visibility = ["PUBLIC"])
''')
    local_roots = {}
    integrations = {}
    library_bindings = []
    for package in packages:
        normal = {d["rename"] or d["name"] for d in package["dependencies"] if d["kind"] is None}
        additions = []
        for dependency in package["dependencies"]:
            alias = dependency["rename"] or dependency["name"]
            if dependency["kind"] != "dev" or alias in normal:
                continue
            table = "dependencies" if not dependency["target"] else "target." + quoted(dependency["target"]) + ".dependencies"
            additions.extend(["[" + table + "." + quoted(alias) + "]", "package = " + quoted(dependency["name"]), "version = " + quoted(dependency["req"]), "default-features = " + str(dependency["uses_default_features"]).lower(), "features = " + quoted(dependency["features"])])
            if dependency.get("path"):
                additions.append("path = " + quoted(dependency["path"]))
        if additions:
            manifest = Path(package["manifest_path"])
            with manifest.open("a") as output:
                output.write("\n" + "\n".join(additions) + "\n")
        primary = next((t for t in package["targets"] if "lib" in t["kind"]), None)
        if primary:
            root_key = Path(primary["src_path"]).relative_to(original).as_posix()
            library_bindings.extend({
                "library_root": root_key,
                "binary_root": Path(target["src_path"]).relative_to(original).as_posix(),
                "binary_name": target["name"],
            } for target in package["targets"] if "bin" in target["kind"])
            environment = {"CARGO_BIN_EXE_" + t["name"]: "$(location :lab_build_" + t["name"].replace("-", "_") + "_bin)" for t in package["targets"] if "bin" in t["kind"]}
            integrations[root_key] = [{"name": "lab_integration_" + t["name"].replace("-", "_"), "crate": t["name"].replace("-", "_"), "root": Path(t["src_path"]).relative_to(original).as_posix(), "env": environment} for t in package["targets"] if "test" in t["kind"]]
        for t in package["targets"]:
            if "lib" in t["kind"] or "bin" in t["kind"]:
                relative = Path(t["src_path"]).relative_to(original).as_posix()
                local_roots[relative] = t["name"].replace("-", "_") + ("_bin" if "bin" in t["kind"] else "_lib")
    put(root, "lab-library-bindings.json", json.dumps(library_bindings, indent=2))
    root_manifest = "consumer/Cargo.toml" if request["project"] == "corpus" else "Cargo.toml"
    if request["project"] == "corpus":
        shutil.copyfile(root / "Cargo.lock", root / "consumer/Cargo.lock")
    # Cargo metadata includes dormant optional packages. Only native graph inputs need fixups.
    active = set(native_packages)
    for path in root.glob("fixups/*/fixups.toml"):
        path.unlink()
    for package in metadata["packages"]:
        if package["id"] not in active:
            continue
        local = package["id"] in set(metadata["workspace_members"])
        package_root = Path(package["manifest_path"]).parent
        patterns = ["src/**/*", "tests/**/*", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml"]
        extra_srcs = [pattern for pattern in patterns if any(path.is_file() for path in package_root.glob(pattern))] if local else ["**/*"]
        content = "extra_srcs = " + quoted(extra_srcs) + "\n"
        if any("custom-build" in t["kind"] for t in package["targets"]):
            # Reindeer and the prelude discard native link directives unless both options are explicit.
            content += "buildscript.run = { rustc_link_lib = true, rustc_link_search = true }\n"
        selected_features = [f.split("/", 1)[-1] for f in request["features"] if f.split("/", 1)[-1] in package["features"]]
        if local and selected_features:
            content += "features = " + quoted(selected_features) + "\n"
        put(root, f"fixups/{package['name']}/fixups.toml", content)
    platforms = {
        "x86_64-unknown-linux-gnu": "linux-x86_64",
        "aarch64-unknown-linux-gnu": "linux-arm64",
        "x86_64-apple-darwin": "macos-x86_64",
        "aarch64-apple-darwin": "macos-arm64",
    }
    native_platform = platforms[request["target"]]
    put(root, "reindeer.toml", f'''manifest_path = {quoted(root_manifest)}
third_party_dir = "."
include_top_level = true
include_workspace_members = true
cargo_env = true
precise_srcs = false
vendor = true
unresolved_fixup_error = true
[cargo]
cargo = {quoted(str(compiler / 'bin/cargo'))}
rustc = {quoted(str(compiler / 'bin/rustc'))}
[buck]
rust_library = "lab_rust_library"
rust_binary = "lab_rust_binary"
buckfile_imports = ''' + "'''" + '''load("@prelude//rust:cargo_buildscript.bzl", "buildscript_run")
load(":lab-rust.bzl", "lab_rust_library", "lab_rust_binary")
''' + "'''\n")
    with (root / "reindeer.toml").open("a") as output:
        output.write(f"\n[platform.{native_platform}]\ntarget = {quoted(request['target'])}\nfeatures = {quoted(['default', *request['features']])}\n")
    put(root, "lab-rust.bzl", '''load("@prelude//:prelude.bzl", "native")
load("@prelude//rust:cargo_package.bzl", "cargo", "apply_platform_attrs")
_LOCAL_ROOTS = ''' + quoted(local_roots) + '''
_INTEGRATIONS = ''' + quoted(integrations) + '''
def _tests(name, platform, kwargs):
    root = kwargs.get("crate_root")
    if root not in _LOCAL_ROOTS:
        return
    test_args = apply_platform_attrs(platform, kwargs)
    for key in ["proc_macro", "preferred_linkage", "link_style", "doctests", "licenses", "contacts", "within_view", "dlopen_enable", "linkable_alias"]:
        test_args.pop(key, None)
    test_args["visibility"] = ["PUBLIC"]
    native.rust_test(name = "lab_test_" + _LOCAL_ROOTS[root], **test_args)
    native.alias(name = "lab_build_" + _LOCAL_ROOTS[root], actual = ":" + name, visibility = ["PUBLIC"])
    for integration in _INTEGRATIONS.get(root, []):
        integration_args = dict(test_args)
        integration_args["crate_root"] = integration["root"]
        integration_args["crate"] = integration["crate"]
        integration_args["deps"] = integration_args.get("deps", []) + [":" + name]
        integration_args["env"] = integration_args.get("env", {}) | integration["env"]
        native.rust_test(name = integration["name"], **integration_args)
def lab_rust_library(name, platform = {}, **kwargs):
    cargo.rust_library(name = name, platform = platform, **kwargs)
    _tests(name, platform, kwargs)
def lab_rust_binary(name, platform = {}, **kwargs):
    cargo.rust_binary(name = name, platform = platform, **kwargs)
    _tests(name, platform, kwargs)
''')
    names = list(local_roots.values())
    integration_names = [t["name"] for tests in integrations.values() for t in tests]
    put(root, "lab-targets.json", json.dumps({"build": ["//:lab_build_" + n for n in names], "test": ["//:lab_test_" + n for n in names] + ["//:" + n for n in integration_names], "binary": ["//:lab_build_" + n for n in names if n.endswith("_bin")]}, indent=2))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "bind-buck":
        bind_buck_libraries(sys.argv[2])
    elif len(sys.argv) == 6 and sys.argv[1] == "generate":
        generate(*sys.argv[2:])
    else:
        raise SystemExit("Use central setup, generate SETUP REQUEST METADATA WORK, or bind-buck WORK")
