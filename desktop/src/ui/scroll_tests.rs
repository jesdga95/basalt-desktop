//! Scrolls every long view a frame at a time and measures what each frame costs the UI thread. The test windows have
//! no display and no real fonts, so the numbers leave out glyph shaping, the GPU and frame pacing.
//!
//! `BASALT_SCROLL_FRAMES=600 cargo test --profile desktop -p basalt-desktop scroll_tests -- --nocapture --test-threads=1`
//! prints a table; the suite runs a short pass with loose limits on time and close
//! ones on the work, which does not depend on the machine.
use super::{Desktop, Page, Panel, ServerTab, V, frames, json, window_tests::window};
use base64::{Engine, engine::general_purpose::STANDARD};
use gpui::{Entity, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const TURNS: usize = 300;

fn code(lines: usize, seed: usize) -> String {
    (0..lines)
        .map(|n| format!("    let value_{seed}_{n} = compute(&state.items[{n}], \"label {}\", {n} * 3)?;\n", n % 17))
        .collect()
}

/// A picture as the composer attaches it.
fn picture(n: u32) -> V {
    let mut png = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::from_fn(640, 400, |x, y| {
        let noise = x.wrapping_mul(2654435761).wrapping_add(y.wrapping_mul(40503)).wrapping_add(n) >> 7;
        ::image::Rgba([noise as u8, (noise >> 8) as u8, (x + n) as u8, 255])
    })
    .write_to(&mut png, ::image::ImageFormat::Png)
    .unwrap();
    let bytes = png.into_inner();
    let url = format!("data:image/png;base64,{}", STANDARD.encode(&bytes));
    json!({"name":format!("shot-{n}.png"),"size":bytes.len(),"image":url})
}

fn answer(n: usize) -> String {
    let prose = "The scheduler keeps every expert that fits on the card and streams the rest, so a longer prompt only \
                 changes how much is read in one step. See `src/engine/scheduler.cpp` and the [notes](https://example.org/notes).";
    let mut out =
        format!("## Step {n}\n\n{prose}\n\n- **First**, read the header.\n- Then `map` the weights.\n- {prose}\n\n");
    match n % 5 {
        0 => out.push_str(&format!("```rust\n{}```\n\n", code(60, n))),
        1 => {
            out.push_str("| Model | Context | Speed |\n|---|---|---|\n");
            for row in 0..12 {
                out.push_str(&format!("| Model {row} | {}K | {} tok/s |\n", 8 << (row % 5), 40 + row * 7));
            }
            out.push('\n');
        }
        2 => out.push_str(&format!("> {prose}\n\n1. One\n2. Two\n3. {prose}\n\n")),
        _ => out.push_str(&format!("{prose}\n\n{prose}\n\n")),
    }
    out + prose
}

fn conversation() -> Vec<V> {
    let mut turns = vec![];
    for n in 0..TURNS {
        let mut question =
            json!({"role":"user","content":format!("Question {n}: what does the scheduler do here, and why?")});
        if n % 25 == 4 {
            question["files"] = json!([picture(n as u32)]);
        }
        turns.push(question);
        if n % 3 == 0 {
            let id = format!("call-{n}");
            turns.push(json!({"role":"assistant","reasoning":"Look at the file first.","content":"","tool_calls":[
                {"id":id,"function":{"name":"read","arguments":"{\"path\":\"src/engine/scheduler.cpp\"}"}}]}));
            turns.push(json!({"role":"tool","tool_call_id":id,"content":code(200, n)}));
        }
        let text =
            if n == TURNS - 10 { format!("The whole file:\n\n```rust\n{}```\n", code(3000, n)) } else { answer(n) };
        turns.push(
            json!({"role":"assistant","reasoning":"Think about it.","content":text,"stats":"412 tokens · 96 tok/s"}),
        );
    }
    turns
}

pub(super) fn chat(ui: &mut Desktop) {
    let s = &mut ui.s;
    s.machine = json!({"id":"one","name":"Studio","kind":"local"});
    s.server = json!({"state":"running","pid":7});
    s.frame =
        json!({"engine":{"model":"qwen4","max_context":262144},"models":[{"id":"qwen4","status":{"value":"loaded"}}]});
    s.chat.id = "long".into();
    s.chat.title = "The scheduler".into();
    s.chat.folder = json!({"id":"f7","name":"project-7","path":"/work/project-7"});
    s.chat.turns = conversation();
    let folder =
        |n: usize| json!({"id":format!("f{n}"),"name":format!("project-{n}"),"path":format!("/work/project-{n}")});
    s.set_folders((0..50).map(folder).collect());
    s.set_chats(
        (0..2000)
            .map(|n| json!({"id":format!("c{n}"),"title":format!("Chat {n} about the engine"),"folder":folder(n % 50),"seq":1,
                "streaming":n % 400 == 0,"waiting":n % 800 == 0}))
            .collect(),
    );
}

pub(super) fn models(ui: &mut Desktop) {
    let s = &mut ui.s;
    let catalog: Vec<V> = (0..80)
        .map(|n| {
            json!({"id":format!("m{n}"),"name":format!("Model {n} 35B A3B"),"repo":format!("o/m{n}"),"input":["text","image"],
                "maxContext":262144,"pack":format!("https://huggingface.co/o/m{n}"),
                "packs":[format!("Model-{n}-NVFP4.basalt"),format!("Model-{n}-MXFP8.basalt")]})
        })
        .collect();
    let speeds: Vec<V> = (0..80).map(|n| json!({"model":format!("m{n}"),"quant":"NVFP4","tps":40 + n * 3})).collect();
    let local: Vec<V> = (0..12)
        .map(|n| json!({"model":format!("m{n}"),"path":format!("/m/{n}.basalt"),"file":format!("Model-{n}-NVFP4.basalt"),"size":2.1e10}))
        .collect();
    s.models = json!({"configured":{},"local":local,"catalog":{"models":catalog}});
    s.cache.insert("/m/v1/speeds".into(), json!({"speeds":speeds}));
    s.hardware = json!({"gpus":[{"index":0,"name":"NVIDIA GeForce RTX 5090","vram_mib":32607}]});
}

fn fit(n: usize) -> V {
    json!({"file":format!("Model-{n}-NVFP4.basalt"),"entry":{"gpu-mode":"single"},"memory":{"verdict":"fits","context":262144,
        "cards":[{"role":"main","total":3.0e10,"experts":{"count":560}}]}})
}

fn log_line(n: usize) -> V {
    json!({"id":n,"source":if n.is_multiple_of(9) { "manager" } else { "engine" },
        "text":format!("[{n:06}] slot 0: prompt 8192 tokens, prefill 31022.4 tok/s, decode 212.7 tok/s, accepted 71.2% of the draft")})
}

struct Bench<'a, 'b> {
    view: Entity<Desktop>,
    win: &'a mut VisualTestContext,
    name: &'b str,
    at: Point<Pixels>,
}

/// What one view may cost per frame: the median in the suite's unoptimized build, and the most of each counted thing.
struct Limits<'a> {
    median_ms: f64,
    counts: &'a [(&'static str, usize)],
}

fn frames_wanted() -> Option<usize> {
    std::env::var("BASALT_SCROLL_FRAMES").ok()?.parse().ok()
}

impl Bench<'_, '_> {
    fn wheel(&mut self, delta: f32) {
        self.win.simulate_event(ScrollEvent {
            position: self.at,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            ..Default::default()
        });
    }

    /// Scrolls away from where the view is, then back and forth. Before a scroll frame `tick` may change the data: that
    /// draws a frame of its own, which is measured apart.
    fn run(&mut self, away: f32, limits: Limits, mut tick: impl FnMut(usize, &mut Desktop) -> bool) {
        self.wheel(away);
        let wanted = frames_wanted().unwrap_or(24);
        let (mut scrolled, mut changed) = (Samples::default(), Samples::default());
        frames::take();
        for n in 0..wanted {
            let started = Start::now();
            let drawn = self.win.update(|w, app| {
                self.view.update(app, |ui, cx| {
                    let drawn = tick(n, ui);
                    if drawn {
                        ui.sync(w, cx);
                    }
                    drawn
                })
            });
            if drawn {
                changed.add(started);
            }
            // a fling, then slow steps of a few pixels
            let step = if n % 40 < 30 { 90. } else { 2.4 };
            let step = if (n / 60) % 2 == 0 { step } else { -step } * away.signum();
            let started = Start::now();
            self.wheel(step);
            scrolled.add(started);
        }
        for (kind, samples) in [("scroll", scrolled), ("data", changed)] {
            samples.check(&format!("{} {kind}", self.name), &limits);
        }
    }
}

/// How long this thread has run on a processor, which leaves out the waits for one on a busy machine.
fn on_processor() -> Duration {
    let read = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    Duration::from_nanos(read.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or_default())
}

struct Start(Instant, Duration);
impl Start {
    fn now() -> Self {
        Self(Instant::now(), on_processor())
    }
}

/// Milliseconds of each frame in whole, in sync, render, layout and paint, and on the processor, and the most of each counted thing.
#[derive(Default)]
struct Samples {
    times: [Vec<f64>; 6],
    most: BTreeMap<&'static str, usize>,
}

impl Samples {
    fn add(&mut self, started: Start) {
        let (total, cpu) = (started.0.elapsed(), on_processor().saturating_sub(started.1));
        let (sync, frame, counts) = frames::take();
        for (all, one) in self.times.iter_mut().zip([total, sync, frame.render, frame.layout, frame.paint, cpu]) {
            all.push(one.as_secs_f64() * 1e3);
        }
        for (what, n) in counts {
            let seen = self.most.entry(what).or_default();
            *seen = n.max(*seen);
        }
    }

    fn check(mut self, name: &str, limits: &Limits) {
        let count = self.times[0].len();
        if count == 0 {
            return;
        }
        for all in &mut self.times {
            all.sort_by(f64::total_cmp);
        }
        let at = |i: usize, q: f64| self.times[i][((count - 1) as f64 * q).round() as usize];
        if frames_wanted().is_some() {
            let line = |i| [0.5, 0.95, 0.99, 1.].map(|q| format!("{:7.2}", at(i, q))).join(" ");
            let [sync, render, layout, paint] = [1, 2, 3, 4].map(|i| at(i, 0.5));
            println!(
                "{name:<34} median, p95, p99, worst: {} | processor {} | sync {sync:.2} render {render:.2} \
                 layout {layout:.2} paint {paint:.2} | {:?}",
                line(0),
                line(5),
                self.most
            );
            return;
        }
        // where the system tells it, the time on a processor: a busy computer makes no frame slower than it is
        let took = if at(5, 0.5) > 0. { at(5, 0.5) } else { at(0, 0.5) };
        assert!(took < limits.median_ms, "{name}: a frame takes {took:.1} ms");
        for (what, limit) in limits.counts {
            let seen = self.most.get(what).copied().unwrap_or_default();
            assert!(seen <= *limit, "{name}: {seen} {what} in one frame, over {limit}");
        }
    }
}

fn bench<'a, 'b>(
    cx: &'a mut TestAppContext,
    name: &'b str,
    page: Page,
    at: (f32, f32),
    fill: impl FnOnce(&mut Desktop),
) -> Bench<'a, 'b> {
    let (view, win) = window(cx, page);
    win.simulate_resize(size(px(1440.), px(900.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            fill(ui);
            ui.s.outbox.clear();
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    win.simulate_mouse_move(point(px(at.0), px(at.1)), None, Default::default());
    Bench { view, win, name, at: point(px(at.0), px(at.1)) }
}

#[gpui::test]
fn long_conversation(cx: &mut TestAppContext) {
    let limits = Limits {
        median_ms: 400.,
        counts: &[("rows", 60), ("blocks", 40), ("markdown parses", 4), ("image decodes", 1), ("outlines", 0)],
    };
    bench(cx, "conversation", Page::Chat, (800., 300.), chat).run(4000., limits, |_, _| false);
}

#[gpui::test]
fn conversation_inside_a_huge_code_block(cx: &mut TestAppContext) {
    let limits = Limits {
        median_ms: 400.,
        counts: &[("rows", 60), ("blocks", 40), ("markdown parses", 4), ("image decodes", 1), ("outlines", 0)],
    };
    bench(cx, "conversation, huge block", Page::Chat, (800., 300.), chat).run(30000., limits, |_, _| false);
}

/// Everything is selected: what is on screen is painted with it, and no more is laid out for that.
#[gpui::test]
fn conversation_all_selected(cx: &mut TestAppContext) {
    let limits = Limits {
        median_ms: 400.,
        counts: &[("rows", 60), ("blocks", 40), ("markdown parses", 4), ("image decodes", 1), ("outlines", 0)],
    };
    let mut bench = bench(cx, "conversation, all selected", Page::Chat, (800., 300.), chat);
    bench.win.update(|_, app| bench.view.read(app).selecting[0].select_all());
    bench.run(4000., limits, |_, _| false);
    let started = Instant::now();
    let text = bench.win.update(|_, app| bench.view.update(app, |ui, cx| ui.selected_text(true, cx))).unwrap();
    if frames_wanted().is_some() {
        println!("copying all of it: {:.1} ms, {} KB", started.elapsed().as_secs_f64() * 1e3, text.len() / 1000);
    }
    assert!(text.starts_with("Question 0") && text.matches("## Step").count() == TURNS - 1);
}

/// A chat is measured whole when it opens. Its code is read for its colours only where it shows.
#[gpui::test]
fn a_long_chat_opens_without_reading_all_its_code(cx: &mut TestAppContext) {
    frames::take();
    bench(cx, "opening", Page::Chat, (800., 300.), chat);
    let (_, _, counts) = frames::take();
    let count = |what| counts.get(what).copied().unwrap_or_default();
    assert!(count("rows") > TURNS && count("code reads") < 20, "{counts:?}");
}

fn stream(n: usize, ui: &mut Desktop, text: &mut String) {
    text.push_str(if n % 12 == 11 { "scheduler.\n\n" } else { "the `scheduler` reads " });
    let last = ui.s.chat.turns.len() - 1;
    ui.s.receive(json!({"event":"agent:event","data":{"chat":"long","type":"turns","from":last,"len":last + 1,
        "turns":[{"role":"assistant","content":text}]}}));
}

#[gpui::test]
fn conversation_while_a_reply_streams(cx: &mut TestAppContext) {
    let mut bench = bench(cx, "conversation, streaming", Page::Chat, (800., 300.), |ui| {
        chat(ui);
        ui.s.chat.streaming = true;
    });
    let mut text = answer(0);
    bench.run(
        4000.,
        Limits {
            median_ms: 400.,
            counts: &[("rows", 80), ("blocks", 40), ("markdown parses", 4), ("image decodes", 1), ("outlines", 1)],
        },
        move |n, ui| {
            stream(n, ui, &mut text);
            true
        },
    );
}

#[gpui::test]
fn sidebar_with_many_projects_while_replies_stream(cx: &mut TestAppContext) {
    let limits = || Limits { median_ms: 400., counts: &[("rows", 90), ("draws", 2), ("blocks", 40)] };
    let mut text = answer(0);
    let mut list = bench(cx, "sidebar, streaming", Page::Chat, (120., 500.), |ui| {
        chat(ui);
        ui.s.chat.streaming = true;
    });
    list.run(4000., limits(), |n, ui| {
        stream(n, ui, &mut text);
        true
    });
    // all chats of a project of its own length
    let mut list = bench(cx, "sidebar, 2000 chats shown", Page::Chat, (120., 500.), |ui| {
        chat(ui);
        for group in 0..50 {
            ui.s.toggle_whole(group);
        }
    });
    list.run(30000., limits(), |_, _| false);
}

#[gpui::test]
fn models_page_while_fits_arrive(cx: &mut TestAppContext) {
    let limits = Limits { median_ms: 400., counts: &[("model rows", 40)] };
    bench(cx, "models, fits arriving", Page::Models, (700., 500.), models).run(-1500., limits, |n, ui| {
        if n % 4 == 0 {
            ui.s.plans.answers.insert(format!("m{}", (n / 4) % 80), fit((n / 4) % 80));
        }
        n % 4 == 0
    });
}

#[gpui::test]
fn engine_log(cx: &mut TestAppContext) {
    let limits = Limits { median_ms: 400., counts: &[("rows", 60)] };
    bench(cx, "engine log", Page::Engine, (800., 400.), |ui| {
        ui.s.open_tab(ServerTab::Log);
        ui.s.logs = (0..2000).map(log_line).collect();
    })
    .run(4000., limits, |n, ui| {
        if n % 6 == 0 {
            ui.s.receive(json!({"event":"stream:message","data":{"type":"log","lines":[log_line(2000 + n)]}}));
        }
        n % 6 == 0
    });
}

#[gpui::test]
fn file_tree(cx: &mut TestAppContext) {
    let limits = Limits { median_ms: 400., counts: &[("rows", 120)] };
    bench(cx, "file tree", Page::Chat, (1250., 500.), |ui| {
        chat(ui);
        ui.s.panel = Panel::Files;
        let entries: Vec<V> = (0..5000).map(|n| json!({"path":format!("module_{n:04}.rs"),"dir":false})).collect();
        ui.s.cache.insert("tree".into(), json!({"entries":entries}));
    })
    .run(-4000., limits, |_, _| false);
}

#[gpui::test]
fn huge_file(cx: &mut TestAppContext) {
    let limits = Limits { median_ms: 400., counts: &[("input shapings", 0), ("rows", 60)] };
    bench(cx, "file viewer", Page::Chat, (1250., 500.), |ui| {
        chat(ui);
        ui.s.panel = Panel::Files;
        ui.s.fields.insert("view-path", "src/lib.rs".into());
        ui.s.project.viewer_generation += 1;
        ui.s.cache.insert("viewer".into(), json!({"text":code(20000, 1)}));
    })
    .run(-4000., limits, |_, _| false);
}

#[gpui::test]
fn open_diff(cx: &mut TestAppContext) {
    let limits = Limits { median_ms: 400., counts: &[("rows", 120)] };
    bench(cx, "diff", Page::Chat, (1250., 500.), |ui| {
        chat(ui);
        ui.s.panel = Panel::Changes;
        let files: Vec<V> =
            (0..100).map(|n| json!({"path":format!("src/file_{n}.rs"),"code":"M","added":9,"removed":2})).collect();
        ui.s.cache.insert("git".into(), json!({"branch":"main","staged":[],"unstaged":files,"head":true}));
        ui.s.toggle_diff("unstaged", "src/file_1.rs");
        let diff: String =
            code(4000, 2).lines().enumerate().map(|(n, l)| format!("{}{l}\n", ["+", "-", " "][n % 3])).collect();
        ui.s.cache.insert("diff/unstaged/src/file_1.rs".into(), json!({"diff":format!("@@ -1 +1 @@\n{diff}")}));
    })
    .run(-4000., limits, |_, _| false);
}

#[gpui::test]
fn config_editor(cx: &mut TestAppContext) {
    let limits = Limits { median_ms: 400., counts: &[("input shapings", 0), ("highlights", 0)] };
    bench(cx, "config editor", Page::Engine, (800., 400.), |ui| {
        ui.s.open_tab(ServerTab::Config);
        let models: Vec<V> = (0..400)
            .map(|n| json!({"alias":format!("m{n}"),"model":format!("/m/{n}.basalt"),"context":262144,"kv":"int8"}))
            .collect();
        let text = serde_json::to_string_pretty(&json!({"models":models})).unwrap();
        ui.s.config = json!({"text":text,"path":"/m/basalt_config.json"});
        ui.s.fields.insert("settings-draft", text);
    })
    .run(-2000., limits, |_, _| false);
}

fn chat_with(cx: &mut TestAppContext, turns: Vec<V>) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "c".into();
            ui.s.chat.folder = json!({"id":"work"});
            ui.s.chat.turns = turns;
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    (view, win)
}

fn turn_wheel(win: &mut VisualTestContext, at: Point<Pixels>, delta: f32) {
    win.simulate_mouse_move(at, None, Default::default());
    let delta = ScrollDelta::Pixels(point(px(0.), px(delta)));
    win.simulate_event(ScrollEvent { position: at, delta, ..Default::default() });
}

/// An edited question keeps the focus and takes what is typed while it is scrolled out of the window, and a box
/// inside a turn is where the reader left it when the turn comes back.
#[gpui::test]
#[cfg_attr(not(debug_assertions), ignore = "GPUI records element bounds only in debug builds")]
fn a_turn_off_screen_keeps_its_focus_and_its_scrolled_box(cx: &mut TestAppContext) {
    let mut turns = vec![
        json!({"role":"user","content":"Read it."}),
        json!({"role":"assistant","content":"","tool_calls":[{"id":"r","function":{"name":"read","arguments":"{\"path\":\"a.rs\"}"}}]}),
        json!({"role":"tool","tool_call_id":"r","content":code(50, 0)}),
        json!({"role":"assistant","content":"Done."}),
    ];
    turns.extend(
        (0..20)
            .flat_map(|n| [json!({"role":"user","content":"Next"}), json!({"role":"assistant","content":answer(n)})]),
    );
    let (view, win) = chat_with(cx, turns);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.cache.insert("work/false/c/1".into(), json!(true));
            ui.s.cache.insert("work/false/c/1/0".into(), json!(true));
            ui.s.begin_edit(false, 0);
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    // a chat opens at its end
    let composer = win.debug_bounds("chat-composer").unwrap();
    let page = point(composer.center().x, composer.top() - px(30.));
    turn_wheel(win, page, 100000.);
    let inside = win.debug_bounds("activity-detail").unwrap().center();
    turn_wheel(win, inside, -60.);
    let offset = |win: &mut VisualTestContext| {
        win.update(|_, app| view.read(app).streams[0].opened("work/false/c/1/0").offset().y)
    };
    assert_eq!(offset(win), px(-60.));
    // past the end of the box, the page scrolls
    turn_wheel(win, page, -3000.);
    assert!(win.update(|_, app| view.read(app).transcripts[0].offset().y) < px(-2000.));
    win.simulate_keystrokes("x");
    win.update(|_, app| assert_eq!(view.read(app).s.field("edit-message"), "Read it.x"));
    turn_wheel(win, page, 100000.);
    assert_eq!(offset(win), px(-60.));
}

/// Turns that change while they are off screen change the scroll range at once.
#[gpui::test]
fn turns_that_change_off_screen_are_measured_again(cx: &mut TestAppContext) {
    let turns: Vec<_> = (0..20)
        .flat_map(|n| [json!({"role":"user","content":"Next"}), json!({"role":"assistant","content":answer(n)})])
        .collect();
    let (view, win) = chat_with(cx, turns.clone());
    let range = |win: &mut VisualTestContext| win.update(|_, app| view.read(app).transcripts[0].max_offset().y);
    let before = range(win);
    let change = |win: &mut VisualTestContext, content: String| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.chat.turns[39] = json!({"role":"assistant","content":content});
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
    };
    change(win, format!("{}\n\n~~~\n{}~~~\n", answer(19), code(100, 1)));
    let longer = range(win);
    // the code, the bar under it and the gap before it
    assert!(longer - before > px(100. * 20.8) && longer - before < px(100. * 20.8 + 120.), "{before} to {longer}");
    change(win, answer(19));
    assert_eq!(range(win), before);
}

/// A message of several lines makes the text field grow and moves the end of the chat. Whoever was at the end still
/// is, so what is sent and its reply come into view. Whoever scrolled up stays where he reads.
#[gpui::test]
fn a_chat_follows_its_end_after_the_text_field_grew(cx: &mut TestAppContext) {
    let turns: Vec<_> = (0..20)
        .flat_map(|n| [json!({"role":"user","content":"Next"}), json!({"role":"assistant","content":answer(n)})])
        .collect();
    let (view, win) = chat_with(cx, turns);
    let type_text = |win: &mut VisualTestContext, text: &str| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.fields.insert("message", text.into());
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
    };
    let send = |win: &mut VisualTestContext| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.fields.insert("message", String::new());
                ui.s.chat.turns.push(json!({"role":"user","content":"One\nTwo\nThree"}));
                ui.s.chat.streaming = true;
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
    };
    let left = |win: &mut VisualTestContext| {
        win.update(|_, app| {
            let handle = &view.read(app).transcripts[0];
            handle.max_offset().y + handle.offset().y
        })
    };
    assert!(left(win) <= px(1.), "a chat opens at its end");
    type_text(win, "One\nTwo\nThree\nFour");
    assert!(left(win) > px(20.), "the field grew: {}", left(win));
    send(win);
    assert!(left(win) <= px(1.), "{} below the end of the view", left(win));

    let composer = win.debug_bounds("chat-composer").unwrap();
    turn_wheel(win, point(composer.center().x, composer.top() - px(30.)), 600.);
    let up = left(win);
    assert!(up > px(500.));
    type_text(win, "One\nTwo\nThree\nFour");
    send(win);
    assert!(left(win) > px(500.), "the reader was moved from {up} to {}", left(win));
}
