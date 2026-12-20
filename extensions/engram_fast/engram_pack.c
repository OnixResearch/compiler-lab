/*
 * engram_pack.c — Streaming zero-page-crossing 4KB Engram shard packer.
 *
 * Interleaves each rank-local Engram row's [dim bytes FP8 weight | sb bytes UE8M0 scale]
 * into `rows_per_page = 4096 / (dim + sb)` contiguous records per 4096-byte page
 * (for DeepSeek-V4.1: dim=256, sb=8, row_stride=264 -> 15 rows/page = 3960 B <= 4096 B).
 *
 * Properties:
 *   - Eliminates 2x NVMe random IOPS per miss (1 single 4KB read instead of 2) AND
 *     eliminates 100% of 4KB page-boundary crossings.
 *   - Uses streaming 64 MiB buffers + POSIX_FADV_DONTNEED so Linux page cache stays
 *     clean on unified-memory hosts (safe to run alongside live workloads).
 *   - Verifies 1,024 deterministic pseudo-random rows bit-for-bit against the source
 *     safetensors file BEFORE exiting 0.
 *
 * Usage:
 *   engram_pack <src_safetensors> <w_off> <s_off> <row_start> <num_rows> <dim> <block_size> <dst_packed>
 */

#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define PAGE_BYTES 4096
#define CHUNK_PAGES 16384 /* 64 MiB output chunk per iteration -> tiny RAM footprint */

static int pread_all(int fd, uint8_t *buf, size_t len, int64_t off) {
    size_t got = 0;
    while (got < len) {
        ssize_t n = pread(fd, buf + got, len - got, (off_t)(off + (int64_t)got));
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1;
        got += (size_t)n;
    }
    return 0;
}

static int pwrite_all(int fd, const uint8_t *buf, size_t len, int64_t off) {
    size_t put = 0;
    while (put < len) {
        ssize_t n = pwrite(fd, buf + put, len - put, (off_t)(off + (int64_t)put));
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        put += (size_t)n;
    }
    return 0;
}

static double now_s(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec * 1e-9;
}

int main(int argc, char **argv) {
    if (argc != 9) {
        fprintf(stderr, "usage: %s <src> <w_off> <s_off> <row_start> <num_rows> <dim> <block_size> <dst>\n", argv[0]);
        return 2;
    }
    const char *src_path = argv[1];
    int64_t w_base = strtoll(argv[2], NULL, 10);
    int64_t s_base = strtoll(argv[3], NULL, 10);
    int64_t row_start = strtoll(argv[4], NULL, 10);
    int64_t num_rows = strtoll(argv[5], NULL, 10);
    int32_t dim = (int32_t)strtol(argv[6], NULL, 10);
    int32_t block_size = (int32_t)strtol(argv[7], NULL, 10);
    const char *dst_path = argv[8];

    if (num_rows <= 0 || dim <= 0 || block_size <= 0 || (dim % block_size) != 0) {
        fprintf(stderr, "invalid geometry\n");
        return 2;
    }
    int32_t sb = dim / block_size;
    int32_t row_stride = dim + sb;
    int32_t rpp = PAGE_BYTES / row_stride;
    if (rpp <= 0 || row_stride * rpp > PAGE_BYTES) {
        fprintf(stderr, "row_stride=%d does not fit in 4096B page\n", row_stride);
        return 2;
    }

    int sfd = open(src_path, O_RDONLY);
    if (sfd < 0) { perror("open src"); return 1; }
    int dfd = open(dst_path, O_RDWR | O_CREAT | O_TRUNC, 0644);
    if (dfd < 0) { perror("open dst"); close(sfd); return 1; }

    int64_t total_pages = (num_rows + rpp - 1) / rpp;
    int64_t total_out_bytes = total_pages * (int64_t)PAGE_BYTES;
    if (ftruncate(dfd, (off_t)total_out_bytes) != 0) {
        perror("ftruncate");
        close(sfd); close(dfd);
        return 1;
    }

    size_t max_chunk_rows = (size_t)CHUNK_PAGES * (size_t)rpp;
    uint8_t *w_buf = (uint8_t *)malloc(max_chunk_rows * (size_t)dim);
    uint8_t *s_buf = (uint8_t *)malloc(max_chunk_rows * (size_t)sb);
    uint8_t *out_buf = (uint8_t *)malloc((size_t)CHUNK_PAGES * (size_t)PAGE_BYTES);
    if (!w_buf || !s_buf || !out_buf) {
        fprintf(stderr, "oom allocating streaming buffers\n");
        return 1;
    }

    double t0 = now_s();
    int64_t page_done = 0;
    while (page_done < total_pages) {
        int64_t pages_now = total_pages - page_done;
        if (pages_now > CHUNK_PAGES) pages_now = CHUNK_PAGES;
        int64_t rel_first = page_done * (int64_t)rpp;
        int64_t rows_now = pages_now * (int64_t)rpp;
        if (rel_first + rows_now > num_rows) rows_now = num_rows - rel_first;

        int64_t w_off = w_base + (row_start + rel_first) * (int64_t)dim;
        int64_t s_off = s_base + (row_start + rel_first) * (int64_t)sb;
        size_t w_len = (size_t)rows_now * (size_t)dim;
        size_t s_len = (size_t)rows_now * (size_t)sb;

        if (pread_all(sfd, w_buf, w_len, w_off) != 0 || pread_all(sfd, s_buf, s_len, s_off) != 0) {
            fprintf(stderr, "read error at rel=%lld\n", (long long)rel_first);
            return 1;
        }
        posix_fadvise(sfd, (off_t)w_off, (off_t)w_len, POSIX_FADV_DONTNEED);
        posix_fadvise(sfd, (off_t)s_off, (off_t)s_len, POSIX_FADV_DONTNEED);

        size_t out_len = (size_t)pages_now * (size_t)PAGE_BYTES;
        memset(out_buf, 0, out_len);
        for (int64_t p = 0; p < pages_now; p++) {
            uint8_t *pg = out_buf + (size_t)p * (size_t)PAGE_BYTES;
            int64_t base_r = p * (int64_t)rpp;
            for (int32_t sl = 0; sl < rpp; sl++) {
                int64_t r = base_r + sl;
                if (r >= rows_now) break;
                uint8_t *dst = pg + (size_t)sl * (size_t)row_stride;
                memcpy(dst, w_buf + (size_t)r * (size_t)dim, (size_t)dim);
                memcpy(dst + dim, s_buf + (size_t)r * (size_t)sb, (size_t)sb);
            }
        }

        int64_t out_off = page_done * (int64_t)PAGE_BYTES;
        if (pwrite_all(dfd, out_buf, out_len, out_off) != 0) {
            perror("pwrite");
            return 1;
        }
        posix_fadvise(dfd, (off_t)out_off, (off_t)out_len, POSIX_FADV_DONTNEED);
        page_done += pages_now;
    }

    if (fsync(dfd) != 0) { perror("fsync"); return 1; }
    posix_fadvise(dfd, 0, 0, POSIX_FADV_DONTNEED);

    /* Bit-exact spot verification of 1,024 deterministic rows (including first, last, and straddlers) */
    uint8_t *ref_row = (uint8_t *)malloc((size_t)row_stride);
    uint8_t *got_row = (uint8_t *)malloc((size_t)row_stride);
    uint64_t seed = 0x517cc1b727220a95ULL ^ (uint64_t)row_start;
    int checks = (num_rows < 1024) ? (int)num_rows : 1024;
    for (int i = 0; i < checks; i++) {
        int64_t rel;
        if (i == 0) rel = 0;
        else if (i == 1) rel = num_rows - 1;
        else if (i == 2 && num_rows > rpp) rel = rpp - 1;
        else if (i == 3 && num_rows > rpp) rel = rpp;
        else {
            seed = seed * 6364136223846793005ULL + 1442695040888963407ULL;
            rel = (int64_t)(seed % (uint64_t)num_rows);
        }
        int64_t w_off = w_base + (row_start + rel) * (int64_t)dim;
        int64_t s_off = s_base + (row_start + rel) * (int64_t)sb;
        int64_t p_off = (rel / rpp) * (int64_t)PAGE_BYTES + (rel % rpp) * (int64_t)row_stride;
        if (pread_all(sfd, ref_row, (size_t)dim, w_off) != 0 ||
            pread_all(sfd, ref_row + dim, (size_t)sb, s_off) != 0 ||
            pread_all(dfd, got_row, (size_t)row_stride, p_off) != 0) {
            fprintf(stderr, "verify read failed at rel=%lld\n", (long long)rel);
            return 1;
        }
        if (memcmp(ref_row, got_row, (size_t)row_stride) != 0) {
            fprintf(stderr, "BIT MISMATCH at rel=%lld!\n", (long long)rel);
            return 1;
        }
    }

    double dt = now_s() - t0;
    printf("PACKED OK: rows=[%lld, %lld) (%lld rows -> %lld pages = %.2f GiB, rpp=%d) in %.2fs (%.2f GB/s), verified %d/%d bit-exact\n",
           (long long)row_start, (long long)(row_start + num_rows), (long long)num_rows,
           (long long)total_pages, (double)total_out_bytes / 1073741824.0, rpp,
           dt, (double)total_out_bytes / (dt * 1e9), checks, checks);

    free(ref_row); free(got_row); free(w_buf); free(s_buf); free(out_buf);
    close(sfd); close(dfd);
    return 0;
}
