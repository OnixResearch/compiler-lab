#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

/* These are fixed protocol bounds, not the loop trip counts. */
enum { MAX = 32 * 4, GUARD = 2, WORDS = MAX + 2 * GUARD };

extern void dispatch(unsigned map, uint32_t *out, uint32_t *scratch,
                     const uint32_t *a, const uint32_t *b, const uint32_t *m,
                     size_t n, unsigned fault);

static int read_words(uint32_t *p, size_t n) {
    for (size_t i = 0; i < n; ++i) {
        unsigned char b[4];
        if (fread(b, 1, sizeof b, stdin) != sizeof b) return 0;
        p[i] = (uint32_t)b[0] | ((uint32_t)b[1] << 8) |
               ((uint32_t)b[2] << 16) | ((uint32_t)b[3] << 24);
    }
    return 1;
}

static int write_words(const uint32_t *p, size_t n) {
    for (size_t i = 0; i < n; ++i) {
        uint32_t w = p[i];
        unsigned char b[4] = {w, w >> 8, w >> 16, w >> 24};
        if (fwrite(b, 1, sizeof b, stdout) != sizeof b) return 0;
    }
    return 1;
}

int main(int argc, char **argv) {
    uint32_t a[MAX], b[MAX], m[MAX], out[WORDS], scratch[MAX];
    uint32_t header[2];
    if (argc != 2 || (argv[1][0] != '0' && argv[1][0] != '1') || argv[1][1]) return 2;
    unsigned fault = (unsigned)(argv[1][0] - '0');
    if (!read_words(header, 2)) return 2;
    unsigned maps = header[0], count = header[1];
    if (!maps || maps > 32 || !count || count > MAX || count % 4) return 2;
    size_t total = count + 2 * GUARD;
    for (unsigned map = 0; map < maps; ++map) {
        if (!read_words(a, count) || !read_words(b, count) || !read_words(m, count)) return 2;
        for (size_t n = 0; n <= count; ++n) {
            for (size_t j = 0; j < total; ++j) out[j] = UINT32_C(0xdead0000) + (uint32_t)j;
            dispatch(map, out + GUARD, scratch, a, b, m, n, fault);
            if (!write_words(out, total)) return 3;
        }
    }
    return fgetc(stdin) == EOF && !ferror(stdin) && fflush(stdout) == 0 ? 0 : 3;
}
