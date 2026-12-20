/*
 * dspark_lm_head_int8.cu — Native sm_121a per-row symmetric INT8 GEMV/small-GEMM
 * for DSpark draft `compute_logits` ([M, K=5120] BF16 @ [N=43104, K=5120] INT8).
 *
 * Motivation:
 *   Target `lm_head` stays 100% untouched BF16 (exact target distribution), while
 *   DSpark's draft `lm_head` only forms proposal logits verified by exact block
 *   rejection sampling. Real DeepSeek-V4.1-Flash-1214 `head.weight` per-row
 *   symmetric INT8 achieves cos_sim = 0.999957 and 100.0% top-1 agreement while
 *   halving HBM weight reads (441.4 MB -> 220.7 MB per TP3 rank).
 *
 * Geometry:
 *   - Block = 256 threads = 8 warps = 8 output rows per block; Grid = ceil(N / 8).
 *   - K is tiled in chunks of 512 (10 iterations for K=5120):
 *     all 256 threads cooperatively load x[0..M-1, k_base..k_base+511] into smem,
 *     then each of the 32 lanes per warp loads 1 coalesced 128-bit `int4` (16 int8s)
 *     and accumulates across all M tokens in registers.
 */

#include <cuda_runtime.h>
#include <cuda_bf16.h>
#include <stdint.h>

template <int MAX_M>
__global__ void __launch_bounds__(256, 4) dspark_lm_head_int8_kernel(
    const int8_t* __restrict__ w_i8,      // [N, K]
    const float* __restrict__ w_scale,    // [N]
    const __nv_bfloat16* __restrict__ x,  // [M, K]
    __nv_bfloat16* __restrict__ out,      // [M, N]
    int M,
    int N,
    int K,
    float logits_scale
) {
    constexpr int K_TILE = 512;
    __shared__ __nv_bfloat16 s_x[MAX_M][K_TILE];

    const int tid = threadIdx.x; // 0..255
    const int warp = tid >> 5;   // 0..7
    const int lane = tid & 31;   // 0..31
    const int row = blockIdx.x * 8 + warp;

    float acc[MAX_M];
    #pragma unroll
    for (int m = 0; m < MAX_M; m++) acc[m] = 0.0f;

    const int lane_col = lane * 16; // 32 lanes * 16 = 512 = K_TILE

    for (int k_base = 0; k_base < K; k_base += K_TILE) {
        // Cooperatively load x[0..M-1, k_base..k_base+511]: 256 threads x 2 bf16 (uint32_t) = 512 bf16!
        const int load_col = tid * 2;
        for (int m = 0; m < M; m++) {
            *reinterpret_cast<uint32_t*>(&s_x[m][load_col]) =
                *reinterpret_cast<const uint32_t*>(x + (size_t)m * K + k_base + load_col);
        }
        __syncthreads();

        if (row < N) {
            const int4 w_pack = *reinterpret_cast<const int4*>(
                w_i8 + (size_t)row * K + k_base + lane_col
            );
            const int8_t* w = reinterpret_cast<const int8_t*>(&w_pack);

            #pragma unroll
            for (int m = 0; m < MAX_M; m++) {
                if (m < M) {
                    const __nv_bfloat162* xb2 = reinterpret_cast<const __nv_bfloat162*>(&s_x[m][lane_col]);
                    float a = acc[m];
                    #pragma unroll
                    for (int g = 0; g < 8; g++) {
                        const float2 xf = __bfloat1622float2(xb2[g]);
                        a = fmaf((float)w[2 * g], xf.x, a);
                        a = fmaf((float)w[2 * g + 1], xf.y, a);
                    }
                    acc[m] = a;
                }
            }
        }
        __syncthreads();
    }

    if (row >= N) return;

    const float sc = w_scale[row] * logits_scale;
    #pragma unroll
    for (int m = 0; m < MAX_M; m++) {
        if (m < M) {
            float v = acc[m];
            v += __shfl_xor_sync(0xffffffff, v, 16);
            v += __shfl_xor_sync(0xffffffff, v, 8);
            v += __shfl_xor_sync(0xffffffff, v, 4);
            v += __shfl_xor_sync(0xffffffff, v, 2);
            v += __shfl_xor_sync(0xffffffff, v, 1);
            if (lane == 0) {
                out[(size_t)m * N + row] = __float2bfloat16(v * sc);
            }
        }
    }
}

extern "C" int launch_dspark_lm_head_int8(
    const void* w_i8,
    const void* w_scale,
    const void* x,
    void* out,
    int M,
    int N,
    int K,
    float logits_scale,
    void* stream
) {
    if (M <= 0 || M > 16 || N <= 0 || K <= 0 || (K % 512) != 0) return -1;
    const int grid = (N + 7) / 8;
    cudaStream_t st = (cudaStream_t)stream;
    if (M <= 4) {
        dspark_lm_head_int8_kernel<4><<<grid, 256, 0, st>>>(
            (const int8_t*)w_i8, (const float*)w_scale,
            (const __nv_bfloat16*)x, (__nv_bfloat16*)out, M, N, K, logits_scale);
    } else if (M <= 8) {
        dspark_lm_head_int8_kernel<8><<<grid, 256, 0, st>>>(
            (const int8_t*)w_i8, (const float*)w_scale,
            (const __nv_bfloat16*)x, (__nv_bfloat16*)out, M, N, K, logits_scale);
    } else {
        dspark_lm_head_int8_kernel<16><<<grid, 256, 0, st>>>(
            (const int8_t*)w_i8, (const float*)w_scale,
            (const __nv_bfloat16*)x, (__nv_bfloat16*)out, M, N, K, logits_scale);
    }
    return 0;
}
