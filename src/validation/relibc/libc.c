#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int reject(const char *name) {
    fprintf(stderr, "compiler-lab relibc probe rejection: %s\n", name);
    return 1;
}

static int compare_int(const void *left, const void *right) {
    const int a = *(const int *)left;
    const int b = *(const int *)right;
    return (a > b) - (a < b);
}

int main(void) {
    unsigned char *bytes = calloc(32, sizeof(*bytes));
    unsigned int sum = 0;
    if (bytes == NULL) return reject("calloc");
    for (size_t index = 0; index < 32; ++index) {
        if (bytes[index] != 0) return reject("calloc-zero");
        bytes[index] = (unsigned char)index;
    }
    unsigned char *larger = realloc(bytes, 64);
    if (larger == NULL) {
        free(bytes);
        return reject("realloc");
    }
    bytes = larger;
    for (size_t index = 0; index < 32; ++index) {
        if (bytes[index] != index) return reject("realloc-preserve");
    }
    for (size_t index = 32; index < 64; ++index) bytes[index] = (unsigned char)index;
    for (size_t index = 0; index < 64; ++index) sum += bytes[index];
    free(bytes);
    char *copy = malloc(16);
    if (copy == NULL) return reject("malloc");
    memset(copy, 'x', 15);
    copy[15] = '\0';
    if (strlen(copy) != 15 || copy[0] != 'x' || copy[14] != 'x') return reject("malloc-write");
    free(copy);
    if (sum != 2016) return reject("allocation-sum");
    if (printf("allocation=%u\n", sum) < 0) return reject("allocation-output");

    char overlap[16] = "abcdefghij";
    if (memmove(overlap + 2, overlap, 8) != overlap + 2) return reject("memmove-return");
    if (memcmp(overlap, "ababcdefgh", 11) != 0) return reject("memmove-right");
    memmove(overlap, overlap + 2, 8);
    if (memcmp(overlap, "abcdefghgh", 11) != 0) return reject("memmove-left");
    if (printf("memmove=%s\n", overlap) < 0) return reject("memmove-output");

    char text[32];
    if (strcpy(text, "alpha") != text) return reject("strcpy");
    if (strcat(text, ":beta") != text) return reject("strcat");
    if (strlen(text) != 10 || strcmp(text, "alpha:beta") != 0) return reject("strings");
    if (strchr(text, ':') != text + 5 || strstr(text, "beta") != text + 6) return reject("string-search");
    if (strchr(text, 'z') != NULL) return reject("string-absent");
    if (printf("strings=%s\n", text) < 0) return reject("strings-output");

    char *end = NULL;
    errno = 0;
    long signed_value = strtol(" -12345tail", &end, 10);
    if (signed_value != -12345 || end == NULL || strcmp(end, "tail") != 0 || errno != 0) return reject("strtol");
    unsigned long unsigned_value = strtoul("0xff!", &end, 0);
    if (unsigned_value != 255 || end == NULL || strcmp(end, "!") != 0) return reject("strtoul");
    errno = 0;
    long overflow = strtol("9999999999999999999999999999999999999999", &end, 10);
    if (overflow != LONG_MAX || errno != ERANGE || *end != '\0') return reject("strtol-overflow");
    const char invalid[] = "word";
    if (strtol(invalid, &end, 10) != 0 || end != invalid) return reject("strtol-no-digits");
    if (printf("conversion=%ld,%lu,overflow\n", signed_value, unsigned_value) < 0) return reject("conversion-output");

    int values[] = {INT_MAX, 0, -7, INT_MIN, 42, -7};
    const int expected[] = {INT_MIN, -7, -7, 0, 42, INT_MAX};
    qsort(values, sizeof(values) / sizeof(values[0]), sizeof(values[0]), compare_int);
    for (size_t index = 0; index < sizeof(values) / sizeof(values[0]); ++index) {
        if (values[index] != expected[index]) return reject("qsort");
    }
    int key = 42;
    int *found = bsearch(&key, values, sizeof(values) / sizeof(values[0]), sizeof(values[0]), compare_int);
    if (found == NULL || *found != 42) return reject("bsearch");
    if (printf("sorting=min,-7,-7,0,42,max\n") < 0) return reject("sorting-output");

    char formatted[64];
    int count = snprintf(formatted, sizeof(formatted), "%s:%d:%04x", "item", -17, 42u);
    if (count != 13 || strcmp(formatted, "item:-17:002a") != 0) return reject("snprintf");
    char short_buffer[5];
    if (snprintf(short_buffer, sizeof(short_buffer), "%s", "abcdef") != 6 || strcmp(short_buffer, "abcd") != 0) return reject("snprintf-truncate");
    int number = 0;
    unsigned int hex = 0;
    char word[8] = {0};
    if (sscanf("37 ff word", "%d %x %7s", &number, &hex, word) != 3 || number != 37 || hex != 255 || strcmp(word, "word") != 0) return reject("sscanf");
    FILE *stream = tmpfile();
    if (stream == NULL) return reject("tmpfile");
    if (fprintf(stream, "%s %d\n", "record", 73) != 10 || fflush(stream) != 0) return reject("file-write");
    rewind(stream);
    char line[32];
    if (fgets(line, sizeof(line), stream) == NULL || strcmp(line, "record 73\n") != 0) return reject("file-read");
    if (fgetc(stream) != EOF || !feof(stream) || ferror(stream)) return reject("file-eof");
    if (fclose(stream) != 0) return reject("file-close");
    if (printf("formatted=item:-17:002a,37,255,word,record 73\n") < 0) return reject("formatted-output");
    return fflush(stdout) == 0 ? 0 : reject("stdout-flush");
}
