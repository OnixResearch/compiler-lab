#include <cuda_bf16.h>
#include <cuda_runtime.h>
#include <stdint.h>

// Zero-atomic single-pass streaming mHC hc_prenorm_gemm for SM121a (M in 12..32).
// Keeps x_s[M, 512] in FP32 smem (converting bf16->f32 ONCE instead of N=24 times!),
// removes the per-m __syncthreads() barrier storm from v3 (only ONE __syncthreads()!),
// and streams fn[0..N-1, k0..k0+511] ONCE from DRAM in 128-bit float4s.
template <int K_CHUNK>
__global__ void mhc_stage1_v3b_kernel(
    const __nv_bfloat16* __restrict__ x,   // [M, K]
    const float* __restrict__ fn,          // [N, K]
    float* __restrict__ part_out,          // [S, M, N]
    float* __restrict__ part_sq,           // [S, M]
    int M, int N, int K
) {
    const int s = blockIdx.x;
    const int k0 = s * K_CHUNK;
    const int tid = threadIdx.x;   // 0..255 (8 warps)
    const int warp = tid >> 5;     // 0..7
    const int lane = tid & 31;     // 0..31

    extern __shared__ float x_s[]; // [M, K_CHUNK] float
    __shared__ float sq_warp[8 * 32];

    for (int m = 0; m < M; ++m) {
        const __nv_bfloat162* x2 = reinterpret_cast<const __nv_bfloat162*>(x + (size_t)m * K + k0);
        __nv_bfloat162 v2 = x2[tid];
        float2 f2 = __bfloat1622float2(v2);
        x_s[m * K_CHUNK + 2 * tid]     = f2.x;
        x_s[m * K_CHUNK + 2 * tid + 1] = f2.y;
        float sq = f2.x * f2.x + f2.y * f2.y;
        #pragma unroll
        for (int off = 16; off > 0; off >>= 1) sq += __shfl_down_sync(0xffffffff, sq, off);
        if (lane == 0) sq_warp[warp * 32 + m] = sq;
    }
    __syncthreads();

    if (tid < M) {
        float tot = 0.0f;
        #pragma unroll
        for (int w = 0; w < 8; ++w) tot += sq_warp[w * 32 + tid];
        part_sq[s * M + tid] = tot;
    }

    // Each of 8 warps processes 3 rows of fn (for N=24) in 128-bit float4s.
    const int i0 = lane * 4;
    const int i1 = (lane + 32) * 4;
    const int i2 = (lane + 64) * 4;
    const int i3 = (lane + 96) * 4;
    for (int n = warp; n < N; n += 8) {
        const float4* fn4 = reinterpret_cast<const float4*>(fn + (size_t)n * K + k0);
        float4 w0 = fn4[lane];
        float4 w1 = fn4[lane + 32];
        float4 w2 = fn4[lane + 64];
        float4 w3 = fn4[lane + 96];
        for (int m = 0; m < M; ++m) {
            const float* xm = x_s + m * K_CHUNK;
            float4 a0 = *reinterpret_cast<const float4*>(xm + i0);
            float4 a1 = *reinterpret_cast<const float4*>(xm + i1);
            float4 a2 = *reinterpret_cast<const float4*>(xm + i2);
            float4 a3 = *reinterpret_cast<const float4*>(xm + i3);
            float acc = a0.x * w0.x + a0.y * w0.y + a0.z * w0.z + a0.w * w0.w
                      + a1.x * w1.x + a1.y * w1.y + a1.z * w1.z + a1.w * w1.w
                      + a2.x * w2.x + a2.y * w2.y + a2.z * w2.z + a2.w * w2.w
                      + a3.x * w3.x + a3.y * w3.y + a3.z * w3.z + a3.w * w3.w;
            #pragma unroll
            for (int off = 16; off > 0; off >>= 1) acc += __shfl_down_sync(0xffffffff, acc, off);
            if (lane == 0) part_out[(s * M + m) * N + n] = acc;
        }
    }
}

__global__ void mhc_stage2_v3b_kernel(
    const float* __restrict__ part_out,
    const float* __restrict__ part_sq,
    float* __restrict__ out,
    float* __restrict__ sqrsum,
    int S, int M, int N
) {
    int idx = blockIdx.x * blockDim.x + threadIdx.x;
    int total_out = M * N;
    if (idx < total_out) {
        float acc = 0.0f;
        for (int s = 0; s < S; ++s) acc += part_out[s * total_out + idx];
        out[idx] = acc;
    } else if (idx < total_out + M) {
        int m = idx - total_out;
        float acc = 0.0f;
        for (int s = 0; s < S; ++s) acc += part_sq[s * M + m];
        sqrsum[m] = acc;
    }
}

static float* g_part_buf = nullptr;
static size_t g_part_cap = 0;

extern "C" int mhc_prenorm_sm121_prealloc(int max_m, int max_n, int max_k) {
    int S = (max_k + 511) / 512;
    size_t need = (size_t)S * (size_t)max_m * (size_t)(max_n + 1) * sizeof(float);
    if (need > g_part_cap) {
        if (g_part_buf) cudaFree(g_part_buf);
        if (cudaMalloc(&g_part_buf, need) != cudaSuccess) { g_part_buf = nullptr; g_part_cap = 0; return -2; }
        g_part_cap = need;
    }
    return 0;
}

extern "C" int mhc_prenorm_sm121_launch(
    const void* x, const void* fn, void* out, void* sqrsum,
    int M, int N, int K, cudaStream_t stream
) {
    if (M <= 0 || M > 32 || N <= 0 || K <= 0 || (K % 512) != 0) return -1;
    const int S = K / 512;
    size_t need = (size_t)S * (size_t)M * (size_t)(N + 1) * sizeof(float);
    if (need > g_part_cap) {
        if (mhc_prenorm_sm121_prealloc(32, N > 64 ? N : 64, K) != 0) return -2;
    }
    float* part_out = g_part_buf;
    float* part_sq  = g_part_buf + (size_t)S * (size_t)M * (size_t)N;
    size_t smem_bytes = (size_t)M * 512 * sizeof(float);
    if (smem_bytes > 48 * 1024) {
        cudaFuncSetAttribute(mhc_stage1_v3b_kernel<512>, cudaFuncAttributeMaxDynamicSharedMemorySize, (int)smem_bytes);
    }
    mhc_stage1_v3b_kernel<512><<<S, 256, smem_bytes, stream>>>(
        (const __nv_bfloat16*)x, (const float*)fn, part_out, part_sq, M, N, K
    );
    int total_elems = M * N + M;
    mhc_stage2_v3b_kernel<<<(total_elems + 127) / 128, 128, 0, stream>>>(
        part_out, part_sq, (float*)out, (float*)sqrsum, S, M, N
    );
    return 0;
}
