//! aarch64 dot kernels using the dot-product extension (SDOT), `MR` activation rows per weight row.
//! Compile-checked on x86 hosts via `cargo check --target aarch64-apple-darwin`; validated by the shared
//! reference tests when run on an ARM machine.
#![allow(clippy::needless_range_loop)]
use crate::qgemm::{q4k_scales, Q4K, Q6K, Q8K};
use std::arch::aarch64::*;

#[target_feature(enable = "dotprod")]
pub unsafe fn q4k_neon<const MR: usize>(w: &[Q4K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    let mut res = [0f32; MR];
    let m4 = vdupq_n_u8(0x0F);
    for (bi, wb) in w.iter().enumerate() {
        let (d, dmin) = (crate::qgemm::f16_fast(wb.d), crate::qgemm::f16_fast(wb.dmin));
        let (sc, mn) = q4k_scales(&wb.scales);
        let (sc, mn) = (sc.to_le_bytes(), mn.to_le_bytes());
        let mut acc = [vdupq_n_s32(0); MR];
        for g in 0..4 {
            let q0 = vld1q_u8(wb.qs.as_ptr().add(32 * g));
            let q1 = vld1q_u8(wb.qs.as_ptr().add(32 * g + 16));
            let lo = [vreinterpretq_s8_u8(vandq_u8(q0, m4)), vreinterpretq_s8_u8(vandq_u8(q1, m4))];
            let hi = [vreinterpretq_s8_u8(vshrq_n_u8(q0, 4)), vreinterpretq_s8_u8(vshrq_n_u8(q1, 4))];
            for r in 0..MR {
                let p = a[r].get_unchecked(bi).qs.as_ptr();
                let t0 = vdotq_s32(
                    vdotq_s32(vdupq_n_s32(0), lo[0], vld1q_s8(p.add(64 * g))),
                    lo[1],
                    vld1q_s8(p.add(64 * g + 16)),
                );
                let t1 = vdotq_s32(
                    vdotq_s32(vdupq_n_s32(0), hi[0], vld1q_s8(p.add(64 * g + 32))),
                    hi[1],
                    vld1q_s8(p.add(64 * g + 48)),
                );
                acc[r] = vmlaq_n_s32(acc[r], t0, sc[2 * g] as i32);
                acc[r] = vmlaq_n_s32(acc[r], t1, sc[2 * g + 1] as i32);
            }
        }
        for r in 0..MR {
            let ab = a[r].get_unchecked(bi);
            let mut sm = 0i32;
            for j in 0..8 {
                sm += mn[j] as i32 * (ab.bsums[2 * j] as i32 + ab.bsums[2 * j + 1] as i32);
            }
            res[r] += ab.d * (d * vaddvq_s32(acc[r]) as f32 - dmin * sm as f32);
        }
    }
    res
}

#[target_feature(enable = "dotprod")]
pub unsafe fn q6k_neon<const MR: usize>(w: &[Q6K], a: &[&[Q8K]; MR]) -> [f32; MR] {
    let mut res = [0f32; MR];
    let (m4, m3) = (vdupq_n_u8(0x0F), vdupq_n_u8(0x03));
    for (bi, wb) in w.iter().enumerate() {
        let d = crate::qgemm::f16_fast(wb.d);
        let mut acc = [vdupq_n_s32(0); MR];
        for c in 0..2 {
            for h in 0..2 {
                let ql0 = vld1q_u8(wb.ql.as_ptr().add(64 * c + 16 * h));
                let ql1 = vld1q_u8(wb.ql.as_ptr().add(64 * c + 32 + 16 * h));
                let qh = vld1q_u8(wb.qh.as_ptr().add(32 * c + 16 * h));
                let v = [
                    vorrq_u8(vandq_u8(ql0, m4), vshlq_n_u8(vandq_u8(qh, m3), 4)),
                    vorrq_u8(vandq_u8(ql1, m4), vshlq_n_u8(vandq_u8(vshrq_n_u8(qh, 2), m3), 4)),
                    vorrq_u8(vshrq_n_u8(ql0, 4), vshlq_n_u8(vandq_u8(vshrq_n_u8(qh, 4), m3), 4)),
                    vorrq_u8(vshrq_n_u8(ql1, 4), vshlq_n_u8(vshrq_n_u8(qh, 6), 4)),
                ];
                for k in 0..4 {
                    let sc = wb.scales[8 * c + 2 * k + h] as i32;
                    let vk = vreinterpretq_s8_u8(v[k]);
                    for r in 0..MR {
                        let av = vld1q_s8(a[r].get_unchecked(bi).qs.as_ptr().add(128 * c + 32 * k + 16 * h));
                        acc[r] = vmlaq_n_s32(acc[r], vdotq_s32(vdupq_n_s32(0), vk, av), sc);
                    }
                }
            }
        }
        for r in 0..MR {
            let ab = a[r].get_unchecked(bi);
            let mut sb = 0i32;
            for g in 0..16 {
                sb += wb.scales[g] as i32 * ab.bsums[g] as i32;
            }
            res[r] += d * ab.d * (vaddvq_s32(acc[r]) - 32 * sb) as f32;
        }
    }
    res
}
