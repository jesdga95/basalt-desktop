//! Token sampling: greedy, or temperature / top-k / top-p with a repetition penalty.
#[derive(Debug, Clone)]
pub struct Sampling {
    pub temperature: f32,
    pub top_k: usize,
    pub top_p: f32,
    pub repeat_penalty: f32,
    pub seed: u64,
}

impl Default for Sampling {
    /// Defaults from the model's generation_config (temp 0.1, top_k 50, repetition penalty 1.1).
    fn default() -> Self {
        Self { temperature: 0.1, top_k: 50, top_p: 1.0, repeat_penalty: 1.1, seed: 0 }
    }
}

pub struct Sampler {
    cfg: Sampling,
    rng: u64,
}

const PENALTY_WINDOW: usize = 64;

impl Sampler {
    pub fn new(cfg: Sampling) -> Self {
        let rng = cfg.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
        Self { cfg, rng: rng | 1 }
    }
    fn next_f32(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn sample(&mut self, logits: &mut [f32], history: &[u32]) -> u32 {
        if self.cfg.repeat_penalty != 1.0 {
            let start = history.len().saturating_sub(PENALTY_WINDOW);
            for &t in &history[start..] {
                let l = &mut logits[t as usize];
                *l = if *l > 0.0 { *l / self.cfg.repeat_penalty } else { *l * self.cfg.repeat_penalty };
            }
        }
        if self.cfg.temperature <= 0.0 {
            return argmax(logits);
        }
        let mut idx: Vec<u32> = (0..logits.len() as u32).collect();
        let k = if self.cfg.top_k == 0 { logits.len() } else { self.cfg.top_k.min(logits.len()) };
        idx.select_nth_unstable_by(k - 1, |&a, &b| logits[b as usize].total_cmp(&logits[a as usize]));
        idx.truncate(k);
        idx.sort_unstable_by(|&a, &b| logits[b as usize].total_cmp(&logits[a as usize]));
        let max = logits[idx[0] as usize];
        let mut p: Vec<f32> = idx.iter().map(|&i| ((logits[i as usize] - max) / self.cfg.temperature).exp()).collect();
        let sum: f32 = p.iter().sum();
        p.iter_mut().for_each(|x| *x /= sum);
        if self.cfg.top_p < 1.0 {
            let mut c = 0.0;
            let mut keep = p.len();
            for (i, x) in p.iter().enumerate() {
                c += x;
                if c >= self.cfg.top_p {
                    keep = i + 1;
                    break;
                }
            }
            p.truncate(keep);
            let s: f32 = p.iter().sum();
            p.iter_mut().for_each(|x| *x /= s);
        }
        let r = self.next_f32();
        let mut c = 0.0;
        for (i, x) in p.iter().enumerate() {
            c += x;
            if r < c {
                return idx[i];
            }
        }
        idx[p.len() - 1]
    }
}

pub fn argmax(v: &[f32]) -> u32 {
    let (mut bi, mut bv) = (0usize, f32::NEG_INFINITY);
    for (i, &x) in v.iter().enumerate() {
        if x > bv {
            bv = x;
            bi = i;
        }
    }
    bi as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn greedy_and_topk() {
        let mut s = Sampler::new(Sampling { temperature: 0.0, repeat_penalty: 1.0, ..Default::default() });
        assert_eq!(s.sample(&mut [0.1, 2.0, 1.0], &[]), 1);
        let mut s = Sampler::new(Sampling { temperature: 1.0, top_k: 1, repeat_penalty: 1.0, ..Default::default() });
        assert_eq!(s.sample(&mut [0.1, 2.0, 1.0], &[]), 1);
        let mut s = Sampler::new(Sampling { temperature: 0.0, repeat_penalty: 2.0, ..Default::default() });
        assert_eq!(s.sample(&mut [0.1, 2.0, 1.5], &[1]), 2);
    }
}
