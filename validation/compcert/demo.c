#include <stdio.h>
int main(void) {
    unsigned long sum = 0;
    for (unsigned long i = 0; i < 10; i++) {
        sum += i;
    }
    printf("%lu\n", sum);
    return 0;
}
