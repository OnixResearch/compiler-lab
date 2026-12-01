# Mantle dependency edit on amd64 Linux

## Result

The runtime starts an amd64 guest. The dev shell stopped at the disk limit. The first unmet gate is disk space.

## Runtime gate

The command below returned `x86_64` and exit status 0.

```sh
/run/current-system/sw/bin/container run --platform linux/amd64 --rm ubuntu:24.04 uname -m
```

The image is `docker.io/library/ubuntu:24.04` for linux/amd64.
The image digest is `sha256:9a04f13b3f80ef056361e30868593b1cfd2279fe19e4081cb93a90bf56819d6a`.
The runtime version is 1.6.1.

## Container setup

I created the named container `mantle-amd64` with these settings:

- platform linux/amd64
- 4 CPUs and 8 GiB memory
- DNS server 1.1.1.1
- repository read-only at `/lab`
- output directory at `/out`

The container ran ubuntu:24.04.
I installed Nix 2.36.0 from the release tarball.

Nix first stopped with this error:

```text
error: unable to load seccomp BPF program: Invalid argument
```

The setting `filter-syscalls = false` cleared this error.
Flake evaluation then worked.
The seccomp error is not the first unmet gate.

## First failure: disk space

The recipe names the `.#build-system` dev shell.
I ran this command:

```sh
nix build --dry-run --no-link /lab#devShells.x86_64-linux.build-system
```

The dry run lists 18 derivations to build and 386 store paths.
For 369 paths the binary cache gives these sizes:

- download: 2.94 GiB
- unpacked: 11.11 GiB

17 paths are absent from the cache.
Only 18 of the 386 paths exist in the host Nix store.

Free space was 3410588 KiB (3.25 GiB) at the measurement.
The contract stops the run below 1 GiB.
The usable budget was therefore 2.25 GiB.
This budget is below the 2.94 GiB download and far below the 11.11 GiB unpacked size.
Free space also fell to 1090700 KiB during the work.

## Input limits

The local setup lacks these inputs:

- `/lab/.tools/build-system-mantle/setup.json`
- local Git repositories for the pinned source objects
- a candidate revision, executable, and contract profile

The recipe names these as setup limits.

## Cleanup

I stopped and deleted the container `mantle-amd64`.

```sh
container stop mantle-amd64
container delete mantle-amd64
```

No container from this work remains.
Free space is 2717756 KiB after the cleanup.
I kept the measurement files in `validation/mantle_dependency_edit/runtime/out/`:

- `dry-run.txt`
- `paths.txt`
- `hashes.txt`
- `sizes.txt`

The first unmet gate is disk space for the pinned x86_64-linux dev shell closure.
