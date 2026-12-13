//! LFM3 (hybrid short-conv + GQA attention) on candle, loading GGUF (Q4_K_M, Q8_0, ...).
//! Architecture follows llama.cpp src/models/lfm3.cpp and the HF modeling_lfm3.py.
use crate::{ops, qgemm};
use anyhow::{anyhow, bail, Result};
use candle_core::quantized::{
    gguf_file,
    k_quants::{BlockQ6K, BlockQ8_0, GgmlType},
    GgmlDType, QMatMul, QTensor,
};
use candle_core::{DType, Device, Module, Tensor, D};
use candle_nn::ops::{rms_norm, softmax_last_dim};
use candle_nn::rotary_emb::rope_thd;
use std::io::{Read, Seek};
use std::sync::Arc;

/// Rows per prefill chunk (llama.cpp ubatch default).
pub const PREFILL_CHUNK: usize = 512;

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Config {
    pub n_layer: usize,
    pub n_embd: usize,
    pub n_head: usize,
    pub head_dim: usize,
    pub n_ff: usize,
    pub eps: f64,
    pub conv_l: usize,
    pub window: usize,
    pub theta_full: f32,
    pub theta_swa: f32,
    pub rot_pairs_full: usize,
    pub kv_heads: Vec<usize>, // 0 = conv layer
    pub swa: Vec<bool>,
    pub vocab: usize,
    pub ctx_train: usize,
}

fn md_u32(c: &gguf_file::Content, k: &str) -> Result<usize> {
    Ok(c.metadata.get(k).ok_or_else(|| anyhow!("missing gguf key {k}"))?.to_u32()? as usize)
}
fn md_f32(c: &gguf_file::Content, k: &str) -> Result<f32> {
    Ok(c.metadata.get(k).ok_or_else(|| anyhow!("missing gguf key {k}"))?.to_f32()?)
}

impl Config {
    fn from_gguf(c: &gguf_file::Content) -> Result<Self> {
        match c.metadata.get("general.architecture").map(|v| v.to_string().cloned()) {
            Some(Ok(a)) if a == "lfm3" => {}
            _ => bail!("not an lfm3 GGUF"),
        }
        let n_layer = md_u32(c, "lfm3.block_count")?;
        let kv_heads = c
            .metadata
            .get("lfm3.attention.head_count_kv")
            .ok_or_else(|| anyhow!("head_count_kv"))?
            .to_vec()?
            .iter()
            .map(|v| v.to_i32().map(|x| x as usize))
            .collect::<candle_core::Result<Vec<_>>>()?;
        let swa = c
            .metadata
            .get("lfm3.attention.sliding_window_pattern")
            .ok_or_else(|| anyhow!("swa pattern"))?
            .to_vec()?
            .iter()
            .map(|v| v.to_bool())
            .collect::<candle_core::Result<Vec<_>>>()?;
        if kv_heads.len() != n_layer || swa.len() != n_layer {
            bail!("layer array length mismatch");
        }
        let head_dim = md_u32(c, "lfm3.attention.key_length")?;
        // Partial RoPE is stored as rope_freqs.weight: 1.0 for rotated pairs, 1e30 for masked ones.
        let rot_pairs_full = head_dim / 2; // refined from rope_freqs.weight in load()
        Ok(Config {
            n_layer,
            n_embd: md_u32(c, "lfm3.embedding_length")?,
            n_head: md_u32(c, "lfm3.attention.head_count")?,
            head_dim,
            n_ff: md_u32(c, "lfm3.feed_forward_length")?,
            eps: md_f32(c, "lfm3.attention.layer_norm_rms_epsilon")? as f64,
            conv_l: md_u32(c, "lfm3.shortconv.l_cache")?,
            window: md_u32(c, "lfm3.attention.sliding_window")?,
            theta_full: md_f32(c, "lfm3.rope.freq_base")?,
            theta_swa: md_f32(c, "lfm3.rope.freq_base_swa")?,
            rot_pairs_full,
            kv_heads,
            swa,
            vocab: 0,
            ctx_train: md_u32(c, "lfm3.context_length")?,
        })
    }
}

thread_local! {
    /// Wall time (seconds) spent in quantized matmuls and in the attention core on this thread; read by `bench`.
    pub static PROF: std::cell::Cell<[f64; 3]> = const { std::cell::Cell::new([0.0; 3]) };
}

/// Quantized linear layer. On CPU every row count goes through the tiled int8 kernels in `qgemm`;
/// other devices use candle's quantized matmul.
struct Lin {
    q: QMatMul,
    w: Arc<QTensor>,
    qw: qgemm::QWeight,
}

impl Lin {
    fn new(w: Arc<QTensor>) -> Result<Self> {
        let (n, k) = w.shape().dims2()?;
        Ok(Lin { q: QMatMul::from_arc(w.clone())?, qw: qgemm::QWeight { dtype: w.dtype(), n, k }, w })
    }
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        if !x.device().is_cpu() {
            return Ok(self.q.forward(x)?);
        }
        let m = x.dim(0)?;
        let x = x.contiguous()?.flatten_all()?.to_vec1::<f32>()?;
        let out = self.qw.matmul(&self.w.data()?, &x, m)?;
        Ok(Tensor::from_vec(out, (m, self.qw.n), &Device::Cpu)?)
    }
}

fn qm(m: &Lin, x: &Tensor) -> Result<Tensor> {
    let t = std::time::Instant::now();
    let y = m.forward(x)?;
    PROF.with(|p| {
        let mut v = p.get();
        v[0] += t.elapsed().as_secs_f64();
        p.set(v);
    });
    Ok(y)
}

struct Norm(Tensor, f32, Vec<f32>);
impl Norm {
    fn fwd(&self, x: &Tensor) -> Result<Tensor> {
        Ok(rms_norm(&x.contiguous()?, &self.0, self.1)?)
    }
}

struct Ffn {
    gate: Lin,
    up: Lin,
    down: Lin,
}
impl Ffn {
    fn fwd(&self, x: &Tensor) -> Result<Tensor> {
        let g = qm(&self.gate, x)?;
        let u = qm(&self.up, x)?;
        qm(&self.down, &ops::silu_mul(&g, &u)?)
    }
}

struct Conv {
    in_proj: Lin,
    out_proj: Lin,
    w: Vec<f32>, /* tap-major [l][n_embd] */
}
struct Attn {
    q: Lin,
    k: Lin,
    v: Lin,
    o: Lin,
    gate: Lin,
    q_norm: Norm,
    k_norm: Norm,
    swa: bool,
    kv_heads: usize,
}
#[allow(clippy::large_enum_variant)]
enum Mixer {
    Conv(Conv),
    Attn(Attn),
}
struct Layer {
    op_norm: Norm,
    mixer: Mixer,
    post_op: Option<Norm>,
    ffn_norm: Norm,
    ffn: Ffn,
    post_ffn: Option<Norm>,
}

pub struct Model {
    pub cfg: Config,
    embd: Arc<QTensor>,
    embd_row_bytes: usize,
    out: Lin,
    out_norm: Norm,
    layers: Vec<Layer>,
    inv_freq_full: Vec<f32>,
    inv_freq_swa: Vec<f32>,
    device: Device,
}

enum LayerState {
    Conv(Tensor),
    Kv { k: Tensor, v: Tensor },
}

/// Per-sequence state: conv tails and KV caches. `tokens` is what has been fed so far.
pub struct State {
    layers: Vec<LayerState>,
    pub tokens: Vec<u32>,
    max_ctx: usize,
    /// Conv tails at `ckpt_pos` (the end of the last prompt). KV rows below the position never change, and the
    /// conv tails are replaced rather than mutated, so a handle clone is a snapshot.
    ckpt: Option<(usize, Vec<Option<Tensor>>)>,
}

fn load_q<R: Read + Seek>(c: &gguf_file::Content, r: &mut R, name: &str, dev: &Device) -> Result<Arc<QTensor>> {
    Ok(Arc::new(c.tensor(r, name, dev).map_err(|e| anyhow!("tensor {name}: {e}"))?))
}

impl Model {
    pub fn load(path: &std::path::Path, device: &Device) -> Result<Self> {
        let mut f = std::fs::File::open(path)?;
        let content = gguf_file::Content::read(&mut f)?;
        let mut cfg = Config::from_gguf(&content)?;
        let r = &mut f;
        let ld = |r: &mut std::fs::File, n: &str| load_q(&content, r, n, device);
        let mm = |r: &mut std::fs::File, n: &str| -> Result<Lin> {
            let w = ld(r, n)?;
            Lin::new(w)
        };
        let norm = |r: &mut std::fs::File, n: &str| -> Result<Norm> {
            {
                let w = ld(r, n)?.dequantize(device)?;
                let v = w.to_vec1::<f32>()?;
                Ok(Norm(w, cfg.eps as f32, v))
            }
        };
        let embd = ld(r, "token_embd.weight")?;
        cfg.vocab = embd.shape().dims()[0];
        let embd_row_bytes = embd.dtype().type_size() * cfg.n_embd / embd.dtype().block_size();
        let out = match content.tensor_infos.get("output.weight") {
            Some(_) => mm(r, "output.weight")?,
            None => Lin::new(embd.clone())?,
        };
        let out_norm = norm(r, "output_norm.weight")?;
        // rope_freqs: count of unmasked pairs on full-attention layers.
        if content.tensor_infos.contains_key("rope_freqs.weight") {
            let rf = ld(r, "rope_freqs.weight")?.dequantize(&Device::Cpu)?.to_vec1::<f32>()?;
            cfg.rot_pairs_full = rf.iter().filter(|&&x| x < 1e20).count();
        }
        let hd = cfg.head_dim;
        let freqs = |theta: f32, pairs: usize| -> Vec<f32> {
            (0..hd / 2).map(|i| if i < pairs { 1.0 / theta.powf(2.0 * i as f32 / hd as f32) } else { 0.0 }).collect()
        };
        let inv_freq_full = freqs(cfg.theta_full, cfg.rot_pairs_full);
        let inv_freq_swa = freqs(cfg.theta_swa, hd / 2);
        let mut layers = Vec::new();
        for i in 0..cfg.n_layer {
            let p = |s: &str| format!("blk.{i}.{s}");
            let mixer = if cfg.kv_heads[i] == 0 {
                let w = ld(r, &p("shortconv.conv.weight"))?.dequantize(device)?; // [n_embd, L]
                let w = w.t()?.contiguous()?.flatten_all()?.to_vec1::<f32>()?;
                Mixer::Conv(Conv {
                    in_proj: mm(r, &p("shortconv.in_proj.weight"))?,
                    out_proj: mm(r, &p("shortconv.out_proj.weight"))?,
                    w,
                })
            } else {
                Mixer::Attn(Attn {
                    q: mm(r, &p("attn_q.weight"))?,
                    k: mm(r, &p("attn_k.weight"))?,
                    v: mm(r, &p("attn_v.weight"))?,
                    o: mm(r, &p("attn_output.weight"))?,
                    gate: mm(r, &p("attn_gate.weight"))?,
                    q_norm: norm(r, &p("attn_q_norm.weight"))?,
                    k_norm: norm(r, &p("attn_k_norm.weight"))?,
                    swa: cfg.swa[i],
                    kv_heads: cfg.kv_heads[i],
                })
            };
            let has_post = content.tensor_infos.contains_key(&p("post_attention_norm.weight"));
            layers.push(Layer {
                op_norm: norm(r, &p("attn_norm.weight"))?,
                mixer,
                post_op: if has_post { Some(norm(r, &p("post_attention_norm.weight"))?) } else { None },
                ffn_norm: norm(r, &p("ffn_norm.weight"))?,
                ffn: Ffn {
                    gate: mm(r, &p("ffn_gate.weight"))?,
                    up: mm(r, &p("ffn_up.weight"))?,
                    down: mm(r, &p("ffn_down.weight"))?,
                },
                post_ffn: if has_post { Some(norm(r, &p("post_ffw_norm.weight"))?) } else { None },
            });
        }
        Ok(Model {
            cfg,
            embd,
            embd_row_bytes,
            out,
            out_norm,
            layers,
            inv_freq_full,
            inv_freq_swa,
            device: device.clone(),
        })
    }

    pub fn new_state(&self, max_ctx: usize) -> Result<State> {
        let c = &self.cfg;
        let mut layers = Vec::new();
        for i in 0..c.n_layer {
            layers.push(if c.kv_heads[i] == 0 {
                LayerState::Conv(Tensor::zeros((c.conv_l - 1, c.n_embd), DType::F32, &self.device)?)
            } else {
                let sh = (c.kv_heads[i], max_ctx, c.head_dim);
                LayerState::Kv {
                    k: Tensor::zeros(sh, DType::F32, &self.device)?,
                    v: Tensor::zeros(sh, DType::F32, &self.device)?,
                }
            });
        }
        Ok(State { layers, tokens: vec![], max_ctx, ckpt: None })
    }

    /// Token embedding rows, dequantized on the host (the table is far too large to dequantize whole).
    fn embed(&self, toks: &[u32]) -> Result<Tensor> {
        let n = self.cfg.n_embd;
        let data = self.embd.data()?;
        let mut out = vec![0f32; toks.len() * n];
        for (i, &t) in toks.iter().enumerate() {
            let row = &data[t as usize * self.embd_row_bytes..(t as usize + 1) * self.embd_row_bytes];
            let dst = &mut out[i * n..(i + 1) * n];
            match self.embd.dtype() {
                GgmlDType::Q6K => BlockQ6K::to_float(
                    unsafe { std::slice::from_raw_parts(row.as_ptr() as *const BlockQ6K, n / 256) },
                    dst,
                ),
                GgmlDType::Q8_0 => BlockQ8_0::to_float(
                    unsafe { std::slice::from_raw_parts(row.as_ptr() as *const BlockQ8_0, n / 32) },
                    dst,
                ),
                GgmlDType::F32 => {
                    dst.copy_from_slice(unsafe { std::slice::from_raw_parts(row.as_ptr() as *const f32, n) })
                }
                d => bail!("unsupported token_embd type {d:?}"),
            }
        }
        Ok(Tensor::from_vec(out, (toks.len(), n), &self.device)?)
    }

    fn rope_tables(&self, inv: &[f32], pos: usize, t: usize) -> Result<(Tensor, Tensor)> {
        let h = inv.len();
        let mut c = Vec::with_capacity(t * h);
        let mut s = Vec::with_capacity(t * h);
        for p in pos..pos + t {
            for &f in inv {
                let a = p as f32 * f;
                c.push(a.cos());
                s.push(a.sin());
            }
        }
        Ok((Tensor::from_vec(c, (t, h), &self.device)?, Tensor::from_vec(s, (t, h), &self.device)?))
    }

    /// Feed `toks` at the end of the sequence; returns logits [vocab] for the last token.
    pub fn forward(&self, st: &mut State, toks: &[u32]) -> Result<Tensor> {
        let mut last = None;
        for chunk in toks.chunks(PREFILL_CHUNK) {
            last = Some(self.forward_chunk(st, chunk)?);
        }
        last.ok_or_else(|| anyhow!("empty input"))
    }

    fn forward_chunk(&self, st: &mut State, toks: &[u32]) -> Result<Tensor> {
        let c = &self.cfg;
        let t = toks.len();
        let pos = st.tokens.len();
        if pos + t > st.max_ctx {
            bail!("context overflow: {} > {}", pos + t, st.max_ctx);
        }
        let mut x = self.embed(toks)?;
        let rf = self.rope_tables(&self.inv_freq_full, pos, t)?;
        let rs = self.rope_tables(&self.inv_freq_swa, pos, t)?;
        let (g, hd) = (c.n_head, c.head_dim);
        for (layer, ls) in self.layers.iter().zip(st.layers.iter_mut()) {
            let h = layer.op_norm.fwd(&x)?;
            let y = match (&layer.mixer, ls) {
                (Mixer::Conv(cv), LayerState::Conv(tail)) => {
                    let bcx = qm(&cv.in_proj, &h)?;
                    let (y, new_tail) = ops::conv_mix(&bcx, tail, &cv.w, c.n_embd, c.conv_l)?;
                    *tail = new_tail;
                    qm(&cv.out_proj, &y)?
                }
                (Mixer::Attn(a), LayerState::Kv { k: kc, v: vc }) => {
                    let kvh = a.kv_heads;
                    let q = a.q_norm.fwd(&qm(&a.q, &h)?.reshape((t, g, hd))?)?;
                    let k = a.k_norm.fwd(&qm(&a.k, &h)?.reshape((t, kvh, hd))?)?;
                    let v = qm(&a.v, &h)?.reshape((t, kvh, hd))?;
                    let (cos, sin) = if a.swa { &rs } else { &rf };
                    let q = rope_thd(&q.unsqueeze(0)?.contiguous()?, cos, sin)?.squeeze(0)?;
                    let k = rope_thd(&k.unsqueeze(0)?.contiguous()?, cos, sin)?.squeeze(0)?;
                    kc.slice_set(&k.transpose(0, 1)?.contiguous()?, 1, pos)?;
                    vc.slice_set(&v.transpose(0, 1)?.contiguous()?, 1, pos)?;
                    let ta = std::time::Instant::now();
                    // visible key range
                    let start = if a.swa { (pos + 1).saturating_sub(c.window) } else { 0 };
                    let s = pos + t - start;
                    let ks = kc.narrow(1, start, s)?.contiguous()?;
                    let vs = vc.narrow(1, start, s)?.contiguous()?;
                    let grp = g / kvh;
                    // [T, kvh*grp, hd] -> [kvh, grp*T, hd]
                    let qq = q
                        .reshape((t, kvh, grp, hd))?
                        .permute((1, 2, 0, 3))?
                        .reshape((kvh, grp * t, hd))?
                        .contiguous()?;
                    let mut sc = (qq.matmul(&ks.transpose(1, 2)?)? * (1.0 / (hd as f64).sqrt()))?;
                    if t > 1 || a.swa {
                        let mut m = vec![0f32; t * s];
                        for i in 0..t {
                            let qp = pos + i;
                            for j in 0..s {
                                let kp = start + j;
                                if kp > qp || (a.swa && qp - kp >= c.window) {
                                    m[i * s + j] = f32::NEG_INFINITY;
                                }
                            }
                        }
                        let m = Tensor::from_vec(m, (t, s), &self.device)?;
                        sc = sc.reshape((kvh, grp, t, s))?.broadcast_add(&m)?.reshape((kvh, grp * t, s))?;
                    }
                    let p = softmax_last_dim(&sc)?;
                    let o = p.matmul(&vs)?; // [kvh, grp*T, hd]
                    let o = o.reshape((kvh, grp, t, hd))?.permute((2, 0, 1, 3))?.reshape((t, g, hd))?;
                    PROF.with(|p| {
                        let mut v = p.get();
                        v[1] += ta.elapsed().as_secs_f64();
                        p.set(v);
                    });
                    let o = ops::gate_mul(&o.reshape((t, g * hd))?.contiguous()?, &qm(&a.gate, &h)?, hd)?;
                    qm(&a.o, &o)?
                }
                _ => unreachable!(),
            };
            x = ops::add_norm(&x, &y, layer.post_op.as_ref().map(|n| (&n.2[..], n.1)))?;
            let f = layer.ffn.fwd(&layer.ffn_norm.fwd(&x)?)?;
            x = ops::add_norm(&x, &f, layer.post_ffn.as_ref().map(|n| (&n.2[..], n.1)))?;
        }
        st.tokens.extend_from_slice(toks);
        let last = x.narrow(0, t - 1, 1)?;
        let last = self.out_norm.fwd(&last)?;
        Ok(qm(&self.out, &last)?.squeeze(0)?.to_dtype(DType::F32)?)
    }
}

impl State {
    /// Remember the current position so a later request that diverges after it can resume from here.
    pub fn checkpoint(&mut self) {
        let tails =
            self.layers.iter().map(|l| if let LayerState::Conv(t) = l { Some(t.clone()) } else { None }).collect();
        self.ckpt = Some((self.tokens.len(), tails));
    }

    pub fn checkpoint_pos(&self) -> Option<usize> {
        self.ckpt.as_ref().map(|c| c.0)
    }

    /// Roll back to the checkpoint; the caller guarantees the first `checkpoint_pos` tokens are unchanged.
    pub fn rewind(&mut self) {
        if let Some((pos, tails)) = &self.ckpt {
            self.tokens.truncate(*pos);
            for (l, t) in self.layers.iter_mut().zip(tails) {
                if let (LayerState::Conv(cur), Some(t)) = (l, t) {
                    *cur = t.clone();
                }
            }
        }
    }

    /// Drop everything and start over (conv state and KV are not rewindable in general).
    pub fn reset(&mut self, m: &Model) -> Result<()> {
        *self = m.new_state(self.max_ctx)?;
        Ok(())
    }
}

#[allow(dead_code)]
fn _unused(_: &Tensor) {
    let _ = D::Minus1;
}
