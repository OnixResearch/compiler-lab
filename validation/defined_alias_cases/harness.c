#include <inttypes.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>

_Static_assert(CHAR_BIT == 8, "eight-bit bytes required");

extern uint64_t alias_kernel(unsigned char *a, unsigned char *b, uint64_t acc);

static int parse_word(const unsigned char row[17], uint64_t *value) {
    if (row[16] != '\n') {
        return 0;
    }
    uint64_t word = 0;
    for (size_t i = 0; i < 16; ++i) {
        unsigned char ch = row[i];
        unsigned int digit;
        if ('0' <= ch && ch <= '9') {
            digit = ch - '0';
        } else if ('a' <= ch && ch <= 'f') {
            digit = ch - 'a' + 10;
        } else {
            return 0;
        }
        word = (word << 4) | digit;
    }
    *value = word;
    return 1;
}

int main(void) {
    unsigned char row[17];
    for (size_t index = 0; ; ++index) {
        size_t count = fread(row, 1, sizeof row, stdin);
        if (count == 0 && feof(stdin) && !ferror(stdin)) {
            break;
        }
        uint64_t input;
        if (count != sizeof row || !parse_word(row, &input)) {
            return 2;
        }
        unsigned char image[] = INITIAL;
        uint64_t result = alias_kernel(image + A_BASE, image + B_BASE, input);
#if GUARD_CONTROL
        image[sizeof image - 1] ^= 1;
#endif
        printf("%zu %016" PRIx64 " ", index, result);
        for (size_t pos = 0; pos < sizeof image; ++pos) {
            printf("%02x", (unsigned int)image[pos]);
        }
        putchar('\n');
    }
    return fflush(stdout) == EOF || ferror(stdout);
}
