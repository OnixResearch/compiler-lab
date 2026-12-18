#include <stdint.h>
#include <stdio.h>
#include <time.h>

int main(int argc, char **argv) {
    const char *path = argc > 1 ? argv[1] : "validation/goose/csr/csr_input.txt";
    FILE *file = fopen(path, "r");
    if (!file) {
        fprintf(stderr, "cannot read %s\n", path);
        return 2;
    }
    uint32_t offsets[7];
    uint32_t targets[12];
    for (int i = 0; i < 7; i++) {
        if (fscanf(file, "%u", &offsets[i]) != 1) return 2;
    }
    for (int i = 0; i < 12; i++) {
        if (fscanf(file, "%u", &targets[i]) != 1) return 2;
    }
    fclose(file);
    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    uint64_t total = 0;
    for (uint32_t round = 0; round < 100000000; round++) {
        uint32_t sum = 0;
        for (uint32_t v = 0; v < 6; v++) {
            for (uint32_t e = offsets[v]; e < offsets[v + 1]; e++) {
                sum += v * 10 + targets[e];
            }
        }
        total += sum;
    }
    clock_gettime(CLOCK_MONOTONIC, &t1);
    uint64_t ns = (uint64_t)(t1.tv_sec - t0.tv_sec) * 1000000000ull
                + (uint64_t)(t1.tv_nsec - t0.tv_nsec);
    printf("%llu:%u:%llu\n", (unsigned long long)total, 12u, (unsigned long long)ns);
    return 0;
}
