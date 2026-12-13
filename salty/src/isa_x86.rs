//! x86_64 vector operations for the panel kernels: AVX512-VNNI (16 columns per vector), AVX-VNNI and AVX2
//! (8 columns per vector; AVX2 emulates the dot product with maddubs + madd, which cannot overflow for 4-bit
//! and 6-bit weights against int8 activations).
use crate::panel::Isa;
use std::arch::x86_64::*;

pub struct Avx512;

impl Isa for Avx512 {
    type B = __m512i;
    type I = __m512i;
    type F = __m512;
    const W: usize = 16;
    #[inline(always)]
    unsafe fn ldb(p: *const u8) -> __m512i {
        _mm512_loadu_si512(p as *const _)
    }
    #[inline(always)]
    unsafe fn and_b(a: __m512i, mask: u8) -> __m512i {
        _mm512_and_si512(a, _mm512_set1_epi8(mask as i8))
    }
    #[inline(always)]
    unsafe fn stb(p: *mut u8, a: __m512i) {
        _mm512_storeu_si512(p as *mut _, a)
    }
    #[inline(always)]
    unsafe fn or_b(a: __m512i, b: __m512i) -> __m512i {
        _mm512_or_si512(a, b)
    }
    #[inline(always)]
    unsafe fn shl4(a: __m512i) -> __m512i {
        _mm512_slli_epi16::<4>(a)
    }
    #[inline(always)]
    unsafe fn shl2(a: __m512i) -> __m512i {
        _mm512_slli_epi16::<2>(a)
    }
    #[inline(always)]
    unsafe fn shr4(a: __m512i) -> __m512i {
        _mm512_srli_epi16::<4>(a)
    }
    #[inline(always)]
    unsafe fn shr2(a: __m512i) -> __m512i {
        _mm512_srli_epi16::<2>(a)
    }
    #[inline(always)]
    unsafe fn zi() -> __m512i {
        _mm512_setzero_si512()
    }
    #[inline(always)]
    unsafe fn dot(acc: __m512i, w: __m512i, a: *const u8) -> __m512i {
        _mm512_dpbusd_epi32(acc, w, _mm512_set1_epi32((a as *const i32).read_unaligned()))
    }
    #[inline(always)]
    unsafe fn add(a: __m512i, b: __m512i) -> __m512i {
        _mm512_add_epi32(a, b)
    }
    #[inline(always)]
    unsafe fn sub(a: __m512i, b: __m512i) -> __m512i {
        _mm512_sub_epi32(a, b)
    }
    #[inline(always)]
    unsafe fn mul(a: __m512i, b: __m512i) -> __m512i {
        _mm512_mullo_epi32(a, b)
    }
    #[inline(always)]
    unsafe fn shl5(a: __m512i) -> __m512i {
        _mm512_slli_epi32::<5>(a)
    }
    #[inline(always)]
    unsafe fn ld_i8x(p: *const u8) -> __m512i {
        _mm512_cvtepi8_epi32(_mm_loadu_si128(p as *const __m128i))
    }
    #[inline(always)]
    unsafe fn ld_pairs(p: *const u8) -> __m512i {
        _mm512_cvtepi8_epi16(_mm256_loadu_si256(p as *const __m256i))
    }
    #[inline(always)]
    unsafe fn lo16(x: __m512i) -> __m512i {
        _mm512_srai_epi32::<16>(_mm512_slli_epi32::<16>(x))
    }
    #[inline(always)]
    unsafe fn hi16(x: __m512i) -> __m512i {
        _mm512_srai_epi32::<16>(x)
    }
    #[inline(always)]
    unsafe fn dot_pairs(acc: __m512i, pairs: __m512i, bp: i32) -> __m512i {
        _mm512_dpwssd_epi32(acc, pairs, _mm512_set1_epi32(bp))
    }
    #[inline(always)]
    unsafe fn ld_f16(p: *const u8) -> __m512 {
        _mm512_cvtph_ps(_mm256_loadu_si256(p as *const __m256i))
    }
    #[inline(always)]
    unsafe fn zf() -> __m512 {
        _mm512_setzero_ps()
    }
    #[inline(always)]
    unsafe fn cvt(i: __m512i) -> __m512 {
        _mm512_cvtepi32_ps(i)
    }
    #[inline(always)]
    unsafe fn fmul(a: __m512, b: __m512) -> __m512 {
        _mm512_mul_ps(a, b)
    }
    #[inline(always)]
    unsafe fn fmadd(a: __m512, b: __m512, c: __m512) -> __m512 {
        _mm512_fmadd_ps(a, b, c)
    }
    #[inline(always)]
    unsafe fn fnmadd(a: __m512, b: __m512, c: __m512) -> __m512 {
        _mm512_fnmadd_ps(a, b, c)
    }
    #[inline(always)]
    unsafe fn fset(x: f32) -> __m512 {
        _mm512_set1_ps(x)
    }
    #[inline(always)]
    unsafe fn store(v: __m512, p: *mut f32) {
        _mm512_storeu_ps(p, v)
    }
    #[inline(always)]
    unsafe fn prefetch(p: *const u8) {
        _mm_prefetch::<_MM_HINT_T0>(p as *const i8)
    }
}

/// 256-bit vectors; `VNNI` selects AVX-VNNI dot-product instructions over the AVX2 emulation.
pub struct X256<const VNNI: bool>;

impl<const VNNI: bool> Isa for X256<VNNI> {
    type B = __m256i;
    type I = __m256i;
    type F = __m256;
    const W: usize = 8;
    #[inline(always)]
    unsafe fn ldb(p: *const u8) -> __m256i {
        _mm256_loadu_si256(p as *const __m256i)
    }
    #[inline(always)]
    unsafe fn and_b(a: __m256i, mask: u8) -> __m256i {
        _mm256_and_si256(a, _mm256_set1_epi8(mask as i8))
    }
    #[inline(always)]
    unsafe fn stb(p: *mut u8, a: __m256i) {
        _mm256_storeu_si256(p as *mut __m256i, a)
    }
    #[inline(always)]
    unsafe fn or_b(a: __m256i, b: __m256i) -> __m256i {
        _mm256_or_si256(a, b)
    }
    #[inline(always)]
    unsafe fn shl4(a: __m256i) -> __m256i {
        _mm256_slli_epi16::<4>(a)
    }
    #[inline(always)]
    unsafe fn shl2(a: __m256i) -> __m256i {
        _mm256_slli_epi16::<2>(a)
    }
    #[inline(always)]
    unsafe fn shr4(a: __m256i) -> __m256i {
        _mm256_srli_epi16::<4>(a)
    }
    #[inline(always)]
    unsafe fn shr2(a: __m256i) -> __m256i {
        _mm256_srli_epi16::<2>(a)
    }
    #[inline(always)]
    unsafe fn zi() -> __m256i {
        _mm256_setzero_si256()
    }
    #[inline(always)]
    unsafe fn dot(acc: __m256i, w: __m256i, a: *const u8) -> __m256i {
        let bc = _mm256_set1_epi32((a as *const i32).read_unaligned());
        if VNNI {
            _mm256_dpbusd_avx_epi32(acc, w, bc)
        } else {
            _mm256_add_epi32(acc, _mm256_madd_epi16(_mm256_maddubs_epi16(w, bc), _mm256_set1_epi16(1)))
        }
    }
    #[inline(always)]
    unsafe fn add(a: __m256i, b: __m256i) -> __m256i {
        _mm256_add_epi32(a, b)
    }
    #[inline(always)]
    unsafe fn sub(a: __m256i, b: __m256i) -> __m256i {
        _mm256_sub_epi32(a, b)
    }
    #[inline(always)]
    unsafe fn mul(a: __m256i, b: __m256i) -> __m256i {
        _mm256_mullo_epi32(a, b)
    }
    #[inline(always)]
    unsafe fn shl5(a: __m256i) -> __m256i {
        _mm256_slli_epi32::<5>(a)
    }
    #[inline(always)]
    unsafe fn ld_i8x(p: *const u8) -> __m256i {
        _mm256_cvtepi8_epi32(_mm_loadl_epi64(p as *const __m128i))
    }
    #[inline(always)]
    unsafe fn ld_pairs(p: *const u8) -> __m256i {
        _mm256_cvtepi8_epi16(_mm_loadu_si128(p as *const __m128i))
    }
    #[inline(always)]
    unsafe fn lo16(x: __m256i) -> __m256i {
        _mm256_srai_epi32::<16>(_mm256_slli_epi32::<16>(x))
    }
    #[inline(always)]
    unsafe fn hi16(x: __m256i) -> __m256i {
        _mm256_srai_epi32::<16>(x)
    }
    #[inline(always)]
    unsafe fn dot_pairs(acc: __m256i, pairs: __m256i, bp: i32) -> __m256i {
        if VNNI {
            _mm256_dpwssd_avx_epi32(acc, pairs, _mm256_set1_epi32(bp))
        } else {
            _mm256_add_epi32(acc, _mm256_madd_epi16(pairs, _mm256_set1_epi32(bp)))
        }
    }
    #[inline(always)]
    unsafe fn ld_f16(p: *const u8) -> __m256 {
        _mm256_cvtph_ps(_mm_loadu_si128(p as *const __m128i))
    }
    #[inline(always)]
    unsafe fn zf() -> __m256 {
        _mm256_setzero_ps()
    }
    #[inline(always)]
    unsafe fn cvt(i: __m256i) -> __m256 {
        _mm256_cvtepi32_ps(i)
    }
    #[inline(always)]
    unsafe fn fmul(a: __m256, b: __m256) -> __m256 {
        _mm256_mul_ps(a, b)
    }
    #[inline(always)]
    unsafe fn fmadd(a: __m256, b: __m256, c: __m256) -> __m256 {
        _mm256_fmadd_ps(a, b, c)
    }
    #[inline(always)]
    unsafe fn fnmadd(a: __m256, b: __m256, c: __m256) -> __m256 {
        _mm256_fnmadd_ps(a, b, c)
    }
    #[inline(always)]
    unsafe fn fset(x: f32) -> __m256 {
        _mm256_set1_ps(x)
    }
    #[inline(always)]
    unsafe fn store(v: __m256, p: *mut f32) {
        _mm256_storeu_ps(p, v)
    }
    #[inline(always)]
    unsafe fn prefetch(p: *const u8) {
        _mm_prefetch::<_MM_HINT_T0>(p as *const i8)
    }
}
