//! Running one tool call: the workspace tools through `work` (edits and commands wait for the user), subagents through
//! the loop, Salty's through its own tools. What the mode does not allow is refused here, whatever the model tries.
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::agents::{self, Agent, Kind};
use crate::results::{describe, plural};
use crate::runloop::{run, Ctx, Decision, Held, Mode};
use crate::turns::Turns;
use crate::work::{fs, Answer, Folder};

/// Run call `c`, whose tool turn is `t`; answers the text the model gets back, of at most about `max` bytes.
pub async fn exec(
    ctx: &Arc<Ctx>,
    agent: &Agent,
    c: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Result<String, String> {
    let name = c["function"]["name"].as_str().unwrap_or("");
    let Ok(args) =
        serde_json::from_str::<Value>(c["function"]["arguments"].as_str().filter(|s| !s.is_empty()).unwrap_or("{}"))
    else {
        return Ok("Error: the arguments are not valid JSON.".into());
    };
    let args = if args.is_object() { args } else { json!({}) };
    let folder = match &agent.kind {
        Kind::Salty => return salty(ctx, agent, name, &args, turns, t).await,
        Kind::Work(f) | Kind::Sub(f) => f,
    };
    if name == agents::VIEW_TOOL && !agent.tools.iter().any(|t| t["function"]["name"] == name) {
        return Ok("Error: this model takes no images, so view_image is not available".into());
    }
    if !agent.tools.iter().any(|t| t["function"]["name"] == name) {
        return Ok(format!("Error: {} has no tool {name}", agent.name.to_lowercase()));
    }
    if let Some(why) = refused(ctx.mode(), name) {
        turns.edit(t, |x| x["note"] = json!("plan mode"));
        return Ok(format!("Error: {why}"));
    }
    match name {
        "browser" => browser(ctx, &args, turns, t, max).await,
        "task" => Ok(task(ctx, folder, &args, turns, t, max).await),
        "read" | "search" => {
            let kept = args["path"].as_str().and_then(|p| Some((p, ctx.app.outputs.find(&turns.chat(), p)?)));
            match kept {
                Some((path, file)) => output(name, &args, path, &file?, turns, t, max),
                None => workspace(ctx, folder, name, &args, turns, t, max).await,
            }
        }
        agents::JOBS_TOOL => {
            let (text, note) = crate::jobs::tool(ctx, &args, turns, max.min(ctx.settings.output_max())).await?;
            turns.edit(t, |x| x["note"] = json!(note));
            Ok(text)
        }
        // the run ends with this round, and the answer becomes this turn's result
        crate::ask::TOOL => {
            let question = crate::ask::question(&args)?;
            turns.edit(t, |x| x["ask"] = question);
            Ok(String::new())
        }
        _ => workspace(ctx, folder, name, &args, turns, t, max).await,
    }
}

/// The tools plan mode lets through: they change nothing, or (a command) ask the user every time. A tool that is not
/// here is refused, so a new one is safe until it is listed.
const PLAN_TOOLS: [&str; 8] =
    ["read", "search", "list", agents::VIEW_TOOL, "task", crate::ask::TOOL, "run", agents::JOBS_TOOL];

/// Why the mode does not let the tool run, for the model; None when it may.
fn refused(mode: Mode, name: &str) -> Option<String> {
    (mode == Mode::Plan && !PLAN_TOOLS.contains(&name))
        .then(|| format!("{name} is not available in plan mode. Nothing was changed: put the change in the plan"))
}

async fn salty(
    ctx: &Arc<Ctx>,
    agent: &Agent,
    name: &str,
    args: &Value,
    turns: &Arc<Turns>,
    t: usize,
) -> Result<String, String> {
    if name == agents::CONFIG_TOOL {
        if !agent.tools.iter().any(|t| t["function"]["name"] == name) {
            return Ok(format!("Error: no tool named {name}"));
        }
        return Ok(match crate::salty::suggest_config(&ctx.app, &ctx.model.ep, args).await {
            // the card shows the block the turn keeps
            Ok(applied) => {
                let text = crate::salty::suggested_text(args, &applied);
                turns.edit(t, |x| x["block"] = applied.block);
                text
            }
            Err(e) => format!("Error: {name} failed: {e}"),
        });
    }
    // the user's latest question widens the docs search beyond the model's query
    let asked = turns.read(|ts| {
        ts.iter().rev().find(|x| x["role"] == "user").and_then(|x| x["content"].as_str()).unwrap_or("").to_string()
    });
    crate::salty::exec(&ctx.app, &ctx.model.ep, &ctx.model.name, ctx.model.tz_min, &asked, name, args)
        .await
        .map_err(|e| format!("{name} failed: {e}"))
}

/// A subagent on its own turns: its steps show on turn `t`, and what it holds for approval is answered in the chat like
/// any other.
async fn task(ctx: &Arc<Ctx>, folder: &Folder, args: &Value, turns: &Arc<Turns>, t: usize, max: usize) -> String {
    let sub = Turns::following(vec![json!({"role": "user", "content": args["task"].as_str().unwrap_or("")})], turns, t);
    let h = agents::subagent(folder, &ctx.settings);
    run(ctx, &sub, Some(&h), false).await;
    let (answer, steps) = sub.read(|v| {
        let last = v.iter().rev().find(|x| x["role"] == "assistant");
        let part = |key: &str| last.and_then(|x| x[key].as_str()).filter(|s| !s.is_empty());
        // half an answer is not passed on as a whole one
        let a = match (part("content"), part("error")) {
            (Some(a), Some(e)) => format!("{a}\n\n[The subagent did not finish. {e}]"),
            (a, e) => a.or(e).unwrap_or("The subagent gave no answer.").to_string(),
        };
        (a, v.iter().filter(|x| x["role"] == "tool").count())
    });
    turns.edit(t, |x| x["note"] = json!(plural(steps, "step", "steps")));
    if answer.len() <= max {
        return answer;
    }
    let cut = crate::work::output::clip(&answer, max, None);
    match ctx.app.outputs.save(&turns.chat(), "task", &answer) {
        Ok(name) => {
            let rest = format!("{cut}\n[read {name} for all of it]");
            turns.edit(t, |x| x["full"] = json!(name));
            rest
        }
        Err(_) => cut,
    }
}

/// `read` or `search` in a result that was too long for the conversation, kept in `file`.
fn output(
    tool: &str,
    args: &Value,
    name: &str,
    file: &std::path::Path,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Result<String, String> {
    let n = |k: &str| args[k].as_u64().map(|v| v as usize);
    let result = if tool == "read" {
        json!(fs::read_part(file, name, n("from").unwrap_or(1), n("limit"), max)?)
    } else {
        let query = args["query"].as_str().ok_or("search needs \"query\"")?;
        json!(fs::search_in(vec![(file.to_path_buf(), name.to_string())], query, args["literal"] == true)?)
    };
    let (text, note) = describe(tool, &result, max);
    turns.edit(t, |x| x["note"] = json!(note));
    Ok(text)
}

/// Hold an edit or a command (`pending`: what the card shows, with its `id`) on turn `t` until the user decides. It
/// stays on the turn with the decision, so the step still shows what was approved or denied. A stop denies it.
async fn hold(ctx: &Arc<Ctx>, turns: &Arc<Turns>, t: usize, pending: Value) -> Result<Decision, String> {
    let id = pending["id"].as_str().unwrap_or("").to_string();
    let (tx, rx) = oneshot::channel();
    let edit = pending["kind"] == "edit" || pending["kind"] == "browser";
    ctx.waiting.lock().unwrap().insert(id.clone(), Held { edit, tx });
    if ctx.cancel.is_cancelled() {
        ctx.decide(&id, Decision::no());
    } else if edit && ctx.mode() == Mode::Plan {
        // the chat went to plan mode while the edit was worked out
        ctx.decide(&id, Decision::planning());
    }
    turns.edit(t, |x| x["pending"] = pending);
    turns.flush();
    let d = rx.await.unwrap_or_else(|_| Decision::no());
    turns.edit(t, |x| x["decided"] = json!(if d.yes { "approved" } else { "denied" }));
    turns.flush();
    turns.checkpoint(&ctx.app).map_err(|e| format!("Could not save the decision. Nothing was run. {e}"))?;
    Ok(d)
}

async fn browser(ctx: &Arc<Ctx>, args: &Value, turns: &Arc<Turns>, t: usize, max: usize) -> Result<String, String> {
    let action = crate::browser::Action::parse(args)?;
    let id = basalt_common::util::random_token();
    let pending = {
        let mut session = ctx.browser.lock().await;
        if std::mem::take(&mut session.interrupted) && !matches!(action, crate::browser::Action::Read) {
            return Ok("The user returned control. Read the page again before acting.".into());
        }
        if session.id.is_empty() {
            session.id = basalt_common::util::random_token();
        }
        let command = action.describe(session.tab.as_ref())?;
        session.target = match &action {
            crate::browser::Action::Click { target } | crate::browser::Action::Fill { target, .. } => Some(*target),
            _ => None,
        };
        session.pending = id.clone();
        json!({"kind":"browser","id":id,"command":command,"browser":session.id,"preview":session.tab.is_some()})
    };
    let decision = hold(ctx, turns, t, pending).await;
    ctx.wait_for_browser().await;
    let mut session = ctx.browser.lock().await;
    session.pending.clear();
    session.target = None;
    let d = decision?;
    if std::mem::take(&mut session.interrupted) {
        turns.edit(t, |x| x["decided"] = json!("taken_over"));
        return Ok("The user took control. The requested action was discarded. Request read to see the current page before proceeding.".into());
    }
    if !d.yes || ctx.mode() == Mode::Plan || ctx.cancel.is_cancelled() {
        return Ok(format!("Browser action denied. {}", d.reason));
    }
    tokio::select! {
        _=ctx.cancel.cancelled()=>Err("Browser stopped.".into()),
        result=tokio::time::timeout(std::time::Duration::from_secs(25),session.run(&action,max))=>
            result.map_err(|_|"Browser timed out. Reopen the page.")?
    }
}

/// A tool of the folder: done at once, or once the user approved it.
async fn workspace(
    ctx: &Arc<Ctx>,
    folder: &Folder,
    name: &str,
    args: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Result<String, String> {
    if name == "run" {
        turns.edit(t, |x| x["command"] = args["command"].clone());
        turns.checkpoint(&ctx.app)?;
    }
    let work = &ctx.app.work;
    let mut answer = work.tool(&folder.id, name, args, ctx.mode(), max)?;
    if let Answer::Pending(mut p) = answer {
        // the card says how the command is to run
        for how in ["background", "timeout"] {
            if name == "run" && !args[how].is_null() {
                p[how] = args[how].clone();
            }
        }
        let id = p["id"].as_str().unwrap_or("").to_string();
        let d = match hold(ctx, turns, t, p).await {
            Ok(d) => d,
            Err(e) => {
                let _ = work.decide(&folder.id, &id, false);
                return Err(e);
            }
        };
        answer = work.decide(&folder.id, &id, d.yes)?;
        if !d.yes {
            let what = if name == "run" { "command" } else { "edit" };
            let why = d.reason.trim();
            return Ok(if why.is_empty() {
                format!("The user denied this {what}.")
            } else {
                format!("The user denied this {what}: {why}")
            });
        }
        if let Some(p) = &d.prefix {
            work.allow(&folder.id, p)?;
        }
    }
    let result = match answer {
        // its step is written as it runs
        Answer::Run(c) => {
            return crate::jobs::run(ctx, &folder.path, &c, args, turns, t, max.min(ctx.settings.output_max())).await
        }
        Answer::Done(v) | Answer::Pending(v) => v,
    };
    // what the step shows besides its note: an edit's diff, or the picture (which the loop sends with the result)
    if name == "write" || name == "edit" {
        let e = json!({"path": result["path"], "diff": result["diff"], "added": result["added"], "removed": result["removed"]});
        turns.edit(t, |x| x["edit"] = e);
    }
    if name == agents::VIEW_TOOL {
        turns.edit(t, |x| x["image"] = result["image"].clone());
    }
    let (text, note) = describe(name, &result, max);
    turns.edit(t, |x| x["note"] = json!(note));
    Ok(text)
}
