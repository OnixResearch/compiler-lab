// OnixResearch SM121a Zero-Padding Native MXFP4 MoE GEMV for DSpark (v2).
// Uses native Blackwell sm_121a PTX `cvt.rn.f16x2.e2m1x2` (1 cycle for 2 E2M1 weights,
// eliminating v1's 32-way constant-cache serialization on c_e2m1_lut!) + FP16x2 dot
// inside each 32-element block before scaling in FP32!
#include <cuda_bf16.h>
#include <cuda_fp16.h>
#include <cuda_fp8.h>
#include <cuda_fp4.h>
#include <cuda_runtime.h>
#include <stdint.h>

__device__ __forceinline__ float ue8m0_to_f32(uint32_t exp_u8) {
    if (exp_u8 == 0) return 5.877471754111438e-39f;
    return __uint_as_float(exp_u8 << 23);
}

__device__ __forceinline__ __half2 cvt_e2m1x2_to_f16x2(uint32_t byte_u8) {
    return __nv_cvt_fp4x2_to_halfraw2((__nv_fp4x2_storage_t)(byte_u8 & 0xFFu), __NV_E2M1);
}

__device__ __forceinline__ float dot16_fp8_fp4_hw(const uint4& a16, const uint2& w8) {
    const uint32_t a_words[4] = { a16.x, a16.y, a16.z, a16.w };
    const uint32_t w_words[2] = { w8.x, w8.y };
    __half2 acc2 = __float2half2_rn(0.0f);
    #pragma unroll
    for (int p = 0; p < 4; ++p) {
        uint32_t aw = a_words[p];
        __half2 a0 = __nv_cvt_fp8x2_to_halfraw2((__nv_fp8x2_storage_t)(aw & 0xFFFFu), __NV_E4M3);
        __half2 a1 = __nv_cvt_fp8x2_to_halfraw2((__nv_fp8x2_storage_t)(aw >> 16), __NV_E4M3);
        uint32_t ww = (w_words[p >> 1] >> ((p & 1) * 16));
        __half2 w0 = cvt_e2m1x2_to_f16x2(ww & 0xFFu);
        __half2 w1 = cvt_e2m1x2_to_f16x2((ww >> 8) & 0xFFu);
        acc2 = __hfma2(a0, w0, acc2);
        acc2 = __hfma2(a1, w1, acc2);
    }
    float2 f = __half22float2(acc2);
    return f.x + f.y;
}

__device__ __forceinline__ float dot16_bf16_fp4_hw(const uint4& a0_8, const uint4& a1_8, const uint2& w8) {
    const __nv_bfloat162* b0 = reinterpret_cast<const __nv_bfloat162*>(&a0_8);
    const __nv_bfloat162* b1 = reinterpret_cast<const __nv_bfloat162*>(&a1_8);
    float acc = 0.0f;
    #pragma unroll
    for (int j = 0; j < 4; ++j) {
        float2 fa = __bfloat1622float2(b0[j]);
        float2 fw = __half22float2(cvt_e2m1x2_to_f16x2((w8.x >> (j * 8)) & 0xFFu));
        acc += fa.x * fw.x + fa.y * fw.y;
    }
    #pragma unroll
    for (int j = 0; j < 4; ++j) {
        float2 fa = __bfloat1622float2(b1[j]);
        float2 fw = __half22float2(cvt_e2m1x2_to_f16x2((w8.y >> (j * 8)) & 0xFFu));
        acc += fa.x * fw.x + fa.y * fw.y;
    }
    return acc;
}

// Kernel 1: Fused FC1 (gate + up) + SwiGLU-limit.
// Grid = (I / 4, M * topk), Block = 128 (4 warps).
// Use __ldg for read-only weights & scales.
template <bool A1S_IS_UE8M0>
__global__ void mxfp4_moe_fc1_swiglu_v2_kernel(
    const uint8_t* __restrict__ a1q,
    const void* __restrict__ a1s,
    int64_t a1s_stride_m, int64_t a1s_stride_k,
    const uint8_t* __restrict__ w1,
    const int32_t* __restrict__ s1,
    int64_t s1_stride_e, int64_t s1_stride_n, int64_t s1_stride_k,
    const int32_t* __restrict__ topk_ids,
    __nv_bfloat16* __restrict__ inter,
    int M, int topk, int H, int I, float limit
) {
    const int pair_idx = blockIdx.y;
    const int m = pair_idx / topk;
    const int e = topk_ids[pair_idx];
    const int warp = threadIdx.x >> 5;
    const int lane = threadIdx.x & 31;
    const int i = blockIdx.x * 4 + warp;
    if (i >= I || e < 0) return;

    const int n_gate = i;
    const int n_up   = I + i;
    const int h_half = H >> 1;

    const uint8_t* a_row  = a1q + (size_t)m * H;
    const uint8_t* wg_row = w1 + ((size_t)e * (2 * I) + n_gate) * h_half;
    const uint8_t* wu_row = w1 + ((size_t)e * (2 * I) + n_up)   * h_half;
    const int32_t* sg_base = s1 + (size_t)e * s1_stride_e + (size_t)n_gate * s1_stride_n;
    const int32_t* su_base = s1 + (size_t)e * s1_stride_e + (size_t)n_up   * s1_stride_n;

    float g_acc = 0.0f;
    float u_acc = 0.0f;

    for (int k0 = 0; k0 < H; k0 += 512) {
        const int col = k0 + lane * 16;
        if (col < H) {
            const int k128 = col >> 7;
            const int sub32 = (col >> 5) & 3;
            float a_sc;
            if constexpr (A1S_IS_UE8M0) {
                const int32_t* a1s_i32 = reinterpret_cast<const int32_t*>(a1s);
                int32_t sw = __ldg(&a1s_i32[(size_t)m * a1s_stride_m + (size_t)(k128 >> 2) * a1s_stride_k]);
                a_sc = ue8m0_to_f32(((uint32_t)sw >> ((k128 & 3) * 8)) & 0xFFu);
            } else {
                const float* a1s_f32 = reinterpret_cast<const float*>(a1s);
                a_sc = __ldg(&a1s_f32[(size_t)m * a1s_stride_m + (size_t)k128 * a1s_stride_k]);
            }
            uint4 a16 = __ldg(reinterpret_cast<const uint4*>(a_row + col));
            uint2 wg8 = __ldg(reinterpret_cast<const uint2*>(wg_row + (col >> 1)));
            uint2 wu8 = __ldg(reinterpret_cast<const uint2*>(wu_row + (col >> 1)));
            uint32_t sg_w = (uint32_t)__ldg(&sg_base[(size_t)k128 * s1_stride_k]);
            uint32_t su_w = (uint32_t)__ldg(&su_base[(size_t)k128 * s1_stride_k]);
            float sg = ue8m0_to_f32((sg_w >> (sub32 * 8)) & 0xFFu) * a_sc;
            float su = ue8m0_to_f32((su_w >> (sub32 * 8)) & 0xFFu) * a_sc;

            g_acc += dot16_fp8_fp4_hw(a16, wg8) * sg;
            u_acc += dot16_fp8_fp4_hw(a16, wu8) * su;
        }
    }

    #pragma unroll
    for (int off = 16; off > 0; off >>= 1) {
        g_acc += __shfl_down_sync(0xffffffff, g_acc, off);
        u_acc += __shfl_down_sync(0xffffffff, u_acc, off);
    }
    if (lane == 0) {
        if (limit > 0.0f) {
            g_acc = fminf(g_acc, limit);
            u_acc = fminf(fmaxf(u_acc, -limit), limit);
        }
        float silu_g = g_acc / (1.0f + expf(-g_acc));
        inter[(size_t)pair_idx * I + i] = __float2bfloat16(silu_g * u_acc);
    }
}

// Kernel 2: Fused FC2 + weighted topk combine (ZERO atomics, ZERO memset!).
__global__ void mxfp4_moe_fc2_combine_v2_kernel(
    const __nv_bfloat16* __restrict__ inter,
    const uint8_t* __restrict__ w2,
    const int32_t* __restrict__ s2,
    int64_t s2_stride_e, int64_t s2_stride_n, int64_t s2_stride_k,
    const int32_t* __restrict__ topk_ids,
    const float* __restrict__ topk_weights,
    __nv_bfloat16* __restrict__ output,
    int M, int topk, int H, int I
) {
    const int m = blockIdx.y;
    const int warp = threadIdx.x >> 5;
    const int lane = threadIdx.x & 31;
    const int h = blockIdx.x * 8 + warp;
    if (h >= H) return;

    const int i_half = I >> 1;
    float out_acc = 0.0f;

    for (int tk = 0; tk < topk; ++tk) {
        const int pair_idx = m * topk + tk;
        const int e = topk_ids[pair_idx];
        if (e < 0) continue;
        const float rw = topk_weights[pair_idx];

        const __nv_bfloat16* a_row = inter + (size_t)pair_idx * I;
        const uint8_t* w_row = w2 + ((size_t)e * H + h) * i_half;
        const int32_t* s_base = s2 + (size_t)e * s2_stride_e + (size_t)h * s2_stride_n;

        float e_acc = 0.0f;
        for (int k0 = 0; k0 < I; k0 += 512) {
            const int col = k0 + lane * 16;
            if (col < I) {
                const int k128 = col >> 7;
                const int sub32 = (col >> 5) & 3;
                uint4 a0 = __ldg(reinterpret_cast<const uint4*>(a_row + col));
                uint4 a1 = __ldg(reinterpret_cast<const uint4*>(a_row + col + 8));
                uint2 w8 = __ldg(reinterpret_cast<const uint2*>(w_row + (col >> 1)));
                uint32_t sw = (uint32_t)__ldg(&s_base[(size_t)k128 * s2_stride_k]);
                float sc = ue8m0_to_f32((sw >> (sub32 * 8)) & 0xFFu);
                e_acc += dot16_bf16_fp4_hw(a0, a1, w8) * sc;
            }
        }
        out_acc += e_acc * rw;
    }

    #pragma unroll
    for (int off = 16; off > 0; off >>= 1) out_acc += __shfl_down_sync(0xffffffff, out_acc, off);
    if (lane == 0) output[(size_t)m * H + h] = __float2bfloat16(out_acc);
}

extern "C" int dspark_mxfp4_moe_sm121_launch(
    const void* a1q, const void* a1s, int a1s_is_ue8m0,
    int64_t a1s_stride_m, int64_t a1s_stride_k,
    const void* w1, const void* s1,
    int64_t s1_stride_e, int64_t s1_stride_n, int64_t s1_stride_k,
    const void* w2, const void* s2,
    int64_t s2_stride_e, int64_t s2_stride_n, int64_t s2_stride_k,
    const void* topk_ids, const void* topk_weights,
    void* inter_buf, void* output,
    int M, int topk, int H, int I, float limit,
    cudaStream_t stream
) {
    if (M <= 0 || M > 32 || topk <= 0 || H <= 0 || I <= 0 || (H % 128) != 0 || (I % 128) != 0) return -1;
    dim3 g1((I + 3) / 4, M * topk, 1);
    if (a1s_is_ue8m0) {
        mxfp4_moe_fc1_swiglu_v2_kernel<true><<<g1, 128, 0, stream>>>(
            (const uint8_t*)a1q, a1s, a1s_stride_m, a1s_stride_k,
            (const uint8_t*)w1, (const int32_t*)s1, s1_stride_e, s1_stride_n, s1_stride_k,
            (const int32_t*)topk_ids, (__nv_bfloat16*)inter_buf, M, topk, H, I, limit);
    } else {
        mxfp4_moe_fc1_swiglu_v2_kernel<false><<<g1, 128, 0, stream>>>(
            (const uint8_t*)a1q, a1s, a1s_stride_m, a1s_stride_k,
            (const uint8_t*)w1, (const int32_t*)s1, s1_stride_e, s1_stride_n, s1_stride_k,
            (const int32_t*)topk_ids, (__nv_bfloat16*)inter_buf, M, topk, H, I, limit);
    }
    dim3 g2((H + 7) / 8, M, 1);
    mxfp4_moe_fc2_combine_v2_kernel<<<g2, 256, 0, stream>>>(
        (const __nv_bfloat16*)inter_buf,
        (const uint8_t*)w2, (const int32_t*)s2, s2_stride_e, s2_stride_n, s2_stride_k,
        (const int32_t*)topk_ids, (const float*)topk_weights, (__nv_bfloat16*)output, M, topk, H, I);
    return 0;
}
