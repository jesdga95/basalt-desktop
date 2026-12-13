//! x86_64 dot kernels: AVX2 (maddubs/madd) and AVX-VNNI (dpbusd), `MR` activation rows per weight row.
#![allow(clippy::needless_range_loop)]
use crate::qgemm::{q4k_scales, Q4K, Q6K, Q8K};
use std::arch::x86_64::*;

/// f16 -> f32 with the F16C instruction (the `half` crate only uses it when compiled with the feature on).
#[inline(always)]
unsafe fn h2f(x: half::f16) -> f32 {
    _mm_cvtss_f32(_mm_cvtph_ps(_mm_cvtsi32_si128(x.to_bits() as i32)))
}

#[inline(always)]
unsafe fn ld(p: *const u8) -> __m256i {
    _mm256_loadu_si256(p as *const __m256i)
}

#[inline(always)]
unsafe fn hsum_ps(v: __m256) -> f32 {
    let s = _mm_add_ps(_mm256_castps256_ps128(v), _mm256_extractf128_ps(v, 1));
    let s = _mm_add_ps(s, _mm_movehl_ps(s, s));
    let s = _mm_add_ss(s, _mm_shuffle_ps(s, s, 1));
    _mm_cvtss_f32(s)
}

#[inline(always)]
unsafe fn fma_cvt(acc: __m256, v: __m256i, scale: f32) -> __m256 {
    _mm256_fmadd_ps(_mm256_cvtepi32_ps(v), _mm256_set1_ps(scale), acc)
}

#[inline(always)]
unsafe fn fold512(v: __m512i) -> __m256i {
    _mm256_add_epi32(_mm512_castsi512_si256(v), _mm512_extracti64x4_epi64(v, 1))
}

/// acc += sum over groups of 4 bytes of (u8 * i8), i32 lanes.
#[inline(always)]
unsafe fn dp<const VNNI: bool>(acc: __m256i, u: __m256i, i: __m256i) -> __m256i {
    if VNNI {
        _mm256_dpbusd_avx_epi32(acc, u, i)
    } else {
        _mm256_add_epi32(acc, _mm256_madd_epi16(_mm256_maddubs_epi16(u, i), _mm256_set1_epi16(1)))
    }
}

#[inline(always)]
unsafe fn q4k_impl<const MR: usize, const VNNI: bool>(w: &[Q4K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    let mut res = [0f32; MR];
    let m4 = _mm256_set1_epi8(0x0F);
    let ones = _mm256_set1_epi16(1);
    let (mut fs, mut fm) = ([_mm256_setzero_ps(); MR], [_mm256_setzero_ps(); MR]);
    for (bi, wb) in w.iter().enumerate() {
        let (d, dmin) = (h2f(wb.d), h2f(wb.dmin));
        let (sc, mn) = q4k_scales(&wb.scales);
        let (sc, mn) = (sc.to_le_bytes(), mn.to_le_bytes());
        let mins = _mm256_cvtepu8_epi32(_mm_loadl_epi64(mn.as_ptr() as *const __m128i));
        let mut acc = [_mm256_setzero_si256(); MR];
        for g in 0..4 {
            let q = ld(wb.qs.as_ptr().add(32 * g));
            let lo = _mm256_and_si256(q, m4);
            let hi = _mm256_and_si256(_mm256_srli_epi16(q, 4), m4);
            let (s0, s1) = (sc[2 * g] as i32, sc[2 * g + 1] as i32);
            for r in 0..MR {
                let ab = a[r].get_unchecked(bi);
                let a0 = ld(ab.qs.as_ptr().add(64 * g) as *const u8);
                let a1 = ld(ab.qs.as_ptr().add(64 * g + 32) as *const u8);
                if VNNI {
                    let t0 = _mm256_dpbusd_avx_epi32(_mm256_setzero_si256(), lo, a0);
                    let t1 = _mm256_dpbusd_avx_epi32(_mm256_setzero_si256(), hi, a1);
                    acc[r] = _mm256_add_epi32(acc[r], _mm256_mullo_epi32(t0, _mm256_set1_epi32(s0)));
                    acc[r] = _mm256_add_epi32(acc[r], _mm256_mullo_epi32(t1, _mm256_set1_epi32(s1)));
                } else {
                    let p0 = _mm256_madd_epi16(_mm256_maddubs_epi16(lo, a0), _mm256_set1_epi16(s0 as i16));
                    let p1 = _mm256_madd_epi16(_mm256_maddubs_epi16(hi, a1), _mm256_set1_epi16(s1 as i16));
                    acc[r] = _mm256_add_epi32(acc[r], _mm256_add_epi32(p0, p1));
                }
            }
        }
        for r in 0..MR {
            let ab = a[r].get_unchecked(bi);
            let bs = _mm256_madd_epi16(ld(ab.bsums.as_ptr() as *const u8), ones);
            fs[r] = fma_cvt(fs[r], acc[r], d * ab.d);
            fm[r] = fma_cvt(fm[r], _mm256_mullo_epi32(bs, mins), dmin * ab.d);
        }
    }
    for r in 0..MR {
        res[r] = hsum_ps(fs[r]) - hsum_ps(fm[r]);
    }
    res
}

#[inline(always)]
unsafe fn q6k_impl<const MR: usize, const VNNI: bool>(w: &[Q6K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    let mut res = [0f32; MR];
    let m4 = _mm256_set1_epi8(0x0F);
    let m3 = _mm256_set1_epi8(0x03);
    let mut fs = [_mm256_setzero_ps(); MR];
    for (bi, wb) in w.iter().enumerate() {
        let d = h2f(wb.d);
        let mut acc = [_mm256_setzero_si256(); MR];
        for c in 0..2 {
            let ql0 = ld(wb.ql.as_ptr().add(64 * c));
            let ql1 = ld(wb.ql.as_ptr().add(64 * c + 32));
            let qh = ld(wb.qh.as_ptr().add(32 * c));
            let hb = |sh: i32| -> __m256i {
                let v = match sh {
                    0 => qh,
                    2 => _mm256_srli_epi16(qh, 2),
                    4 => _mm256_srli_epi16(qh, 4),
                    _ => _mm256_srli_epi16(qh, 6),
                };
                _mm256_slli_epi16(_mm256_and_si256(v, m3), 4)
            };
            let v = [
                _mm256_or_si256(_mm256_and_si256(ql0, m4), hb(0)),
                _mm256_or_si256(_mm256_and_si256(ql1, m4), hb(2)),
                _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16(ql0, 4), m4), hb(4)),
                _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16(ql1, 4), m4), hb(6)),
            ];
            for k in 0..4 {
                let (sa, sb) = (wb.scales[8 * c + 2 * k] as i32, wb.scales[8 * c + 2 * k + 1] as i32);
                let sv = _mm256_setr_epi32(sa, sa, sa, sa, sb, sb, sb, sb);
                for r in 0..MR {
                    let ab = a[r].get_unchecked(bi);
                    let av = ld(ab.qs.as_ptr().add(128 * c + 32 * k) as *const u8);
                    let t = dp::<VNNI>(_mm256_setzero_si256(), v[k], av);
                    acc[r] = _mm256_add_epi32(acc[r], _mm256_mullo_epi32(t, sv));
                }
            }
        }
        let sc16 = _mm256_cvtepi8_epi16(_mm_loadu_si128(wb.scales.as_ptr() as *const __m128i));
        for r in 0..MR {
            let ab = a[r].get_unchecked(bi);
            let bs = _mm256_madd_epi16(sc16, ld(ab.bsums.as_ptr() as *const u8));
            fs[r] = fma_cvt(fs[r], _mm256_sub_epi32(acc[r], _mm256_slli_epi32(bs, 5)), d * ab.d);
        }
    }
    for r in 0..MR {
        res[r] = hsum_ps(fs[r]);
    }
    res
}

#[target_feature(enable = "avx2,f16c,fma")]
pub unsafe fn q4k_avx2<const MR: usize>(w: &[Q4K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    q4k_impl::<MR, false>(w, a)
}
#[target_feature(enable = "avx2,f16c,fma,avxvnni")]
pub unsafe fn q4k_vnni<const MR: usize>(w: &[Q4K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    q4k_impl::<MR, true>(w, a)
}
#[target_feature(enable = "avx2,f16c,fma")]
pub unsafe fn q6k_avx2<const MR: usize>(w: &[Q6K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    q6k_impl::<MR, false>(w, a)
}
#[target_feature(enable = "avx2,f16c,fma,avxvnni")]
pub unsafe fn q6k_vnni<const MR: usize>(w: &[Q6K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    q6k_impl::<MR, true>(w, a)
}

// ---- AVX-512 VNNI: 64 bytes per dpbusd ----

#[inline(always)]
unsafe fn ld512(p: *const u8) -> __m512i {
    _mm512_loadu_si512(p as *const _)
}

#[inline(always)]
unsafe fn pair(lo: __m256i, hi: __m256i) -> __m512i {
    _mm512_inserti64x4(_mm512_castsi256_si512(lo), hi, 1)
}

#[target_feature(enable = "avx2,f16c,fma,avx512f,avx512bw,avx512vnni")]
pub unsafe fn q4k_512<const MR: usize>(w: &[Q4K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    let mut res = [0f32; MR];
    let m4 = _mm512_set1_epi8(0x0F);
    let ones = _mm256_set1_epi16(1);
    // i16 lane i of a scale vector takes scale (i / 16) of its 8-scale source, offset by the half-block
    let lane = |j0: i16, j1: i16| {
        _mm512_set_epi16(
            j1, j1, j1, j1, j1, j1, j1, j1, j1, j1, j1, j1, j1, j1, j1, j1, j0, j0, j0, j0, j0, j0, j0, j0, j0, j0, j0,
            j0, j0, j0, j0, j0,
        )
    };
    let idx = [lane(0, 1), lane(2, 3), lane(4, 5), lane(6, 7)];
    let (mut fs, mut fm) = ([_mm256_setzero_ps(); MR], [_mm256_setzero_ps(); MR]);
    for (bi, wb) in w.iter().enumerate() {
        let (d, dmin) = (h2f(wb.d), h2f(wb.dmin));
        let (sc, mn) = q4k_scales(&wb.scales);
        let mins = _mm256_cvtepu8_epi32(_mm_cvtsi64_si128(mn as i64));
        let sc32 = _mm512_castsi256_si512(_mm256_cvtepu8_epi32(_mm_cvtsi64_si128(sc as i64)));
        let mut acc = [_mm512_setzero_si512(); MR];
        for h in 0..2 {
            let q = ld512(wb.qs.as_ptr().add(64 * h));
            let lo = _mm512_and_si512(q, m4);
            let hi = _mm512_and_si512(_mm512_srli_epi16(q, 4), m4);
            let w_a = _mm512_shuffle_i64x2(lo, hi, 0x44); // [lo0, hi0]
            let w_b = _mm512_shuffle_i64x2(lo, hi, 0xEE); // [lo1, hi1]
            let s_a = _mm512_permutexvar_epi32(idx[2 * h], sc32);
            let s_b = _mm512_permutexvar_epi32(idx[2 * h + 1], sc32);
            for r in 0..MR {
                let p = a[r].get_unchecked(bi).qs.as_ptr() as *const u8;
                // t = per-lane sums of 4 products (fits i16); dpwssd then adds t * scale (scale lanes have a zero high half)
                let t_a = _mm512_dpbusd_epi32(_mm512_setzero_si512(), w_a, ld512(p.add(128 * h)));
                let t_b = _mm512_dpbusd_epi32(_mm512_setzero_si512(), w_b, ld512(p.add(128 * h + 64)));
                acc[r] = _mm512_dpwssd_epi32(_mm512_dpwssd_epi32(acc[r], t_a, s_a), t_b, s_b);
            }
        }
        for r in 0..MR {
            let ab = a[r].get_unchecked(bi);
            let bs = _mm256_madd_epi16(ld(ab.bsums.as_ptr() as *const u8), ones);
            fs[r] = fma_cvt(fs[r], fold512(acc[r]), d * ab.d);
            fm[r] = fma_cvt(fm[r], _mm256_mullo_epi32(bs, mins), dmin * ab.d);
        }
    }
    for r in 0..MR {
        res[r] = hsum_ps(fs[r]) - hsum_ps(fm[r]);
    }
    res
}

#[target_feature(enable = "avx2,f16c,fma,avx512f,avx512bw,avx512vnni")]
pub unsafe fn q6k_512<const MR: usize>(w: &[Q6K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    let mut res = [0f32; MR];
    let m4 = _mm512_set1_epi8(0x0F);
    let m3 = _mm256_set1_epi8(0x03);
    let m3_512 = _mm512_set1_epi8(0x03);
    let mut fs = [_mm256_setzero_ps(); MR];
    let idx16 = _mm512_setr_epi32(0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3);
    let lo16 = _mm512_set1_epi32(0xFFFF);
    let idx_c = [
        (idx16, _mm512_add_epi32(idx16, _mm512_set1_epi32(4))),
        (_mm512_add_epi32(idx16, _mm512_set1_epi32(8)), _mm512_add_epi32(idx16, _mm512_set1_epi32(12))),
    ];
    for (bi, wb) in w.iter().enumerate() {
        let d = h2f(wb.d);
        let sc32 = _mm512_and_si512(_mm512_cvtepi8_epi32(_mm_loadu_si128(wb.scales.as_ptr() as *const __m128i)), lo16);
        let mut acc = [_mm512_setzero_si512(); MR];
        for c in 0..2 {
            let l = ld512(wb.ql.as_ptr().add(64 * c));
            let qh = ld(wb.qh.as_ptr().add(32 * c));
            let qh01 = pair(qh, _mm256_srli_epi16(qh, 2));
            let qh23 = pair(_mm256_srli_epi16(qh, 4), _mm256_srli_epi16(qh, 6));
            let hi01 = _mm512_slli_epi16(_mm512_and_si512(qh01, m3_512), 4);
            let hi23 = _mm512_slli_epi16(_mm512_and_si512(qh23, m3_512), 4);
            let v01 = _mm512_or_si512(_mm512_and_si512(l, m4), hi01);
            let v23 = _mm512_or_si512(_mm512_and_si512(_mm512_srli_epi16(l, 4), m4), hi23);
            let s01 = _mm512_permutexvar_epi32(idx_c[c].0, sc32);
            let s23 = _mm512_permutexvar_epi32(idx_c[c].1, sc32);
            for r in 0..MR {
                let p = a[r].get_unchecked(bi).qs.as_ptr() as *const u8;
                let t01 = _mm512_dpbusd_epi32(_mm512_setzero_si512(), v01, ld512(p.add(128 * c)));
                let t23 = _mm512_dpbusd_epi32(_mm512_setzero_si512(), v23, ld512(p.add(128 * c + 64)));
                acc[r] = _mm512_dpwssd_epi32(_mm512_dpwssd_epi32(acc[r], t01, s01), t23, s23);
            }
        }
        let sc16 = _mm256_cvtepi8_epi16(_mm_loadu_si128(wb.scales.as_ptr() as *const __m128i));
        for r in 0..MR {
            let ab = a[r].get_unchecked(bi);
            let bs = _mm256_madd_epi16(sc16, ld(ab.bsums.as_ptr() as *const u8));
            fs[r] = fma_cvt(fs[r], _mm256_sub_epi32(fold512(acc[r]), _mm256_slli_epi32(bs, 5)), d * ab.d);
        }
    }
    let _ = m3;
    for r in 0..MR {
        res[r] = hsum_ps(fs[r]);
    }
    res
}

/// Bytes of one repacked 16-column Q4_K panel per 256-wide block: qs, scales, paired mins, d, dmin.
pub const PANEL_BLOCK: usize = 2368;
const P_SC: usize = 2048;
const P_MN: usize = 2176;
const P_D: usize = 2304;
const P_DM: usize = 2336;

/// Dot products of one 16-column repacked Q4_K panel (`nb` blocks) with MR activation rows. Weights are laid out
/// so that one `vpdpbusd` covers 16 columns x 4 k-values and the 8 dot steps of a 32-value sub-block accumulate
/// into the same register; the sub-block scale is applied once per sub-block instead of once per dot step.
/// `A` independent accumulators per row hide dpbusd latency when MR is small.
#[target_feature(enable = "avx2,f16c,fma,avx512f,avx512bw,avx512vnni")]
pub unsafe fn q4k_panel<const MR: usize, const A: usize>(w: &[u8], a: &[&[Q8K]; MR]) -> [[f32; 16]; MR] {
    let nb = w.len() / PANEL_BLOCK;
    let m4 = _mm512_set1_epi8(0x0F);
    let mut fa = [_mm512_setzero_ps(); MR];
    for bi in 0..nb {
        let base = w.as_ptr().add(bi * PANEL_BLOCK);
        let dv = _mm512_cvtph_ps(_mm256_loadu_si256(base.add(P_D) as *const __m256i));
        let dmv = _mm512_cvtph_ps(_mm256_loadu_si256(base.add(P_DM) as *const __m256i));
        let mut isum = [_mm512_setzero_si512(); MR];
        for sb in 0..8 {
            let mut acc = [[_mm512_setzero_si512(); A]; MR];
            for g in 0..8 {
                let q = ld512(base.add((sb / 2) * 512 + g * 64));
                let wv =
                    if sb % 2 == 1 { _mm512_and_si512(_mm512_srli_epi16(q, 4), m4) } else { _mm512_and_si512(q, m4) };
                for r in 0..MR {
                    let p = a[r].get_unchecked(bi).qs.as_ptr().add(32 * sb + 4 * g) as *const i32;
                    let bc = _mm512_set1_epi32(p.read_unaligned());
                    acc[r][g % A] = _mm512_dpbusd_epi32(acc[r][g % A], wv, bc);
                }
            }
            let scv = _mm512_cvtepu8_epi32(_mm_loadu_si128(base.add(P_SC + 16 * sb) as *const __m128i));
            for r in 0..MR {
                let mut t = acc[r][0];
                for u in 1..A {
                    t = _mm512_add_epi32(t, acc[r][u]);
                }
                isum[r] = _mm512_add_epi32(isum[r], _mm512_mullo_epi32(t, scv));
            }
        }
        let mut ms = [_mm512_setzero_si512(); MR];
        for p in 0..4 {
            let mv = _mm512_cvtepu8_epi16(ld(base.add(P_MN + 32 * p)));
            for r in 0..MR {
                let b = &a[r].get_unchecked(bi).bsums;
                let lo = (b[4 * p] + b[4 * p + 1]) as u16 as u32;
                let hi = (b[4 * p + 2] + b[4 * p + 3]) as u16 as u32;
                ms[r] = _mm512_dpwssd_epi32(ms[r], mv, _mm512_set1_epi32((lo | hi << 16) as i32));
            }
        }
        for r in 0..MR {
            let ad = _mm512_set1_ps(a[r].get_unchecked(bi).d);
            fa[r] = _mm512_fmadd_ps(_mm512_cvtepi32_ps(isum[r]), _mm512_mul_ps(dv, ad), fa[r]);
            fa[r] = _mm512_fnmadd_ps(_mm512_cvtepi32_ps(ms[r]), _mm512_mul_ps(dmv, ad), fa[r]);
        }
    }
    let mut out = [[0f32; 16]; MR];
    for r in 0..MR {
        _mm512_storeu_ps(out[r].as_mut_ptr(), fa[r]);
    }
    out
}

/// Single-row variant of `q4k_panel` (decode): each weight vector is loaded once and feeds both nibble halves,
/// since with one activation row the weight unpacking, not the dot products, dominates.
#[target_feature(enable = "avx2,f16c,fma,avx512f,avx512bw,avx512vnni")]
pub unsafe fn q4k_panel_row(w: &[u8], a: &[&[Q8K]; 1]) -> [[f32; 16]; 1] {
    let nb = w.len() / PANEL_BLOCK;
    let m4 = _mm512_set1_epi8(0x0F);
    let mut fa = _mm512_setzero_ps();
    for bi in 0..nb {
        let base = w.as_ptr().add(bi * PANEL_BLOCK);
        let ab = a[0].get_unchecked(bi);
        let dv = _mm512_cvtph_ps(_mm256_loadu_si256(base.add(P_D) as *const __m256i));
        let dmv = _mm512_cvtph_ps(_mm256_loadu_si256(base.add(P_DM) as *const __m256i));
        let mut isum = _mm512_setzero_si512();
        for c in 0..4 {
            let (mut lo, mut hi) = ([_mm512_setzero_si512(); 4], [_mm512_setzero_si512(); 4]);
            for g in 0..8 {
                let q = ld512(base.add(c * 512 + g * 64));
                let p = ab.qs.as_ptr().add(64 * c + 4 * g) as *const i32;
                lo[g % 4] =
                    _mm512_dpbusd_epi32(lo[g % 4], _mm512_and_si512(q, m4), _mm512_set1_epi32(p.read_unaligned()));
                let ph = ab.qs.as_ptr().add(64 * c + 32 + 4 * g) as *const i32;
                hi[g % 4] = _mm512_dpbusd_epi32(
                    hi[g % 4],
                    _mm512_and_si512(_mm512_srli_epi16(q, 4), m4),
                    _mm512_set1_epi32(ph.read_unaligned()),
                );
            }
            let s = |x: [__m512i; 4]| _mm512_add_epi32(_mm512_add_epi32(x[0], x[1]), _mm512_add_epi32(x[2], x[3]));
            let sl = _mm512_cvtepu8_epi32(_mm_loadu_si128(base.add(P_SC + 16 * (2 * c)) as *const __m128i));
            let sh = _mm512_cvtepu8_epi32(_mm_loadu_si128(base.add(P_SC + 16 * (2 * c + 1)) as *const __m128i));
            isum =
                _mm512_add_epi32(isum, _mm512_add_epi32(_mm512_mullo_epi32(s(lo), sl), _mm512_mullo_epi32(s(hi), sh)));
        }
        let mut ms = _mm512_setzero_si512();
        for p in 0..4 {
            let b = &ab.bsums;
            let lo = (b[4 * p] + b[4 * p + 1]) as u16 as u32;
            let hi = (b[4 * p + 2] + b[4 * p + 3]) as u16 as u32;
            ms = _mm512_dpwssd_epi32(
                ms,
                _mm512_cvtepu8_epi16(ld(base.add(P_MN + 32 * p))),
                _mm512_set1_epi32((lo | hi << 16) as i32),
            );
        }
        let ad = _mm512_set1_ps(ab.d);
        fa = _mm512_fmadd_ps(_mm512_cvtepi32_ps(isum), _mm512_mul_ps(dv, ad), fa);
        fa = _mm512_fnmadd_ps(_mm512_cvtepi32_ps(ms), _mm512_mul_ps(dmv, ad), fa);
    }
    let mut out = [[0f32; 16]; 1];
    _mm512_storeu_ps(out[0].as_mut_ptr(), fa);
    out
}

/// Bytes of one repacked 16-column Q6_K panel per 256-wide block: ql, qh, paired scales, d.
pub const PANEL6_BLOCK: usize = 3360;
const P6_QH: usize = 2048;
const P6_SC: usize = 3072;
const P6_D: usize = 3328;

/// Q6_K counterpart of `q4k_panel`: ql/qh stay packed (4-byte groups of 16 columns) and are expanded per use; the
/// sixteen 16-value sub-block scales are applied once per sub-block, and the -32 offset is folded in via
/// sum(scale * bsum).
#[target_feature(enable = "avx2,f16c,fma,avx512f,avx512bw,avx512vnni")]
pub unsafe fn q6k_panel<const MR: usize, const A: usize>(w: &[u8], a: &[&[Q8K]; MR]) -> [[f32; 16]; MR] {
    let nb = w.len() / PANEL6_BLOCK;
    let m4 = _mm512_set1_epi8(0x0F);
    let m30 = _mm512_set1_epi8(0x30);
    let mut fa = [_mm512_setzero_ps(); MR];
    for bi in 0..nb {
        let base = w.as_ptr().add(bi * PANEL6_BLOCK);
        let dv = _mm512_cvtph_ps(_mm256_loadu_si256(base.add(P6_D) as *const __m256i));
        let mut isum = [_mm512_setzero_si512(); MR];
        let mut ms = [_mm512_setzero_si512(); MR];
        for p in 0..8 {
            // scales of sub-blocks 2p (low half) and 2p+1 (high half) of each column, as i16 pairs per 32-bit lane
            let pairs = _mm512_cvtepi8_epi16(ld(base.add(P6_SC + 32 * p)));
            let s_even = _mm512_srai_epi32(_mm512_slli_epi32(pairs, 16), 16);
            let s_odd = _mm512_srai_epi32(pairs, 16);
            for r in 0..MR {
                let bp = (a[r].get_unchecked(bi).bsums.as_ptr().add(2 * p) as *const i32).read_unaligned();
                ms[r] = _mm512_dpwssd_epi32(ms[r], pairs, _mm512_set1_epi32(bp));
            }
            let (c, kk) = (p / 4, p % 4);
            // sub-block 2p covers values 128c + 32kk + [0,16), 2p+1 the next 16
            for (h, sv) in [(0usize, s_even), (1usize, s_odd)] {
                let mut acc = [[_mm512_setzero_si512(); A]; MR];
                for g in 0..4 {
                    let gg = 4 * h + g;
                    let l = ld512(base.add((16 * c + 8 * (kk & 1) + gg) * 64));
                    let hq = ld512(base.add(P6_QH + (8 * c + gg) * 64));
                    let lo =
                        if kk >= 2 { _mm512_and_si512(_mm512_srli_epi16(l, 4), m4) } else { _mm512_and_si512(l, m4) };
                    let hb = match kk {
                        0 => _mm512_and_si512(_mm512_slli_epi16(hq, 4), m30),
                        1 => _mm512_and_si512(_mm512_slli_epi16(hq, 2), m30),
                        2 => _mm512_and_si512(hq, m30),
                        _ => _mm512_and_si512(_mm512_srli_epi16(hq, 2), m30),
                    };
                    let wv = _mm512_or_si512(lo, hb);
                    for r in 0..MR {
                        let pa =
                            a[r].get_unchecked(bi).qs.as_ptr().add(128 * c + 32 * kk + 16 * h + 4 * g) as *const i32;
                        acc[r][g % A] = _mm512_dpbusd_epi32(acc[r][g % A], wv, _mm512_set1_epi32(pa.read_unaligned()));
                    }
                }
                for r in 0..MR {
                    let mut t = acc[r][0];
                    for u in 1..A {
                        t = _mm512_add_epi32(t, acc[r][u]);
                    }
                    isum[r] = _mm512_add_epi32(isum[r], _mm512_mullo_epi32(t, sv));
                }
            }
        }
        for r in 0..MR {
            let ad = _mm512_set1_ps(a[r].get_unchecked(bi).d);
            let v = _mm512_sub_epi32(isum[r], _mm512_slli_epi32(ms[r], 5));
            fa[r] = _mm512_fmadd_ps(_mm512_cvtepi32_ps(v), _mm512_mul_ps(dv, ad), fa[r]);
        }
    }
    let mut out = [[0f32; 16]; MR];
    for r in 0..MR {
        _mm512_storeu_ps(out[r].as_mut_ptr(), fa[r]);
    }
    out
}
