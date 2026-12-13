//! Tiled int8 matmul on GGUF quantized weights: Q8_K activations times Q4_K / Q6_K weights (Q8_0 x Q8_0 for
//! Q8_0 files), one kernel family for any number of rows (1 = decode, many = prompt chunks).
//!
//! Layout and arithmetic follow ggml: the dot products are exact integer sums, combined with the f32 block
//! scales, so results track llama.cpp's CPU backend up to float summation order. Weights are streamed once per
//! call: columns are split across threads, and inside a column tile every activation row chunk reuses the
//! weight rows while they sit in cache. ISA is picked at runtime (AVX-VNNI / AVX2 on x86_64, dotprod on aarch64).
#![allow(clippy::needless_range_loop, clippy::chunks_exact_to_as_chunks)]
use crate::pool::par_rows;
use anyhow::{bail, Result};
use candle_core::quantized::{
    k_quants::{BlockQ8_0, GgmlType},
    GgmlDType,
};
use half::f16;
use std::sync::OnceLock;

pub const QK_K: usize = 256;

/// Integer-only f16 -> f32 for normal numbers and zero (block scales are never subnormal); used where there is
/// no hardware conversion enabled at compile time.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn f16_fast(x: f16) -> f32 {
    let b = x.to_bits() as u32;
    if b & 0x7fff == 0 {
        return f32::from_bits(b << 16);
    }
    f32::from_bits(((b & 0x8000) << 16) | (((b & 0x7fff) << 13) + 0x3800_0000))
}

/// Nanoseconds spent quantizing activations / in the tiled dot loops (read by `bench`).
pub static PROF_NS: [std::sync::atomic::AtomicU64; 2] =
    [std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0)];
fn add_ns(i: usize, t: std::time::Instant) {
    PROF_NS[i].fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
}

#[repr(C)]
pub struct Q4K {
    pub d: f16,
    pub dmin: f16,
    pub scales: [u8; 12],
    pub qs: [u8; 128],
}
#[repr(C)]
pub struct Q6K {
    pub ql: [u8; 128],
    pub qh: [u8; 64],
    pub scales: [i8; 16],
    pub d: f16,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Q8K {
    pub d: f32,
    pub qs: [i8; 256],
    pub bsums: [i16; 16],
}
const _: () = assert!(std::mem::size_of::<Q4K>() == 144);
const _: () = assert!(std::mem::size_of::<Q6K>() == 210);
const _: () = assert!(std::mem::size_of::<Q8K>() == 292);

impl Q8K {
    const ZERO: Q8K = Q8K { d: 0.0, qs: [0; 256], bsums: [0; 16] };
}

/// ggml `quantize_row_q8_K` (reference rounding).
pub fn quantize_q8k(x: &[f32], out: &mut [Q8K]) {
    for (b, xs) in out.iter_mut().zip(x.chunks_exact(QK_K)) {
        let amax = xs.iter().fold(0f32, |m, &v| m.max(v.abs()));
        if amax == 0.0 {
            *b = Q8K::ZERO;
            continue;
        }
        // signed value of the first element with the largest magnitude
        let max = xs.iter().copied().find(|v| v.abs() == amax).unwrap_or(amax);
        let iscale = -127.0 / max;
        for (q, &v) in b.qs.iter_mut().zip(xs) {
            // round-to-nearest-even via the float magic number (ggml `nearest_int`), vectorizes on baseline SSE2
            let f = iscale * v + 12582912.0;
            *q = (((f.to_bits() as i32) & 0x007f_ffff) - 0x0040_0000).min(127) as i8;
        }
        for (s, g) in b.bsums.iter_mut().zip(b.qs.chunks_exact(16)) {
            *s = g.iter().map(|&q| q as i16).sum();
        }
        b.d = 1.0 / iscale;
    }
}

/// 6-bit scales and mins of a Q4_K block (ggml `get_scale_min_k4`), eight bytes each packed little-endian into
/// a u64 (byte j = value j), decoded four at a time with u32 bit tricks.
#[inline(always)]
pub fn q4k_scales(s: &[u8; 12]) -> (u64, u64) {
    let a = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
    let b = u32::from_le_bytes([s[4], s[5], s[6], s[7]]);
    let c = u32::from_le_bytes([s[8], s[9], s[10], s[11]]);
    let sc_lo = a & 0x3f3f_3f3f;
    let mn_lo = b & 0x3f3f_3f3f;
    let sc_hi = (c & 0x0f0f_0f0f) | (((a >> 6) & 0x0303_0303) << 4);
    let mn_hi = ((c >> 4) & 0x0f0f_0f0f) | (((b >> 6) & 0x0303_0303) << 4);
    (sc_lo as u64 | (sc_hi as u64) << 32, mn_lo as u64 | (mn_hi as u64) << 32)
}

#[cfg(test)]
pub fn q4k_dot_ref(w: &[Q4K], a: &[Q8K]) -> f32 {
    let mut sum = 0f32;
    for (wb, ab) in w.iter().zip(a) {
        let (sc, mn) = q4k_scales(&wb.scales);
        let (sc, mn) = (sc.to_le_bytes(), mn.to_le_bytes());
        let (mut si, mut sm) = (0i32, 0i32);
        for j in 0..8 {
            let g = j / 2;
            let mut t = 0i32;
            for l in 0..32 {
                let byte = wb.qs[g * 32 + l];
                let q = if j % 2 == 0 { byte & 15 } else { byte >> 4 } as i32;
                t += q * ab.qs[j * 32 + l] as i32;
            }
            si += sc[j] as i32 * t;
            sm += mn[j] as i32 * (ab.bsums[2 * j] as i32 + ab.bsums[2 * j + 1] as i32);
        }
        sum += ab.d * (wb.d.to_f32() * si as f32 - wb.dmin.to_f32() * sm as f32);
    }
    sum
}

#[cfg(test)]
pub fn q6k_dot_ref(w: &[Q6K], a: &[Q8K]) -> f32 {
    let mut sum = 0f32;
    for (wb, ab) in w.iter().zip(a) {
        let mut total = 0i32;
        for c in 0..2 {
            for l in 0..32 {
                let (ql0, ql1, qh) = (wb.ql[64 * c + l], wb.ql[64 * c + 32 + l], wb.qh[32 * c + l]);
                let q = [
                    (ql0 & 15) | ((qh & 3) << 4),
                    (ql1 & 15) | (((qh >> 2) & 3) << 4),
                    (ql0 >> 4) | (((qh >> 4) & 3) << 4),
                    (ql1 >> 4) | (((qh >> 6) & 3) << 4),
                ];
                for (k, &qv) in q.iter().enumerate() {
                    let sc = wb.scales[8 * c + 2 * k + l / 16] as i32;
                    total += sc * (qv as i32 - 32) * ab.qs[128 * c + 32 * k + l] as i32;
                }
            }
        }
        sum += wb.d.to_f32() * ab.d * total as f32;
    }
    sum
}

pub type Dot4<W> = unsafe fn(&[W], &[&[Q8K]; MR_MAIN]) -> [f32; MR_MAIN];
/// Activation rows per weight row in the main kernels.
pub const MR_MAIN: usize = 8;
pub type Dot1<W> = unsafe fn(&[W], &[&[Q8K]; 1]) -> [f32; 1];

pub struct Kernels {
    pub name: &'static str,
    pub q4k4: Dot4<Q4K>,
    pub q4k1: Dot1<Q4K>,
    pub q6k4: Dot4<Q6K>,
    pub q6k1: Dot1<Q6K>,
    /// Repacked 16-column Q4_K panel kernels (8 rows, 1 row), where the CPU has them.
    pub panel: Option<Panels>,
}

/// Panel kernels for Q4_K and Q6_K: (8 rows, 1 row) each.
pub struct Panels {
    pub q4: (Panel8, Panel1),
    pub q6: (Panel8, Panel1),
}

pub type Panel8 = unsafe fn(&[u8], &[&[Q8K]; MR_MAIN]) -> [[f32; 16]; MR_MAIN];
pub type Panel1 = unsafe fn(&[u8], &[&[Q8K]; 1]) -> [[f32; 16]; 1];

#[cfg(target_arch = "x86_64")]
pub fn kernels() -> Result<&'static Kernels> {
    use crate::kern_x86::*;
    static K: OnceLock<Option<Kernels>> = OnceLock::new();
    K.get_or_init(|| {
        if is_x86_feature_detected!("avx512vnni")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
        {
            Some(Kernels {
                name: "avx512-vnni",
                q4k4: q4k_512::<MR_MAIN>,
                q4k1: q4k_512::<1>,
                q6k4: q6k_512::<MR_MAIN>,
                q6k1: q6k_512::<1>,
                panel: Some(Panels {
                    q4: (q4k_panel::<MR_MAIN, 1>, q4k_panel_row),
                    q6: (q6k_panel::<MR_MAIN, 1>, q6k_panel::<1, 4>),
                }),
            })
        } else if is_x86_feature_detected!("avxvnni")
            && is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
        {
            Some(Kernels {
                name: "avx-vnni",
                q4k4: q4k_vnni::<MR_MAIN>,
                q4k1: q4k_vnni::<1>,
                q6k4: q6k_vnni::<MR_MAIN>,
                q6k1: q6k_vnni::<1>,
                panel: None,
            })
        } else if is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
        {
            Some(Kernels {
                name: "avx2",
                q4k4: q4k_avx2::<MR_MAIN>,
                q4k1: q4k_avx2::<1>,
                q6k4: q6k_avx2::<MR_MAIN>,
                q6k1: q6k_avx2::<1>,
                panel: None,
            })
        } else {
            None
        }
    })
    .as_ref()
    .ok_or_else(|| anyhow::anyhow!("this CPU lacks AVX2; basalt-salty needs AVX2 (or AVX-VNNI) on x86_64"))
}

#[cfg(target_arch = "aarch64")]
pub fn kernels() -> Result<&'static Kernels> {
    use crate::kern_arm::*;
    static K: OnceLock<Option<Kernels>> = OnceLock::new();
    K.get_or_init(|| {
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            Some(Kernels {
                name: "neon-dotprod",
                q4k4: q4k_neon::<MR_MAIN>,
                q4k1: q4k_neon::<1>,
                q6k4: q6k_neon::<MR_MAIN>,
                q6k1: q6k_neon::<1>,
                panel: None,
            })
        } else {
            None
        }
    })
    .as_ref()
    .ok_or_else(|| anyhow::anyhow!("this CPU lacks the ARM dot-product extension"))
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn kernels() -> Result<&'static Kernels> {
    bail!("basalt-salty supports x86_64 and aarch64 only")
}

/// A weight matrix [n, k] in its GGUF block format, borrowed from a candle QTensor's storage.
pub struct QWeight {
    pub dtype: GgmlDType,
    pub n: usize,
    pub k: usize,
    /// Q4_K weights repacked into 16-column panels, when the selected kernels use them (then the block data is not read).
    packed: Option<Vec<u8>>,
}

struct QRows(*mut Q8K);
unsafe impl Sync for QRows {}

struct SyncPtr(*mut f32);
unsafe impl Send for SyncPtr {}
unsafe impl Sync for SyncPtr {}

fn cast<T>(b: &[u8]) -> &[T] {
    assert_eq!(b.as_ptr() as usize % std::mem::align_of::<T>(), 0);
    // SAFETY: candle stores quantized tensors as aligned Vec<block>; callers pass whole-block byte views.
    unsafe { std::slice::from_raw_parts(b.as_ptr() as *const T, b.len() / std::mem::size_of::<T>()) }
}

/// One column tile: four activation rows stay in L1 while the tile's weight rows (L2-resident) stream past them.
#[allow(clippy::too_many_arguments)]
fn run_tile<W>(
    w: &[W],
    nb: usize,
    n: usize,
    (c0, c1): (usize, usize),
    (r0, r1): (usize, usize),
    acts: &[Q8K],
    (d4, d1): (Dot4<W>, Dot1<W>),
    optr: &SyncPtr,
) {
    let mut r = r0;
    while r + MR_MAIN <= r1 {
        let a = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| &acts[(r + i) * nb..(r + i + 1) * nb]);
        for col in c0..c1 {
            // SAFETY: kernels were selected by runtime feature detection; output cells are disjoint per tile.
            let d = unsafe { d4(&w[col * nb..(col + 1) * nb], &a) };
            for (i, v) in d.iter().enumerate() {
                unsafe { *optr.0.add((r + i) * n + col) = *v };
            }
        }
        r += MR_MAIN;
    }
    while r < r1 {
        let a = [&acts[r * nb..(r + 1) * nb]];
        for col in c0..c1 {
            let d = unsafe { d1(&w[col * nb..(col + 1) * nb], &a) };
            unsafe { *optr.0.add(r * n + col) = d[0] };
        }
        r += 1;
    }
}

/// Repack Q4_K rows [n, nb] into 16-column panels: per (group, block) 2368 bytes, see `kern_x86::q4k_panel`.
/// Repack Q6_K rows [n, nb] into 16-column panels (3360 bytes per group and block), see `kern_x86::q6k_panel`.
fn pack_q6k(w: &[Q6K], n: usize, nb: usize) -> Vec<u8> {
    const BLK: usize = 3360;
    let mut out = vec![0u8; n / 16 * nb * BLK];
    for gi in 0..n / 16 {
        for bi in 0..nb {
            let dst = &mut out[(gi * nb + bi) * BLK..(gi * nb + bi + 1) * BLK];
            for col in 0..16 {
                let b = &w[(gi * 16 + col) * nb + bi];
                for v in 0..32 {
                    dst[v * 64 + col * 4..][..4].copy_from_slice(&b.ql[4 * v..4 * v + 4]);
                }
                for v in 0..16 {
                    dst[2048 + v * 64 + col * 4..][..4].copy_from_slice(&b.qh[4 * v..4 * v + 4]);
                }
                for s in 0..16 {
                    dst[3072 + 32 * (s / 2) + 2 * col + (s % 2)] = b.scales[s] as u8;
                }
                dst[3328 + 2 * col..][..2].copy_from_slice(&b.d.to_bits().to_le_bytes());
            }
        }
    }
    out
}

fn pack_q4k(w: &[Q4K], n: usize, nb: usize) -> Vec<u8> {
    const BLK: usize = 2368;
    let mut out = vec![0u8; n / 16 * nb * BLK];
    for gi in 0..n / 16 {
        for bi in 0..nb {
            let dst = &mut out[(gi * nb + bi) * BLK..(gi * nb + bi + 1) * BLK];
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
                    dst[2048 + 16 * sb + col] = sc[sb];
                }
                for p in 0..4 {
                    dst[2176 + 32 * p + 2 * col] = mn[2 * p];
                    dst[2176 + 32 * p + 2 * col + 1] = mn[2 * p + 1];
                }
                dst[2304 + 2 * col..][..2].copy_from_slice(&b.d.to_bits().to_le_bytes());
                dst[2336 + 2 * col..][..2].copy_from_slice(&b.dmin.to_bits().to_le_bytes());
            }
        }
    }
    out
}

impl QWeight {
    pub fn unpacked(dtype: GgmlDType, n: usize, k: usize) -> Self {
        QWeight { dtype, n, k, packed: None }
    }

    /// Describe a weight; with panel kernels available, Q4_K data is repacked now so `matmul` never reads `wbytes` for it.
    /// Returns true if the weight was repacked (the caller may then drop the block data).
    pub fn new(dtype: GgmlDType, n: usize, k: usize, wbytes: &[u8]) -> Result<(Self, bool)> {
        let mut packed = None;
        if n.is_multiple_of(16) && k.is_multiple_of(QK_K) && kernels()?.panel.is_some() {
            match dtype {
                GgmlDType::Q4K => packed = Some(pack_q4k(cast::<Q4K>(wbytes), n, k / QK_K)),
                GgmlDType::Q6K => packed = Some(pack_q6k(cast::<Q6K>(wbytes), n, k / QK_K)),
                _ => {}
            }
        }
        let was = packed.is_some();
        Ok((QWeight { dtype, n, k, packed }, was))
    }

    fn matmul_panels(&self, p: &[u8], acts: &[Q8K], m: usize, optr: &SyncPtr) {
        let (n, nb) = (self.n, self.k / QK_K);
        let ps = kernels().unwrap().panel.as_ref().unwrap();
        let ((p8, p1), blk) = if self.dtype == GgmlDType::Q4K { (ps.q4, 2368) } else { (ps.q6, 3360) };
        let threads = crate::pool::threads();
        let ng = n / 16;
        let gt = if m < 8 {
            (ng / (threads * 4)).clamp(1, 16)
        } else if nb <= 8 {
            4
        } else {
            2
        };
        let mc = ((256 * 1024 / (nb * 292)) / MR_MAIN * MR_MAIN).clamp(MR_MAIN, m.max(MR_MAIN));
        let (ct, rt) = (ng.div_ceil(gt), m.div_ceil(mc));
        let stride = nb * blk;
        crate::pool::global().run(ct * rt, &|t| {
            let (c, rc) = (t % ct, t / ct);
            let (r0, r1) = (rc * mc, ((rc + 1) * mc).min(m));
            let mut r = r0;
            while r + MR_MAIN <= r1 {
                let a = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| &acts[(r + i) * nb..(r + i + 1) * nb]);
                for gi in c * gt..((c + 1) * gt).min(ng) {
                    // SAFETY: kernels were selected by runtime feature detection; output cells are disjoint per tile.
                    let d = unsafe { p8(&p[gi * stride..(gi + 1) * stride], &a) };
                    for (i, row) in d.iter().enumerate() {
                        unsafe { std::ptr::copy_nonoverlapping(row.as_ptr(), optr.0.add((r + i) * n + gi * 16), 16) };
                    }
                }
                r += MR_MAIN;
            }
            while r < r1 {
                let a = [&acts[r * nb..(r + 1) * nb]];
                for gi in c * gt..((c + 1) * gt).min(ng) {
                    let d = unsafe { p1(&p[gi * stride..(gi + 1) * stride], &a) };
                    unsafe { std::ptr::copy_nonoverlapping(d[0].as_ptr(), optr.0.add(r * n + gi * 16), 16) };
                }
                r += 1;
            }
        });
    }

    /// out[m, n] = x[m, k] . w[n, k]^T. `wbytes` is the raw block data of the weight.
    pub fn matmul(&self, wbytes: &[u8], x: &[f32], m: usize) -> Result<Vec<f32>> {
        let (n, k) = (self.n, self.k);
        if k % QK_K != 0 && self.dtype != GgmlDType::Q8_0 {
            bail!("k = {k} is not a multiple of {QK_K}");
        }
        let mut out = vec![0f32; m * n];
        let optr = SyncPtr(out.as_mut_ptr());
        let optr = &optr;
        let threads = crate::pool::threads();
        let nt = (n / (threads * 12)).clamp(2, 32);
        match self.dtype {
            GgmlDType::Q4K | GgmlDType::Q6K => {
                let kern = kernels()?;
                let nb = k / QK_K;
                let t_q = std::time::Instant::now();
                let mut acts = vec![Q8K::ZERO; m * nb];
                if m < 16 {
                    acts.chunks_mut(nb).zip(x.chunks(k)).for_each(|(a, xs)| quantize_q8k(xs, a));
                } else {
                    let ar = QRows(acts.as_mut_ptr());
                    let ar = &ar;
                    par_rows(m, 4, &|r| {
                        quantize_q8k(&x[r * k..(r + 1) * k], unsafe {
                            std::slice::from_raw_parts_mut(ar.0.add(r * nb), nb)
                        })
                    });
                }
                add_ns(0, t_q);
                let t_d = std::time::Instant::now();
                let acts = &acts;
                if let Some(p) = &self.packed {
                    self.matmul_panels(p, acts, m, optr);
                    add_ns(1, t_d);
                    return Ok(out);
                }
                let tile = |(c0, c1): (usize, usize), (r0, r1): (usize, usize)| {
                    if self.dtype == GgmlDType::Q4K {
                        run_tile(cast::<Q4K>(wbytes), nb, n, (c0, c1), (r0, r1), acts, (kern.q4k4, kern.q4k1), optr);
                    } else {
                        run_tile(cast::<Q6K>(wbytes), nb, n, (c0, c1), (r0, r1), acts, (kern.q6k4, kern.q6k1), optr);
                    }
                };
                // 2-D tiles: a column tile of weights and a row chunk of activations both stay in L2
                let nt = if m < 8 {
                    (n / (threads * 8)).clamp(2, 64)
                } else if nb <= 8 {
                    64
                } else {
                    32
                };
                let mc = ((256 * 1024 / (nb * 292)) / MR_MAIN * MR_MAIN).clamp(MR_MAIN, m.max(MR_MAIN));
                let (ct, rt) = (n.div_ceil(nt), m.div_ceil(mc));
                crate::pool::global().run(ct * rt, &|t| {
                    let (c, r) = (t % ct, t / ct);
                    tile(((c * nt), ((c + 1) * nt).min(n)), (r * mc, ((r + 1) * mc).min(m)));
                });
                add_ns(1, t_d);
            }
            GgmlDType::Q8_0 => {
                let nb = k / 32;
                let w: &[BlockQ8_0] = cast(wbytes);
                let mut acts = vec![BlockQ8_0::zeros(); m * nb];
                for (a, xs) in acts.chunks_mut(nb).zip(x.chunks(k)) {
                    BlockQ8_0::from_float(xs, a);
                }
                let acts = &acts;
                crate::pool::global().run(n.div_ceil(nt), &|t| {
                    for col in t * nt..((t + 1) * nt).min(n) {
                        let wr = &w[col * nb..(col + 1) * nb];
                        for r in 0..m {
                            let v = BlockQ8_0::vec_dot(k, wr, &acts[r * nb..(r + 1) * nb]);
                            unsafe { *optr.0.add(r * n + col) = v };
                        }
                    }
                });
            }
            d => bail!("unsupported weight type {d:?}"),
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rand_bytes<T>(n: usize, seed: u64) -> Vec<T> {
        let mut s = seed | 1;
        let mut v: Vec<u8> = (0..n * std::mem::size_of::<T>())
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s >> 24) as u8
            })
            .collect();
        let p = v.as_mut_ptr() as *mut T;
        let cap = v.capacity() / std::mem::size_of::<T>();
        std::mem::forget(v);
        // SAFETY: only used in tests with plain-old-data block types; alignment fixed up below.
        let _ = cap;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(unsafe {
                std::ptr::read_unaligned((p as *const u8).add(i * std::mem::size_of::<T>()) as *const T)
            });
        }
        out
    }

    fn acts(nb: usize, rows: usize) -> Vec<Q8K> {
        let mut s = 12345u64;
        let x: Vec<f32> = (0..nb * QK_K * rows)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                ((s >> 20) as f32 / (1u64 << 44) as f32 - 0.5) * 4.0
            })
            .collect();
        let mut out = vec![Q8K::ZERO; nb * rows];
        out.chunks_mut(nb).zip(x.chunks(nb * QK_K)).for_each(|(o, xs)| quantize_q8k(xs, o));
        out
    }

    fn fix_f16_q4(w: &mut [Q4K]) {
        for b in w {
            b.d = f16::from_f32(0.01);
            b.dmin = f16::from_f32(0.02);
        }
    }

    #[test]
    fn kernels_match_reference() {
        let nb = 9;
        let a = acts(nb, MR_MAIN);
        let rows: Vec<&[Q8K]> = a.chunks(nb).collect();
        let mut w4 = rand_bytes::<Q4K>(nb, 7);
        fix_f16_q4(&mut w4);
        let mut w6 = rand_bytes::<Q6K>(nb, 9);
        for b in &mut w6 {
            b.d = f16::from_f32(0.003);
        }
        let k = kernels().unwrap();
        let r4 = unsafe { (k.q4k4)(&w4, &[rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6], rows[7]]) };
        let r6 = unsafe { (k.q6k4)(&w6, &[rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6], rows[7]]) };
        for i in 0..MR_MAIN {
            let e4 = q4k_dot_ref(&w4, rows[i]);
            let e6 = q6k_dot_ref(&w6, rows[i]);
            assert!((r4[i] - e4).abs() <= 1e-4 * e4.abs().max(1.0), "q4k {} {} vs {}", k.name, r4[i], e4);
            assert!((r6[i] - e6).abs() <= 1e-4 * e6.abs().max(1.0), "q6k {} {} vs {}", k.name, r6[i], e6);
            let s4 = unsafe { (k.q4k1)(&w4, &[rows[i]]) };
            let s6 = unsafe { (k.q6k1)(&w6, &[rows[i]]) };
            assert_eq!(s4[0], r4[i]);
            assert_eq!(s6[0], r6[i]);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn panel_kernel_matches_reference() {
        let Some(ps) = &kernels().unwrap().panel else { return };
        let (p8, p1) = ps.q4;
        let (nb, n) = (3, 32);
        let a = acts(nb, MR_MAIN);
        let rows: Vec<&[Q8K]> = a.chunks(nb).collect();
        let mut w4 = rand_bytes::<Q4K>(nb * n, 11);
        fix_f16_q4(&mut w4);
        let p = pack_q4k(&w4, n, nb);
        let stride = nb * 2368;
        for gi in 0..2 {
            let r8 = unsafe {
                p8(
                    &p[gi * stride..(gi + 1) * stride],
                    &[rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6], rows[7]],
                )
            };
            for i in 0..MR_MAIN {
                let r1 = unsafe { p1(&p[gi * stride..(gi + 1) * stride], &[rows[i]]) };
                for c in 0..16 {
                    let e = q4k_dot_ref(&w4[(gi * 16 + c) * nb..(gi * 16 + c + 1) * nb], rows[i]);
                    assert!((r8[i][c] - e).abs() <= 1e-4 * e.abs().max(1.0), "{gi} {i} {c}: {} vs {e}", r8[i][c]);
                    assert!((r1[0][c] - e).abs() <= 1e-4 * e.abs().max(1.0), "1row {} vs {e}", r1[0][c]);
                }
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn q6_panel_kernel_matches_reference() {
        let Some(ps) = &kernels().unwrap().panel else { return };
        let (p8, p1) = ps.q6;
        let (nb, n) = (3, 32);
        let a = acts(nb, MR_MAIN);
        let rows: Vec<&[Q8K]> = a.chunks(nb).collect();
        let mut w6 = rand_bytes::<Q6K>(nb * n, 13);
        for b in &mut w6 {
            b.d = f16::from_f32(0.003);
        }
        let p = pack_q6k(&w6, n, nb);
        let stride = nb * 3360;
        for gi in 0..2 {
            let r8 = unsafe {
                p8(
                    &p[gi * stride..(gi + 1) * stride],
                    &[rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6], rows[7]],
                )
            };
            for i in 0..MR_MAIN {
                let r1 = unsafe { p1(&p[gi * stride..(gi + 1) * stride], &[rows[i]]) };
                for c in 0..16 {
                    let e = q6k_dot_ref(&w6[(gi * 16 + c) * nb..(gi * 16 + c + 1) * nb], rows[i]);
                    assert!((r8[i][c] - e).abs() <= 1e-4 * e.abs().max(1.0), "{gi} {i} {c}: {} vs {e}", r8[i][c]);
                    assert!((r1[0][c] - e).abs() <= 1e-4 * e.abs().max(1.0), "1row {} vs {e}", r1[0][c]);
                }
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_x86_variant_matches_reference() {
        use crate::kern_x86::*;
        let nb = 5;
        let a = acts(nb, 1);
        let mut w4 = rand_bytes::<Q4K>(nb, 3);
        fix_f16_q4(&mut w4);
        let mut w6 = rand_bytes::<Q6K>(nb, 5);
        for b in &mut w6 {
            b.d = f16::from_f32(0.003);
        }
        let (e4, e6) = (q4k_dot_ref(&w4, &a), q6k_dot_ref(&w6, &a));
        let mut variants: Vec<([f32; 1], [f32; 1])> =
            vec![unsafe { (q4k_avx2::<1>(&w4, &[&a]), q6k_avx2::<1>(&w6, &[&a])) }];
        if is_x86_feature_detected!("avxvnni") {
            variants.push(unsafe { (q4k_vnni::<1>(&w4, &[&a]), q6k_vnni::<1>(&w6, &[&a])) });
        }
        if is_x86_feature_detected!("avx512vnni") && is_x86_feature_detected!("avx512bw") {
            variants.push(unsafe { (q4k_512::<1>(&w4, &[&a]), q6k_512::<1>(&w6, &[&a])) });
        }
        for (r4, r6) in variants {
            assert!((r4[0] - e4).abs() <= 1e-4 * e4.abs().max(1.0), "{} vs {}", r4[0], e4);
            assert!((r6[0] - e6).abs() <= 1e-4 * e6.abs().max(1.0), "{} vs {}", r6[0], e6);
        }
    }

    /// Manual kernel throughput check: `cargo test --profile salty -- --ignored --nocapture kernel_speed`.
    #[test]
    #[ignore]
    fn kernel_speed() {
        let nb = 8; // k = 2048
        let a = acts(nb, MR_MAIN);
        let rows: Vec<&[Q8K]> = a.chunks(nb).collect();
        let mut w4 = rand_bytes::<Q4K>(nb * 64, 7);
        fix_f16_q4(&mut w4);
        let k = kernels().unwrap();
        let mut variants: Vec<(&str, Dot4<Q4K>)> = vec![("selected", k.q4k4)];
        #[cfg(target_arch = "x86_64")]
        {
            use crate::kern_x86::*;
            variants.push(("avx2", q4k_avx2::<MR_MAIN>));
            variants.push(("avx-vnni", q4k_vnni::<MR_MAIN>));
        }
        for (name, f) in variants {
            let cols = 64usize;
            let mut best = 0f64;
            let mut sink = 0f32;
            for _ in 0..7 {
                let t = std::time::Instant::now();
                for _ in 0..3000 {
                    for c in 0..cols {
                        let r = unsafe {
                            f(
                                &w4[c * nb..(c + 1) * nb],
                                &[rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6], rows[7]],
                            )
                        };
                        sink += r[0];
                    }
                }
                let ops = 2.0 * 3000.0 * cols as f64 * nb as f64 * 256.0 * MR_MAIN as f64;
                best = best.max(ops / t.elapsed().as_secs_f64() / 1e9);
            }
            println!("{name}: {best:.1} GOPS (sink {sink})");
        }
    }
}
