// OnixResearch Compiler-Lab: Native SM121a (GB10) MXFP8 Batched GEMM for DeepSeek-V4.1 wo_a
//
// Eliminates EmulationMxfp8LinearKernel BF16 dequantization on SM121a (consumer Blackwell,
// where DeepGemmMxfp8BmmLinearKernel rejects capability family 120):
//   - Keeps wo_a weights in native MXFP8 (float8_e4m3fn + plain row-major UE8M0 block-32 scales)
//     saving 541 MiB VRAM across 43 layers (40 target + 3 DSpark)
//   - Reads X [M, G, K] BF16 directly (no .transpose(0,1), no activation FP8 quant launch)
//   - Writes Y [M, G, N] BF16 directly in a single CUDA-graph-capturable kernel launch
//
// Dispatch:
//   M <= 8        : full-warp (32 lanes/row) 128-bit coalesced MXFP8 BMM GEMV
//   9 <= M <= 16  : coalesced-smem Tensor Core mma.sync.m16n8k16 (M_TILES=1, BN=32)
//   17 <= M <= 32 : coalesced-smem Tensor Core mma.sync.m16n8k16 (M_TILES=2, BN=32)
//   M > 32        : M-tiled Tensor Core mma.sync.m16n8k16 (WM=32, BN=64, grid.z=ceil(M/32))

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
__global__ void mxfp8_woa_bmm_gemv_w32_kernel(
    const __nv_bfloat16* __restrict__ X,   // [M, G, K] or [G, M, K]
    const uint8_t* __restrict__ W,         // [G, N, K]
    const uint8_t* __restrict__ Wsf,       // [G, N, K/32]
    __nv_bfloat16* __restrict__ Y,         // [M, G, N]
    int M, int G, int N, int K,
    size_t x_m_stride, size_t x_g_stride
) {
    constexpr int WARPS_PER_BLK = 4;
    int warp_id = threadIdx.x >> 5;
    int lane = threadIdx.x & 31;
    int n = blockIdx.x * WARPS_PER_BLK + warp_id;
    int g = blockIdx.y;
    if (n >= N || g >= G) return;

    float acc[M_STATIC];
    #pragma unroll
    for (int m = 0; m < M_STATIC; ++m) acc[m] = 0.0f;

    int gn = g * N + n;
    const uint8_t* w_row = W + (size_t)gn * (size_t)K;
    const uint8_t* wsf_row = Wsf + (size_t)gn * (size_t)(K >> 5);
    const size_t x_g_off = (size_t)g * x_g_stride;

    for (int k_base = 0; k_base < K; k_base += 512) {
        int k = k_base + lane * 16;
        if (k < K) {
            uint4 w16 = *reinterpret_cast<const uint4*>(w_row + k);
            float w_scale = e8m0_to_float(wsf_row[k >> 5]);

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
                    const __nv_bfloat16* xm = X + (size_t)m * x_m_stride + x_g_off + k;
                    uint4 x0 = *reinterpret_cast<const uint4*>(xm);
                    uint4 x1 = *reinterpret_cast<const uint4*>(xm + 8);
                    const __nv_bfloat162* xb0 = reinterpret_cast<const __nv_bfloat162*>(&x0);
                    const __nv_bfloat162* xb1 = reinterpret_cast<const __nv_bfloat162*>(&x1);
                    float s = 0.0f;
                    #pragma unroll
                    for (int j = 0; j < 4; ++j) {
                        float2 xv = __bfloat1622float2(xb0[j]);
                        s = fmaf(xv.x, wf[j * 2], s);
                        s = fmaf(xv.y, wf[j * 2 + 1], s);
                    }
                    #pragma unroll
                    for (int j = 0; j < 4; ++j) {
                        float2 xv = __bfloat1622float2(xb1[j]);
                        s = fmaf(xv.x, wf[8 + j * 2], s);
                        s = fmaf(xv.y, wf[8 + j * 2 + 1], s);
                    }
                    acc[m] += s;
                }
            }
        }
    }

    const size_t y_m_stride = (size_t)G * (size_t)N;
    const size_t y_g_off = (size_t)g * (size_t)N + (size_t)n;
    #pragma unroll
    for (int m = 0; m < M_STATIC; ++m) {
        if (m < M) {
            float v = acc[m];
            #pragma unroll
            for (int off = 16; off > 0; off >>= 1) {
                v += __shfl_down_sync(0xffffffffu, v, off);
            }
            if (lane == 0) {
                Y[(size_t)m * y_m_stride + y_g_off] = __float2bfloat16(v);
            }
        }
    }
}

template <int M_TILES, int N_TILES_PER_WARP>
__global__ void mxfp8_woa_bmm_tc_kernel(
    const __nv_bfloat16* __restrict__ X,   // [M, G, K] or [G, M, K]
    const uint8_t* __restrict__ W,         // [G, N, K]
    const uint8_t* __restrict__ Wsf,       // [G, N, K/32]
    __nv_bfloat16* __restrict__ Y,         // [M, G, N]
    int M, int G, int N, int K,
    size_t x_m_stride, size_t x_g_stride
) {
    constexpr int WARPS = 4;
    constexpr int WARP_N = N_TILES_PER_WARP * 8;
    constexpr int BN = WARPS * WARP_N; // 32 or 64
    constexpr int WM = M_TILES * 16;   // 16 or 32
    constexpr int BK = 64;

    int warp_id = threadIdx.x >> 5;
    int lane = threadIdx.x & 31;
    int group_id = lane >> 2;
    int tid_in_grp = lane & 3;

    int n_blk_base = blockIdx.x * BN;
    int g = blockIdx.y;
    int m_blk_base = blockIdx.z * WM;
    if (g >= G || n_blk_base >= N || m_blk_base >= M) return;

    int n_warp = n_blk_base + warp_id * WARP_N;
    const size_t x_g_off = (size_t)g * x_g_stride;
    const size_t w_g_base = (size_t)g * (size_t)N * (size_t)K;
    const size_t wsf_g_base = (size_t)g * (size_t)N * (size_t)(K >> 5);
    const int k_blocks = K >> 5;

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
        int total_vx = WM * 8; // 8 uint4s per row (64 bf16 = 128B)
        for (int vi = threadIdx.x; vi < total_vx; vi += 128) {
            int rm = vi >> 3;
            int ck = (vi & 7) * 8;
            int gm = m_blk_base + rm;
            if (gm < M) {
                *reinterpret_cast<uint4*>(&sX[rm][ck]) =
                    *reinterpret_cast<const uint4*>(X + (size_t)gm * x_m_stride + x_g_off + k + ck);
            } else {
                *reinterpret_cast<uint4*>(&sX[rm][ck]) = make_uint4(0, 0, 0, 0);
            }
        }

        #pragma unroll
        for (int vi = threadIdx.x; vi < BN * 4; vi += 128) {
            int rn = vi >> 2;
            int ck = (vi & 3) * 16;
            int ln = n_blk_base + rn;
            if (ln < N) {
                *reinterpret_cast<uint4*>(&sW[rn][ck]) =
                    *reinterpret_cast<const uint4*>(W + w_g_base + (size_t)ln * (size_t)K + k + ck);
            } else {
                *reinterpret_cast<uint4*>(&sW[rn][ck]) = make_uint4(0, 0, 0, 0);
            }
        }

        if (threadIdx.x < BN * 2) {
            int rn = threadIdx.x >> 1;
            int sb = threadIdx.x & 1;
            int ln = n_blk_base + rn;
            if (ln < N) {
                int bk = (k >> 5) + sb;
                sWsf[rn][sb] = e8m0_to_float(Wsf[wsf_g_base + (size_t)ln * (size_t)k_blocks + bk]);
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

    const size_t y_m_stride = (size_t)G * (size_t)N;
    const size_t y_g_off = (size_t)g * (size_t)N;
    #pragma unroll
    for (int mt = 0; mt < M_TILES; ++mt) {
        int r0 = m_blk_base + mt * 16 + group_id;
        int r1 = r0 + 8;
        #pragma unroll
        for (int nt = 0; nt < N_TILES_PER_WARP; ++nt) {
            int c0 = n_warp + nt * 8 + tid_in_grp * 2;
            if (r0 < M && c0 + 1 < N) {
                __nv_bfloat162 out0 = __floats2bfloat162_rn(acc[mt][nt][0], acc[mt][nt][1]);
                *reinterpret_cast<__nv_bfloat162*>(Y + (size_t)r0 * y_m_stride + y_g_off + c0) = out0;
            }
            if (r1 < M && c0 + 1 < N) {
                __nv_bfloat162 out1 = __floats2bfloat162_rn(acc[mt][nt][2], acc[mt][nt][3]);
                *reinterpret_cast<__nv_bfloat162*>(Y + (size_t)r1 * y_m_stride + y_g_off + c0) = out1;
            }
        }
    }
}

} // namespace

extern "C" int mxfp8_woa_bmm_launch(
    const void* X,
    const void* W,
    const void* Wsf,
    void* Y,
    int M, int G, int N, int K,
    int x_m_stride, int x_g_stride,
    int force_bn,
    void* stream_ptr
) {
    if (M <= 0 || G <= 0 || N <= 0 || K <= 0 || (K % 64) != 0 || (N % 8) != 0) {
        return -1;
    }
    cudaStream_t stream = (cudaStream_t)stream_ptr;
    const auto* x_p = (const __nv_bfloat16*)X;
    const auto* w_p = (const uint8_t*)W;
    const auto* wsf_p = (const uint8_t*)Wsf;
    auto* y_p = (__nv_bfloat16*)Y;
    size_t xm_s = (x_m_stride > 0) ? (size_t)x_m_stride : (size_t)G * (size_t)K;
    size_t xg_s = (x_g_stride > 0) ? (size_t)x_g_stride : (size_t)K;

    if (M <= 8 && force_bn == 0) {
        dim3 block(128);
        dim3 grid((N + 3) / 4, G);
        if (M == 1) {
            mxfp8_woa_bmm_gemv_w32_kernel<1><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        } else if (M <= 2) {
            mxfp8_woa_bmm_gemv_w32_kernel<2><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        } else if (M <= 4) {
            mxfp8_woa_bmm_gemv_w32_kernel<4><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        } else if (M == 5) {
            mxfp8_woa_bmm_gemv_w32_kernel<5><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        } else if (M == 6) {
            mxfp8_woa_bmm_gemv_w32_kernel<6><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        } else {
            mxfp8_woa_bmm_gemv_w32_kernel<8><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        }
        return (int)cudaGetLastError();
    }

    dim3 block(128);
    if (M <= 16) {
        if (force_bn == 64) {
            dim3 grid((N + 63) / 64, G, 1);
            mxfp8_woa_bmm_tc_kernel<1, 2><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        } else {
            dim3 grid((N + 31) / 32, G, 1);
            mxfp8_woa_bmm_tc_kernel<1, 1><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
        }
        return (int)cudaGetLastError();
    }

    int use_bn64 = (force_bn == 64) || (force_bn == 0 && M > 64);
    if (use_bn64) {
        dim3 grid((N + 63) / 64, G, (M + 31) / 32);
        mxfp8_woa_bmm_tc_kernel<2, 2><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
    } else {
        dim3 grid((N + 31) / 32, G, (M + 31) / 32);
        mxfp8_woa_bmm_tc_kernel<2, 1><<<grid, block, 0, stream>>>(x_p, w_p, wsf_p, y_p, M, G, N, K, xm_s, xg_s);
    }
    return (int)cudaGetLastError();
}
