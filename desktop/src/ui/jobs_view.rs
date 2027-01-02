//! The commands that run in the background, above the message box: what runs and for how long, its last line, where a
//! server answers, its output and Stop. And the question before quitting ends them.
use super::{dialog::*, shell::*, *};
use basalt_desktop::jobs::{now, ran};

/// More than this many are shown when asked for.
const ROWS: usize = 3;
/// How many the question before quitting names.
const NAMED: usize = 6;
const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x84878e;

/// The command on one line.
fn line(command: &str) -> String {
    command.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An address without what every address has.
fn short(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest).trim_end_matches('/')
}

/// A small icon button of a command.
fn tool(
    cx: &Cx,
    id: String,
    symbol: &'static str,
    name: &'static str,
    f: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    let face = row()
        .size(px(26.))
        .flex_none()
        .justify_center()
        .rounded(px(7.))
        .group("job-tool")
        .hover(|d| d.bg(rgb(HOVER)))
        .child(
            icon(symbol).size(px(16.)).text_color(rgb(0x6c6f76)).group_hover("job-tool", |d| d.text_color(rgb(INK))),
        );
    action(cx, SharedString::from(id.clone()), face, f)
        .debug_selector(move || id)
        .role(accesskit::Role::Button)
        .aria_label(name)
        .tooltip(move |_, cx| cx.new(|_| Tip(name.into())).into())
}

/// Draws the window again every second while a running time is on screen.
fn each_second() -> impl IntoElement {
    #[derive(Default)]
    struct Waiting(bool);
    impl Global for Waiting {}
    let schedule = |window: &Window, cx: &mut App| {
        if std::mem::replace(&mut cx.default_global::<Waiting>().0, true) {
            return;
        }
        let window = window.window_handle();
        let timer = cx.background_executor().timer(std::time::Duration::from_secs(1));
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| {
                cx.default_global::<Waiting>().0 = false;
                let _ = window.update(cx, |_, window, _| window.refresh());
            })
        })
        .detach();
    };
    canvas(move |_, window, cx| schedule(window, cx), |_, _, _, _| {}).absolute().size_0()
}

/// What a command printed last, as a step shows output.
pub(super) fn printed(text: Div) -> Div {
    div()
        .bg(rgb(0x121315))
        .rounded(px(8.))
        .py(px(8.))
        .px(px(12.))
        .child(text.line_height(px(12.5 * 1.7)).font_family("Geist Mono"))
}

impl Desktop {
    /// The commands in the background of the open chat; None when nothing runs.
    pub(super) fn jobs_strip(&self, cx: &Cx) -> Option<Div> {
        let s = &self.s;
        let jobs = s.jobs_of(&s.chat.id);
        if jobs.is_empty() {
            return None;
        }
        let key = format!("jobs/{}", s.chat.id);
        let all = s.data(&key) == true;
        let shown = if all { jobs.len() } else { jobs.len().min(ROWS) };
        let more = (jobs.len() > ROWS).then(|| {
            let title = if all { "Show fewer".to_owned() } else { format!("{} more", jobs.len() - ROWS) };
            let face = row()
                .h(px(28.))
                .px(px(10.))
                .rounded(px(8.))
                .hover(|d| d.bg(rgb(0x1e1f23)))
                .child(label(title, 13., DIM));
            action(cx, "jobs-all", face, move |s| {
                s.cache.insert(key.clone(), json!(!all));
            })
            .debug_selector(|| "jobs-all".into())
        });
        Some(
            col()
                .debug_selector(|| "jobs".into())
                .rounded(px(12.))
                .bg(rgb(CARD))
                .p(px(4.))
                .gap(px(1.))
                .child(each_second())
                .child(
                    scroll("jobs-list")
                        .flex_initial()
                        .max_h(px(280.))
                        .gap(px(1.))
                        .children(jobs[..shown].iter().map(|j| self.job_row(j, cx))),
                )
                .children(more),
        )
    }

    fn job_row(&self, job: &V, cx: &Cx) -> Div {
        let s = &self.s;
        let id = text(&job["id"]).to_owned();
        let stopping = job["stopping"] == true;
        let tail = text(&job["tail"]);
        let key = format!("job/{}/{id}", s.chat.id);
        let open = s.data(&key) == true && !tail.is_empty();
        let command = line(text(&job["command"]));
        let last = tail.lines().last().unwrap_or_default().trim().to_owned();
        let name = SharedString::from(command.clone());
        let face = row()
            .h(px(32.))
            .pl(px(9.))
            .pr(px(8.))
            .gap(px(10.))
            .min_w_0()
            .rounded(px(8.))
            .hover(|d| d.bg(rgb(0x1e1f23)))
            .child(steps::status_hexagon(if stopping { WARN } else { GREEN }))
            // as wide as it is, up to a part of the line: the last output takes the rest
            .child(
                label(command, 13., INK)
                    .font_family("Geist Mono")
                    .flex_none()
                    .max_w(relative(0.6))
                    .truncate()
                    .debug_selector(|| "job-command".into()),
            )
            .child(row().min_w_0().flex_1().when(!open, |d| d.child(ellipsized(last, "Geist Mono", 12.5, DIM))));
        let press = {
            let key = key.clone();
            move |s: &mut State| {
                s.cache.insert(key.clone(), json!(!open));
            }
        };
        let toggle = action(cx, SharedString::from(format!("job-{id}")), face, press)
            .flex_1()
            .min_w_0()
            .debug_selector({
                let id = id.clone();
                move || format!("job-{id}")
            })
            .tooltip(move |_, cx| cx.new(|_| Tip(name.clone())).into());
        let url = job["url"].as_str().map(|url| {
            let (to, id) = (url.to_owned(), format!("job-url-{id}"));
            label(short(url).to_owned(), 13., ACCENT)
                .flex_none()
                .max_w(px(200.))
                .truncate()
                .hover(|d| d.underline())
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| cx.open_url(&to))
        });
        let (output, stop) = (id.clone(), id.clone());
        let line = row()
            .gap(px(8.))
            .pr(px(4.))
            .child(toggle)
            .children(url)
            .child(
                label(if stopping { "Stopping".into() } else { ran(job, now()) }, 12.5, DIM)
                    .flex_none()
                    .debug_selector(|| "job-time".into()),
            )
            .child(
                row()
                    .flex_none()
                    .child(tool(cx, format!("job-output-{id}"), "file", "Open the whole output", move |s| {
                        s.open_output(&output)
                    }))
                    .child(if stopping {
                        div().size(px(26.)).into_any_element()
                    } else {
                        tool(cx, format!("job-stop-{id}"), "stop", "Stop", move |s| s.stop_job(&stop))
                            .into_any_element()
                    }),
            );
        col().flex_none().min_w_0().child(line).when(open, |d| {
            d.child(
                printed(label(tail.to_owned(), 12.5, 0xc9ccd1))
                    .mx(px(4.))
                    .mt(px(2.))
                    .mb(px(4.))
                    .debug_selector(|| "job-tail".into()),
            )
        })
    }

    /// For the step that runs now: let the reply go on without its command, or stop only the command.
    pub(super) fn command_tools(&self, call: &str, cx: &Cx) -> Div {
        let (one, two) = (call.to_owned(), call.to_owned());
        row()
            .flex_none()
            .child(tool(cx, "command-aside".into(), "min", "Move to the background", move |s| {
                s.release_command(&one, false)
            }))
            .child(tool(cx, "command-stop".into(), "stop", "Stop this command", move |s| s.release_command(&two, true)))
    }

    /// Quitting ends what runs in the background, so it asks first.
    pub(super) fn quit_dialog(&self, cx: &Cx) -> Div {
        let jobs = self.s.all_jobs();
        let downloading = self.s.local_downloads_running();
        let resume = "Quitting interrupts local downloads. Resume them in Models > Downloads.";
        if jobs.is_empty() {
            let summary = if downloading { resume } else { "The download is no longer running." };
            return DialogPrompt::new("Quit Basalt?", summary, "Quit", State::quit_with_jobs).show(&self.s, cx);
        }
        let one = jobs.len() == 1;
        let title = if one {
            "A command is still running".to_owned()
        } else {
            format!("{} commands are still running", jobs.len())
        };
        let restart = self.s.restarts_after_jobs();
        let confirm = match (one, restart) {
            (true, false) => "Stop it and quit",
            (false, false) => "Stop them and quit",
            (true, true) => "Stop it and restart",
            (false, true) => "Stop them and restart",
        };
        let mut list = col().mt(px(4.)).gap(px(6.)).children(jobs.iter().take(NAMED).map(|j| {
            row().gap(px(10.)).min_w_0().child(steps::status_hexagon(GREEN)).child(ellipsized(
                line(text(&j["command"])),
                "Geist Mono",
                13.,
                INK,
            ))
        }));
        if jobs.len() > NAMED {
            list = list.child(label(format!("and {} more", jobs.len() - NAMED), 13., SOFT));
        }
        let summary = if restart { "They end when Basalt restarts." } else { "They end when Basalt quits." };
        let summary = if one { summary.replace("They end", "It ends") } else { summary.to_owned() };
        let summary = if downloading { format!("{summary} {resume}") } else { summary };
        DialogPrompt::new(title, summary, confirm, State::quit_with_jobs).child(list).show(&self.s, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Closing, Page, Panel, V, json, may_close, window_tests::window};
    use super::{line, now, short};
    use gpui::{TestAppContext, VisualTestContext, px, size};

    #[test]
    fn an_address_is_shown_without_its_scheme() {
        assert_eq!(short("http://localhost:5173/"), "localhost:5173");
        assert_eq!(short("https://127.0.0.1:5000/app"), "127.0.0.1:5000/app");
        assert_eq!(line("  cd web &&\n  npm run dev "), "cd web && npm run dev");
    }

    fn job(n: usize) -> V {
        json!({"id":format!("run-{n}"),"command":format!("npm run part-{n} -- --with-a-long-argument"),
               "started":now() - 134_000,"tail":"ready\n  Local: http://localhost:5173/","url":"http://localhost:5173/","bytes":40})
    }
    fn click(win: &mut VisualTestContext, name: &'static str) {
        let at = win.debug_bounds(name).unwrap_or_else(|| panic!("no {name} on screen")).center();
        win.simulate_click(at, Default::default());
        win.run_until_parked();
    }

    #[gpui::test]
    fn the_strip_shows_what_runs_and_acts_on_it(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Chat);
        for width in [1280., 960.] {
            win.simulate_resize(size(px(width), px(720.)));
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.chat.id = "c".into();
                    ui.s.chat.folder = json!({"id":"f","name":"shop"});
                    ui.s.chat.turns =
                        vec![json!({"role":"user","content":"go"}), json!({"role":"assistant","content":"Done."})];
                    ui.s.agent_event(&json!({"type":"jobs","chat":"c","jobs":(1..=5).map(job).collect::<Vec<_>>()}));
                    ui.sync(w, cx);
                    ui.s.outbox.clear();
                })
            });
            win.run_until_parked();
            let (strip, composer) = (win.debug_bounds("jobs").unwrap(), win.debug_bounds("chat-composer").unwrap());
            assert!(strip.bottom() <= composer.top(), "it stands above the message box");
            assert_eq!((strip.left(), strip.right()), (composer.left(), composer.right()));
            let (time, stop) = (win.debug_bounds("job-time").unwrap(), win.debug_bounds("job-stop-run-1").unwrap());
            assert!(win.debug_bounds("job-command").unwrap().size.width > px(120.), "the command can be read");
            assert!(time.right() <= stop.left() && stop.right() <= strip.right(), "nothing is cut off at {width}");
            assert!(win.debug_bounds("job-stop-run-4").is_none(), "three, and the rest on demand");
            click(win, "jobs-all");
            assert!(win.debug_bounds("job-run-5").is_some());
            click(win, "jobs-all");
            // a line opens to what the command printed last
            assert!(win.debug_bounds("job-tail").is_none());
            click(win, "job-run-2");
            assert!(win.debug_bounds("job-tail").unwrap().size.height > px(40.));
            click(win, "job-run-2");
            click(win, "job-stop-run-1");
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!(s.job("run-1").unwrap()["stopping"], true);
            });
            assert!(win.debug_bounds("job-stop-run-1").is_none(), "it is being stopped");
            click(win, "job-output-run-2");
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!((s.open_output_name(), s.panel), (Some("run-2"), Panel::Files));
            });
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.panel = Panel::Closed;
                    ui.sync(w, cx)
                })
            });
            win.run_until_parked();
        }
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.agent_event(&json!({"type":"jobs","chat":"c","jobs":[]}));
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        assert!(win.debug_bounds("jobs").is_none());
    }

    #[gpui::test]
    fn closing_the_window_asks_first_and_quits_on_the_answer(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Models);
        win.update(|w, app| {
            app.set_global(Closing(view.downgrade()));
            assert!(may_close(w, app), "nothing runs");
            view.update(app, |ui, cx| {
                ui.s.agent_event(&json!({"type":"jobs","chat":"other","jobs":[job(1), job(2)]}));
                ui.sync(w, cx)
            });
            assert!(!may_close(w, app));
        });
        win.run_until_parked();
        click(win, "prompt-cancel");
        win.update(|w, app| {
            let s = &view.read(app).s;
            assert!(s.modal.is_none() && !s.quit);
            assert!(!may_close(w, app), "it asks again the next time");
        });
        win.run_until_parked();
        win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some(basalt_desktop::jobs::QUIT)));
        assert!(win.debug_bounds("prompt-accept").is_some());
    }
}
