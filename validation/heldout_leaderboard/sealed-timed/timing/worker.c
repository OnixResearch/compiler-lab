
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <mach/mach.h>
#include <mach/thread_policy.h>

typedef uint64_t (*fn_t)(uint64_t, uint64_t);

static void die(const char *message) {
    perror(message);
    _exit(2);
}

static void read_all(int fd, void *buffer, size_t count) {
    unsigned char *p = buffer;
    while (count) {
        ssize_t got = read(fd, p, count);
        if (got <= 0) _exit(3);
        p += got;
        count -= (size_t)got;
    }
}

static void write_all(int fd, const void *buffer, size_t count) {
    const unsigned char *p = buffer;
    while (count) {
        ssize_t put = write(fd, p, count);
        if (put <= 0) _exit(3);
        p += put;
        count -= (size_t)put;
    }
}

static fn_t load(const char *path) {
    FILE *file = fopen(path, "rb");
    if (file == NULL) die(path);
    if (fseek(file, 0, SEEK_END)) die("seek");
    long length = ftell(file);
    if (length <= 0 || length > 16384) _exit(4);
    void *page = mmap(NULL, 16384, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (page == MAP_FAILED) die("mmap");
    rewind(file);
    if (fread(page, 1, (size_t)length, file) != (size_t)length) die("read");
    fclose(file);
    if (mprotect(page, 16384, PROT_READ | PROT_EXEC)) die("mprotect");
    __builtin___clear_cache((char *)page, (char *)page + 16384);
    return (fn_t)page;
}

static uint64_t batch(fn_t function, const uint64_t *input, size_t count, int repetitions) {
    uint64_t accumulator = 0;
    for (int pass = 0; pass < repetitions; pass++) {
        for (size_t index = 0; index < count; index++) {
            uint64_t x = input[2 * index];
            uint64_t y = input[2 * index + 1];
            uint64_t expected = x ^ ((y << 17) | (y >> 47));
            uint64_t got = function(x, y);
            if (got != expected) _exit(5);
            accumulator ^= got;
        }
    }
    return accumulator;
}

int main(int argc, char **argv) {
    if (argc != 5) _exit(2);
    thread_affinity_policy_data_t affinity = {0};
    thread_policy_set(mach_thread_self(), THREAD_AFFINITY_POLICY,
                      (thread_policy_t)&affinity, THREAD_AFFINITY_POLICY_COUNT);
    fn_t baseline = load(argv[1]);
    fn_t candidate = load(argv[2]);
    FILE *file = fopen(argv[3], "rb");
    if (file == NULL) die(argv[3]);
    uint64_t input[256];
    size_t words = fread(input, sizeof(uint64_t), 256, file);
    fclose(file);
    if (words != 256) _exit(6);
    int repetitions = atoi(argv[4]);
    if (repetitions < 1) _exit(7);
    unsigned char command;
    for (;;) {
        read_all(STDIN_FILENO, &command, 1);
        if (command == 'Q') return 0;
        unsigned char ack = 6;
        if (command == 'B') batch(baseline, input, 128, repetitions);
        else if (command == 'C') batch(candidate, input, 128, repetitions);
        else if (command != 'P') ack = 21;
        write_all(STDOUT_FILENO, &ack, 1);
    }
}
