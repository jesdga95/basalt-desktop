//! Single-worker inference thread: owns the model and one cached sequence, runs jobs in order.
use crate::model::{Model, State};
use crate::sampler::{Sampler, Sampling};
use anyhow::Result;
use std::sync::mpsc;
use tokenizers::Tokenizer;

pub const IM_END: u32 = 124900;

pub struct Job {
    pub prompt: String,
    pub sampling: Sampling,
    pub max_tokens: usize,
    pub stop: Vec<String>,
    pub events: tokio::sync::mpsc::UnboundedSender<Event>,
}

#[derive(Debug)]
pub enum Event {
    /// New decoded text.
    Text(String),
    Done {
        finish: &'static str,
        prompt_tokens: usize,
        completion_tokens: usize,
        cached_tokens: usize,
        prompt_ms: f64,
        decode_ms: f64,
    },
    Error(String),
}

pub struct Engine {
    pub tx: mpsc::Sender<Job>,
}

impl Engine {
    pub fn spawn(model: Model, tok: Tokenizer, ctx: usize) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        let mut st = model.new_state(ctx)?;
        std::thread::Builder::new().name("infer".into()).spawn(move || {
            while let Ok(job) = rx.recv() {
                if let Err(e) = run(&model, &tok, &mut st, &job) {
                    let _ = job.events.send(Event::Error(e.to_string()));
                    let _ = st.reset(&model);
                }
            }
        })?;
        Ok(Self { tx })
    }
}

pub fn encode(tok: &Tokenizer, text: &str) -> Result<Vec<u32>> {
    Ok(tok.encode(text, false).map_err(|e| anyhow::anyhow!(e))?.get_ids().to_vec())
}

fn run(model: &Model, tok: &Tokenizer, st: &mut State, job: &Job) -> Result<()> {
    let ids = encode(tok, &job.prompt)?;
    // Reuse the cached sequence: whole (the prompt extends it), or up to the checkpoint taken at the end of the
    // previous prompt (the prompt diverges inside the previous answer, e.g. its reasoning was dropped).
    let common = ids.iter().zip(&st.tokens).take_while(|(a, b)| a == b).count();
    let cached = if common == st.tokens.len() && common > 0 && common < ids.len() {
        common
    } else if let Some(cp) = st.checkpoint_pos().filter(|&cp| cp > 0 && cp <= common && cp < ids.len()) {
        st.rewind();
        cp
    } else {
        st.reset(model)?;
        0
    };
    let t0 = std::time::Instant::now();
    let mut logits = model.forward(st, &ids[cached..])?;
    st.checkpoint();
    let prompt_ms = t0.elapsed().as_secs_f64() * 1e3;
    let t1 = std::time::Instant::now();
    let mut sampler = Sampler::new(job.sampling.clone());
    let mut gen: Vec<u32> = vec![];
    let mut sent = String::new();
    let mut finish = "length";
    let mut cut = false;
    while gen.len() < job.max_tokens {
        let mut l = logits.to_vec1::<f32>()?;
        let hist: Vec<u32> = ids.iter().chain(gen.iter()).copied().collect();
        let t = sampler.sample(&mut l, &hist);
        if t == IM_END {
            finish = "stop";
            break;
        }
        gen.push(t);
        let text = tok.decode(&gen, true).map_err(|e| anyhow::anyhow!(e))?;
        // stop strings
        if let Some(p) = job.stop.iter().filter_map(|s| text.find(s.as_str())).min() {
            if p > sent.len() && job.events.send(Event::Text(text[sent.len()..p].to_string())).is_err() {
                return Ok(());
            }
            sent = text[..p].to_string();
            finish = "stop";
            cut = true;
            break;
        }
        // hold back incomplete UTF-8 and possible stop-string prefixes
        let mut end = text.len();
        if text.ends_with('\u{FFFD}') {
            end = sent.len();
        }
        let hold = job
            .stop
            .iter()
            .map(|s| (1..s.len()).rev().find(|&n| s.is_char_boundary(n) && text.ends_with(&s[..n])).unwrap_or(0))
            .max()
            .unwrap_or(0);
        end = end.saturating_sub(hold).max(sent.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end > sent.len() {
            if job.events.send(Event::Text(text[sent.len()..end].to_string())).is_err() {
                st.reset(model)?;
                return Ok(());
            }
            sent = text[..end].to_string();
        }
        if gen.len() < job.max_tokens {
            logits = model.forward(st, &[t])?;
        }
    }
    if !cut {
        let text = tok.decode(&gen, true).map_err(|e| anyhow::anyhow!(e))?;
        if text.len() > sent.len() && text.is_char_boundary(sent.len()) {
            let _ = job.events.send(Event::Text(text[sent.len()..].to_string()));
        }
    }
    let _ = job.events.send(Event::Done {
        finish,
        prompt_tokens: ids.len(),
        completion_tokens: gen.len(),
        cached_tokens: cached,
        prompt_ms,
        decode_ms: t1.elapsed().as_secs_f64() * 1e3,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const TOKENIZER: &str = "/mnt/nvme/models/salty-small/lfm3-ft/base/tokenizer.json";

    /// Token ids captured from llama.cpp (llama-server /tokenize) for the same prompts.
    #[test]
    fn tokenizer_and_template_match_llama_cpp() {
        let Ok(tok) = Tokenizer::from_file(TOKENIZER) else {
            eprintln!("skipped: tokenizer.json absent");
            return;
        };
        let p = crate::chat::render_prompt(
            &[json!({"role":"user","content":"Write a short poem about volcanic rock."})],
            &[],
            true,
        );
        assert_eq!(
            encode(&tok, &p).unwrap(),
            vec![
                124894, 124899, 5922, 207, 22497, 267, 2789, 15042, 836, 31169, 4589, 22, 124900, 207, 124899, 63514,
                207, 124901
            ]
        );
        let tools = [
            json!({"type":"function","function":{"name":"get_weather","description":"Get weather for a city","parameters":{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}}}),
        ];
        let p = crate::chat::render_prompt(
            &[json!({"role":"user","content":"What's the weather in Paris right now?"})],
            &tools,
            true,
        );
        let ids = encode(&tok, &p).unwrap();
        assert_eq!(&ids[..6], &[124894, 124899, 23630, 207, 125017, 207]);
        assert_eq!(ids.len(), 73);
    }
}
