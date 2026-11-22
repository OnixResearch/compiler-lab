typedef unsigned long usize;

static inline long syscall3(long number, long a, long b, long c) {
    long result;
    __asm__ volatile("syscall"
                     : "=a"(result)
                     : "a"(number), "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "memory");
    return result;
}

static long read_stdin(char *buffer, usize length) {
    return syscall3(0, 0, (long)buffer, (long)length);
}

static long write_stdout(const char *buffer, usize length) {
    return syscall3(1, 1, (long)buffer, (long)length);
}

static void exit_process(int code) {
    syscall3(60, code, 0, 0);
    __builtin_unreachable();
}

static usize format_count(char *out, unsigned long value) {
    char digits[20];
    usize count = 0;
    if (value == 0) {
        out[0] = '0';
        return 1;
    }
    while (value > 0) {
        digits[count++] = (char)('0' + (value % 10));
        value /= 10;
    }
    for (usize i = 0; i < count; i++) {
        out[i] = digits[count - 1 - i];
    }
    return count;
}

void _start(void) {
    char buffer[4096];
    char out[80];
    unsigned long bytes = 0;
    unsigned long lines = 0;
    unsigned long words = 0;
    int in_word = 0;
    for (;;) {
        long n = read_stdin(buffer, sizeof buffer);
        if (n <= 0) {
            break;
        }
        bytes += (unsigned long)n;
        for (long i = 0; i < n; i++) {
            char c = buffer[i];
            if (c == '\n') {
                lines++;
            }
            if (c == ' ' || c == '\n' || c == '\t' || c == '\r' || c == '\v' || c == '\f') {
                in_word = 0;
            } else if (!in_word) {
                in_word = 1;
                words++;
            }
        }
    }
    usize length = 0;
    length += format_count(out + length, lines);
    out[length++] = ' ';
    length += format_count(out + length, words);
    out[length++] = ' ';
    length += format_count(out + length, bytes);
    out[length++] = '\n';
    long total = 0;
    while (total < (long)length) {
        long written = write_stdout(out + total, (usize)((long)length - total));
        if (written <= 0) {
            break;
        }
        total += written;
    }
    exit_process(0);
}
