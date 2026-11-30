#include <ctype.h>
#include <inttypes.h>
#include <stdio.h>
#include <string.h>

enum { WORDS = 116 };

void lab_batch(const uint64_t *restrict a, const uint64_t *restrict b,
               uint64_t *restrict out, size_t len);

static int next_nonspace(void) {
    int c;
    do {
        c = getchar();
    } while (isspace(c));
    return c;
}

static int read_word(uint64_t *out) {
    int c = next_nonspace();
    uint64_t n = 0;
    if (!isdigit(c)) return 0;
    do {
        unsigned digit = (unsigned)(c - '0');
        if (n > (UINT64_MAX - digit) / 10) return 0;
        n = 10 * n + digit;
        c = getchar();
    } while (isdigit(c));
    if (c != EOF && !isspace(c)) return 0;
    *out = n;
    return 1;
}

// r[impl vector_batches.prefix_words]
int main(int argc, char **argv) {
    int control_index = -1;
    if (argc == 2 && strcmp(argv[1], "wrong-last") == 0) control_index = 8;
    else if (argc == 2 && strcmp(argv[1], "wrong-suffix") == 0) control_index = 9;
    else if (argc != 1) return 2;

    uint64_t a[WORDS], b[WORDS], guarded[WORDS + 2];
    uint64_t *out = guarded + 1;
    size_t lengths[WORDS + 1];
    for (size_t i = 0; i < WORDS; ++i) {
        if (!read_word(&a[i]) || !read_word(&b[i])) return 1;
    }
    for (size_t i = 0; i <= WORDS; ++i) {
        uint64_t len;
        if (!read_word(&len) || len != i) return 1;
        lengths[i] = (size_t)len;
    }
    if (next_nonspace() != EOF || ferror(stdin)) return 1;

    for (size_t i = 0; i <= WORDS; ++i) {
        size_t len = lengths[i];
        guarded[0] = UINT64_C(0x1e57cafe1e57cafe);
        guarded[WORDS + 1] = UINT64_C(0xfeedba5efeedba5e);
        for (size_t j = 0; j < WORDS; ++j) out[j] = UINT64_C(0x5aa51111aa552222);
        lab_batch(a, b, out, len);
        // Observer controls change one bit after the batch returns.
        if (len == 9 && control_index >= 0) out[control_index] ^= UINT64_C(1);
        printf("%zu", len);
        for (size_t j = 0; j < WORDS + 2; ++j) printf(" %016" PRIx64, guarded[j]);
        putchar('\n');
    }
    return fflush(stdout) != 0 || ferror(stdout);
}
