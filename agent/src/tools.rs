//! Running one tool call: the workspace tools through `work` (edits and commands wait for the user), helpers through
//! the loop, Salty's through its own tools.
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::agents::{self, Agent, Kind};
use crate::runloop::{run, Ctx, Decision};
use crate::turns::Turns;
use crate::work::Answer;

fn n(r: &Value, k: &str) -> f64 {
    r[k].as_f64().unwrap_or(0.0)
}

fn plural(c: usize, one: &str, many: &str) -> String {
    format!("{c} {}", if c == 1 { one } else { many })
}

/// A tool's result as the model reads it, and the short note on its row.
pub fn describe(name: &str, r: &Value) -> (String, String) {
    let text = |k: &str| r[k].as_str().unwrap_or("").to_string();
    match name {
        "read" => {
            let last = n(r, "from") + n(r, "lines") - 1.0;
            (
                format!("{} lines {}-{} of {}\n{}", text("path"), n(r, "from"), last, n(r, "total"), text("text")),
                format!("{} lines", n(r, "lines")),
            )
        }
        "search" => {
            let hits = r["hits"].as_array().cloned().unwrap_or_default();
            let t = if hits.is_empty() {
                "No matches.".to_string()
            } else {
                hits.iter()
                    .map(|h| {
                        format!(
                            "{}:{}: {}",
                            h["path"].as_str().unwrap_or(""),
                            h["line"],
                            h["text"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (t, plural(hits.len(), "hit", "hits"))
        }
        "list" => {
            let e = r["entries"].as_array().cloned().unwrap_or_default();
            let t = e
                .iter()
                .map(|x| format!("{}{}", x["path"].as_str().unwrap_or(""), if x["dir"] == true { "/" } else { "" }))
                .collect::<Vec<_>>()
                .join("\n");
            (if t.is_empty() { "Empty.".into() } else { t }, format!("{} entries", e.len()))
        }
        "edit" => (
            format!("Edited {} (+{} -{}).", text("path"), n(r, "added"), n(r, "removed")),
            format!(
                "+{} \u{2212}{} \u{b7} {}",
                n(r, "added"),
                n(r, "removed"),
                if r["auto"] == true { "applied" } else { "approved" }
            ),
        ),
        "run" => {
            let exit = match r["exit"].as_i64() {
                Some(c) => format!("exit {c}"),
                None if r["timed_out"] == true => "stopped at the time limit".into(),
                None => "ended by a signal".into(),
            };
            let secs = format!("{:.1}", n(r, "seconds"));
            (
                format!("{exit} after {secs} s\n{}", text("output")),
                format!("{exit} \u{b7} {secs} s{}", if r["auto"] == true { " \u{b7} allowed" } else { "" }),
            )
        }
        _ => (r.to_string(), String::new()),
    }
}

/// Run call `c`, whose tool turn is `t`; answers the text the model gets back.
pub async fn exec(ctx: &Arc<Ctx>, agent: &Agent, c: &Value, turns: &Arc<Turns>, t: usize) -> Result<String, String> {
    let name = c["function"]["name"].as_str().unwrap_or("");
    let Ok(args) =
        serde_json::from_str::<Value>(c["function"]["arguments"].as_str().filter(|s| !s.is_empty()).unwrap_or("{}"))
    else {
        return Ok("Error: the arguments are not valid JSON.".into());
    };
    let args = if args.is_object() { args } else { json!({}) };
    let (folder, helper) = match &agent.kind {
        Kind::Salty => {
            return crate::salty::exec(&ctx.app, &ctx.model.ep, &ctx.model.name, ctx.model.tz_min, name, &args).await
        }
        Kind::Work(f) => (f, false),
        Kind::Helper(f) => (f, true),
    };
    if helper && !matches!(name, "read" | "search" | "list") {
        return Ok("Error: the helper can only list, search and read".into());
    }
    if name == "task" {
        let sub = Turns::new(vec![json!({"role": "user", "content": args["task"].as_str().unwrap_or("")})], None);
        let h = agents::helper(folder);
        run(ctx, &sub, Some(&h), false).await;
        let (answer, steps) = sub.read(|v| {
            let last = v.iter().rev().find(|x| x["role"] == "assistant");
            let a = last
                .and_then(|x| x["content"].as_str().filter(|s| !s.is_empty()).or_else(|| x["error"].as_str()))
                .unwrap_or("The helper gave no answer.");
            (a.to_string(), v.iter().filter(|x| x["role"] == "tool").count())
        });
        turns.edit(t, |x| x["note"] = json!(plural(steps, "step", "steps")));
        return Ok(answer);
    }
    let mut result = match ctx.app.work.tool(&folder.id, name, &args).await? {
        Answer::Done(v) => v,
        Answer::Pending(p) => {
            let id = p["id"].as_str().unwrap_or("").to_string();
            let (tx, rx) = oneshot::channel();
            ctx.waiting.lock().unwrap().insert(id.clone(), tx);
            if ctx.cancel.is_cancelled() {
                ctx.decide(&id, Decision { yes: false, always: false });
            }
            turns.edit(t, |x| x["pending"] = p.clone());
            turns.flush();
            let d = rx.await.unwrap_or(Decision { yes: false, always: false });
            turns.edit(t, |x| {
                if let Some(o) = x.as_object_mut() {
                    o.remove("pending");
                }
                x["decided"] = json!(if d.yes { "approved" } else { "denied" });
            });
            turns.flush();
            let r = ctx.app.work.decide(&folder.id, &id, d.yes, d.always).await?;
            if !d.yes {
                return Ok(format!("The user denied this {}.", if name == "edit" { "edit" } else { "command" }));
            }
            r
        }
    };
    if !result.is_object() {
        result = json!({});
    }
    let (text, note) = describe(name, &result);
    turns.edit(t, |x| x["note"] = json!(note));
    Ok(text)
}
