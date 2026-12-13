mod chat;
mod engine;
#[cfg(target_arch = "aarch64")]
mod isa_arm;
#[cfg(target_arch = "x86_64")]
mod isa_x86;
mod model;
mod ops;
mod panel;
mod pool;
mod qgemm;
mod sampler;
mod server;
use anyhow::{bail, Context, Result};
use candle_core::Device;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(about = "Tiny local inference server for the Salty assistant model (LFM3 GGUF on candle)")]
struct Cli {
    /// CPU threads (0 = all cores, at most 16)
    #[arg(long, global = true, default_value_t = 0)]
    threads: usize,
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    /// Serve an OpenAI-style API on 127.0.0.1 (port chosen by the OS, printed as `port=N` on stdout).
    Serve {
        #[arg(long)]
        model: PathBuf,
        /// Bearer token file; must be readable by its owner only (mode 0600) on unix.
        #[arg(long)]
        token_file: PathBuf,
        /// tokenizer.json (default: next to the model file)
        #[arg(long)]
        tokenizer: Option<PathBuf>,
        #[arg(long, default_value_t = 8192)]
        ctx: usize,
        #[arg(long, default_value = "salty")]
        model_name: String,
        /// Use Metal (needs the `metal` cargo feature)
        #[arg(long)]
        metal: bool,
        /// Exit when stdin closes: the app that started this process keeps the pipe open while it runs, so the
        /// server never outlives it, even after a crash.
        #[arg(long)]
        stop_with_stdin: bool,
    },
    /// Greedy-generate from token ids (JSON array on stdin); prints a JSON array of ids. Used for parity tests.
    /// Teacher-forced check: stdin {"ids":[..],"ref":[..]}; prints per-position top-1 agreement and logit margins.
    Force { model: PathBuf },
    /// Benchmark: prefill `--pp` synthetic tokens, then decode `--tg` greedy tokens. Prints JSON.
    Bench {
        model: PathBuf,
        #[arg(long, default_value_t = 2048)]
        pp: usize,
        #[arg(long, default_value_t = 128)]
        tg: usize,
    },
    Gen {
        model: PathBuf,
        #[arg(long)]
        stop_eos: bool,
        #[arg(long, default_value_t = 512)]
        n: usize,
        #[arg(long, default_value_t = 8192)]
        ctx: usize,
    },
}

fn read_token(p: &std::path::Path) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(p).with_context(|| format!("token file {}", p.display()))?.permissions().mode();
        if mode & 0o077 != 0 {
            bail!("token file {} must not be accessible by group/others (mode {:o})", p.display(), mode & 0o777);
        }
    }
    let t = std::fs::read_to_string(p).with_context(|| format!("token file {}", p.display()))?.trim().to_string();
    if t.len() < 16 {
        bail!("token in {} is too short (need >= 16 chars)", p.display());
    }
    Ok(t)
}

fn device(metal: bool) -> Result<Device> {
    if metal {
        Ok(Device::new_metal(0)?)
    } else {
        Ok(Device::Cpu)
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let threads =
        if cli.threads > 0 { cli.threads } else { std::thread::available_parallelism().map_or(8, |n| n.get()).min(16) };
    if threads > 0 {
        // candle sizes its GEMM parallelism from this variable (set while still single-threaded)
        std::env::set_var("RAYON_NUM_THREADS", threads.to_string());
        pool::init(threads);
        rayon::ThreadPoolBuilder::new().num_threads(threads).build_global()?;
    }
    match cli.cmd {
        Cmd::Serve { model, token_file, tokenizer, ctx, model_name, metal, stop_with_stdin } => {
            if stop_with_stdin {
                std::thread::spawn(|| {
                    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                    std::process::exit(0);
                });
            }
            let token = read_token(&token_file)?;
            let tok_path = tokenizer.unwrap_or_else(|| model.with_file_name("tokenizer.json"));
            let tok = tokenizers::Tokenizer::from_file(&tok_path)
                .map_err(|e| anyhow::anyhow!("{}: {e}", tok_path.display()))?;
            let m = model::Model::load(&model, &device(metal)?)?;
            eprintln!("basalt-salty: {} kernels, {} threads", panel::kernels()?.name, pool::threads());
            let engine = engine::Engine::spawn(m, tok, ctx)?;
            let app = Arc::new(server::App { engine, token, model_name, ctx, counter: Default::default() });
            tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?.block_on(
                async move {
                    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
                    println!("port={}", l.local_addr()?.port());
                    use std::io::Write;
                    std::io::stdout().flush()?;
                    axum::serve(l, server::router(app)).await?;
                    anyhow::Ok(())
                },
            )?;
        }
        Cmd::Force { model } => {
            let m = model::Model::load(&model, &Device::Cpu)?;
            let v: serde_json::Value = serde_json::from_reader(std::io::stdin())?;
            let ids: Vec<u32> = serde_json::from_value(v["ids"].clone())?;
            let rf: Vec<u32> = serde_json::from_value(v["ref"].clone())?;
            let mut st = m.new_state(ids.len() + rf.len() + 8)?;
            let mut logits = m.forward(&mut st, &ids)?;
            let mut rows = vec![];
            for (i, &r) in rf.iter().enumerate() {
                let l = logits.to_vec1::<f32>()?;
                let top = sampler::argmax(&l);
                let mx = l[top as usize];
                let lse = mx + l.iter().map(|x| (x - mx).exp()).sum::<f32>().ln();
                rows.push(serde_json::json!([i, top, r, l[top as usize] - l[r as usize], l[r as usize] - lse]));
                if i + 1 < rf.len() {
                    logits = m.forward(&mut st, &[r])?;
                }
            }
            println!("{}", serde_json::Value::Array(rows));
        }
        Cmd::Bench { model, pp, tg } => {
            let m = model::Model::load(&model, &Device::Cpu)?;
            let ids: Vec<u32> = (0..pp as u32).map(|i| 1000 + (i.wrapping_mul(2654435761) >> 8) % 50000).collect();
            let mut st = m.new_state(pp + tg + 8)?;
            let t0 = std::time::Instant::now();
            let mut logits = m.forward(&mut st, &ids)?;
            let pp_s = t0.elapsed().as_secs_f64();
            let pp_prof = model::PROF.with(|p| p.replace([0.0; 8]));
            let t1 = std::time::Instant::now();
            for _ in 0..tg {
                let t = sampler::argmax(&logits.to_vec1::<f32>()?);
                logits = m.forward(&mut st, &[t])?;
            }
            let tg_s = t1.elapsed().as_secs_f64();
            eprintln!(
                "qgemm: quantize {:.2}s, dots {:.2}s (whole run)",
                qgemm::PROF_NS[0].load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e9,
                qgemm::PROF_NS[1].load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e9
            );
            let tg_prof = model::PROF.with(|p| p.get());
            eprintln!("prefill per-op seconds: qmatmul {:.2} attention {:.2} rms-norms {:.2} rope+kv {:.2} conv {:.2} residual {:.2} silu*mul {:.2} embed {:.2}", pp_prof[0], pp_prof[1], pp_prof[2], pp_prof[3], pp_prof[4], pp_prof[5], pp_prof[6], pp_prof[7]);
            eprintln!("decode per-op seconds: qmatmul {:.2} attention {:.2} rms-norms {:.2} rope+kv {:.2} conv {:.2} residual {:.2} silu*mul {:.2} embed {:.2}", tg_prof[0], tg_prof[1], tg_prof[2], tg_prof[3], tg_prof[4], tg_prof[5], tg_prof[6], tg_prof[7]);
            println!(
                "{{\"pp\":{pp},\"pp_tps\":{:.2},\"tg\":{tg},\"tg_tps\":{:.2}}}",
                pp as f64 / pp_s,
                tg as f64 / tg_s
            );
        }
        Cmd::Gen { model, stop_eos, n, ctx } => {
            let t0 = std::time::Instant::now();
            let m = model::Model::load(&model, &Device::Cpu)?;
            eprintln!("loaded in {:?}", t0.elapsed());
            let ids: Vec<u32> = serde_json::from_reader(std::io::stdin())?;
            let mut st = m.new_state(ctx)?;
            let t1 = std::time::Instant::now();
            let mut logits = m.forward(&mut st, &ids)?;
            eprintln!("prefill {} toks {:?}", ids.len(), t1.elapsed());
            let mut out = vec![];
            let t2 = std::time::Instant::now();
            for _ in 0..n {
                let v = logits.to_vec1::<f32>()?;
                let (mut bi, mut bv) = (0, f32::MIN);
                for (i, &x) in v.iter().enumerate() {
                    if x > bv {
                        bv = x;
                        bi = i;
                    }
                }
                if stop_eos && bi as u32 == engine::IM_END {
                    break;
                }
                out.push(bi as u32);
                logits = m.forward(&mut st, &[bi as u32])?;
            }
            eprintln!("decode {} toks {:?}", n, t2.elapsed());
            println!("{}", serde_json::to_string(&out)?);
        }
    }
    Ok(())
}
