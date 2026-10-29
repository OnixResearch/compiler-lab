#include <stdio.h>
#include <string.h>

int main(void) {
    const size_t actual = strlen("relibc");
    if (actual != 7) {
        fprintf(stderr, "compiler-lab relibc false-expectation: strlen=%zu expected=7\n", actual);
        return 86;
    }
    return 0;
}
