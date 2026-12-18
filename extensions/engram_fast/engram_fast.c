/*
 * engram_fast.c — Native C persistent-pthread Engram disk reader + 4-way
 * set-associative bit-exact FP8+UE8M0 hot-row cache + 65,536-entry BF16 LUT.
 *
 * Bit-exact contract:
 *   For every (fp8_byte in 0..255, scale_byte in 0..255), caller initializes
 *   bf16_lut[scale_byte * 256 + fp8_byte] directly from PyTorch's exact
 *   `(uint8.view(float8_e4m3fn).float() * ((s.int32() << 23).view(float32))).bfloat16()`
 *   table (65,536 entries = 128 KiB, L2-resident on GB10 Neoverse V2).
 *   Therefore every dequantized output element is bit-for-bit identical (0 ULP,
 *   0 bit differences) to the Python DiskEngramTable reference across all inputs.
 */

#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define CACHE_WAYS 4
#define MAX_LAYERS 8
#define MAX_POOL_THREADS 32

typedef struct {
    int64_t tags[CACHE_WAYS];
    uint8_t lru[CACHE_WAYS]; /* 0 = MRU, 3 = LRU */
} CacheSetMeta;

typedef struct {
    int w_fd;
    int s_fd;
    int64_t w_off;
    int64_t s_off;
    int64_t vocab_start;
    int64_t vocab_end;
    int32_t dim;
    int32_t sb;
    int32_t block_size;
    int32_t row_stride; /* dim + sb */

    /* 4-way set-associative hot-row cache (raw uint8 w[dim] + s[sb]) */
    size_t num_sets; /* power of 2, or 0 if disabled */
    CacheSetMeta *meta;
    uint8_t *slab;

    /* Telemetry */
    uint64_t lookups;
    uint64_t hits;
    uint64_t misses;
    uint64_t disk_reads;
} EngramTableC;

typedef struct {
    int layer_idx;
    int64_t rel;
    uint8_t *dst_ws;
    int rc;
} MissReadItem;

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv_work;
    pthread_cond_t cv_done;
    pthread_t threads[MAX_POOL_THREADS];
    int nthreads;
    int shutdown;

    uint64_t gen;
    EngramTableC **tables;
    MissReadItem *items;
    int total_items;
    int next_item;
    int active_workers;
} ThreadPool;

static uint16_t g_bf16_lut[256 * 256];
static int g_lut_ready = 0;

static ThreadPool g_pool;
static int g_pool_ready = 0;
static pthread_mutex_t g_init_mu = PTHREAD_MUTEX_INITIALIZER;

static uint64_t g_total_stage_calls = 0;
static uint64_t g_total_stage_ns = 0;
static uint64_t g_total_io_ns = 0;

static inline uint64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static inline int pread_full(int fd, uint8_t *buf, size_t nbytes, int64_t off) {
    size_t got = 0;
    while (got < nbytes) {
        ssize_t n = pread(fd, buf + got, nbytes - got, (off_t)(off + (int64_t)got));
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1;
        got += (size_t)n;
    }
    return 0;
}

static void *pool_worker(void *arg) {
    (void)arg;
    uint64_t my_gen = 0;
    pthread_mutex_lock(&g_pool.mu);
    for (;;) {
        while (!g_pool.shutdown && g_pool.gen == my_gen) {
            pthread_cond_wait(&g_pool.cv_work, &g_pool.mu);
        }
        if (g_pool.shutdown) {
            pthread_mutex_unlock(&g_pool.mu);
            return NULL;
        }
        my_gen = g_pool.gen;
        EngramTableC **tables = g_pool.tables;
        MissReadItem *items = g_pool.items;
        int total = g_pool.total_items;
        pthread_mutex_unlock(&g_pool.mu);

        for (;;) {
            int idx = __atomic_fetch_add(&g_pool.next_item, 1, __ATOMIC_RELAXED);
            if (idx >= total) break;
            MissReadItem *it = &items[idx];
            EngramTableC *tbl = tables[it->layer_idx];

            int rc1 = pread_full(tbl->w_fd, it->dst_ws, (size_t)tbl->dim,
                                 tbl->w_off + it->rel * (int64_t)tbl->dim);
            int rc2 = 0;
            if (rc1 == 0) {
                rc2 = pread_full(tbl->s_fd, it->dst_ws + tbl->dim, (size_t)tbl->sb,
                                 tbl->s_off + it->rel * (int64_t)tbl->sb);
            }
            it->rc = (rc1 == 0 && rc2 == 0) ? 0 : -1;
        }

        pthread_mutex_lock(&g_pool.mu);
        g_pool.active_workers--;
        if (g_pool.active_workers == 0) {
            pthread_cond_signal(&g_pool.cv_done);
        }
    }
}

void engram_init_lut(const uint16_t *lut_65536) {
    memcpy(g_bf16_lut, lut_65536, sizeof(g_bf16_lut));
    g_lut_ready = 1;
}

void engram_init_pool(int nthreads) {
    pthread_mutex_lock(&g_init_mu);
    if (!g_pool_ready) {
        if (nthreads < 1) nthreads = 1;
        if (nthreads > MAX_POOL_THREADS) nthreads = MAX_POOL_THREADS;
        memset(&g_pool, 0, sizeof(g_pool));
        pthread_mutex_init(&g_pool.mu, NULL);
        pthread_cond_init(&g_pool.cv_work, NULL);
        pthread_cond_init(&g_pool.cv_done, NULL);
        g_pool.nthreads = nthreads;
        for (int i = 0; i < nthreads; i++) {
            pthread_create(&g_pool.threads[i], NULL, pool_worker, NULL);
        }
        g_pool_ready = 1;
    }
    pthread_mutex_unlock(&g_init_mu);
}

static size_t next_pow2_down(size_t v) {
    if (v == 0) return 0;
    size_t p = 1;
    while ((p << 1) <= v) p <<= 1;
    return p;
}

void *engram_table_create(
    int w_fd, int64_t w_off,
    int s_fd, int64_t s_off,
    int64_t vocab_start, int64_t vocab_end,
    int32_t dim, int32_t block_size,
    size_t cache_rows
) {
    EngramTableC *t = (EngramTableC *)calloc(1, sizeof(EngramTableC));
    if (!t) return NULL;
    t->w_fd = w_fd;
    t->s_fd = s_fd;
    t->w_off = w_off;
    t->s_off = s_off;
    t->vocab_start = vocab_start;
    t->vocab_end = vocab_end;
    t->dim = dim;
    t->block_size = block_size;
    t->sb = dim / block_size;
    t->row_stride = t->dim + t->sb;

    size_t nsets = next_pow2_down(cache_rows / CACHE_WAYS);
    if (nsets > 0) {
        t->meta = (CacheSetMeta *)malloc(nsets * sizeof(CacheSetMeta));
        t->slab = (uint8_t *)malloc(nsets * CACHE_WAYS * (size_t)t->row_stride);
        if (!t->meta || !t->slab) {
            free(t->meta);
            free(t->slab);
            t->meta = NULL;
            t->slab = NULL;
            nsets = 0;
        } else {
            for (size_t i = 0; i < nsets; i++) {
                for (int w = 0; w < CACHE_WAYS; w++) {
                    t->meta[i].tags[w] = -1;
                    t->meta[i].lru[w] = (uint8_t)w;
                }
            }
        }
    }
    t->num_sets = nsets;
    return (void *)t;
}

void engram_table_destroy(void *handle) {
    EngramTableC *t = (EngramTableC *)handle;
    if (!t) return;
    free(t->meta);
    free(t->slab);
    free(t);
}

static inline size_t hash_set(int64_t rel, size_t mask) {
    uint64_t h = (uint64_t)rel * 0x9e3779b97f4a7c15ULL;
    return (size_t)((h ^ (h >> 32)) & (uint64_t)mask);
}

static inline const uint8_t *cache_lookup(EngramTableC *t, int64_t rel) {
    if (t->num_sets == 0) return NULL;
    size_t s = hash_set(rel, t->num_sets - 1);
    CacheSetMeta *m = &t->meta[s];
    for (int w = 0; w < CACHE_WAYS; w++) {
        if (m->tags[w] == rel) {
            uint8_t old_rank = m->lru[w];
            if (old_rank != 0) {
                for (int k = 0; k < CACHE_WAYS; k++) {
                    if (m->lru[k] < old_rank) m->lru[k]++;
                }
                m->lru[w] = 0;
            }
            return t->slab + ((s * CACHE_WAYS + (size_t)w) * (size_t)t->row_stride);
        }
    }
    return NULL;
}

static inline void cache_insert(EngramTableC *t, int64_t rel, const uint8_t *ws) {
    if (t->num_sets == 0) return;
    size_t s = hash_set(rel, t->num_sets - 1);
    CacheSetMeta *m = &t->meta[s];
    int victim = -1;
    for (int w = 0; w < CACHE_WAYS; w++) {
        if (m->tags[w] == rel) {
            victim = w;
            break;
        }
        if (m->tags[w] == -1) {
            victim = w;
        }
    }
    if (victim < 0) {
        for (int w = 0; w < CACHE_WAYS; w++) {
            if (m->lru[w] == CACHE_WAYS - 1) {
                victim = w;
                break;
            }
        }
        if (victim < 0) victim = 0;
    }
    uint8_t old_rank = m->lru[victim];
    for (int k = 0; k < CACHE_WAYS; k++) {
        if (m->lru[k] < old_rank) m->lru[k]++;
    }
    m->lru[victim] = 0;
    m->tags[victim] = rel;
    memcpy(t->slab + ((s * CACHE_WAYS + (size_t)victim) * (size_t)t->row_stride),
           ws, (size_t)t->row_stride);
}

static inline void dequant_row_lut(
    const uint8_t *w, const uint8_t *s,
    int32_t sb, int32_t block_size,
    uint16_t *out_bf16
) {
    for (int32_t b = 0; b < sb; b++) {
        const uint16_t *lut = &g_bf16_lut[(size_t)s[b] << 8];
        const uint8_t *wb = w + (size_t)b * (size_t)block_size;
        uint16_t *ob = out_bf16 + (size_t)b * (size_t)block_size;
        for (int32_t j = 0; j < block_size; j++) {
            ob[j] = lut[wb[j]];
        }
    }
}

typedef struct {
    int layer_idx;
    uint16_t *out_ptr;
    int miss_idx;
} PendingFill;

typedef struct {
    int64_t key_rel;
    int32_t key_layer;
    int32_t miss_idx;
} DedupSlot;

int engram_stage_batch(
    int32_t n_tokens,
    int32_t num_hash_layers,
    int32_t actual_heads,
    int32_t local_heads,
    const int32_t *hash_host,
    int32_t num_engrams,
    void **table_handles,
    const int32_t *layer_hash_indices,
    uint16_t **out_bf16_ptrs
) {
    if (!g_lut_ready || n_tokens <= 0 || num_engrams <= 0 || num_engrams > MAX_LAYERS) {
        return -1;
    }
    if (!g_pool_ready) {
        engram_init_pool(16);
    }

    uint64_t t_start = now_ns();
    EngramTableC *tables[MAX_LAYERS];
    int32_t max_row_stride = 0;
    for (int li = 0; li < num_engrams; li++) {
        tables[li] = (EngramTableC *)table_handles[li];
        if (tables[li]->row_stride > max_row_stride) {
            max_row_stride = tables[li]->row_stride;
        }
    }

    size_t max_slots = (size_t)num_engrams * (size_t)n_tokens * (size_t)actual_heads;

    PendingFill stack_fills[256];
    MissReadItem stack_misses[256];
    DedupSlot stack_dedup[512];
    uint8_t stack_scratch[256 * 264];

    PendingFill *fills = stack_fills;
    MissReadItem *misses = stack_misses;
    DedupSlot *dedup = stack_dedup;
    uint8_t *scratch = stack_scratch;
    size_t dedup_cap = 512;
    int heap_alloc = 0;

    if (max_slots > 256 || max_row_stride > 264) {
        dedup_cap = 1;
        while (dedup_cap < max_slots * 2) dedup_cap <<= 1;
        fills = (PendingFill *)malloc(max_slots * sizeof(PendingFill));
        misses = (MissReadItem *)malloc(max_slots * sizeof(MissReadItem));
        dedup = (DedupSlot *)malloc(dedup_cap * sizeof(DedupSlot));
        scratch = (uint8_t *)malloc(max_slots * (size_t)max_row_stride);
        if (!fills || !misses || !dedup || !scratch) {
            free(fills); free(misses); free(dedup); free(scratch);
            return -1;
        }
        heap_alloc = 1;
    }

    for (size_t i = 0; i < dedup_cap; i++) {
        dedup[i].key_layer = -1;
    }
    size_t dedup_mask = dedup_cap - 1;

    int num_fills = 0;
    int num_misses = 0;

    for (int li = 0; li < num_engrams; li++) {
        EngramTableC *tbl = tables[li];
        int32_t lhi = layer_hash_indices[li];
        uint16_t *out_base = out_bf16_ptrs[li];
        int32_t dim = tbl->dim;
        int32_t sb = tbl->sb;
        int32_t bs = tbl->block_size;

        for (int32_t t = 0; t < n_tokens; t++) {
            const int32_t *hrow = hash_host + ((size_t)t * (size_t)num_hash_layers + (size_t)lhi) * (size_t)actual_heads;
            uint16_t *out_tok = out_base + (size_t)t * (size_t)local_heads * (size_t)dim;

            for (int32_t h = 0; h < local_heads; h++) {
                uint16_t *out_dst = out_tok + (size_t)h * (size_t)dim;
                if (h >= actual_heads) {
                    memset(out_dst, 0, (size_t)dim * sizeof(uint16_t));
                    continue;
                }
                int64_t row_id = (int64_t)hrow[h];
                if (row_id < tbl->vocab_start || row_id >= tbl->vocab_end) {
                    memset(out_dst, 0, (size_t)dim * sizeof(uint16_t));
                    continue;
                }
                int64_t rel = row_id - tbl->vocab_start;
                tbl->lookups++;
                const uint8_t *cached = cache_lookup(tbl, rel);
                if (cached != NULL) {
                    tbl->hits++;
                    dequant_row_lut(cached, cached + dim, sb, bs, out_dst);
                } else {
                    tbl->misses++;
                    uint64_t kh = ((uint64_t)rel * 0x9e3779b97f4a7c15ULL) ^ ((uint64_t)li * 0xbf58476d1ce4e5b9ULL);
                    size_t slot = (size_t)((kh ^ (kh >> 32)) & dedup_mask);
                    int miss_idx = -1;
                    for (;;) {
                        if (dedup[slot].key_layer == -1) {
                            miss_idx = num_misses++;
                            dedup[slot].key_layer = li;
                            dedup[slot].key_rel = rel;
                            dedup[slot].miss_idx = miss_idx;
                            misses[miss_idx].layer_idx = li;
                            misses[miss_idx].rel = rel;
                            misses[miss_idx].dst_ws = scratch + (size_t)miss_idx * (size_t)max_row_stride;
                            misses[miss_idx].rc = 0;
                            tbl->disk_reads++;
                            break;
                        }
                        if (dedup[slot].key_layer == li && dedup[slot].key_rel == rel) {
                            miss_idx = dedup[slot].miss_idx;
                            break;
                        }
                        slot = (slot + 1) & dedup_mask;
                    }
                    fills[num_fills].layer_idx = li;
                    fills[num_fills].out_ptr = out_dst;
                    fills[num_fills].miss_idx = miss_idx;
                    num_fills++;
                }
            }
        }
    }

    int io_err = 0;
    if (num_misses > 0) {
        uint64_t t_io0 = now_ns();
        if (num_misses <= 2 || g_pool.nthreads <= 1) {
            for (int i = 0; i < num_misses; i++) {
                EngramTableC *tbl = tables[misses[i].layer_idx];
                int rc1 = pread_full(tbl->w_fd, misses[i].dst_ws, (size_t)tbl->dim,
                                     tbl->w_off + misses[i].rel * (int64_t)tbl->dim);
                int rc2 = (rc1 == 0) ? pread_full(tbl->s_fd, misses[i].dst_ws + tbl->dim, (size_t)tbl->sb,
                                                  tbl->s_off + misses[i].rel * (int64_t)tbl->sb) : -1;
                misses[i].rc = (rc1 == 0 && rc2 == 0) ? 0 : -1;
            }
        } else {
            pthread_mutex_lock(&g_pool.mu);
            g_pool.tables = tables;
            g_pool.items = misses;
            g_pool.total_items = num_misses;
            g_pool.next_item = 0;
            g_pool.active_workers = g_pool.nthreads;
            g_pool.gen++;
            pthread_cond_broadcast(&g_pool.cv_work);
            while (g_pool.active_workers > 0) {
                pthread_cond_wait(&g_pool.cv_done, &g_pool.mu);
            }
            pthread_mutex_unlock(&g_pool.mu);
        }
        g_total_io_ns += (now_ns() - t_io0);

        for (int i = 0; i < num_misses; i++) {
            if (misses[i].rc != 0) {
                io_err = -1;
                break;
            }
            EngramTableC *tbl = tables[misses[i].layer_idx];
            cache_insert(tbl, misses[i].rel, misses[i].dst_ws);
        }

        if (io_err == 0) {
            for (int i = 0; i < num_fills; i++) {
                EngramTableC *tbl = tables[fills[i].layer_idx];
                const uint8_t *ws = misses[fills[i].miss_idx].dst_ws;
                dequant_row_lut(ws, ws + tbl->dim, tbl->sb, tbl->block_size, fills[i].out_ptr);
            }
        }
    }

    if (heap_alloc) {
        free(fills);
        free(misses);
        free(dedup);
        free(scratch);
    }

    g_total_stage_calls++;
    g_total_stage_ns += (now_ns() - t_start);
    return io_err;
}

void engram_get_stats(
    void *table_handle,
    uint64_t *out_lookups,
    uint64_t *out_hits,
    uint64_t *out_misses,
    uint64_t *out_disk_reads,
    uint64_t *out_stage_calls,
    uint64_t *out_stage_ns,
    uint64_t *out_io_ns
) {
    EngramTableC *t = (EngramTableC *)table_handle;
    if (t) {
        if (out_lookups) *out_lookups = t->lookups;
        if (out_hits) *out_hits = t->hits;
        if (out_misses) *out_misses = t->misses;
        if (out_disk_reads) *out_disk_reads = t->disk_reads;
    }
    if (out_stage_calls) *out_stage_calls = g_total_stage_calls;
    if (out_stage_ns) *out_stage_ns = g_total_stage_ns;
    if (out_io_ns) *out_io_ns = g_total_io_ns;
}
