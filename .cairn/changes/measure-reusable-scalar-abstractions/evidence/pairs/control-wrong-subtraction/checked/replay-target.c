#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
extern uint64_t probe(uint64_t, uint64_t);
int main(void) {
  printf("%" PRIu64 "\n", probe(UINT64_C(0), UINT64_C(0)));
  printf("%" PRIu64 "\n", probe(UINT64_C(0), UINT64_C(1)));
  printf("%" PRIu64 "\n", probe(UINT64_C(0), UINT64_C(9223372036854775808)));
  printf("%" PRIu64 "\n", probe(UINT64_C(0), UINT64_C(18446744073709551615)));
  printf("%" PRIu64 "\n", probe(UINT64_C(1), UINT64_C(0)));
  printf("%" PRIu64 "\n", probe(UINT64_C(1), UINT64_C(1)));
  printf("%" PRIu64 "\n", probe(UINT64_C(1), UINT64_C(9223372036854775808)));
  printf("%" PRIu64 "\n", probe(UINT64_C(1), UINT64_C(18446744073709551615)));
  printf("%" PRIu64 "\n", probe(UINT64_C(9223372036854775808), UINT64_C(0)));
  printf("%" PRIu64 "\n", probe(UINT64_C(9223372036854775808), UINT64_C(1)));
  printf("%" PRIu64 "\n", probe(UINT64_C(9223372036854775808), UINT64_C(9223372036854775808)));
  printf("%" PRIu64 "\n", probe(UINT64_C(9223372036854775808), UINT64_C(18446744073709551615)));
  printf("%" PRIu64 "\n", probe(UINT64_C(18446744073709551615), UINT64_C(0)));
  printf("%" PRIu64 "\n", probe(UINT64_C(18446744073709551615), UINT64_C(1)));
  printf("%" PRIu64 "\n", probe(UINT64_C(18446744073709551615), UINT64_C(9223372036854775808)));
  printf("%" PRIu64 "\n", probe(UINT64_C(18446744073709551615), UINT64_C(18446744073709551615)));
  return 0;
}
