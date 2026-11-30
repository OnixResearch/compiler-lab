import hashlib
import json
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

from validation.wasm_f32_add import oracle as pilot

from .cases import encode

LANE = Path(__file__).resolve().parent
ROOT = LANE.parents[1]
DRIVER = LANE / "driver.c"
NATIVE_FLAGS = ["-std=c11", "-O2", "-fno-fast-math", "-ffp-contract=off",
                "-frounding-math", "-fno-builtin-fma", "-fno-builtin-fmaf"]
REF_FLAGS = ["-std=c11", "-O2", "-DREFERENCE", "-DSOFTFLOAT_FAST_INT64", "-Isource/include"]
MAKE_COMPILE = ("{} -c -Werror=implicit-function-declaration -DSOFTFLOAT_FAST_INT64 "
                "$(SOFTFLOAT_OPTS) $(C_INCLUDES) -O2 -o $@")
MAKE_OPTIONS = "-DSOFTFLOAT_ROUND_ODD -DINLINE_LEVEL=5 -DSOFTFLOAT_FAST_DIV32TO16 -DSOFTFLOAT_FAST_DIV64TO32"


def command(argv, cwd=None):
    result = subprocess.run(argv, cwd=cwd, check=True, capture_output=True, text=True, timeout=120)
    return result.stdout.strip()


def identity(name):
    path = shutil.which(str(name))
    if not path:
        raise ValueError(f"tool unavailable: {name}")
    path = str(Path(path).absolute())
    return dict(path=path, version=command([path, "--version"]), sha256=pilot.digest(path))


def target():
    return dict(system=platform.system(), release=platform.release(), machine=platform.machine(),
                version=platform.version(), byteorder=sys.byteorder)


def recipe():
    return dict(release="3e", archive_sha256=pilot.ARCHIVE_SHA256, platform=pilot.PLATFORM,
                specialization=pilot.SPECIALIZATION, flags=REF_FLAGS, make_compile=MAKE_COMPILE,
                make_options=MAKE_OPTIONS,
                rounding="near-even", tininess="after-rounding", driver_sha256=pilot.digest(DRIVER))


def links(binary):
    if sys.platform == "darwin":
        # System libraries can reside in the dyld shared cache. Bind the OS build too.
        return dict(os_build=command(["sw_vers", "-buildVersion"]),
                    entries=command(["otool", "-L", str(binary)]).splitlines()[1:])
    if sys.platform.startswith("linux"):
        entries = []
        for line in command(["ldd", str(binary)]).splitlines():
            if "not found" in line:
                raise ValueError("native linked library unavailable")
            path = line.split("=>")[-1].strip().split()[0]
            if path.startswith("/"):
                entries.append(dict(path=path, sha256=pilot.digest(path)))
        return dict(entries=entries)
    raise ValueError("unsupported native library identity")


def build(out, archive, cc, native):
    if sys.byteorder != "little":
        raise ValueError("unsupported host byte order")
    compiler = identity(cc)
    cc = compiler["path"]
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != pilot.ARCHIVE_SHA256:
        raise ValueError("invalid reference: SoftFloat archive digest mismatch")
    out.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as temp:
        archive_copy = Path(temp) / "verified.zip"
        archive_copy.write_bytes(data)
        with zipfile.ZipFile(archive_copy) as release:
            release.extractall(temp)
        source = Path(temp) / "SoftFloat-3e"
        # A whole-tree digest includes the selected source, headers and upstream build recipe.
        tree = {str(p.relative_to(source)): pilot.digest(p) for p in sorted(source.rglob("*")) if p.is_file()}
        make = identity("make")
        archiver = str(Path(shutil.which("ar") or "/nonexistent/ar").absolute())
        make_cmd = [make["path"], "-C", pilot.PLATFORM, f"SPECIALIZE_TYPE={pilot.SPECIALIZATION}",
                    f"SOFTFLOAT_OPTS={MAKE_OPTIONS}", f"COMPILE_C={MAKE_COMPILE.format(cc)}",
                    f"MAKELIB={archiver} crs $@"]
        shutil.copyfile(DRIVER, source / "driver.c")
        ref_cmd = [cc, *REF_FLAGS, "driver.c", f"{pilot.PLATFORM}/softfloat.a", "-o", "oracle"]
        command(make_cmd, source)
        command(ref_cmd, source)
        shutil.copy2(source / "oracle", out / "oracle")
        commands = [make_cmd, ref_cmd]
        record = dict(recipe=recipe(), compiler=compiler, target=target(), commands=commands,
                      source_sha256=hashlib.sha256(encode(tree)).hexdigest(), make=make,
                      archiver=dict(path=archiver, sha256=pilot.digest(archiver)),
                      oracle_sha256=pilot.digest(out / "oracle"))
        if native:
            native_cmd = [cc, *NATIVE_FLAGS, "driver.c", "-lm", "-o", "native"]
            command(native_cmd, source)
            shutil.copy2(source / "native", out / "native")
            record["native"] = dict(command=native_cmd, flags=NATIVE_FLAGS,
                                    sha256=pilot.digest(out / "native"), links=links(out / "native"))
    (out / "build.json").write_bytes(encode(record))


def check(root, native):
    try:
        record = json.loads((root / "build.json").read_bytes())
        if record["recipe"] != recipe() or pilot.digest(root / "oracle") != record["oracle_sha256"]:
            raise ValueError("recipe or executable digest differs")
    except (OSError, KeyError, ValueError) as exc:
        raise ValueError(f"invalid reference: {exc}") from exc
    if record["target"] != target() or record["compiler"] != identity(record["compiler"]["path"]):
        raise ValueError("tool drift: build compiler or target differs")
    if native:
        if "native" not in record:
            raise ValueError("unsupported: no native candidate in build")
        settings = record["native"]
        if (settings["flags"] != NATIVE_FLAGS or settings["sha256"] != pilot.digest(root / "native")
                or settings["links"] != links(root / "native")):
            raise ValueError("tool drift: native executable, settings or linked libraries differ")
    return record
