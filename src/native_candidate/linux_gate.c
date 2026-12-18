/* The host builds this gate without candidate inputs. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <limits.h>
#include <linux/audit.h>
#include <linux/magic.h>
#include <linux/sched.h>
#include <linux/capability.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <stdio.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/vfs.h>
#include <sys/statvfs.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

#if defined(__aarch64__)
#define LAB_AUDIT_ARCH AUDIT_ARCH_AARCH64
#elif defined(__x86_64__)
#define LAB_AUDIT_ARCH AUDIT_ARCH_X86_64
#else
#error "The Linux policy gate supports AArch64 and x86-64 only"
#endif

/* Static x86-64 startup sets the thread pointer through arch_prctl. */
#if defined(SYS_arch_prctl)
#define LAB_ARCH_PRCTL SYS_arch_prctl,
#else
#define LAB_ARCH_PRCTL
#endif

#define OUTPUT_BYTES (4U * 1024U * 1024U)
#define SCRATCH_BYTES (32U * 1024U * 1024U)
#define MEMORY_BYTES (1024U * 1024U * 1024U)
#define READY "compiler-lab Linux boundary ready"

static void require(int condition, const char *check) {
    if (!condition) {
        fprintf(stderr, "Linux boundary check failed: %s\n", check);
        exit(125);
    }
}

static void limit(int resource, rlim_t maximum) {
    struct rlimit value;
    require(getrlimit(resource, &value) == 0, "read resource limit");
    if (value.rlim_cur > maximum) value.rlim_cur = maximum;
    value.rlim_max = value.rlim_cur;
    require(setrlimit(resource, &value) == 0, "set resource limit");
}

static void namespaces(char **ids) {
    const char *names[] = {"user", "mnt", "pid", "net", "ipc", "uts"};
    for (size_t i = 0; i < sizeof(names) / sizeof(*names); ++i) {
        char path[64];
        struct stat info;
        snprintf(path, sizeof(path), "/proc/self/ns/%s", names[i]);
        require(stat(path, &info) == 0, path);
        require((uintmax_t)info.st_ino != strtoumax(ids[i], NULL, 10), names[i]);
        fprintf(stderr, "namespace %s %" PRIuMAX "\n", names[i], (uintmax_t)info.st_ino);
    }
    require(getpid() == 1, "owned PID namespace init");

    FILE *net = fopen("/proc/net/dev", "r");
    char *line = NULL;
    size_t length = 0;
    int loopback = 0;
    require(net != NULL, "read network interface list");
    while (getline(&line, &length, net) >= 0) {
        char *colon = strchr(line, ':');
        if (!colon) continue;
        *colon = '\0';
        require(strcmp(line + strspn(line, " \t"), "lo") == 0, "only loopback exists");
        ++loopback;
    }
    require(!ferror(net) && loopback == 1, "check network interface list");
    free(line);
    fclose(net);
}

static int option(const char *options, const char *wanted) {
    size_t length = strlen(wanted);
    for (const char *p = options; p != NULL; ) {
        if (strncmp(p, wanted, length) == 0 && (p[length] == ',' || p[length] == '\0')) return 1;
        p = strchr(p, ',');
        if (p != NULL) ++p;
    }
    return 0;
}

/* Check the effective mount set, not only the Bubblewrap argument list. */
static void mounts(char **paths, size_t count) {
    FILE *table = fopen("/proc/self/mountinfo", "r");
    char *line = NULL;
    size_t length = 0;
    unsigned char *seen = calloc(count, 1);
    const char *masks[] = {"/proc/sys", "/proc/sysrq-trigger", "/proc/irq", "/proc/bus"};
    unsigned char masked[sizeof(masks) / sizeof(*masks)] = {0};
    require(table != NULL && seen != NULL, "read mount table");
    while (getline(&line, &length, table) >= 0) {
        char *saved = NULL;
        char *field = strtok_r(line, " ", &saved);
        for (int i = 0; i < 4 && field != NULL; ++i) field = strtok_r(NULL, " ", &saved);
        char *flags = strtok_r(NULL, " ", &saved);
        require(field != NULL && flags != NULL, "mount record fields");
        size_t i = 0;
        while (i < count && strcmp(field, paths[i]) != 0) ++i;
        if (i < count) {
            require(!seen[i], "duplicate mount");
            seen[i] = 1;
        } else {
            size_t j = 0;
            while (j < sizeof(masked) && strcmp(field, masks[j]) != 0) ++j;
            require(j < sizeof(masked) && !masked[j], field);
            masked[j] = 1;
        }
        require(option(flags, "nosuid") && option(flags, "nodev"), field);
        require(option(flags, strcmp(field, "/jail/tmp") == 0 ? "rw" : "ro"), field);
        fprintf(stderr, "mount %s %s\n", field, flags);
    }
    require(!ferror(table), "read complete mount table");
    for (size_t i = 0; i < count; ++i) require(seen[i], paths[i]);
    struct statfs root;
    require(statfs("/", &root) == 0 && root.f_type == TMPFS_MAGIC, "empty tmpfs root");
    struct statfs proc;
    require(statfs("/proc", &proc) == 0 && proc.f_type == PROC_SUPER_MAGIC, "private proc filesystem");
    free(seen);
    free(line);
    fclose(table);
}

static void missing(const char *path) {
    struct stat info;
    require(lstat(path, &info) < 0 && errno == ENOENT, path);
}

static void filesystem(const char *private_path, int build) {
    static const char expected[] = "compiler-lab synthetic allowed input\n";
    char actual[sizeof(expected)];
    int fd = open("/policy-sentinel", O_RDONLY | O_NOFOLLOW);
    require(fd >= 0, "open allowed synthetic sentinel");
    require(read(fd, actual, sizeof(actual)) == (ssize_t)sizeof(expected) - 1 &&
            memcmp(actual, expected, sizeof(expected) - 1) == 0, "read allowed synthetic sentinel");
    require(close(fd) == 0, "close allowed synthetic sentinel");
    require(open("/policy-sentinel", O_WRONLY | O_NOFOLLOW) < 0 && errno == EROFS,
            "deny writes to a named input");
    require(open("/.write-check", O_WRONLY | O_CREAT | O_EXCL, 0600) < 0 && errno == EROFS,
            "deny writes to the jail root");
    missing(private_path);
    missing("/proc");
    missing("/home");
    missing("/root");
    missing("/etc");
    missing("/dev");
    if (build) {
        struct statfs scratch;
        require(statfs("/tmp", &scratch) == 0 && scratch.f_type == TMPFS_MAGIC, "tmpfs scratch");
        struct statvfs info;
        require(statvfs("/tmp", &info) == 0 && info.f_frsize != 0 &&
                info.f_blocks <= SCRATCH_BYTES / info.f_frsize, "bounded scratch mount");
        fd = open("/tmp/.write-check", O_WRONLY | O_CREAT | O_EXCL, 0600);
        require(fd >= 0 && close(fd) == 0 && unlink("/tmp/.write-check") == 0,
                "permit scratch writes");
    } else {
        missing("/tmp");
    }
    fputs("checked synthetic read, write denial, and private path absence\n", stderr);
}

/* Default deny. No sockets, namespace entry, PID handles, or process inspection. */
static void filter(int tool, int build) {
    static const int runtime[] = {
        SYS_execve, SYS_exit, SYS_exit_group, SYS_brk, SYS_mmap, SYS_mprotect,
        SYS_munmap, SYS_madvise, SYS_read, SYS_write, SYS_writev, SYS_close,
        SYS_fstat, SYS_newfstatat, SYS_lseek, SYS_futex, SYS_set_tid_address,
        SYS_set_robust_list, SYS_rseq, SYS_rt_sigaction, SYS_rt_sigprocmask,
        SYS_rt_sigreturn, SYS_sigaltstack, SYS_clock_gettime, SYS_gettimeofday,
        SYS_getpid, SYS_gettid, SYS_sched_getaffinity, SYS_getrandom,
        LAB_ARCH_PRCTL
    };
    static const int tools[] = {
        SYS_openat, SYS_readv, SYS_pread64, SYS_pwrite64, SYS_fcntl, SYS_getcwd,
        SYS_getdents64, SYS_readlinkat, SYS_faccessat, SYS_faccessat2, SYS_statx,
        SYS_uname, SYS_sysinfo, SYS_ioctl, SYS_ftruncate, SYS_fstatfs, SYS_statfs,
        SYS_prlimit64, SYS_getuid, SYS_geteuid, SYS_getgid, SYS_getegid,
        SYS_sched_yield, SYS_fsync, SYS_fdatasync, SYS_unlinkat, SYS_renameat,
        SYS_renameat2, SYS_fchmod, SYS_fchmodat, SYS_dup, SYS_dup3, SYS_pipe2,
        SYS_mremap, SYS_getrusage, SYS_times,
        /* LLVM and the x86-64 clang driver check executables with access(2).
           AArch64 has no separate access syscall and uses faccessat. */
#ifdef SYS_access
        SYS_access,
#endif
        LAB_ARCH_PRCTL
    };
    static const int build_only[] = {SYS_wait4, SYS_waitid};
    struct sock_filter code[256];
    size_t n = 0;
#define ADD(instruction) (code[n++] = (struct sock_filter)instruction)
#define PERMIT(number) do { \
        ADD(BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, (number), 0, 1)); \
        ADD(BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW)); \
    } while (0)
    ADD(BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, arch)));
    ADD(BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, LAB_AUDIT_ARCH, 1, 0));
    ADD(BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS));
    ADD(BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)));
    for (size_t i = 0; i < sizeof(runtime) / sizeof(*runtime); ++i) PERMIT(runtime[i]);
    if (tool) for (size_t i = 0; i < sizeof(tools) / sizeof(*tools); ++i) PERMIT(tools[i]);
    if (build) {
        for (size_t i = 0; i < sizeof(build_only) / sizeof(*build_only); ++i) PERMIT(build_only[i]);
        /* The compiler driver may fork (SIGCHLD), but cannot create namespaces. */
        ADD(BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_clone3, 0, 1));
        ADD(BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | ENOSYS));
        ADD(BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_clone, 0, 4));
        ADD(BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, args[0])));
        /* glibc fork and posix_spawn use clone with these flags only. */
        ADD(BPF_STMT(BPF_ALU | BPF_AND | BPF_K,
                     ~(CSIGNAL | CLONE_VM | CLONE_VFORK | CLONE_CHILD_CLEARTID | CLONE_CHILD_SETTID)));
        ADD(BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, 0, 0, 1));
        ADD(BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW));
    }
    ADD(BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EPERM));
#undef PERMIT
#undef ADD
    struct sock_fprog program = {.len = (unsigned short)n, .filter = code};
    require(prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 &&
            prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program) == 0, "install syscall filter");
}

static void denial(int build, int tool) {
    int families[] = {AF_INET, AF_INET6, AF_UNIX};
    for (size_t i = 0; i < sizeof(families) / sizeof(*families); ++i) {
        require(syscall(SYS_socket, families[i], SOCK_STREAM, 0) == -1 && errno == EPERM,
                "deny socket creation without a network request");
    }
    if (!build) {
        long pid = syscall(SYS_clone, SIGCHLD, 0, 0, 0, 0);
        if (pid == 0) _exit(126);
        require(pid == -1 && errno == EPERM, "deny creation of an empty child");
    }
    if (!tool) {
        require(open("/policy-sentinel", O_RDONLY) == -1 && errno == EPERM,
                "deny execution-stage file opens");
    }
    fputs("checked socket denial and stage syscall policy\n", stderr);
}

static void exec_tool(char **command) {
    execv(command[0], command);
    fprintf(stderr, "Linux stage cannot start: %s: %s\n", command[0], strerror(errno));
    _exit(125);
}

static int build_runner(char **command) {
    pid_t pid = fork();
    require(pid >= 0, "start the trusted runner build");
    if (pid == 0) {
        require(dup3(STDERR_FILENO, STDOUT_FILENO, 0) == STDOUT_FILENO, "isolate build diagnostics");
        exec_tool(command);
    }
    int status;
    pid_t waited;
    do { waited = waitpid(pid, &status, 0); } while (waited < 0 && errno == EINTR);
    require(waited == pid, "wait for the trusted runner build");
    if (!WIFEXITED(status)) return 128 + WTERMSIG(status);
    if (WEXITSTATUS(status) != 0) return WEXITSTATUS(status);
    int fd = open("/tmp/runner", O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
    struct stat info;
    require(fd >= 0 && fstat(fd, &info) == 0 && S_ISREG(info.st_mode) &&
            info.st_size > 0 && info.st_size <= OUTPUT_BYTES, "bounded runner binary");
    char buffer[16384];
    for (off_t remaining = info.st_size; remaining > 0; ) {
        ssize_t count = read(fd, buffer, remaining < (off_t)sizeof(buffer) ? (size_t)remaining : sizeof(buffer));
        require(count > 0, "read exactly the built runner bytes");
        for (ssize_t offset = 0; offset < count; ) {
            ssize_t copied = write(STDOUT_FILENO, buffer + offset, (size_t)(count - offset));
            require(copied > 0, "export the built runner bytes");
            offset += copied;
        }
        remaining -= count;
    }
    return 0;
}

int main(int argc, char **argv) {
    require(argc >= 12, "gate arguments");
    int probe = strcmp(argv[1], "probe") == 0;
    int build = strcmp(argv[1], "build") == 0;
    int tool = build || strcmp(argv[1], "tool") == 0;
    require(probe || tool || strcmp(argv[1], "execute") == 0, "stage kind");
    size_t count = 0;
    while (9 + count < (size_t)argc && strcmp(argv[9 + count], "--") != 0) ++count;
    require(9 + count < (size_t)argc && (probe || 10 + count < (size_t)argc), "mount list and command");
    namespaces(argv + 3);
    mounts(argv + 9, count);
    require(chroot("/jail") == 0 && chdir("/") == 0, "enter the final filesystem root");
    require(syscall(SYS_close_range, 3, UINT_MAX, 0) == 0, "close inherited descriptors");
    struct __user_cap_header_struct header = { _LINUX_CAPABILITY_VERSION_3, 0 };
    struct __user_cap_data_struct caps[2] = {{0}};
    require(prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0) == 0 &&
            syscall(SYS_capset, &header, caps) == 0 &&
            prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) == 0, "drop gate privileges");
    limit(RLIMIT_CORE, 0);
    limit(RLIMIT_AS, MEMORY_BYTES);
    limit(RLIMIT_CPU, 60);
    limit(RLIMIT_NPROC, 64);
    limit(RLIMIT_NOFILE, 128);
    limit(RLIMIT_FSIZE, OUTPUT_BYTES);
    limit(RLIMIT_MEMLOCK, 0);
    limit(RLIMIT_STACK, 8U * 1024U * 1024U);
    filesystem(argv[2], build);
    require(clearenv() == 0 && setenv("LC_ALL", "C", 1) == 0 &&
            setenv("PATH", "/tools:/usr/bin:/bin", 1) == 0, "construct the payload environment");
    if (tool) require(setenv("LD_LIBRARY_PATH", "/libraries", 1) == 0, "select named runtime libraries");
    if (build) require(setenv("TMPDIR", "/tmp", 1) == 0, "select private scratch");
    filter(tool, build);
    denial(build, tool);
    fputs(READY "\n", stderr);
    if (probe) return 0;
    char **command = argv + 10 + count;
    return build ? build_runner(command) : (exec_tool(command), 125);
}
