"""Emit the checked integer matrix program as a C11 executable."""

from . import model as schedule_model


_DATA_LIMIT = 16 * 1024 * 1024


def _aligned_size(size):
    return (size + 63) // 64 * 64


def _expression(value, variables):
    if type(value) is int:
        if value < 0:
            return f"(-INT64_C({-value}))"
        return f"INT64_C({value})"
    if isinstance(value, str):
        return variables[value]
    operator, left, right = value
    left = _expression(left, variables)
    right = _expression(right, variables)
    if operator == "min":
        return f"index_min({left}, {right})"
    return f"({left} {operator} {right})"


def _function(name, body, allocations):
    buffers = {"A": "A", "B": "B", "C": "C"}
    lines = [
        f"static NOINLINE void {name}(const uint32_t *restrict A,",
        "    const uint32_t *restrict B, uint32_t *restrict C,",
        "    unsigned char *restrict workspace) {",
    ]
    for index, (buffer, allocation) in enumerate(allocations.items()):
        symbol = f"scratch_{index}"
        buffers[buffer] = symbol
        lines.append(
            f"    uint32_t *{symbol} = (uint32_t *)(void *)"
            f"(workspace + {allocation['offset_bytes']});"
        )
    counter = 0

    def cell(value, variables):
        buffer, index = value
        return f"{buffers[buffer]}[{_expression(index, variables)}]"

    def nodes(sequence, variables, level):
        nonlocal counter
        indent = "    " * level
        for node in sequence:
            operation = node["op"]
            if operation == "for":
                symbol = f"loop_{counter}"
                counter += 1
                start = _expression(node["start"], variables)
                stop = _expression(node["stop"], variables)
                step = _expression(node["step"], variables)
                lines.append(
                    f"{indent}for (int64_t {symbol} = {start}; "
                    f"{symbol} < {stop}; {symbol} += {step}) {{"
                )
                nested = dict(variables)
                nested[node["var"]] = symbol
                nodes(node["body"], nested, level + 1)
                lines.append(f"{indent}}}")
            elif operation == "set":
                destination = cell(node["dst"], variables)
                value = node["value"]
                source = "UINT32_C(0)" if type(value) is int else cell(value, variables)
                lines.append(f"{indent}{destination} = {source};")
            elif operation == "mac":
                destination = cell(node["dst"], variables)
                left = cell(node["left"], variables)
                right = cell(node["right"], variables)
                lines.append(
                    f"{indent}{destination} = (uint32_t)((uint64_t){destination} + "
                    f"(uint64_t){left} * (uint64_t){right});"
                )
            else:
                raise ValueError("The checked phase contains an unknown operation.")

    nodes(body, {}, 1)
    lines.append("}")
    return "\n".join(lines)


def emit(contract, plan, model, instrumented=False):
    """Return C11 source for a program and its exact checked allocation map."""
    if type(instrumented) is not bool:
        raise ValueError("The instrumented flag must be a boolean.")
    checked = schedule_model.check(contract, plan)
    if checked != model:
        raise ValueError("The model record does not match the checked program.")
    phases = {
        node["name"]: node["body"]
        for node in plan["program"]
        if node["op"] == "phase"
    }
    allocations = checked["allocations"]
    functions = "\n\n".join(
        (
            _function("pack_input", phases.get("pack", []), allocations),
            _function("compute_output", phases["compute"], allocations),
        )
    )
    a_words = contract["m"] * contract["lda"]
    b_words = contract["k"] * contract["ldb"]
    c_words = contract["m"] * contract["ldc"]
    a_bytes = _aligned_size(a_words * 4)
    b_bytes = _aligned_size(b_words * 4)
    c_bytes = _aligned_size(c_words * 4)
    workspace_bytes = _aligned_size(checked["workspace_bytes"])
    replacements = {
        "@FUNCTIONS@": functions,
        "@A_WORDS@": str(a_words),
        "@B_WORDS@": str(b_words),
        "@C_WORDS@": str(c_words),
        "@B_OFFSET@": str(a_bytes),
        "@C_OFFSET@": str(a_bytes + b_bytes),
        "@WORKSPACE_OFFSET@": str(a_bytes + b_bytes + c_bytes),
        "@SAMPLES_OFFSET@": str(a_bytes + b_bytes + c_bytes + workspace_bytes),
        "@DATA_LIMIT@": str(_DATA_LIMIT),
        "@M@": str(contract["m"]),
        "@N@": str(contract["n"]),
        "@LDC@": str(contract["ldc"]),
        "@INSTRUMENTED@": "1" if instrumented else "0",
        "@HAS_PACK@": "1" if "pack" in phases else "0",
    }
    source = _RUNTIME
    for key, value in replacements.items():
        source = source.replace(key, value)
    return source


_RUNTIME = r'''#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>

#if defined(__clang__) || defined(__GNUC__)
#define NOINLINE __attribute__((noinline))
#else
#define NOINLINE
#endif

#define INSTRUMENTED @INSTRUMENTED@
#define HAS_PACK @HAS_PACK@
#define DATA_LIMIT UINT64_C(@DATA_LIMIT@)
#define A_WORDS UINT64_C(@A_WORDS@)
#define B_WORDS UINT64_C(@B_WORDS@)
#define C_WORDS UINT64_C(@C_WORDS@)
#define SAMPLES_OFFSET UINT64_C(@SAMPLES_OFFSET@)

static inline int64_t index_min(int64_t a, int64_t b) {
    return a < b ? a : b;
}

@FUNCTIONS@

static int nanoseconds(uint64_t *value) {
    struct timespec stamp;
    if (clock_gettime(CLOCK_MONOTONIC, &stamp) != 0 || stamp.tv_sec < 0 ||
        stamp.tv_nsec < 0 || stamp.tv_nsec >= 1000000000L) {
        return 0;
    }
    if ((uintmax_t)stamp.tv_sec >
        (UINT64_MAX - (uint64_t)stamp.tv_nsec) / UINT64_C(1000000000)) {
        return 0;
    }
    *value = (uint64_t)stamp.tv_sec * UINT64_C(1000000000) +
        (uint64_t)stamp.tv_nsec;
    return 1;
}

static int count_argument(const char *text, uint32_t *result) {
    uint32_t value = 0;
    if (*text == '\0') {
        return 0;
    }
    for (const unsigned char *p = (const unsigned char *)text; *p; ++p) {
        if (*p < '0' || *p > '9') {
            return 0;
        }
        uint32_t digit = (uint32_t)(*p - '0');
        if (value > (UINT32_C(10000) - digit) / UINT32_C(10)) {
            return 0;
        }
        value = value * UINT32_C(10) + digit;
    }
    if (value == 0 || value > 10000) {
        return 0;
    }
    *result = value;
    return 1;
}

static int prepare(const uint32_t *A, const uint32_t *B, uint32_t *C,
    unsigned char *workspace, uint64_t *packing_ns) {
    uint64_t start, stop;
    if (!HAS_PACK) {
        return 1;
    }
    if (!nanoseconds(&start)) {
        return 0;
    }
    pack_input(A, B, C, workspace);
    if (!nanoseconds(&stop) || stop < start ||
        UINT64_MAX - *packing_ns < stop - start) {
        return 0;
    }
    *packing_ns += stop - start;
    return 1;
}

static int invoke(int reused, const uint32_t *A, const uint32_t *B,
    uint32_t *C, unsigned char *workspace, uint64_t *packing_ns) {
    if (!reused && HAS_PACK) {
        if (INSTRUMENTED) {
            if (!prepare(A, B, C, workspace, packing_ns)) {
                return 0;
            }
        } else {
            pack_input(A, B, C, workspace);
        }
    }
    compute_output(A, B, C, workspace);
    return 1;
}

int main(int argc, char **argv) {
    int status = 1;
    const char *error = NULL;
    FILE *input = NULL;
    FILE *output = NULL;
    unsigned char *data = NULL;
    uint32_t samples = 0, batch = 0;
    uint64_t allocation_ns = 0, input_ns = 0, packing_ns = 0, first_ns = 0;
    uint64_t start = 0, stop = 0;
    uint64_t steady_index = 0;
    volatile uint32_t sink = 0;

#define CHECK(condition, message) do { \
    if (!(condition)) { error = (message); goto cleanup; } \
} while (0)

    CHECK(argc == 6, "Expected MODE INPUT OUTPUT SAMPLES BATCH.");
    int reused = strcmp(argv[1], "reused") == 0;
    CHECK(reused || strcmp(argv[1], "cold") == 0, "Invalid mode.");
    CHECK(count_argument(argv[4], &samples) && count_argument(argv[5], &batch),
        "Invalid sample or batch count.");
    const uint32_t byte_order = UINT32_C(1);
    CHECK(CHAR_BIT == 8 && sizeof(uint32_t) == 4 &&
        *(const unsigned char *)&byte_order == 1, "Unsupported host byte order.");

    uint64_t sample_bytes = ((uint64_t)samples * sizeof(uint64_t) + 63) /
        UINT64_C(64) * UINT64_C(64);
    CHECK(SAMPLES_OFFSET <= DATA_LIMIT && sample_bytes <= DATA_LIMIT - SAMPLES_OFFSET,
        "Native data allocation exceeds 16 MiB.");
    uint64_t data_bytes = SAMPLES_OFFSET + sample_bytes;
    CHECK(data_bytes <= SIZE_MAX, "Native data allocation exceeds the host limit.");
    CHECK(nanoseconds(&start), "The allocation clock failed.");
    data = aligned_alloc(64, (size_t)data_bytes);
    CHECK(data != NULL, "Native data allocation failed.");
    CHECK(nanoseconds(&stop) && stop >= start, "The allocation clock failed.");
    allocation_ns = stop - start;
    uint32_t *A = (uint32_t *)(void *)data;
    uint32_t *B = (uint32_t *)(void *)(data + @B_OFFSET@);
    uint32_t *C = (uint32_t *)(void *)(data + @C_OFFSET@);
    unsigned char *workspace = data + @WORKSPACE_OFFSET@;
    uint64_t *sample_times = (uint64_t *)(void *)(data + SAMPLES_OFFSET);

    CHECK(nanoseconds(&start), "The input clock failed.");
    input = fopen(argv[2], "rb");
    CHECK(input != NULL, "Cannot open the input file.");
    struct stat input_stat, output_stat;
    CHECK(fstat(fileno(input), &input_stat) == 0, "Cannot inspect the input file.");
    int output_exists = stat(argv[3], &output_stat);
    CHECK(output_exists == 0 || errno == ENOENT, "Cannot inspect the output file.");
    CHECK(output_exists != 0 || input_stat.st_dev != output_stat.st_dev ||
        input_stat.st_ino != output_stat.st_ino, "Input and output files must differ.");
    CHECK(fread(A, sizeof(uint32_t), (size_t)A_WORDS, input) == (size_t)A_WORDS,
        "Cannot read the complete A buffer.");
    CHECK(fread(B, sizeof(uint32_t), (size_t)B_WORDS, input) == (size_t)B_WORDS,
        "Cannot read the complete B buffer.");
    CHECK(fgetc(input) == EOF && !ferror(input), "The input file has an invalid length.");
    int close_result = fclose(input);
    input = NULL;
    CHECK(close_result == 0, "Cannot close the input file.");
    for (size_t i = 0; i < (size_t)C_WORDS; ++i) {
        C[i] = UINT32_C(0xdeadbeef);
    }
    CHECK(nanoseconds(&stop) && stop >= start, "The input clock failed.");
    input_ns = stop - start;

    if (reused) {
        CHECK(prepare(A, B, C, workspace, &packing_ns), "The preparation clock failed.");
    }
    CHECK(nanoseconds(&start), "The first-call clock failed.");
    CHECK(invoke(reused, A, B, C, workspace, &packing_ns), "The preparation clock failed.");
    CHECK(nanoseconds(&stop) && stop >= start, "The first-call clock failed.");
    first_ns = stop - start;

    for (uint32_t sample = 0; sample < samples; ++sample) {
        CHECK(nanoseconds(&start), "The sample clock failed.");
        for (uint32_t iteration = 0; iteration < batch; ++iteration) {
            CHECK(invoke(reused, A, B, C, workspace, &packing_ns),
                "The preparation clock failed.");
            sink ^= C[(steady_index % UINT64_C(@M@)) * UINT64_C(@LDC@) +
                (steady_index % UINT64_C(@N@))];
            ++steady_index;
        }
        CHECK(nanoseconds(&stop) && stop >= start, "The sample clock failed.");
        sample_times[sample] = stop - start;
    }

    output = fopen(argv[3], "wb");
    CHECK(output != NULL, "Cannot open the output file.");
    CHECK(fwrite(C, sizeof(uint32_t), (size_t)C_WORDS, output) == (size_t)C_WORDS,
        "Cannot write the complete C buffer.");
    CHECK(fflush(output) == 0, "Cannot flush the output file.");
    close_result = fclose(output);
    output = NULL;
    CHECK(close_result == 0, "Cannot close the output file.");

    CHECK(printf("{\"schema\":1,\"mode\":\"%s\",\"allocation_ns\":%" PRIu64
        ",\"input_ns\":%" PRIu64 ",\"packing_ns\":%" PRIu64
        ",\"first_ns\":%" PRIu64 ",\"samples_ns\":[",
        reused ? "reused" : "cold", allocation_ns, input_ns, packing_ns, first_ns) >= 0,
        "Cannot write the result record.");
    for (uint32_t sample = 0; sample < samples; ++sample) {
        CHECK(printf("%s%" PRIu64, sample ? "," : "", sample_times[sample]) >= 0,
            "Cannot write the result record.");
    }
    CHECK(printf("],\"batch\":%" PRIu32 ",\"invocations\":%" PRIu64
        ",\"sink\":%" PRIu32 ",\"data_bytes\":%" PRIu64
        ",\"instrumented\":%s}\n", batch, UINT64_C(1) + steady_index,
        (uint32_t)sink, data_bytes, INSTRUMENTED ? "true" : "false") >= 0,
        "Cannot write the result record.");
    CHECK(fflush(stdout) == 0, "Cannot flush the result record.");
    status = 0;

cleanup:
    if (input != NULL) {
        fclose(input);
    }
    if (output != NULL) {
        fclose(output);
    }
    free(data);
    if (error != NULL) {
        fprintf(stderr, "%s\n", error);
    }
    return status;
}
'''
