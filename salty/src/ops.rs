//! Row-parallel fused elementwise ops for the CPU path. candle's elementwise ops are single-threaded and
//! allocate a tensor per step; at prompt-chunk sizes they cost about as much as the matmuls' scheduling slack,
//! so the conv mixer, residual/post-norm, SwiGLU product and attention gate are done here in one pass each.
#![allow(clippy::too_many_arguments, clippy::chunks_exact_to_as_chunks)]
use crate::pool::{par_rows, Rows};
use anyhow::{bail, Result};
use candle_core::{CpuStorage, Device, Storage, Tensor};

/// exp(x) for x <= ~88 with ~1e-7 relative error, written so the compiler vectorizes loops over it.
#[inline(always)]
pub fn fast_exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    let n = (x * std::f32::consts::LOG2_E + 12_582_912.0) - 12_582_912.0;
    let r = x - n * 0.693_145_75 - n * 1.428_606_8e-6;
    let p = 1.0 + r * (1.0 + r * (0.5 + r * (1.0 / 6.0 + r * (1.0 / 24.0 + r * (1.0 / 120.0 + r * (1.0 / 720.0))))));
    p * f32::from_bits((((n as i32) + 127) << 23) as u32)
}

pub fn with_f32<R>(t: &Tensor, f: impl FnOnce(&[f32]) -> R) -> Result<R> {
    let (st, l) = t.storage_and_layout();
    let Storage::Cpu(CpuStorage::F32(v)) = &*st else { bail!("expected an f32 CPU tensor") };
    if !l.is_contiguous() {
        bail!("expected a contiguous tensor");
    }
    let (o, n) = (l.start_offset(), l.shape().elem_count());
    Ok(f(&v[o..o + n]))
}

fn tensor(v: Vec<f32>, rows: usize, cols: usize) -> Result<Tensor> {
    Ok(Tensor::from_vec(v, (rows, cols), &Device::Cpu)?)
}

/// LFM short-conv mixer. `bcx` is [t, 3n] (B | C | X), `tail` the last `l-1` rows of B*X from before, `w` the
/// depthwise kernel tap-major ([l][n]). Returns (C * conv(B*X), new tail).
pub fn conv_mix(bcx: &Tensor, tail: &Tensor, w: &[f32], n: usize, l: usize) -> Result<(Tensor, Tensor)> {
    let t = bcx.dim(0)?;
    let tl = l - 1;
    with_f32(bcx, |bcx| {
        with_f32(tail, |tail| {
            let mut bx = vec![0f32; (tl + t) * n];
            bx[..tl * n].copy_from_slice(tail);
            {
                let rows = Rows::new(&mut bx[tl * n..], n);
                par_rows(t, 8, &|i| {
                    let (o, r) = (rows.row(i), &bcx[i * 3 * n..(i + 1) * 3 * n]);
                    for c in 0..n {
                        o[c] = r[c] * r[2 * n + c];
                    }
                });
            }
            let mut y = vec![0f32; t * n];
            let yrows = Rows::new(&mut y, n);
            par_rows(t, 8, &|i| {
                let (o, r) = (yrows.row(i), &bcx[i * 3 * n..(i + 1) * 3 * n]);
                for (k, wk) in w.chunks_exact(n).enumerate() {
                    let src = &bx[(i + k) * n..(i + k + 1) * n];
                    if k == 0 {
                        for c in 0..n {
                            o[c] = wk[c] * src[c];
                        }
                    } else {
                        for c in 0..n {
                            o[c] += wk[c] * src[c];
                        }
                    }
                }
                for c in 0..n {
                    o[c] *= r[n + c];
                }
            });
            let new_tail = bx[t * n..].to_vec();
            Ok((tensor(y, t, n)?, tensor(new_tail, tl, n)?))
        })?
    })?
}

/// silu(g) * u
pub fn silu_mul(g: &Tensor, u: &Tensor) -> Result<Tensor> {
    let (t, n) = g.dims2()?;
    with_f32(g, |g| {
        with_f32(u, |u| {
            let mut o = vec![0f32; t * n];
            let rows = Rows::new(&mut o, n);
            par_rows(t, 8, &|i| {
                let (o, g, u) = (rows.row(i), &g[i * n..(i + 1) * n], &u[i * n..(i + 1) * n]);
                for c in 0..n {
                    o[c] = g[c] / (1.0 + fast_exp(-g[c])) * u[c];
                }
            });
            tensor(o, t, n)
        })?
    })?
}

/// x + rms_norm(y) * w (post-norm residual), or x + y when `norm` is None.
pub fn add_norm(x: &Tensor, y: &Tensor, norm: Option<(&[f32], f32)>) -> Result<Tensor> {
    let (t, n) = x.dims2()?;
    with_f32(x, |x| {
        with_f32(y, |y| {
            let mut o = vec![0f32; t * n];
            let rows = Rows::new(&mut o, n);
            par_rows(t, 8, &|i| {
                let (o, x, y) = (rows.row(i), &x[i * n..(i + 1) * n], &y[i * n..(i + 1) * n]);
                match norm {
                    Some((w, eps)) => {
                        let ms = y.iter().map(|v| v * v).sum::<f32>() / n as f32;
                        let r = 1.0 / (ms + eps).sqrt();
                        for c in 0..n {
                            o[c] = x[c] + y[c] * r * w[c];
                        }
                    }
                    None => {
                        for c in 0..n {
                            o[c] = x[c] + y[c];
                        }
                    }
                }
            });
            tensor(o, t, n)
        })?
    })?
}

#[inline(always)]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for l in 0..8 {
            acc[l] += x[l] * y[l];
        }
    }
    acc.iter().sum()
}

/// One query row of causal (optionally sliding-window) attention for all heads, then the sigmoid output gate.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn attn_row(
    out: &mut [f32],
    q: &[f32],
    gate: &[f32],
    kc: &[f32],
    vc: &[f32],
    qp: usize,
    window: Option<usize>,
    (g, kvh, hd, max): (usize, usize, usize, usize),
    scratch: &mut Vec<f32>,
) {
    let start = window.map_or(0, |w| (qp + 1).saturating_sub(w));
    let n = qp + 1 - start;
    let scale = 1.0 / (hd as f32).sqrt();
    let grp = g / kvh;
    for kh in 0..kvh {
        let base = kh * max * hd;
        // scores for the `grp` query heads sharing this kv head, key-major so each K/V row is loaded once
        scratch.clear();
        scratch.resize(grp * n, 0.0);
        for j in 0..n {
            let k = &kc[base + (start + j) * hd..base + (start + j + 1) * hd];
            for hh in 0..grp {
                let h = kh * grp + hh;
                scratch[hh * n + j] = dot(&q[h * hd..(h + 1) * hd], k) * scale;
            }
        }
        let mut inv = [0f32; 8];
        for hh in 0..grp {
            let s = &mut scratch[hh * n..(hh + 1) * n];
            let mx = s.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let mut sum = 0f32;
            for x in s.iter_mut() {
                *x = fast_exp(*x - mx);
                sum += *x;
            }
            inv[hh] = 1.0 / sum / (1.0 + fast_exp(-gate[kh * grp + hh]));
        }
        let o = &mut out[kh * grp * hd..(kh + 1) * grp * hd];
        o.fill(0.0);
        for j in 0..n {
            let v = &vc[base + (start + j) * hd..base + (start + j + 1) * hd];
            for hh in 0..grp {
                let p = scratch[hh * n + j];
                let oh = &mut o[hh * hd..(hh + 1) * hd];
                for d in 0..hd {
                    oh[d] += p * v[d];
                }
            }
        }
        for hh in 0..grp {
            for x in o[hh * hd..(hh + 1) * hd].iter_mut() {
                *x *= inv[hh];
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn attn_rows_avx2(
    out: &mut [f32],
    q: &[f32],
    gate: &[f32],
    kc: &[f32],
    vc: &[f32],
    qp: usize,
    window: Option<usize>,
    dims: (usize, usize, usize, usize),
    scratch: &mut Vec<f32>,
) {
    attn_row(out, q, gate, kc, vc, qp, window, dims, scratch)
}

/// Causal GQA attention over the KV cache ([kvh, max, hd]) for `t` new query rows starting at absolute position
/// `pos`, with the per-head sigmoid gate applied. `q` is [t, g*hd] (already normed and rotated).
pub fn attention(
    q: &Tensor,
    gate: &Tensor,
    kc: &Tensor,
    vc: &Tensor,
    pos: usize,
    window: Option<usize>,
    (g, kvh, hd): (usize, usize, usize),
) -> Result<Tensor> {
    let t = q.dim(0)?;
    let max = kc.dim(1)?;
    let width = g * hd;
    with_f32(q, |q| {
        with_f32(gate, |gate| {
            with_f32(kc, |kc| {
                with_f32(vc, |vc| {
                    let mut out = vec![0f32; t * width];
                    #[cfg(target_arch = "x86_64")]
                    let fast = is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma");
                    let rows = Rows::new(&mut out, width);
                    par_rows(t, 1, &|i| {
                        thread_local!(static SCRATCH: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) });
                        SCRATCH.with(|s| {
                            let mut s = s.borrow_mut();
                            let (o, q, gt) = (rows.row(i), &q[i * width..(i + 1) * width], &gate[i * g..(i + 1) * g]);
                            #[cfg(target_arch = "x86_64")]
                            if fast {
                                // SAFETY: features checked above
                                return unsafe {
                                    attn_rows_avx2(o, q, gt, kc, vc, pos + i, window, (g, kvh, hd, max), &mut s)
                                };
                            }
                            attn_row(o, q, gt, kc, vc, pos + i, window, (g, kvh, hd, max), &mut s)
                        });
                    });
                    tensor(out, t, width)
                })?
            })?
        })?
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_exp_is_accurate() {
        for i in 0..2000 {
            let x = -80.0 + i as f32 * 0.04;
            let (a, b) = (fast_exp(x), x.exp());
            assert!((a - b).abs() <= 2e-6 * b.max(1e-30), "{x}: {a} vs {b}");
        }
    }

    #[test]
    fn attention_matches_naive() {
        let (t, g, kvh, hd, max, pos) = (3usize, 4usize, 2usize, 8usize, 16usize, 5usize);
        let f = |i: usize, s: f32| ((i as f32 * 0.41 + s).sin()) * 0.7;
        let q: Vec<f32> = (0..t * g * hd).map(|i| f(i, 0.2)).collect();
        let kc: Vec<f32> = (0..kvh * max * hd).map(|i| f(i, 0.9)).collect();
        let vc: Vec<f32> = (0..kvh * max * hd).map(|i| f(i, 1.7)).collect();
        let gate: Vec<f32> = (0..t * g).map(|i| f(i, 2.5)).collect();
        let tt = |v: &Vec<f32>, a, b| tensor(v.clone(), a, b).unwrap();
        for window in [None, Some(4usize)] {
            let kct = Tensor::from_vec(kc.clone(), (kvh, max, hd), &Device::Cpu).unwrap();
            let vct = Tensor::from_vec(vc.clone(), (kvh, max, hd), &Device::Cpu).unwrap();
            let o = attention(&tt(&q, t, g * hd), &tt(&gate, t, g), &kct, &vct, pos, window, (g, kvh, hd)).unwrap();
            let o = o.flatten_all().unwrap().to_vec1::<f32>().unwrap();
            for i in 0..t {
                for h in 0..g {
                    let qp = pos + i;
                    let start = window.map_or(0, |w| (qp + 1).saturating_sub(w));
                    let kv = h / (g / kvh);
                    let sc: Vec<f32> = (start..=qp)
                        .map(|j| {
                            (0..hd).map(|d| q[i * g * hd + h * hd + d] * kc[kv * max * hd + j * hd + d]).sum::<f32>()
                                / (hd as f32).sqrt()
                        })
                        .collect();
                    let m = sc.iter().cloned().fold(f32::MIN, f32::max);
                    let e: Vec<f32> = sc.iter().map(|s| (s - m).exp()).collect();
                    let z: f32 = e.iter().sum();
                    for d in 0..hd {
                        let v: f32 = (start..=qp).map(|j| e[j - start] / z * vc[kv * max * hd + j * hd + d]).sum();
                        let want = v / (1.0 + (-gate[i * g + h]).exp());
                        assert!((o[i * g * hd + h * hd + d] - want).abs() < 1e-5);
                    }
                }
            }
        }
    }

    #[test]
    fn conv_mix_matches_naive() {
        let (t, n, l) = (5, 4, 3);
        let f = |i: usize, s: f32| ((i as f32 * 0.37 + s).sin()) * 0.5;
        let bcx: Vec<f32> = (0..t * 3 * n).map(|i| f(i, 0.1)).collect();
        let tail: Vec<f32> = (0..(l - 1) * n).map(|i| f(i, 0.7)).collect();
        let w: Vec<f32> = (0..l * n).map(|i| f(i, 1.3)).collect();
        let (y, nt) =
            conv_mix(&tensor(bcx.clone(), t, 3 * n).unwrap(), &tensor(tail.clone(), l - 1, n).unwrap(), &w, n, l)
                .unwrap();
        let y = y.flatten_all().unwrap().to_vec1::<f32>().unwrap();
        let mut ext = tail.clone();
        for i in 0..t {
            for c in 0..n {
                ext.push(bcx[i * 3 * n + c] * bcx[i * 3 * n + 2 * n + c]);
            }
        }
        for i in 0..t {
            for c in 0..n {
                let mut a = 0.0;
                for k in 0..l {
                    a += w[k * n + c] * ext[(i + k) * n + c];
                }
                assert!((y[i * n + c] - a * bcx[i * 3 * n + n + c]).abs() < 1e-5);
            }
        }
        assert_eq!(nt.flatten_all().unwrap().to_vec1::<f32>().unwrap(), ext[t * n..].to_vec());
    }
}
