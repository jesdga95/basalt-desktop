//! aarch64 vector operations for the panel kernels: 4 columns per vector, the dot product is SDOT from the
//! dot-product extension. Weights are 4-bit / 6-bit values (0..63), so reading them as signed bytes is exact.
//! Compile-checked from x86 hosts (`cargo check --target aarch64-apple-darwin`); the generic kernels these
//! operations plug into are unit-tested on x86 with a scalar `Isa` of the same shape (4 lanes, 2 vectors per call).
use crate::panel::Isa;
use std::arch::aarch64::*;

pub struct Neon;

impl Isa for Neon {
    type B = uint8x16_t;
    type I = int32x4_t;
    type F = float32x4_t;
    const W: usize = 4;
    #[inline(always)]
    unsafe fn ldb(p: *const u8) -> uint8x16_t {
        vld1q_u8(p)
    }
    #[inline(always)]
    unsafe fn and_b(a: uint8x16_t, mask: u8) -> uint8x16_t {
        vandq_u8(a, vdupq_n_u8(mask))
    }
    #[inline(always)]
    unsafe fn stb(p: *mut u8, a: uint8x16_t) {
        vst1q_u8(p, a)
    }
    #[inline(always)]
    unsafe fn or_b(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t {
        vorrq_u8(a, b)
    }
    #[inline(always)]
    unsafe fn shl4(a: uint8x16_t) -> uint8x16_t {
        vshlq_n_u8::<4>(a)
    }
    #[inline(always)]
    unsafe fn shl2(a: uint8x16_t) -> uint8x16_t {
        vshlq_n_u8::<2>(a)
    }
    #[inline(always)]
    unsafe fn shr4(a: uint8x16_t) -> uint8x16_t {
        vshrq_n_u8::<4>(a)
    }
    #[inline(always)]
    unsafe fn shr2(a: uint8x16_t) -> uint8x16_t {
        vshrq_n_u8::<2>(a)
    }
    #[inline(always)]
    unsafe fn zi() -> int32x4_t {
        vdupq_n_s32(0)
    }
    #[inline(always)]
    unsafe fn dot(acc: int32x4_t, w: uint8x16_t, a: *const u8) -> int32x4_t {
        // all four lanes see the same 4 activation bytes
        let bc = vreinterpretq_s8_s32(vld1q_dup_s32(a as *const i32));
        vdotq_s32(acc, vreinterpretq_s8_u8(w), bc)
    }
    #[inline(always)]
    unsafe fn add(a: int32x4_t, b: int32x4_t) -> int32x4_t {
        vaddq_s32(a, b)
    }
    #[inline(always)]
    unsafe fn sub(a: int32x4_t, b: int32x4_t) -> int32x4_t {
        vsubq_s32(a, b)
    }
    #[inline(always)]
    unsafe fn mul(a: int32x4_t, b: int32x4_t) -> int32x4_t {
        vmulq_s32(a, b)
    }
    #[inline(always)]
    unsafe fn shl5(a: int32x4_t) -> int32x4_t {
        vshlq_n_s32::<5>(a)
    }
    #[inline(always)]
    unsafe fn ld_i8x(p: *const u8) -> int32x4_t {
        // 4 bytes -> 4 x i32
        let b = vreinterpret_s8_u32(vdup_n_u32((p as *const u32).read_unaligned()));
        vmovl_s16(vget_low_s16(vmovl_s8(b)))
    }
    #[inline(always)]
    unsafe fn ld_pairs(p: *const u8) -> int32x4_t {
        // 8 bytes -> 8 x i16 = 4 lanes of (low, high) i16 pairs
        vreinterpretq_s32_s16(vmovl_s8(vld1_s8(p as *const i8)))
    }
    #[inline(always)]
    unsafe fn lo16(x: int32x4_t) -> int32x4_t {
        vshrq_n_s32::<16>(vshlq_n_s32::<16>(x))
    }
    #[inline(always)]
    unsafe fn hi16(x: int32x4_t) -> int32x4_t {
        vshrq_n_s32::<16>(x)
    }
    #[inline(always)]
    unsafe fn dot_pairs(acc: int32x4_t, pairs: int32x4_t, bp: i32) -> int32x4_t {
        let lo = vmulq_n_s32(Self::lo16(pairs), (bp as i16) as i32);
        let hi = vmulq_n_s32(Self::hi16(pairs), bp >> 16);
        vaddq_s32(acc, vaddq_s32(lo, hi))
    }
    #[inline(always)]
    unsafe fn ld_f16(p: *const u8) -> float32x4_t {
        let mut v = [0f32; 4];
        for (i, x) in v.iter_mut().enumerate() {
            *x = half::f16::from_bits((p.add(2 * i) as *const u16).read_unaligned()).to_f32();
        }
        vld1q_f32(v.as_ptr())
    }
    #[inline(always)]
    unsafe fn zf() -> float32x4_t {
        vdupq_n_f32(0.0)
    }
    #[inline(always)]
    unsafe fn cvt(i: int32x4_t) -> float32x4_t {
        vcvtq_f32_s32(i)
    }
    #[inline(always)]
    unsafe fn fmul(a: float32x4_t, b: float32x4_t) -> float32x4_t {
        vmulq_f32(a, b)
    }
    #[inline(always)]
    unsafe fn fmadd(a: float32x4_t, b: float32x4_t, c: float32x4_t) -> float32x4_t {
        vfmaq_f32(c, a, b)
    }
    #[inline(always)]
    unsafe fn fnmadd(a: float32x4_t, b: float32x4_t, c: float32x4_t) -> float32x4_t {
        vfmsq_f32(c, a, b)
    }
    #[inline(always)]
    unsafe fn fset(x: f32) -> float32x4_t {
        vdupq_n_f32(x)
    }
    #[inline(always)]
    unsafe fn store(v: float32x4_t, p: *mut f32) {
        vst1q_f32(p, v)
    }
    #[inline(always)]
    unsafe fn prefetch(p: *const u8) {
        std::arch::asm!("prfm pldl1keep, [{0}]", in(reg) p, options(nostack, readonly, preserves_flags));
    }
}
