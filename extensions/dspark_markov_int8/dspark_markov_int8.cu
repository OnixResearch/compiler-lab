/*
 * dspark_markov_int8.cu — Native sm_121a fused full-vocab per-row symmetric INT8
 * DSpark sequential Markov transition-bias GEMV + base_logits add.
 *
 * Motivation:
 *   DeepSeek-V4.1-Flash DSpark executes 4 sequential Markov steps per decode
 *   step, each multiplying a [B, 256] BF16 token embedding against a replicated
 *   [129280, 256] BF16 transition head (66.19 MB x 4 = 264.8 MB HBM traffic/step).
 *   Real-weight analysis of DeepSeek-V4.1-Flash-1214 (`mtp.2.markov_head.head`)
 *   shows Markov bias swings from -86.5 to +19.0 (std=7.75), so top-K candidate
 *   pruning risks missing large Markov transitions, whereas full-vocab per-row
 *   symmetric INT8 achieves cos_sim = 0.999994 (mean logit error = 0.022) while
 *   halving HBM weight traffic (66.2 MB -> 33.6 MB) and fusing `+ base_logits`.
 *
 * Geometry & Dispatch Guard:
 *   - 16 lanes cover all 256 columns via a single 128-bit coalesced `int4` load.
 *   - 1 warp (32 lanes) = 2 rows; 8 warps (256 threads) = 16 rows/block.
 *   - Dispatch guard: optimal for B <= 6 on GB10 (B=1: 1.271 -> 0.587 ms, 2.17x;
 *     B=4: 1.374 -> 0.899 ms, 1.53x); callers fall back to cuBLAS BF16 for B > 6.
 */

#include <cuda_runtime.h>
#include <cuda_bf16.h>
#include <stdint.h>

template <int MAX_B>
__global__ void __launch_bounds__(256, 4) dspark_markov_int8_bias_add_kernel(
    const int8_t* __restrict__ w2_i8,          // [V, 256]
    const float* __restrict__ w2_scale,        // [V]
    const __nv_bfloat16* __restrict__ emb,     // [B, 256]
    const __nv_bfloat16* __restrict__ base_l,  // [B, V] (row stride = base_stride)
    __nv_bfloat16* __restrict__ out_l,         // [B, V]
    int V,
    int B,
    int base_stride,
    float logits_scale
) {
    __shared__ float s_emb[MAX_B][256];
    const int tid = threadIdx.x;
    for (int b = 0; b < B; b++) {
        s_emb[b][tid] = __bfloat162float(emb[b * 256 + tid]);
    }
    __syncthreads();

    const int sub_warp = tid >> 4; // 0..15 (16 rows per block)
    const int lane16 = tid & 15;   // 0..15 (16 cols per lane = 1 int4 load)
    const int row = blockIdx.x * 16 + sub_warp;
    if (row >= V) return;

    const int col_base = lane16 * 16;
    const int4 w_pack = *reinterpret_cast<const int4*>(w2_i8 + (size_t)row * 256 + col_base);
    const int8_t* w = reinterpret_cast<const int8_t*>(&w_pack);

    float acc[MAX_B];
    #pragma unroll
    for (int b = 0; b < MAX_B; b++) acc[b] = 0.0f;

    #pragma unroll
    for (int b = 0; b < MAX_B; b++) {
        if (b < B) {
            const float* eb = &s_emb[b][col_base];
            float a = 0.0f;
            #pragma unroll
            for (int k = 0; k < 16; k++) {
                a = fmaf((float)w[k], eb[k], a);
            }
            acc[b] = a;
        }
    }

    const float sc = w2_scale[row] * logits_scale;
    #pragma unroll
    for (int b = 0; b < MAX_B; b++) {
        if (b < B) {
            float v = acc[b];
            v += __shfl_xor_sync(0xffffffff, v, 8);
            v += __shfl_xor_sync(0xffffffff, v, 4);
            v += __shfl_xor_sync(0xffffffff, v, 2);
            v += __shfl_xor_sync(0xffffffff, v, 1);
            if (lane16 == 0) {
                float bl = __bfloat162float(base_l[(size_t)b * base_stride + row]);
                out_l[(size_t)b * V + row] = __float2bfloat16(bl + v * sc);
            }
        }
    }
}

extern "C" int launch_dspark_markov_int8_bias_add(
    const void* w2_i8,
    const void* w2_scale,
    const void* emb,
    const void* base_l,
    void* out_l,
    int V,
    int B,
    int base_stride,
    float logits_scale,
    void* stream
) {
    if (V <= 0 || B <= 0 || B > 6) return -1;
    const int grid = (V + 15) / 16;
    cudaStream_t st = (cudaStream_t)stream;
    if (B == 1) {
        dspark_markov_int8_bias_add_kernel<1><<<grid, 256, 0, st>>>(
            (const int8_t*)w2_i8, (const float*)w2_scale, (const __nv_bfloat16*)emb,
            (const __nv_bfloat16*)base_l, (__nv_bfloat16*)out_l, V, B, base_stride, logits_scale);
    } else if (B <= 4) {
        dspark_markov_int8_bias_add_kernel<4><<<grid, 256, 0, st>>>(
            (const int8_t*)w2_i8, (const float*)w2_scale, (const __nv_bfloat16*)emb,
            (const __nv_bfloat16*)base_l, (__nv_bfloat16*)out_l, V, B, base_stride, logits_scale);
    } else {
        dspark_markov_int8_bias_add_kernel<6><<<grid, 256, 0, st>>>(
            (const int8_t*)w2_i8, (const float*)w2_scale, (const __nv_bfloat16*)emb,
            (const __nv_bfloat16*)base_l, (__nv_bfloat16*)out_l, V, B, base_stride, logits_scale);
    }
    return 0;
}
