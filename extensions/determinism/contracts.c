#include <inttypes.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

_Static_assert(CHAR_BIT == 8, "Eight-bit bytes are required");
_Static_assert(sizeof(uint64_t) * CHAR_BIT == 64, "Exact uint64_t is required");

/* Use unsigned operations. Do not convert unsigned words to signed integers. */
static uint64_t signed_scale(uint64_t value, uint64_t shift) {
    uint32_t amount = (uint32_t)(shift & UINT64_C(63));
    if (amount == 0u) return value;
    uint64_t result = value >> amount;
    if ((value >> 63u) != 0u) result |= UINT64_MAX << (64u - amount);
    return result;
}

static uint64_t mix64(uint64_t x, uint64_t y) {
    uint64_t z = x + y;
    z = (z ^ (z >> 30u)) * UINT64_C(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27u)) * UINT64_C(0x94d049bb133111eb);
    return z ^ (z >> 31u);
}

static uint64_t slice_end(uint64_t start, uint64_t length) {
    uint64_t end = start + length;
    if (end < start) return UINT64_MAX;
    if (end > (UINT64_C(1) << 63) - 1u) return UINT64_MAX - 1u;
    return end;
}

static uint64_t packed_fields(uint64_t x, uint64_t y) {
    return ((x & UINT64_C(0xffffffff)) << 32) | (y & UINT64_C(0xffffffff));
}

static uint64_t saturating_counter(uint64_t x, uint64_t y) {
    uint64_t sum = x + y;
    return sum < x ? UINT64_MAX : sum;
}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    FILE *input = fopen(argv[1], "r");
    if (input == NULL) return 2;
    char name[32];
    uint64_t x, y;
    int count;
    while ((count = fscanf(input, "%31s %" SCNu64 " %" SCNu64, name, &x, &y)) == 3) {
        uint64_t value;
        if (strcmp(name, "signed-scale") == 0) value = signed_scale(x, y);
        else if (strcmp(name, "mix64") == 0) value = mix64(x, y);
        else if (strcmp(name, "slice-range") == 0) value = slice_end(x, y);
        else if (strcmp(name, "packed-fields") == 0) value = packed_fields(x, y);
        else if (strcmp(name, "saturating-counter") == 0) value = saturating_counter(x, y);
        else { fclose(input); return 2; }
        if (printf("%" PRIu64 "\n", value) < 0) { fclose(input); return 2; }
    }
    int failed = count != EOF || ferror(input);
    if (fclose(input) != 0) failed = 1;
    return failed ? 2 : 0;
}
