/* This adapter changes one publication operation in an owned cache directory. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int result_entry(const char *source)
{
    unsigned char header[4];
    int fd = open(source, O_RDONLY);
    if (fd < 0) return 0;
    ssize_t count = read(fd, header, sizeof(header));
    close(fd);
    return count == sizeof(header) && header[0] == 0xcc && header[1] == 0xac
        && header[2] == 1 && header[3] == 0;
}

int fault_rename(const char *source, const char *target)
{
    const char *root = getenv("LAB_FAULT_ROOT");
    const char *receipt = getenv("LAB_FAULT_RECEIPT");
    const char *mode = getenv("LAB_FAULT_MODE");
    if (root && receipt && mode
        && strncmp(target, root, strlen(root)) == 0
        && target[strlen(root)] == '/' && result_entry(source)) {
        int fd = open(receipt, O_WRONLY | O_CREAT | O_EXCL, 0600);
        if (fd >= 0) {
            dprintf(fd, "%ld\n%s\n%s\n%s\n", (long)getpid(), source, target, mode);
            close(fd);
        }
        if (strcmp(mode, "fail") == 0) {
            errno = EIO;
            return -1;
        }
        if (strcmp(mode, "hold") == 0) {
            raise(SIGSTOP);
            _exit(125);
        }
    }
    return renameat(AT_FDCWD, source, AT_FDCWD, target);
}

#ifdef __APPLE__
__attribute__((used)) static struct {
    const void *replacement;
    const void *original;
} interpose_rename __attribute__((section("__DATA,__interpose"))) = {
    (const void *)(unsigned long)&fault_rename,
    (const void *)(unsigned long)&rename
};
#else
int rename(const char *source, const char *target)
{
    return fault_rename(source, target);
}
#endif
