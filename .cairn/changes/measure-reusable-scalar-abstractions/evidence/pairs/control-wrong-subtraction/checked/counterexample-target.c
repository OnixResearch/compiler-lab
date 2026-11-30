#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
extern uint64_t probe(uint64_t, uint64_t);
int main(void) {
  printf("%" PRIu64 "\n", probe(UINT64_C(1), UINT64_C(0)));
  return 0;
}
