// OnixResearch Compiler-Lab: High-bandwidth SM121a (GB10) MXFP8 Small-M GEMV + Tensor Core GEMM
//
// Reads vLLM FlashInfer CUTLASS weights IN-PLACE with zero extra VRAM:
//   W   : row-major [N, K] float8_e4m3fn
//   Wsf : 1D swizzled F8_128x4 uint8 (UE8M0, block_size=32)
// Supports both BF16 inputs (skipping activation quantization for M<=32) and
// pre-quantized MXFP8 QuantizedActivation inputs (FP8 E4M3 + F8_128x4 UE8M0).
//
// Dispatch:
//   M <= 8        : full-warp (32 lanes/row) 128-bit coalesced GEMV (~220-270 GB/s on GB10)
//   9 <= M <= 32  : coalesced-smem Tensor Core mma.sync.m16n8k16 GEMM (BN=32 for N<=2048, BN=64 for N>2048)

#include <cuda_runtime.h>
#include <cuda_bf16.h>
#include <cuda_fp8.h>
#include <stdint.h>

namespace {

__device__ __forceinline__ float e8m0_to_float(uint8_t s) {
    if (s == 0) return 5.877471754111438e-39f; // 2^-127
    return __uint_as_float((uint32_t)s << 23);
}

__device__ __forceinline__ void fp8x4_to_f4(uint32_t packed, float &f0, float &f1, float &f2, float &f3) {
    __half2 h01 = __nv_cvt_fp8x2_to_halfraw2((__nv_fp8x2_storage_t)(packed & 0xFFFFu), __NV_E4M3);
    __half2 h23 = __nv_cvt_fp8x2_to_halfraw2((__nv_fp8x2_storage_t)(packed >> 16), __NV_E4M3);
    float2 v01 = __half22float2(h01);
    float2 v23 = __half22float2(h23);
    f0 = v01.x; f1 = v01.y; f2 = v23.x; f3 = v23.y;
}

__device__ __forceinline__ uint32_t f2_to_bf16x2_bits(float a, float b) {
    __nv_bfloat162 v = __floats2bfloat162_rn(a, b);
    return *reinterpret_cast<const uint32_t*>(&v);
}

template <int M_STATIC>
__global__ void mxfp8_bf16_gemv_w32_kernel(
    const __nv_bfloat16* __restrict__ X,
    const uint8_t* __restrict__ W,
    const uint8_t* __restrict__ Wsf,
    __nv_bfloat16* __restrict__ Y,
    int M, int N, int K, int num_k_tiles
) {
    constexpr int WARPS_PER_BLK = 4;
    int warp_id = threadIdx.x >> 5;
    int lane = threadIdx.x & 31;
    int n = blockIdx.x * WARPS_PER_BLK + warp_id;
    if (n >= N) return;

    float acc[M_STATIC];
    #pragma unroll
    for (int m = 0; m < M_STATIC; ++m) acc[m] = 0.0f;

    const uint8_t* w_row = W + (size_t)n * (size_t)K;
    int n_tile = n >> 7;
    int n_rem  = n & 127;
    int r4     = n_rem >> 5;
    int r32    = n_rem & 31;
    size_t sf_base = ((size_t)n_tile * (size_t)num_k_tiles) * 512 + (size_t)r32 * 16 + (size_t)r4 * 4;

    for (int k_base = 0; k_base < K; k_base += 512) {
        int k = k_base + lane * 16;
        if (k < K) {
            uint4 w16 = *reinterpret_cast<const uint4*>(w_row + k);
            int bk = k >> 5;
            size_t sf_idx = sf_base + (size_t)(bk >> 2) * 512 + (size_t)(bk & 3);
            float w_scale = e8m0_to_float(Wsf[sf_idx]);

            float wf[16];
            fp8x4_to_f4(w16.x, wf[0],  wf[1],  wf[2],  wf[3]);
            fp8x4_to_f4(w16.y, wf[4],  wf[5],  wf[6],  wf[7]);
            fp8x4_to_f4(w16.z, wf[8],  wf[9],  wf[10], wf[11]);
            fp8x4_to_f4(w16.w, wf[12], wf[13], wf[14], wf[15]);
            #pragma unroll
            for (int i = 0; i < 16; ++i) wf[i] *= w_scale;

            #pragma unroll
            for (int m = 0; m < M_STATIC; ++m) {
                if (m < M) {
                    const __nv_bfloat16* xm = X + (size_t)m * (size_t)K + k;
                    uint4 x0 = *reinterpret_cast<const uint4*>(xm);
                    uint4 x1 = *reinterpret_cast<const uint4*>(xm + 8);
                    const __nv_bfloat162* xb0 = reinterpret_cast<const __nv_bfloat162*>(&x0);
                    const __nv_bfloat162* xb1 = reinterpret_cast<const __nv_bfloat162*>(&x1);
                    float s = 0.0f;
                    #pragma unroll
                    for (int j = 0; j < 4; ++j) {
                        float2 xv = __bfloat1622float2(xb0[j]);
                        s = fmaf(xv.x, wf[j*2], s);
                        s = fmaf(xv.y, wf[j*2 + 1], s);
                    }
                    #pragma unroll
                    for (int j = 0; j < 4; ++j) {
                        float2 xv = __bfloat1622float2(xb1[j]);
                        s = fmaf(xv.x, wf[8 + j*2], s);
                        s = fmaf(xv.y, wf[8 + j*2 + 1], s);
                    }
                    acc[m] += s;
                }
            }
        }
    }

    #pragma unroll
    for (int m = 0; m < M_STATIC; ++m) {
        if (m < M) {
            float v = acc[m];
            #pragma unroll
            for (int off = 16; off > 0; off >>= 1) {
                v += __shfl_down_sync(0xffffffffu, v, off);
            }
            if (lane == 0) {
                Y[(size_t)m * (size_t)N + n] = __float2bfloat16(v);
            }
        }
    }
}

template <int M_STATIC>
__global__ void mxfp8_fp8_gemv_w32_kernel(
    const uint8_t* __restrict__ X,
    const uint8_t* __restrict__ Xsf,
    const uint8_t* __restrict__ W,
    const uint8_t* __restrict__ Wsf,
    __nv_bfloat16* __restrict__ Y,
    int M, int N, int K, int num_k_tiles
) {
    constexpr int WARPS_PER_BLK = 4;
    int warp_id = threadIdx.x >> 5;
    int lane = threadIdx.x & 31;
    int n = blockIdx.x * WARPS_PER_BLK + warp_id;
    if (n >= N) return;

    float acc[M_STATIC];
    #pragma unroll
    for (int m = 0; m < M_STATIC; ++m) acc[m] = 0.0f;

    const uint8_t* w_row = W + (size_t)n * (size_t)K;
    int n_tile = n >> 7;
    int n_rem  = n & 127;
    int r4     = n_rem >> 5;
    int r32    = n_rem & 31;
    size_t wsf_base = ((size_t)n_tile * (size_t)num_k_tiles) * 512 + (size_t)r32 * 16 + (size_t)r4 * 4;

    for (int k_base = 0; k_base < K; k_base += 512) {
        int k = k_base + lane * 16;
        if (k < K) {
            uint4 w16 = *reinterpret_cast<const uint4*>(w_row + k);
            int bk = k >> 5;
            size_t bk_off = (size_t)(bk >> 2) * 512 + (size_t)(bk & 3);
            float w_scale = e8m0_to_float(Wsf[wsf_base + bk_off]);

            float wf[16];
            fp8x4_to_f4(w16.x, wf[0],  wf[1],  wf[2],  wf[3]);
            fp8x4_to_f4(w16.y, wf[4],  wf[5],  wf[6],  wf[7]);
            fp8x4_to_f4(w16.z, wf[8],  wf[9],  wf[10], wf[11]);
            fp8x4_to_f4(w16.w, wf[12], wf[13], wf[14], wf[15]);
            #pragma unroll
            for (int i = 0; i < 16; ++i) wf[i] *= w_scale;

            #pragma unroll
            for (int m = 0; m < M_STATIC; ++m) {
                if (m < M) {
                    uint4 x16 = *reinterpret_cast<const uint4*>(X + (size_t)m * (size_t)K + k);
                    float x_scale = e8m0_to_float(Xsf[bk_off + (size_t)m * 16]);
                    float xf[16];
                    fp8x4_to_f4(x16.x, xf[0],  xf[1],  xf[2],  xf[3]);
                    fp8x4_to_f4(x16.y, xf[4],  xf[5],  xf[6],  xf[7]);
                    fp8x4_to_f4(x16.z, xf[8],  xf[9],  xf[10], xf[11]);
                    fp8x4_to_f4(x16.w, xf[12], xf[13], xf[14], xf[15]);
                    float s = 0.0f;
                    #pragma unroll
                    for (int i = 0; i < 16; ++i) s = fmaf(xf[i], wf[i], s);
                    acc[m] += s * x_scale;
                }
            }
        }
    }

    #pragma unroll
    for (int m = 0; m < M_STATIC; ++m) {
        if (m < M) {
            float v = acc[m];
            #pragma unroll
            for (int off = 16; off > 0; off >>= 1) {
                v += __shfl_down_sync(0xffffffffu, v, off);
            }
            if (lane == 0) {
                Y[(size_t)m * (size_t)N + n] = __float2bfloat16(v);
            }
        }
    }
}

// Coalesced-smem Tensor Core mma.sync.m16n8k16 MXFP8 kernel for M in [9..32].
// N_TILES_PER_WARP = 1 (BN=32, 4 warps x 8 rows) fills all 48 GB10 SMs when N <= 2048!
// N_TILES_PER_WARP = 2 (BN=64, 4 warps x 16 rows) maximizes X reuse when N > 2048!
template <int M_TILES, int N_TILES_PER_WARP, bool FP8_INPUT>
__global__ void mxfp8_tc_coalesced_kernel(
    const void* __restrict__ X_ptr,
    const uint8_t* __restrict__ Xsf,
    const uint8_t* __restrict__ W,
    const uint8_t* __restrict__ Wsf,
    __nv_bfloat16* __restrict__ Y,
    int M, int N, int K, int num_k_tiles
) {
    constexpr int WARPS = 4;
    constexpr int WARP_N = N_TILES_PER_WARP * 8;
    constexpr int BN = WARPS * WARP_N; // 32 or 64
    constexpr int WM = M_TILES * 16;
    constexpr int BK = 64;

    int warp_id = threadIdx.x >> 5;
    int lane = threadIdx.x & 31;
    int group_id = lane >> 2;
    int tid_in_grp = lane & 3;

    int n_blk_base = blockIdx.x * BN;
    int n_warp = n_blk_base + warp_id * WARP_N;

    __shared__ __nv_bfloat16 sX[WM][BK + 8];
    __shared__ uint8_t sW[BN][BK + 16];
    __shared__ float sWsf[BN][2];

    float acc[M_TILES][N_TILES_PER_WARP][4];
    #pragma unroll
    for (int mt = 0; mt < M_TILES; ++mt)
        #pragma unroll
        for (int nt = 0; nt < N_TILES_PER_WARP; ++nt)
            #pragma unroll
            for (int c = 0; c < 4; ++c)
                acc[mt][nt][c] = 0.0f;

    for (int k = 0; k < K; k += BK) {
        if constexpr (!FP8_INPUT) {
            const __nv_bfloat16* X = (const __nv_bfloat16*)X_ptr;
            int total_v = WM * 8;
            for (int vi = threadIdx.x; vi < total_v; vi += 128) {
                int rm = vi >> 3;
                int ck = (vi & 7) * 8;
                if (rm < M) {
                    *reinterpret_cast<uint4*>(&sX[rm][ck]) = *reinterpret_cast<const uint4*>(X + (size_t)rm * (size_t)K + k + ck);
                } else {
                    *reinterpret_cast<uint4*>(&sX[rm][ck]) = make_uint4(0, 0, 0, 0);
                }
            }
        } else {
            const uint8_t* X = (const uint8_t*)X_ptr;
            int total_v = WM * 4;
            for (int vi = threadIdx.x; vi < total_v; vi += 128) {
                int rm = vi >> 2;
                int ck = (vi & 3) * 16;
                if (rm < M) {
                    uint4 x16 = *reinterpret_cast<const uint4*>(X + (size_t)rm * (size_t)K + k + ck);
                    int bk = (k + ck) >> 5;
                    size_t bk_off = (size_t)(bk >> 2) * 512 + (size_t)(bk & 3);
                    float xs = e8m0_to_float(Xsf[bk_off + (size_t)rm * 16]);
                    float xf[16];
                    fp8x4_to_f4(x16.x, xf[0],  xf[1],  xf[2],  xf[3]);
                    fp8x4_to_f4(x16.y, xf[4],  xf[5],  xf[6],  xf[7]);
                    fp8x4_to_f4(x16.z, xf[8],  xf[9],  xf[10], xf[11]);
                    fp8x4_to_f4(x16.w, xf[12], xf[13], xf[14], xf[15]);
                    #pragma unroll
                    for (int j = 0; j < 8; ++j) {
                        *reinterpret_cast<__nv_bfloat162*>(&sX[rm][ck + j*2]) =
                            __floats2bfloat162_rn(xf[j*2] * xs, xf[j*2 + 1] * xs);
                    }
                } else {
                    *reinterpret_cast<uint4*>(&sX[rm][ck]) = make_uint4(0, 0, 0, 0);
                    *reinterpret_cast<uint4*>(&sX[rm][ck + 8]) = make_uint4(0, 0, 0, 0);
                }
            }
        }

        #pragma unroll
        for (int vi = threadIdx.x; vi < BN * 4; vi += 128) {
            int rn = vi >> 2;
            int ck = (vi & 3) * 16;
            int gn = n_blk_base + rn;
            if (gn < N) {
                *reinterpret_cast<uint4*>(&sW[rn][ck]) = *reinterpret_cast<const uint4*>(W + (size_t)gn * (size_t)K + k + ck);
            } else {
                *reinterpret_cast<uint4*>(&sW[rn][ck]) = make_uint4(0, 0, 0, 0);
            }
        }

        if (threadIdx.x < BN * 2) {
            int rn = threadIdx.x >> 1;
            int sb = threadIdx.x & 1;
            int gn = n_blk_base + rn;
            if (gn < N) {
                int n_tile = gn >> 7;
                int n_rem  = gn & 127;
                int r4     = n_rem >> 5;
                int r32    = n_rem & 31;
                int bk = (k >> 5) + sb;
                size_t idx = (((((size_t)n_tile * (size_t)num_k_tiles + (size_t)(bk >> 2)) * 32 + (size_t)r32) * 4 + (size_t)r4) * 4 + (size_t)(bk & 3));
                sWsf[rn][sb] = e8m0_to_float(Wsf[idx]);
            } else {
                sWsf[rn][sb] = 0.0f;
            }
        }
        __syncthreads();

        #pragma unroll
        for (int ks = 0; ks < 4; ++ks) {
            int k_sub = ks * 16;
            int sb = ks >> 1;

            uint32_t a_reg[M_TILES][4];
            #pragma unroll
            for (int mt = 0; mt < M_TILES; ++mt) {
                int r0 = mt * 16 + group_id;
                int r1 = r0 + 8;
                int c0 = k_sub + tid_in_grp * 2;
                int c1 = c0 + 8;
                a_reg[mt][0] = *reinterpret_cast<const uint32_t*>(&sX[r0][c0]);
                a_reg[mt][1] = *reinterpret_cast<const uint32_t*>(&sX[r1][c0]);
                a_reg[mt][2] = *reinterpret_cast<const uint32_t*>(&sX[r0][c1]);
                a_reg[mt][3] = *reinterpret_cast<const uint32_t*>(&sX[r1][c1]);
            }

            int c0 = k_sub + tid_in_grp * 2;
            int c1 = c0 + 8;
            #pragma unroll
            for (int nt = 0; nt < N_TILES_PER_WARP; ++nt) {
                int wn = warp_id * WARP_N + nt * 8 + group_id;
                float sc = sWsf[wn][sb];
                uint16_t raw0 = *reinterpret_cast<const uint16_t*>(&sW[wn][c0]);
                uint16_t raw1 = *reinterpret_cast<const uint16_t*>(&sW[wn][c1]);
                float2 f0 = __half22float2(__nv_cvt_fp8x2_to_halfraw2((__nv_fp8x2_storage_t)raw0, __NV_E4M3));
                float2 f1 = __half22float2(__nv_cvt_fp8x2_to_halfraw2((__nv_fp8x2_storage_t)raw1, __NV_E4M3));
                uint32_t b0 = f2_to_bf16x2_bits(f0.x * sc, f0.y * sc);
                uint32_t b1 = f2_to_bf16x2_bits(f1.x * sc, f1.y * sc);
                #pragma unroll
                for (int mt = 0; mt < M_TILES; ++mt) {
                    asm volatile(
                        "mma.sync.aligned.m16n8k16.row.col.f32.bf16.bf16.f32 "
                        "{%0,%1,%2,%3}, {%4,%5,%6,%7}, {%8,%9}, {%0,%1,%2,%3};"
                        : "+f"(acc[mt][nt][0]), "+f"(acc[mt][nt][1]), "+f"(acc[mt][nt][2]), "+f"(acc[mt][nt][3])
                        : "r"(a_reg[mt][0]), "r"(a_reg[mt][1]), "r"(a_reg[mt][2]), "r"(a_reg[mt][3]),
                          "r"(b0), "r"(b1)
                    );
                }
            }
        }
        __syncthreads();
    }

    #pragma unroll
    for (int mt = 0; mt < M_TILES; ++mt) {
        int r0 = mt * 16 + group_id;
        int r1 = r0 + 8;
        #pragma unroll
        for (int nt = 0; nt < N_TILES_PER_WARP; ++nt) {
            int col = n_warp + nt * 8 + tid_in_grp * 2;
            if (col + 1 < N) {
                if (r0 < M) {
                    *reinterpret_cast<__nv_bfloat162*>(&Y[(size_t)r0 * (size_t)N + col]) =
                        __floats2bfloat162_rn(acc[mt][nt][0], acc[mt][nt][1]);
                }
                if (r1 < M) {
                    *reinterpret_cast<__nv_bfloat162*>(&Y[(size_t)r1 * (size_t)N + col]) =
                        __floats2bfloat162_rn(acc[mt][nt][2], acc[mt][nt][3]);
                }
            }
        }
    }
}

template <bool FP8_INPUT>
int launch_tc(const void* x, const uint8_t* xsf, const uint8_t* w, const uint8_t* wsf,
              __nv_bfloat16* y, int M, int N, int K, int num_k_tiles, cudaStream_t stream) {
    if (N <= 2048) {
        int blocks = (N + 31) / 32;
        if (M <= 16)
            mxfp8_tc_coalesced_kernel<1, 1, FP8_INPUT><<<blocks, 128, 0, stream>>>(x, xsf, w, wsf, y, M, N, K, num_k_tiles);
        else
            mxfp8_tc_coalesced_kernel<2, 1, FP8_INPUT><<<blocks, 128, 0, stream>>>(x, xsf, w, wsf, y, M, N, K, num_k_tiles);
    } else {
        int blocks = (N + 63) / 64;
        if (M <= 16)
            mxfp8_tc_coalesced_kernel<1, 2, FP8_INPUT><<<blocks, 128, 0, stream>>>(x, xsf, w, wsf, y, M, N, K, num_k_tiles);
        else
            mxfp8_tc_coalesced_kernel<2, 2, FP8_INPUT><<<blocks, 128, 0, stream>>>(x, xsf, w, wsf, y, M, N, K, num_k_tiles);
    }
    return (int)cudaGetLastError();
}

} // namespace

extern "C" int mxfp8_bf16_small_m_launch(
    const void* x, const void* w, const void* wsf, void* y,
    int M, int N, int K, void* stream_ptr
) {
    if (M <= 0 || M > 32 || (K & 63) != 0 || (N & 1) != 0) return -1;
    cudaStream_t stream = (cudaStream_t)stream_ptr;
    int num_k_tiles = (K + 127) / 128;
    if (M <= 8) {
        constexpr int WARPS = 4;
        int blocks = (N + WARPS - 1) / WARPS;
        auto launch = [&]<int MS>() {
            mxfp8_bf16_gemv_w32_kernel<MS><<<blocks, WARPS * 32, 0, stream>>>(
                (const __nv_bfloat16*)x, (const uint8_t*)w, (const uint8_t*)wsf,
                (__nv_bfloat16*)y, M, N, K, num_k_tiles);
        };
        if (M <= 1) launch.template operator()<1>();
        else if (M <= 4) launch.template operator()<4>();
        else if (M <= 5) launch.template operator()<5>();
        else launch.template operator()<8>();
        return (int)cudaGetLastError();
    }
    return launch_tc<false>(x, nullptr, (const uint8_t*)w, (const uint8_t*)wsf,
                            (__nv_bfloat16*)y, M, N, K, num_k_tiles, stream);
}

extern "C" int mxfp8_fp8_small_m_launch(
    const void* x, const void* xsf, const void* w, const void* wsf, void* y,
    int M, int N, int K, void* stream_ptr
) {
    if (M <= 0 || M > 32 || (K & 63) != 0 || (N & 1) != 0) return -1;
    cudaStream_t stream = (cudaStream_t)stream_ptr;
    int num_k_tiles = (K + 127) / 128;
    if (M <= 8) {
        constexpr int WARPS = 4;
        int blocks = (N + WARPS - 1) / WARPS;
        auto launch = [&]<int MS>() {
            mxfp8_fp8_gemv_w32_kernel<MS><<<blocks, WARPS * 32, 0, stream>>>(
                (const uint8_t*)x, (const uint8_t*)xsf, (const uint8_t*)w, (const uint8_t*)wsf,
                (__nv_bfloat16*)y, M, N, K, num_k_tiles);
        };
        if (M <= 1) launch.template operator()<1>();
        else if (M <= 4) launch.template operator()<4>();
        else if (M <= 5) launch.template operator()<5>();
        else launch.template operator()<8>();
        return (int)cudaGetLastError();
    }
    return launch_tc<true>(x, (const uint8_t*)xsf, (const uint8_t*)w, (const uint8_t*)wsf,
                           (__nv_bfloat16*)y, M, N, K, num_k_tiles, stream);
}
