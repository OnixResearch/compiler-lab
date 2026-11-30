# Linux isolation attempt in an Apple container guest

## Boundary

This attempt used the Apple container runtime on macOS. The runtime ran a Debian 13 arm64 guest virtual machine. The guest is not a bare-metal Linux host. A guest result is not native host evidence.

The guest kernel is Linux 6.18.5 aarch64. The runtime is Apple container 1.6.1.

## Image and container

- Image: `docker.io/library/debian:13`
- Index digest: `sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2`
- Linux arm64 manifest digest: `sha256:5f7804931eafcc35b5b18ed000c1858c88a5773ff78e1316e6bb6d10d0615fa0`
- Root filesystem diff ID: `sha256:ce12a7779f0f6797952f883bfbfb73bb97fd6f0bfba539360cd1115b9d4339d6`
- Container ID: `linux-isolation`
- Platform: linux/arm64/v8

The guest ran this package set:

| Package | Version |
| --- | --- |
| bubblewrap | 0.12.0-1~deb13u1 |
| clang-19 | 1:19.1.7-3+b1 |
| gcc | 4:14.2.0-1 |
| jq | 1.7.1-6+deb13u4 |
| libc6 | 2.41-12+deb13u5 |
| libc6-dev | 2.41-12+deb13u5 |
| lld-19 | 1:19.1.7-3+b1 |
| llvm-19 | 1:19.1.7-3+b1 |
| musl-dev | 1.2.5-3.1~deb13u1 |

## Work user and mount

The guest started as root. I created user `lab` with uid 1000 and gid 1000. The private work directory `/home/lab/work` has mode 0700 and owner `lab`.

The repository mounted at the same path: `/Users/brittonr/git/compiler-lab`.

The container command is:

```sh
container run -d --name linux-isolation --arch arm64 --dns 1.1.1.1 -c 4 -m 2G \
  -v /Users/brittonr/git/compiler-lab:/Users/brittonr/git/compiler-lab \
  -v /tmp/qemu-work:/tmp/qemu-work docker.io/library/debian:13 sleep infinity
```

## Namespace support

This command exited 0:

```sh
su - lab -c 'unshare -Ur true'
```

`/proc/self/ns/user` exists. The `user.max_user_namespaces` value is 8508. The kernel has no `kernel.unprivileged_userns_clone` entry.

## Bubblewrap failures

This command failed:

```sh
su - lab -c 'bwrap --unshare-user --unshare-pid --unshare-net --unshare-ipc \
  --unshare-uts --disable-userns --as-pid-1 --die-with-parent --cap-drop ALL \
  --cap-add CAP_SYS_CHROOT --clearenv --chdir / --umask 077 --proc /proc \
  --remount-ro /proc --ro-bind / / -- /bin/true'
```

Exact error:

```text
bwrap: Unknown option --umask
```

The `bwrap --help` output for version 0.12.0 does not list `--umask`. The runner in `src/native_candidate/linux.rs` passes `--umask 077` to Bubblewrap.

The same command without `--umask 077` failed with another error:

```text
bwrap: Can't mount proc on /proc: Operation not permitted
```

A direct control confirms the mount refusal:

```sh
su - lab -c 'unshare -Ur -m --propagation private sh -c "mount -t proc proc /proc"'
```

Exact error:

```text
mount: /proc: permission denied.
```

## Refusal matrix

The shape checks in `check-linux.sh` passed inside the guest as user `lab`:

```text
MATRIX_SHAPE_OK
GUEST_EXCLUDED_OK
TEACHER_EXCLUDED_OK
```

The shape check confirms six unique rows. Each row has `native_evidence` false. The prerequisite file excludes `Apple-container guest receipts` and `teacher runs`.

The control script did not run the refusal rows, the host control, or the full control. The script needs the `compiler-lab` Linux binary, and this attempt did not build it.

QemuLinuxAdapter reported that the shared Linux build stopped at cranelift-codegen under a 1 GiB memory limit. It recorded the build result in `validation/target_runners/attempt-linux-adapter.md`. No Linux `compiler-lab` ELF exists, so I did not wait for a shared binary.

## Consequence

The Linux candidate boundary cannot start in this guest. The first unmet gate is the Bubblewrap launch. Bubblewrap rejects the `--umask` option. The guest kernel also refuses the `/proc` mount in an unprivileged user namespace.

The runner started no stage. It wrote no policy digest, no assembly record, no object, no execution record, and no replay record. No native policy or execution evidence exists.

The Apple container guest stays excluded evidence. The `excluded_evidence` list in `src/dataset/linux-target-prerequisites.json` names `Apple-container guest receipts`. A guest receipt cannot replace a matching Linux host.

## Retained state

I removed the failed container `linux-isolation` after this record. The image `docker.io/library/debian:13` stays for a later attempt.

The controls wrote only to the guest temporary directory, so the repository mount did not change. This file holds the record. The Cairn evidence sections reference it.

## Runner follow-up

After this attempt, `src/native_candidate/linux.rs` no longer passes `--umask`.
The child sets its own umask before exec.
The guest kernel `/proc` denial remains.
A native Linux host must rerun the control.
