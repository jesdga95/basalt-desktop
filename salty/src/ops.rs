//! Row-parallel fused elementwise ops for the CPU path. candle's elementwise ops are single-threaded and
//! allocate a tensor per step; at prompt-chunk sizes they cost about as much as the matmuls' scheduling slack,
//! so the conv mixer, residual/post-norm, SwiGLU product and attention gate are done here in one pass each.
use anyhow::{bail, Result};
use candle_core::{CpuStorage, Device, Storage, Tensor};
use rayon::prelude::*;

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
            bx[tl * n..].par_chunks_mut(n).zip(bcx.par_chunks(3 * n)).for_each(|(o, r)| {
                for c in 0..n {
                    o[c] = r[c] * r[2 * n + c];
                }
            });
            let mut y = vec![0f32; t * n];
            y.par_chunks_mut(n).zip(bcx.par_chunks(3 * n)).enumerate().for_each(|(i, (o, r))| {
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
            o.par_chunks_mut(n).zip(g.par_chunks(n)).zip(u.par_chunks(n)).for_each(|((o, g), u)| {
                for c in 0..n {
                    o[c] = g[c] / (1.0 + (-g[c]).exp()) * u[c];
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
            o.par_chunks_mut(n).zip(x.par_chunks(n)).zip(y.par_chunks(n)).for_each(|((o, x), y)| match norm {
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
            });
            tensor(o, t, n)
        })?
    })?
}

/// o[t, h, :] * sigmoid(gate[t, h])
pub fn gate_mul(o: &Tensor, gate: &Tensor, hd: usize) -> Result<Tensor> {
    let (t, width) = o.dims2()?;
    let h = width / hd;
    with_f32(o, |o| {
        with_f32(gate, |g| {
            let mut out = vec![0f32; t * width];
            out.par_chunks_mut(width).zip(o.par_chunks(width)).zip(g.par_chunks(h)).for_each(|((out, o), g)| {
                for hh in 0..h {
                    let s = 1.0 / (1.0 + (-g[hh]).exp());
                    for d in 0..hd {
                        out[hh * hd + d] = o[hh * hd + d] * s;
                    }
                }
            });
            tensor(out, t, width)
        })?
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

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
