//! The one weight layout and kernel family for Q4_K and Q6_K: weights are repacked at load into panels of 16
//! columns so a single dot-product instruction covers several columns x 4 k-values at once, the eight (Q4_K) or
//! sixteen (Q6_K) sub-block dot steps accumulate in one register, and the sub-block scale is applied once per
//! sub-block instead of once per step. Each ISA only supplies the small set of vector operations in `Isa`
//! (AVX512-VNNI, AVX-VNNI, AVX2, NEON dotprod); the kernels themselves are generic and shared.
//!
//! Panel layout (per 16 columns and per 256-wide block, little endian; "vector" = 4 bytes of each of 16 columns):
//!  Q4_K, 2368 B: qs 4 chunks x 8 groups x 64 B (col*4 + j holds qs[32c + 4g + j]), scales 8 x 16 B (sub-block
//!                major), mins as i16 pairs (min[2p], min[2p+1]) per column, d and dmin as f16 per column.
//!  Q6_K, 3360 B: ql 32 vectors, qh 16 vectors (ggml order, 4 bytes per column), scales as i8 pairs
//!                (scale[2p], scale[2p+1]) per column, d as f16 per column.
#![allow(clippy::needless_range_loop)]
use crate::qgemm::{q4k_scales, Q4K, Q6K, Q8K};
use anyhow::{bail, Result};
use std::sync::OnceLock;

pub const Q4_BLK: usize = 2368;
pub const Q6_BLK: usize = 3360;
const P4_SC: usize = 2048;
const P4_MN: usize = 2176;
const P4_D: usize = 2304;
const P4_DM: usize = 2336;
const P6_QH: usize = 2048;
const P6_SC: usize = 3072;
const P6_D: usize = 3328;

/// Vector operations a kernel needs. `B` holds `4 * W` weight bytes, `I` holds `W` i32 lanes, `F` holds `W` f32.
/// All functions are `#[inline(always)]` so they compile with the target features of the kernel entry point.
pub trait Isa {
    type B: Copy;
    type I: Copy;
    type F: Copy;
    /// i32 lanes per vector (= columns per vector)
    const W: usize;
    unsafe fn ldb(p: *const u8) -> Self::B;
    unsafe fn and_b(a: Self::B, mask: u8) -> Self::B;
    unsafe fn or_b(a: Self::B, b: Self::B) -> Self::B;
    unsafe fn stb(p: *mut u8, a: Self::B);
    /// per-byte shifts; the caller masks afterwards, so bits crossing byte boundaries do not matter
    unsafe fn shl4(a: Self::B) -> Self::B;
    unsafe fn shl2(a: Self::B) -> Self::B;
    unsafe fn shr4(a: Self::B) -> Self::B;
    unsafe fn shr2(a: Self::B) -> Self::B;
    unsafe fn zi() -> Self::I;
    /// acc[l] += sum over the 4 bytes of lane l of w (u8) * a (i8), where `a` points at 4 activation bytes shared by all lanes
    unsafe fn dot(acc: Self::I, w: Self::B, a: *const u8) -> Self::I;
    unsafe fn add(a: Self::I, b: Self::I) -> Self::I;
    unsafe fn sub(a: Self::I, b: Self::I) -> Self::I;
    unsafe fn mul(a: Self::I, b: Self::I) -> Self::I;
    unsafe fn shl5(a: Self::I) -> Self::I;
    /// `W` i8 values widened to i32
    unsafe fn ld_i8x(p: *const u8) -> Self::I;
    /// `2 * W` i8 values widened to i16, i.e. W lanes each holding a (low, high) pair of i16
    unsafe fn ld_pairs(p: *const u8) -> Self::I;
    /// sign-extended low / high i16 of every lane
    unsafe fn lo16(x: Self::I) -> Self::I;
    unsafe fn hi16(x: Self::I) -> Self::I;
    /// acc[l] += lo16(pairs[l]) * (bp as i16) + hi16(pairs[l]) * (bp >> 16)
    unsafe fn dot_pairs(acc: Self::I, pairs: Self::I, bp: i32) -> Self::I;
    /// `W` f16 values to f32
    unsafe fn ld_f16(p: *const u8) -> Self::F;
    unsafe fn zf() -> Self::F;
    unsafe fn cvt(i: Self::I) -> Self::F;
    unsafe fn fmul(a: Self::F, b: Self::F) -> Self::F;
    /// a * b + c
    unsafe fn fmadd(a: Self::F, b: Self::F, c: Self::F) -> Self::F;
    /// c - a * b
    unsafe fn fnmadd(a: Self::F, b: Self::F, c: Self::F) -> Self::F;
    unsafe fn fset(x: f32) -> Self::F;
    unsafe fn store(v: Self::F, p: *mut f32);
    /// hint that the cache line at `p` is needed soon
    unsafe fn prefetch(p: *const u8);
}

/// Prefetch distance in blocks: a panel is streamed once per matmul, so decode is bound by how well the next blocks are in flight.
const PF_BLOCKS: usize = 2;

#[inline(always)]
fn pair_at(bsums: &[i16; 16], p: usize) -> i32 {
    // bsums[2p] and bsums[2p+1] as the low / high i16 of one i32
    (bsums[2 * p] as u16 as u32 | (bsums[2 * p + 1] as u16 as u32) << 16) as i32
}

/// Pair of 32-value sub-block sums (sub-blocks 2p and 2p+1) as the low / high i16 of one i32.
#[inline(always)]
fn pair32_at(bsums: &[i16; 16], p: usize) -> i32 {
    ((bsums[4 * p] + bsums[4 * p + 1]) as u16 as u32 | ((bsums[4 * p + 2] + bsums[4 * p + 3]) as u16 as u32) << 16)
        as i32
}

/// One 32-value sub-block of the Q4_K dot.
#[inline(always)]
unsafe fn q4_sb<I: Isa, const MR: usize, const A: usize, const NV: usize>(
    sb: usize,
    base: *const u8,
    a: &[&[Q8K]; MR],
    bi: usize,
    v0: usize,
    isum: &mut [[I::I; NV]; MR],
) {
    let mut acc = [[[I::zi(); A]; NV]; MR];
    for g in 0..8 {
        for v in 0..NV {
            let q = I::ldb(base.add((sb / 2) * 512 + g * 64 + (v0 + v) * I::W * 4));
            let wv = if sb % 2 == 1 { I::and_b(I::shr4(q), 0x0F) } else { I::and_b(q, 0x0F) };
            for r in 0..MR {
                let pa = a[r].get_unchecked(bi).qs.as_ptr().add(32 * sb + 4 * g) as *const u8;
                acc[r][v][g % A] = I::dot(acc[r][v][g % A], wv, pa);
            }
        }
    }
    for v in 0..NV {
        let scv = I::ld_i8x(base.add(P4_SC + 16 * sb + (v0 + v) * I::W));
        for r in 0..MR {
            let mut t = acc[r][v][0];
            for u in 1..A {
                t = I::add(t, acc[r][v][u]);
            }
            isum[r][v] = I::add(isum[r][v], I::mul(t, scv));
        }
    }
}

/// Q4_K panel dot: `MR` activation rows x `NV` vectors of columns starting at vector `v0` of the panel `w`.
/// `A` independent accumulators per row hide dot-product latency when MR is small.
#[inline(always)]
pub unsafe fn q4k_panel<I: Isa, const MR: usize, const A: usize, const NV: usize>(
    w: &[u8],
    a: &[&[Q8K]; MR],
    out: &mut [[f32; 16]; MR],
    v0: usize,
) {
    let nb = w.len() / Q4_BLK;
    let mut fa = [[I::zf(); NV]; MR];
    for bi in 0..nb {
        let base = w.as_ptr().add(bi * Q4_BLK);
        for off in (0..Q4_BLK).step_by(64) {
            I::prefetch(base.wrapping_add(PF_BLOCKS * Q4_BLK + off));
        }
        let mut dv = [I::zf(); NV];
        let mut dmv = [I::zf(); NV];
        for v in 0..NV {
            let o = (v0 + v) * I::W;
            dv[v] = I::ld_f16(base.add(P4_D + 2 * o));
            dmv[v] = I::ld_f16(base.add(P4_DM + 2 * o));
        }
        let mut isum = [[I::zi(); NV]; MR];
        for sb in 0..8 {
            q4_sb::<I, MR, A, NV>(sb, base, a, bi, v0, &mut isum);
        }
        let mut ms = [[I::zi(); NV]; MR];
        for p in 0..4 {
            for v in 0..NV {
                let mv = I::ld_pairs(base.add(P4_MN + 32 * p + (v0 + v) * I::W * 2));
                for r in 0..MR {
                    ms[r][v] = I::dot_pairs(ms[r][v], mv, pair32_at(&a[r].get_unchecked(bi).bsums, p));
                }
            }
        }
        for r in 0..MR {
            let ad = I::fset(a[r].get_unchecked(bi).d);
            for v in 0..NV {
                fa[r][v] = I::fmadd(I::cvt(isum[r][v]), I::fmul(dv[v], ad), fa[r][v]);
                fa[r][v] = I::fnmadd(I::cvt(ms[r][v]), I::fmul(dmv[v], ad), fa[r][v]);
            }
        }
    }
    for r in 0..MR {
        for v in 0..NV {
            I::store(fa[r][v], out[r].as_mut_ptr().add((v0 + v) * I::W));
        }
    }
}

/// The 4-byte-per-column 6-bit weight values of vector group (KK, ql vector `l`, qh vector `hq`).
#[inline(always)]
unsafe fn q6_w<I: Isa, const KK: usize>(l: I::B, hq: I::B) -> I::B {
    let lo = if KK >= 2 { I::and_b(I::shr4(l), 0x0F) } else { I::and_b(l, 0x0F) };
    let hb = match KK {
        0 => I::and_b(I::shl4(hq), 0x30),
        1 => I::and_b(I::shl2(hq), 0x30),
        2 => I::and_b(hq, 0x30),
        _ => I::and_b(I::shr2(hq), 0x30),
    };
    I::or_b(lo, hb)
}

/// Expand one Q6_K panel (ql/qh packed) to one byte per 6-bit value, in the order `q6_step` consumes them:
/// 4096 bytes per block, vector group ((p * 2 + h) * 4 + g) at offset 64 * index.
#[inline(always)]
pub unsafe fn q6_unpack<I: Isa>(w: &[u8], dst: &mut [u8]) {
    let nb = w.len() / Q6_BLK;
    assert!(dst.len() >= nb * 4096);
    macro_rules! one {
        ($bi:ident, $c:literal $kk:literal) => {
            for h in 0..2 {
                for g in 0..4 {
                    let gg = 4 * h + g;
                    for v in 0..16 / I::W {
                        let off = v * I::W * 4;
                        let l = I::ldb(w.as_ptr().add($bi * Q6_BLK + (16 * $c + 8 * ($kk & 1) + gg) * 64 + off));
                        let hq = I::ldb(w.as_ptr().add($bi * Q6_BLK + P6_QH + (8 * $c + gg) * 64 + off));
                        let idx = ((4 * $c + $kk) * 2 + h) * 4 + g;
                        I::stb(dst.as_mut_ptr().add($bi * 4096 + idx * 64 + off), q6_w::<I, $kk>(l, hq));
                    }
                }
            }
        };
    }
    for bi in 0..nb {
        one!(bi, 0 0);
        one!(bi, 0 1);
        one!(bi, 0 2);
        one!(bi, 0 3);
        one!(bi, 1 0);
        one!(bi, 1 1);
        one!(bi, 1 2);
        one!(bi, 1 3);
    }
}

/// Sub-blocks 2p and 2p+1 (p = 4C + KK) of the Q6_K dot: values 128C + 32KK + [0, 32).
#[inline(always)]
unsafe fn q6_step<
    I: Isa,
    const MR: usize,
    const A: usize,
    const NV: usize,
    const C: usize,
    const KK: usize,
    const U: bool,
>(
    base: *const u8,
    uw: *const u8,
    a: &[&[Q8K]; MR],
    bi: usize,
    v0: usize,
    isum: &mut [[I::I; NV]; MR],
    ms: &mut [[I::I; NV]; MR],
) {
    let p = 4 * C + KK;
    for v in 0..NV {
        let pairs = I::ld_pairs(base.add(P6_SC + 32 * p + (v0 + v) * I::W * 2));
        for r in 0..MR {
            ms[r][v] = I::dot_pairs(ms[r][v], pairs, pair_at(&a[r].get_unchecked(bi).bsums, p));
        }
        let sv = [I::lo16(pairs), I::hi16(pairs)];
        for h in 0..2 {
            let mut acc = [[I::zi(); A]; MR];
            for g in 0..4 {
                let gg = 4 * h + g;
                let off = (v0 + v) * I::W * 4;
                let wv = if U {
                    I::ldb(uw.add((((4 * C + KK) * 2 + h) * 4 + g) * 64 + off))
                } else {
                    let l = I::ldb(base.add((16 * C + 8 * (KK & 1) + gg) * 64 + off));
                    let hq = I::ldb(base.add(P6_QH + (8 * C + gg) * 64 + off));
                    q6_w::<I, KK>(l, hq)
                };
                for r in 0..MR {
                    let pa = a[r].get_unchecked(bi).qs.as_ptr().add(128 * C + 32 * KK + 16 * h + 4 * g) as *const u8;
                    acc[r][g % A] = I::dot(acc[r][g % A], wv, pa);
                }
            }
            for r in 0..MR {
                let mut t = acc[r][0];
                for u in 1..A {
                    t = I::add(t, acc[r][u]);
                }
                isum[r][v] = I::add(isum[r][v], I::mul(t, sv[h]));
            }
        }
    }
}

/// Q6_K panel dot, same shape as `q4k_panel`. ql/qh stay packed and are expanded per use; the -32 offset of the
/// 6-bit values is folded in as -32 * sum(scale * bsum).
#[inline(always)]
pub unsafe fn q6k_panel<I: Isa, const MR: usize, const A: usize, const NV: usize, const U: bool>(
    w: &[u8],
    u: &[u8],
    a: &[&[Q8K]; MR],
    out: &mut [[f32; 16]; MR],
    v0: usize,
) {
    let nb = w.len() / Q6_BLK;
    let mut fa = [[I::zf(); NV]; MR];
    for bi in 0..nb {
        let base = w.as_ptr().add(bi * Q6_BLK);
        let uwb = if U { u.as_ptr().add(bi * 4096) } else { std::ptr::null() };
        for off in (0..Q6_BLK).step_by(64) {
            I::prefetch(base.wrapping_add(PF_BLOCKS * Q6_BLK + off));
        }
        let mut dv = [I::zf(); NV];
        for v in 0..NV {
            dv[v] = I::ld_f16(base.add(P6_D + 2 * (v0 + v) * I::W));
        }
        let mut isum = [[I::zi(); NV]; MR];
        let mut ms = [[I::zi(); NV]; MR];
        macro_rules! step {
            ($($c:literal $kk:literal)*) => { $( q6_step::<I, MR, A, NV, $c, $kk, U>(base, uwb, a, bi, v0, &mut isum, &mut ms); )* };
        }
        step!(0 0 0 1 0 2 0 3 1 0 1 1 1 2 1 3);
        for r in 0..MR {
            let ad = I::fset(a[r].get_unchecked(bi).d);
            for v in 0..NV {
                let t = I::sub(isum[r][v], I::shl5(ms[r][v]));
                fa[r][v] = I::fmadd(I::cvt(t), I::fmul(dv[v], ad), fa[r][v]);
            }
        }
    }
    for r in 0..MR {
        for v in 0..NV {
            I::store(fa[r][v], out[r].as_mut_ptr().add((v0 + v) * I::W));
        }
    }
}

/// Entry point of a panel kernel: `w` is the `nb` blocks of one 16-column panel, `a` the activation rows (their
/// count is the kernel's `mr`), `out[r]` receives the 16 dot products of row r.
pub type PanelFn = unsafe fn(&[u8], &[&[Q8K]], &mut [[f32; 16]]);
/// Q6_K multi-row kernel over a panel already expanded by `Kernels::q6_unpack`: (panel, unpacked, rows, out).
pub type Q6MainFn = unsafe fn(&[u8], &[u8], &[&[Q8K]], &mut [[f32; 16]]);
pub type Q6UnpackFn = unsafe fn(&[u8], &mut [u8]);

pub struct Kernels {
    pub name: &'static str,
    /// activation rows handled per call by the `*_main` kernels
    pub mr: usize,
    pub q4_main: PanelFn,
    pub q4_one: PanelFn,
    pub q6_main: Q6MainFn,
    pub q6_unpack: Q6UnpackFn,
    pub q6_one: PanelFn,
}

/// Define a kernel entry point with the ISA's target features enabled. The entry takes `$mr` rows and runs the
/// kernel `$mr / $km` times with `$km` rows each (smaller register footprint, weights unpacked once per call).
macro_rules! entry_q6 {
    ($main:ident, $one:ident, $unpack:ident, $feat:literal, $isa:ty, $mr:literal, $km:literal) => {
        #[target_feature(enable = $feat)]
        unsafe fn $main(w: &[u8], u: &[u8], a: &[&[Q8K]], out: &mut [[f32; 16]]) {
            assert!(a.len() == $mr && out.len() == $mr);
            for (a, out) in a.chunks_exact($km).zip(out.chunks_exact_mut($km)) {
                let a: &[&[Q8K]; $km] = a.try_into().unwrap();
                let out: &mut [[f32; 16]; $km] = out.try_into().unwrap();
                for v0 in 0..16 / <$isa as Isa>::W {
                    q6k_panel::<$isa, $km, 1, 1, true>(w, u, a, out, v0);
                }
            }
        }
        #[target_feature(enable = $feat)]
        unsafe fn $one(w: &[u8], a: &[&[Q8K]], out: &mut [[f32; 16]]) {
            let a: &[&[Q8K]; 1] = a.try_into().unwrap();
            let out: &mut [[f32; 16]; 1] = out.try_into().unwrap();
            for v0 in 0..16 / <$isa as Isa>::W {
                q6k_panel::<$isa, 1, 4, 1, false>(w, &[], a, out, v0);
            }
        }
        #[target_feature(enable = $feat)]
        unsafe fn $unpack(w: &[u8], dst: &mut [u8]) {
            q6_unpack::<$isa>(w, dst)
        }
    };
}

macro_rules! entry {
    ($name:ident, $feat:literal, $kern:ident, $isa:ty, $mr:literal, $acc:literal, $nv:literal) => {
        entry!($name, $feat, $kern, $isa, $mr, $mr, $acc, $nv);
    };
    ($name:ident, $feat:literal, $kern:ident, $isa:ty, $mr:literal, $km:literal, $acc:literal, $nv:literal) => {
        #[target_feature(enable = $feat)]
        unsafe fn $name(w: &[u8], a: &[&[Q8K]], out: &mut [[f32; 16]]) {
            assert!(a.len() == $mr && out.len() == $mr);
            for (a, out) in a.chunks_exact($km).zip(out.chunks_exact_mut($km)) {
                let a: &[&[Q8K]; $km] = a.try_into().unwrap();
                let out: &mut [[f32; 16]; $km] = out.try_into().unwrap();
                for v0 in (0..16 / <$isa as Isa>::W).step_by($nv) {
                    $kern::<$isa, $km, $acc, $nv>(w, a, out, v0);
                }
            }
        }
    };
}

#[cfg(target_arch = "x86_64")]
mod x86_entries {
    use super::*;
    use crate::isa_x86::{Avx512, X256};
    const F512: &str = "avx2,fma,f16c,avx512f,avx512bw,avx512vnni";
    entry!(q4_512_8, "avx2,fma,f16c,avx512f,avx512bw,avx512vnni", q4k_panel, Avx512, 8, 1, 1);
    entry!(q4_512_1, "avx2,fma,f16c,avx512f,avx512bw,avx512vnni", q4k_panel, Avx512, 1, 4, 1);
    entry_q6!(q6_512_8, q6_512_1, q6_512_u, "avx2,fma,f16c,avx512f,avx512bw,avx512vnni", Avx512, 8, 4);
    entry!(q4_vnni_4, "avx2,fma,f16c,avxvnni", q4k_panel, X256<true>, 4, 1, 1);
    entry!(q4_vnni_1, "avx2,fma,f16c,avxvnni", q4k_panel, X256<true>, 1, 4, 1);
    entry_q6!(q6_vnni_4, q6_vnni_1, q6_vnni_u, "avx2,fma,f16c,avxvnni", X256<true>, 4, 4);
    entry!(q4_avx2_4, "avx2,fma,f16c", q4k_panel, X256<false>, 4, 1, 1);
    entry!(q4_avx2_1, "avx2,fma,f16c", q4k_panel, X256<false>, 1, 4, 1);
    entry_q6!(q6_avx2_4, q6_avx2_1, q6_avx2_u, "avx2,fma,f16c", X256<false>, 4, 4);

    pub fn all() -> Vec<Kernels> {
        let _ = F512;
        let mut v = Vec::new();
        if is_x86_feature_detected!("avx512vnni")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
        {
            v.push(Kernels {
                name: "avx512-vnni",
                mr: 8,
                q4_main: q4_512_8,
                q4_one: q4_512_1,
                q6_main: q6_512_8,
                q6_unpack: q6_512_u,
                q6_one: q6_512_1,
            });
        }
        if is_x86_feature_detected!("avxvnni")
            && is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
        {
            v.push(Kernels {
                name: "avx-vnni",
                mr: 4,
                q4_main: q4_vnni_4,
                q4_one: q4_vnni_1,
                q6_main: q6_vnni_4,
                q6_unpack: q6_vnni_u,
                q6_one: q6_vnni_1,
            });
        }
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c") {
            v.push(Kernels {
                name: "avx2",
                mr: 4,
                q4_main: q4_avx2_4,
                q4_one: q4_avx2_1,
                q6_main: q6_avx2_4,
                q6_unpack: q6_avx2_u,
                q6_one: q6_avx2_1,
            });
        }
        v
    }
}

#[cfg(target_arch = "aarch64")]
mod arm_entries {
    use super::*;
    use crate::isa_arm::Neon;
    entry!(q4_neon_4, "dotprod", q4k_panel, Neon, 4, 1, 2);
    entry!(q4_neon_1, "dotprod", q4k_panel, Neon, 1, 4, 2);
    entry_q6!(q6_neon_4, q6_neon_1, q6_neon_u, "dotprod", Neon, 4, 4);

    pub fn all() -> Vec<Kernels> {
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            vec![Kernels {
                name: "neon-dotprod",
                mr: 4,
                q4_main: q4_neon_4,
                q4_one: q4_neon_1,
                q6_main: q6_neon_4,
                q6_unpack: q6_neon_u,
                q6_one: q6_neon_1,
            }]
        } else {
            Vec::new()
        }
    }
}

/// Every kernel set this CPU can run, best first.
pub fn available() -> Vec<Kernels> {
    #[cfg(target_arch = "x86_64")]
    return x86_entries::all();
    #[cfg(target_arch = "aarch64")]
    return arm_entries::all();
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    Vec::new()
}

/// The kernel set used by the process: the best available, or the one named by `SALTY_ISA` (for tests and
/// measurements; an unavailable name is an error).
pub fn kernels() -> Result<&'static Kernels> {
    static K: OnceLock<Result<Kernels, String>> = OnceLock::new();
    K.get_or_init(|| {
        let mut all = available();
        if all.is_empty() {
            return Err(
                "this CPU lacks AVX2 (x86_64) or the dot-product extension (aarch64); basalt-salty cannot run here"
                    .into(),
            );
        }
        match std::env::var("SALTY_ISA") {
            Ok(want) => match all.iter().position(|k| k.name == want) {
                Some(i) => Ok(all.swap_remove(i)),
                None => Err(format!(
                    "SALTY_ISA={want} is not available here (have: {})",
                    all.iter().map(|k| k.name).collect::<Vec<_>>().join(", ")
                )),
            },
            Err(_) => Ok(all.remove(0)),
        }
    })
    .as_ref()
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// Repack Q4_K rows [n, nb blocks] into 16-column panels.
pub fn pack_q4k(w: &[Q4K], n: usize, nb: usize) -> Vec<u8> {
    let mut out = vec![0u8; n / 16 * nb * Q4_BLK];
    for gi in 0..n / 16 {
        for bi in 0..nb {
            let dst = &mut out[(gi * nb + bi) * Q4_BLK..(gi * nb + bi + 1) * Q4_BLK];
            for col in 0..16 {
                let b = &w[(gi * 16 + col) * nb + bi];
                for c in 0..4 {
                    for g in 0..8 {
                        for j in 0..4 {
                            dst[c * 512 + g * 64 + col * 4 + j] = b.qs[32 * c + 4 * g + j];
                        }
                    }
                }
                let (sc, mn) = q4k_scales(&b.scales);
                let (sc, mn) = (sc.to_le_bytes(), mn.to_le_bytes());
                for sb in 0..8 {
                    dst[P4_SC + 16 * sb + col] = sc[sb];
                }
                for p in 0..4 {
                    dst[P4_MN + 32 * p + 2 * col] = mn[2 * p];
                    dst[P4_MN + 32 * p + 2 * col + 1] = mn[2 * p + 1];
                }
                dst[P4_D + 2 * col..][..2].copy_from_slice(&b.d.to_bits().to_le_bytes());
                dst[P4_DM + 2 * col..][..2].copy_from_slice(&b.dmin.to_bits().to_le_bytes());
            }
        }
    }
    out
}

/// Repack Q6_K rows [n, nb blocks] into 16-column panels.
pub fn pack_q6k(w: &[Q6K], n: usize, nb: usize) -> Vec<u8> {
    let mut out = vec![0u8; n / 16 * nb * Q6_BLK];
    for gi in 0..n / 16 {
        for bi in 0..nb {
            let dst = &mut out[(gi * nb + bi) * Q6_BLK..(gi * nb + bi + 1) * Q6_BLK];
            for col in 0..16 {
                let b = &w[(gi * 16 + col) * nb + bi];
                for v in 0..32 {
                    dst[v * 64 + col * 4..][..4].copy_from_slice(&b.ql[4 * v..4 * v + 4]);
                }
                for v in 0..16 {
                    dst[P6_QH + v * 64 + col * 4..][..4].copy_from_slice(&b.qh[4 * v..4 * v + 4]);
                }
                for s in 0..16 {
                    dst[P6_SC + 32 * (s / 2) + 2 * col + (s % 2)] = b.scales[s] as u8;
                }
                dst[P6_D + 2 * col..][..2].copy_from_slice(&b.d.to_bits().to_le_bytes());
            }
        }
    }
    out
}

pub fn check_shape(n: usize, k: usize) -> Result<()> {
    if !n.is_multiple_of(16) || !k.is_multiple_of(crate::qgemm::QK_K) {
        bail!("weight shape [{n}, {k}] is not supported: rows must be a multiple of 16 and columns of 256");
    }
    Ok(())
}
