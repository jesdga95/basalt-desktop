//! Tiled int8 matmul on GGUF quantized weights: Q8_K activations times Q4_K / Q6_K weights (Q8_0 x Q8_0 for
//! Q8_0 files), one kernel family for any number of rows (1 = decode, many = prompt chunks).
//!
//! Layout and arithmetic follow ggml: the dot products are exact integer sums, combined with the f32 block
//! scales, so results track llama.cpp's CPU backend up to float summation order. Weights are streamed once per
//! call: columns are split across threads, and inside a column tile every activation row chunk reuses the
//! weight rows while they sit in cache. ISA is picked at runtime (AVX-VNNI / AVX2 on x86_64, dotprod on aarch64).
#![allow(clippy::needless_range_loop, clippy::chunks_exact_to_as_chunks)]
use crate::panel::{check_shape, kernels, pack_q4k, pack_q6k, Q4_BLK, Q6_BLK};
use crate::pool::par_rows;
use anyhow::{bail, Result};
use candle_core::quantized::{
    k_quants::{BlockQ8_0, GgmlType},
    GgmlDType,
};
use half::f16;

pub const QK_K: usize = 256;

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

impl QWeight {
    pub fn unpacked(dtype: GgmlDType, n: usize, k: usize) -> Self {
        QWeight { dtype, n, k, packed: None }
    }

    /// Describe a weight. Q4_K / Q6_K data is repacked into panels now (the returned flag is true, and the block data
    /// is not needed afterwards); Q8_0 keeps using the block data.
    pub fn new(dtype: GgmlDType, n: usize, k: usize, wbytes: &[u8]) -> Result<(Self, bool)> {
        let packed = match dtype {
            GgmlDType::Q4K => {
                check_shape(n, k)?;
                Some(pack_q4k(cast::<Q4K>(wbytes), n, k / QK_K))
            }
            GgmlDType::Q6K => {
                check_shape(n, k)?;
                Some(pack_q6k(cast::<Q6K>(wbytes), n, k / QK_K))
            }
            _ => None,
        };
        let was = packed.is_some();
        Ok((QWeight { dtype, n, k, packed }, was))
    }

    fn matmul_panels(&self, p: &[u8], acts: &[Q8K], m: usize, optr: &SyncPtr) -> Result<()> {
        let (n, nb) = (self.n, self.k / QK_K);
        let kern = kernels()?;
        let q6 = self.dtype == GgmlDType::Q6K;
        let blk = if q6 { Q6_BLK } else { Q4_BLK };
        let mr = kern.mr;
        let threads = crate::pool::threads();
        let ng = n / 16;
        let gt = if m < 8 {
            (ng / (threads * 4)).clamp(1, 16)
        } else if nb <= 8 {
            4
        } else {
            2
        };
        let mc = ((256 * 1024 / (nb * 292)) / mr * mr).clamp(mr, m.max(mr));
        let (ct, rt) = (ng.div_ceil(gt), m.div_ceil(mc));
        let stride = nb * blk;
        thread_local!(static UNPACKED: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) });
        crate::pool::global().run(ct * rt, &|t| {
            let (c, rc) = (t % ct, t / ct);
            let (r0, r1) = (rc * mc, ((rc + 1) * mc).min(m));
            let (g0, g1) = (c * gt, ((c + 1) * gt).min(ng));
            let panel = |gi: usize| &p[gi * stride..(gi + 1) * stride];
            let wide_rows = r1 - r0 >= mr;
            let mut out = [[0f32; 16]; 8];
            UNPACKED.with(|u| {
                let mut u = u.borrow_mut();
                let ub = nb * 4096;
                if q6 && wide_rows {
                    if u.len() < ub * gt {
                        u.resize(ub * gt, 0);
                    }
                    for gi in g0..g1 {
                        // SAFETY: kernels were selected by runtime feature detection.
                        unsafe { (kern.q6_unpack)(panel(gi), &mut u[(gi - g0) * ub..(gi - g0 + 1) * ub]) };
                    }
                }
                // row chunk outer, panels inner: a row's outputs for the whole tile are written back to back
                let mut r = r0;
                while r + mr <= r1 {
                    let mut a: [&[Q8K]; 8] = [&[]; 8];
                    for (i, x) in a.iter_mut().enumerate().take(mr) {
                        *x = &acts[(r + i) * nb..(r + i + 1) * nb];
                    }
                    for gi in g0..g1 {
                        unsafe {
                            if q6 {
                                (kern.q6_main)(
                                    panel(gi),
                                    &u[(gi - g0) * ub..(gi - g0 + 1) * ub],
                                    &a[..mr],
                                    &mut out[..mr],
                                )
                            } else {
                                (kern.q4_main)(panel(gi), &a[..mr], &mut out[..mr])
                            }
                        };
                        for (i, row) in out.iter().enumerate().take(mr) {
                            // SAFETY: output cells are disjoint per (row, group) task
                            unsafe {
                                std::ptr::copy_nonoverlapping(row.as_ptr(), optr.0.add((r + i) * n + gi * 16), 16)
                            };
                        }
                    }
                    r += mr;
                }
                let one = if q6 { kern.q6_one } else { kern.q4_one };
                while r < r1 {
                    let a = [&acts[r * nb..(r + 1) * nb]];
                    for gi in g0..g1 {
                        unsafe { one(panel(gi), &a, &mut out[..1]) };
                        unsafe { std::ptr::copy_nonoverlapping(out[0].as_ptr(), optr.0.add(r * n + gi * 16), 16) };
                    }
                    r += 1;
                }
            });
        });
        Ok(())
    }

    /// out[m, n] = x[m, k] . w[n, k]^T. `wbytes` is the raw block data of the weight (only read for Q8_0).
    pub fn matmul(&self, wbytes: &[u8], x: &[f32], m: usize) -> Result<Vec<f32>> {
        let (n, k) = (self.n, self.k);
        let mut out = vec![0f32; m * n];
        let optr = SyncPtr(out.as_mut_ptr());
        let optr = &optr;
        let threads = crate::pool::threads();
        let nt = (n / (threads * 12)).clamp(2, 32);
        match self.dtype {
            GgmlDType::Q4K | GgmlDType::Q6K => {
                let Some(p) = &self.packed else { bail!("Q4_K/Q6_K weight was not repacked") };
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
                self.matmul_panels(p, &acts, m, optr)?;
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

    /// A scalar `Isa` with the shape NEON has (4 lanes, 2 vectors per call): checks the shared kernels and the panel
    /// layout for that shape on any host.
    struct Scalar;
    impl crate::panel::Isa for Scalar {
        type B = [u8; 16];
        type I = [i32; 4];
        type F = [f32; 4];
        const W: usize = 4;
        unsafe fn ldb(p: *const u8) -> [u8; 16] {
            std::ptr::read_unaligned(p as *const [u8; 16])
        }
        unsafe fn and_b(a: [u8; 16], m: u8) -> [u8; 16] {
            a.map(|x| x & m)
        }
        unsafe fn stb(p: *mut u8, a: [u8; 16]) {
            std::ptr::copy_nonoverlapping(a.as_ptr(), p, 16)
        }
        unsafe fn or_b(a: [u8; 16], b: [u8; 16]) -> [u8; 16] {
            std::array::from_fn(|i| a[i] | b[i])
        }
        unsafe fn shl4(a: [u8; 16]) -> [u8; 16] {
            a.map(|x| x << 4)
        }
        unsafe fn shl2(a: [u8; 16]) -> [u8; 16] {
            a.map(|x| x << 2)
        }
        unsafe fn shr4(a: [u8; 16]) -> [u8; 16] {
            a.map(|x| x >> 4)
        }
        unsafe fn shr2(a: [u8; 16]) -> [u8; 16] {
            a.map(|x| x >> 2)
        }
        unsafe fn zi() -> [i32; 4] {
            [0; 4]
        }
        unsafe fn dot(acc: [i32; 4], w: [u8; 16], a: *const u8) -> [i32; 4] {
            std::array::from_fn(|l| {
                acc[l] + (0..4).map(|j| w[4 * l + j] as i32 * *(a.add(j) as *const i8) as i32).sum::<i32>()
            })
        }
        unsafe fn add(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
            std::array::from_fn(|i| a[i] + b[i])
        }
        unsafe fn sub(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
            std::array::from_fn(|i| a[i] - b[i])
        }
        unsafe fn mul(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
            std::array::from_fn(|i| a[i] * b[i])
        }
        unsafe fn shl5(a: [i32; 4]) -> [i32; 4] {
            a.map(|x| x << 5)
        }
        unsafe fn ld_i8x(p: *const u8) -> [i32; 4] {
            std::array::from_fn(|i| *(p.add(i) as *const i8) as i32)
        }
        unsafe fn ld_pairs(p: *const u8) -> [i32; 4] {
            std::array::from_fn(|i| {
                let (lo, hi) = (*(p.add(2 * i) as *const i8) as i16, *(p.add(2 * i + 1) as *const i8) as i16);
                (lo as u16 as u32 | (hi as u16 as u32) << 16) as i32
            })
        }
        unsafe fn lo16(x: [i32; 4]) -> [i32; 4] {
            x.map(|v| v as i16 as i32)
        }
        unsafe fn hi16(x: [i32; 4]) -> [i32; 4] {
            x.map(|v| v >> 16)
        }
        unsafe fn dot_pairs(acc: [i32; 4], pairs: [i32; 4], bp: i32) -> [i32; 4] {
            std::array::from_fn(|i| {
                acc[i] + (pairs[i] as i16 as i32) * (bp as i16 as i32) + (pairs[i] >> 16) * (bp >> 16)
            })
        }
        unsafe fn ld_f16(p: *const u8) -> [f32; 4] {
            std::array::from_fn(|i| f16::from_bits((p.add(2 * i) as *const u16).read_unaligned()).to_f32())
        }
        unsafe fn zf() -> [f32; 4] {
            [0.0; 4]
        }
        unsafe fn cvt(i: [i32; 4]) -> [f32; 4] {
            i.map(|v| v as f32)
        }
        unsafe fn fmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
            std::array::from_fn(|i| a[i] * b[i])
        }
        unsafe fn fmadd(a: [f32; 4], b: [f32; 4], c: [f32; 4]) -> [f32; 4] {
            std::array::from_fn(|i| a[i] * b[i] + c[i])
        }
        unsafe fn fnmadd(a: [f32; 4], b: [f32; 4], c: [f32; 4]) -> [f32; 4] {
            std::array::from_fn(|i| c[i] - a[i] * b[i])
        }
        unsafe fn fset(x: f32) -> [f32; 4] {
            [x; 4]
        }
        unsafe fn store(v: [f32; 4], p: *mut f32) {
            std::ptr::copy_nonoverlapping(v.as_ptr(), p, 4)
        }
        unsafe fn prefetch(_: *const u8) {}
    }

    type Fns = (
        &'static str,
        usize,
        crate::panel::PanelFn,
        crate::panel::PanelFn,
        crate::panel::Q6MainFn,
        crate::panel::Q6UnpackFn,
        crate::panel::PanelFn,
    );

    fn check_all(f: &Fns) {
        let (name, mr, q4m, q4o, q6m, q6u, q6o) = *f;
        let (nb, n) = (3, 32);
        let a = acts(nb, mr);
        let rows: Vec<&[Q8K]> = a.chunks(nb).collect();
        let mut w4 = rand_bytes::<Q4K>(nb * n, 11);
        fix_f16_q4(&mut w4);
        let mut w6 = rand_bytes::<Q6K>(nb * n, 13);
        for b in &mut w6 {
            b.d = f16::from_f32(0.003);
        }
        let (p4, p6) = (pack_q4k(&w4, n, nb), pack_q6k(&w6, n, nb));
        for gi in 0..2 {
            let s4 = &p4[gi * nb * Q4_BLK..(gi + 1) * nb * Q4_BLK];
            let s6 = &p6[gi * nb * Q6_BLK..(gi + 1) * nb * Q6_BLK];
            let (mut o4, mut o6) = (vec![[0f32; 16]; mr], vec![[0f32; 16]; mr]);
            unsafe {
                q4m(s4, &rows[..mr], &mut o4);
                let mut un = vec![0u8; nb * 4096];
                q6u(s6, &mut un);
                q6m(s6, &un, &rows[..mr], &mut o6);
            }
            for i in 0..mr {
                let (mut one4, mut one6) = ([[0f32; 16]; 1], [[0f32; 16]; 1]);
                unsafe {
                    q4o(s4, &rows[i..i + 1], &mut one4);
                    q6o(s6, &rows[i..i + 1], &mut one6);
                }
                for c in 0..16 {
                    let e4 = q4k_dot_ref(&w4[(gi * 16 + c) * nb..(gi * 16 + c + 1) * nb], rows[i]);
                    let e6 = q6k_dot_ref(&w6[(gi * 16 + c) * nb..(gi * 16 + c + 1) * nb], rows[i]);
                    let ok = |g: f32, e: f32| (g - e).abs() <= 1e-4 * e.abs().max(1.0);
                    assert!(ok(o4[i][c], e4), "{name} q4 {gi} {i} {c}: {} vs {e4}", o4[i][c]);
                    assert!(ok(one4[0][c], e4), "{name} q4 one {gi} {i} {c}: {} vs {e4}", one4[0][c]);
                    assert!(ok(o6[i][c], e6), "{name} q6 {gi} {i} {c}: {} vs {e6}", o6[i][c]);
                    assert!(ok(one6[0][c], e6), "{name} q6 one {gi} {i} {c}: {} vs {e6}", one6[0][c]);
                }
            }
        }
    }

    /// Manual kernel throughput check: `SALTY_ISA=avx2 cargo test --release -- --ignored --nocapture kernel_speed`.
    #[test]
    #[ignore]
    fn kernel_speed() {
        let k = kernels().unwrap();
        let (nb, groups) = (8usize, std::env::var("GROUPS").ok().and_then(|s| s.parse().ok()).unwrap_or(64usize)); // k = 2048, 1024 columns: 1.2 MB of weights, L2 resident
        let a = acts(nb, k.mr);
        let rows: Vec<&[Q8K]> = a.chunks(nb).collect();
        let mut w4 = rand_bytes::<Q4K>(nb * groups * 16, 7);
        fix_f16_q4(&mut w4);
        let p4 = pack_q4k(&w4, groups * 16, nb);
        let mut w6 = rand_bytes::<Q6K>(nb * groups * 16, 9);
        for b in &mut w6 {
            b.d = f16::from_f32(0.003);
        }
        let p6 = pack_q6k(&w6, groups * 16, nb);
        for (label, f, mr, p, blk, bpv) in [
            ("q4 main", k.q4_main, k.mr, &p4, Q4_BLK, 0.5625),
            ("q4 one", k.q4_one, 1, &p4, Q4_BLK, 0.5625),
            ("q6 one", k.q6_one, 1, &p6, Q6_BLK, 0.8203),
        ] {
            let mut out = vec![[0f32; 16]; mr];
            let mut best = 0f64;
            for _ in 0..7 {
                let t = std::time::Instant::now();
                for _ in 0..(200 * 64 / groups).max(1) {
                    for g in 0..groups {
                        unsafe { f(&p[g * nb * blk..(g + 1) * nb * blk], &rows[..mr], &mut out) };
                    }
                }
                let secs = t.elapsed().as_secs_f64();
                let gops =
                    2.0 * (200 * 64 / groups).max(1) as f64 * groups as f64 * 16.0 * nb as f64 * 256.0 * mr as f64
                        / secs
                        / 1e9;
                best = best.max(gops);
            }
            println!("{} {label}: {best:.0} GOPS, {:.1} GB/s of weights", k.name, best / (2.0 * mr as f64) * bpv);
        }
    }

    #[test]
    #[ignore]
    fn matmul_prefill_speed() {
        let threads: usize = std::env::var("THREADS").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
        crate::pool::init(threads);
        for (n, k, m) in [(2048usize, 2048usize, 256usize), (8192, 2048, 2048), (2048, 8192, 2048), (2048, 2048, 2048)]
        {
            let mut w4 = rand_bytes::<Q4K>(n * k / QK_K, 7);
            fix_f16_q4(&mut w4);
            let bytes: &[u8] = unsafe { std::slice::from_raw_parts(w4.as_ptr() as *const u8, w4.len() * 144) };
            let (qw, _) = QWeight::new(GgmlDType::Q4K, n, k, bytes).unwrap();
            let x: Vec<f32> = (0..m * k).map(|i| (i as f32 * 0.37).sin()).collect();
            let mut best = 0f64;
            for _ in 0..4 {
                let t = std::time::Instant::now();
                std::hint::black_box(qw.matmul(&[], &x, m).unwrap());
                best = best.max(2.0 * (n * k * m) as f64 / t.elapsed().as_secs_f64() / 1e9);
            }
            println!("matmul {n}x{k} m={m}: {best:.0} GOPS ({threads} threads)");
        }
    }

    #[test]
    #[ignore]
    fn matmul_decode_speed() {
        crate::pool::init(1);
        let (n, k) = (7680usize, 2048usize);
        let mut w4 = rand_bytes::<Q4K>(n * k / QK_K, 7);
        fix_f16_q4(&mut w4);
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(w4.as_ptr() as *const u8, w4.len() * 144) };
        let (qw, _) = QWeight::new(GgmlDType::Q4K, n, k, bytes).unwrap();
        let x: Vec<f32> = (0..k).map(|i| (i as f32 * 0.37).sin()).collect();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            for _ in 0..50 {
                std::hint::black_box(qw.matmul(&[], &x, 1).unwrap());
            }
            let us = t.elapsed().as_secs_f64() / 50.0 * 1e6;
            println!("matmul m=1 {n}x{k}: {us:.0} us, {:.1} GB/s", (n * k) as f64 * 0.578 / us / 1e3);
        }
    }

    #[test]
    fn every_available_kernel_matches_reference() {
        let all = crate::panel::available();
        assert!(!all.is_empty());
        for k in &all {
            check_all(&(k.name, k.mr, k.q4_main, k.q4_one, k.q6_main, k.q6_unpack, k.q6_one));
        }
    }

    #[test]
    fn scalar_isa_with_neon_shape_matches_reference() {
        use crate::panel::{q4k_panel, q6k_panel};
        macro_rules! scalar {
            ($name:ident, $mr:literal, $acc:literal) => {
                unsafe fn $name(w: &[u8], a: &[&[Q8K]], out: &mut [[f32; 16]]) {
                    let a: &[&[Q8K]; $mr] = a.try_into().unwrap();
                    let out: &mut [[f32; 16]; $mr] = out.try_into().unwrap();
                    for v0 in (0..4).step_by(2) {
                        q4k_panel::<Scalar, $mr, $acc, 2>(w, a, out, v0);
                    }
                }
            };
        }
        scalar!(q4m, 4, 1);
        scalar!(q4o, 1, 4);
        unsafe fn q6m(w: &[u8], u: &[u8], a: &[&[Q8K]], out: &mut [[f32; 16]]) {
            let a: &[&[Q8K]; 4] = a.try_into().unwrap();
            let out: &mut [[f32; 16]; 4] = out.try_into().unwrap();
            for v0 in (0..4).step_by(2) {
                q6k_panel::<Scalar, 4, 1, 2, true>(w, u, a, out, v0);
            }
        }
        unsafe fn q6o(w: &[u8], a: &[&[Q8K]], out: &mut [[f32; 16]]) {
            let a: &[&[Q8K]; 1] = a.try_into().unwrap();
            let out: &mut [[f32; 16]; 1] = out.try_into().unwrap();
            for v0 in (0..4).step_by(2) {
                q6k_panel::<Scalar, 1, 4, 2, false>(w, &[], a, out, v0);
            }
        }
        unsafe fn q6u(w: &[u8], dst: &mut [u8]) {
            crate::panel::q6_unpack::<Scalar>(w, dst)
        }
        check_all(&("scalar", 4, q4m, q4o, q6m, q6u, q6o));
    }
}
