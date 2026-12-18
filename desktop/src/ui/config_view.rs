use super::{shell::*, *};

impl Desktop {
    pub(super) fn config_dialog(&self, review: bool, cx: &Cx) -> Div {
        let s = &self.s;
        let check = s.data("check");
        let saving = s.data("config-busy") == true;
        let mut body = col().w_full().min_h_0().gap(px(16.));
        if review {
            body = body.child(self.config_diff(cx));
        } else {
            body = body.child(self.field("config").measure("config-editor", cx));
        }
        let actions = dialog_footer().measure("config-footer", cx);
        if saving {
            return body.child(actions.child(dialog_disabled("Saving…")));
        }
        let ask = control("hex", "Ask Salty").measure("config-ask", cx);
        let mut actions = actions
            .child(if s.model().is_empty() {
                ask.id("config-ask")
                    .opacity(0.34)
                    .tooltip(|_, cx| cx.new(|_| Tip("Start a model to ask Salty".into())).into())
                    .into_any_element()
            } else {
                action(cx, "config-ask", ask, State::ask_config).into_any_element()
            })
            .child(div().flex_1());
        if review {
            actions = actions.child(action(
                cx,
                "config-edit",
                dialog_cancel_style("Edit config").measure("config-edit", cx),
                State::revise_config,
            ));
        }
        if !review || check["error"].is_string() {
            actions = actions.child(action(
                cx,
                "config-check",
                dialog_accept(if review { "Try again" } else { "Check" }).measure("config-check", cx),
                State::check_config,
            ));
        } else if s.can_save_config() && s.data("engine-busy") != true {
            let title = if s.server["state"] == "running" { "Save and restart" } else { "Save" };
            actions = actions.child(action(
                cx,
                "config-save",
                dialog_accept(title).measure("config-save", cx),
                State::save_config,
            ));
        }
        body.child(actions)
    }

    fn config_diff(&self, cx: &Cx) -> Stateful<Div> {
        let check = self.s.data("check");
        let diff = text(&check["diff"]);
        let mut view = scroll("config-diff")
            .flex_initial()
            .max_h(px(410.))
            .py(px(10.))
            .bg(rgb(0x121315))
            .rounded(px(8.))
            .measure("config-diff", cx);
        if check.is_null() {
            return view.child(
                row().gap(px(8.)).px(px(16.)).child(steps::spinner(self.started.elapsed().as_secs_f32())).child(label(
                    "Checking config…",
                    14.,
                    SOFT,
                )),
            );
        }
        if let Some(error) = check["error"].as_str() {
            return view.child(label(error.to_owned(), 14., RED).px(px(16.)));
        }
        for problem in list(&check["problems"]) {
            let at = text(&problem["at"]);
            let message = text(&problem["message"]);
            view = view.child(
                label(format!("{at}  {message}").trim().to_owned(), 14., RED).px(px(16.)).mb(px(6.)).flex_none(),
            );
        }
        if diff.is_empty() {
            return view.when(check["valid"] == true, |d| d.child(label("No changes to save.", 14., SOFT).px(px(16.))));
        }
        let multiple = diff.lines().filter(|l| l.starts_with("@@")).nth(1).is_some();
        view.children(
            diff_rows(diff)
                .filter(|line| multiple || !line.starts_with("@@"))
                .map(|line| diff_line(line).font_family("Geist Mono")),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Page, Panel, ServerTab, V, json, window_tests::window};
    use gpui::{Focusable, TestAppContext, VisualTestContext, px, size};

    fn click(win: &mut VisualTestContext, name: &'static str) {
        let target = win.debug_bounds(name).unwrap_or_else(|| panic!("Missing {name}"));
        win.simulate_click(target.center(), Default::default());
        win.run_until_parked();
    }

    #[gpui::test]
    fn ask_salty_waits_for_a_model_without_moving_the_editor_or_diff(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Engine);
        win.simulate_resize(size(px(1000.), px(680.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.edit_config("{}".into());
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        for (mode, selector) in [("config", "config-editor"), ("config-review", "config-diff")] {
            if mode == "config-review" {
                click(win, "config-check");
            }
            let before = win.debug_bounds(selector).unwrap();
            let footer = win.debug_bounds("config-footer").unwrap();
            click(win, "config-ask");
            assert_eq!(win.debug_bounds(selector), Some(before));
            assert_eq!(win.debug_bounds("config-footer"), Some(footer));
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!(s.modal.as_deref(), Some(mode));
                assert_eq!(s.field("config"), "{}");
                assert!(s.error.is_empty(), "{mode}: {}", s.error);
                assert!(s.salty.queued.is_none());
            });
        }
    }

    #[gpui::test]
    fn saved_pack_updates_the_visible_editor_even_when_the_config_event_arrives_first(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Models);
        win.simulate_resize(size(px(1100.), px(720.)));
        let old = json!({"text":r#"{"models":[{"model":"/first","alias":"first"}]}"#});
        let stale = win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.config = old.clone();
                ui.s.open_tab(ServerTab::Config);
                let stale = ui.s.outbox.last().unwrap()["id"].clone();
                ui.s.add_pack(&json!({"model":"second","path":"/second"}));
                ui.sync(w, cx);
                stale
            })
        });
        win.run_until_parked();
        click(win, "config-check");
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                let id = ui.s.outbox.last().unwrap()["id"].clone();
                ui.s.receive(json!({"id":id,"reply":{"ok":true,"value":{"valid":true,"diff":"+second"}}}));
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        click(win, "config-save");
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                let put = ui.s.outbox.last().unwrap().clone();
                assert_eq!(put["args"][0], "PUT");
                let saved = put["args"][2]["text"].clone();
                assert!(saved.as_str().unwrap().contains("/second"));
                ui.s.receive(json!({"event":"stream:message","data":{"type":"config"}}));
                let event = ui.s.outbox.last().unwrap()["id"].clone();
                ui.s.receive(json!({"id":event,"reply":{"ok":true,"value":{"text":saved}}}));
                ui.s.receive(json!({"id":put["id"],"reply":{"ok":true,"value":{}}}));
                ui.s.receive(json!({"id":stale,"reply":{"ok":true,"value":old}}));
                ui.sync(w, cx);
                assert!(ui.s.shows_config() && ui.s.modal.is_none());
                assert_eq!(ui.inputs["settings-draft"].read(cx).text(), saved.as_str().unwrap());
                assert_eq!(ui.s.data("draft-base"), &saved);
                assert_eq!(ui.s.config["text"], saved);
                assert!(!ui.s.can_save_settings());
            })
        });
    }

    #[gpui::test]
    fn salty_suggestion_checks_then_reviews_only_the_diff(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(1000.), px(680.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.config = json!({"text":r#"{"models":[{"alias":"demo","model":"demo.basalt"}]}"#});
                ui.s.server = json!({"state":"running"});
                ui.s.panel = Panel::Salty;
                ui.s.salty.id = "salty".into();
                ui.s.salty.turns = vec![
                    json!({"role":"user","content":"Change the context"}),
                    json!({"role":"assistant","content":"~~~json\n{\"alias\":\"demo\",\"context\":8192}\n~~~"}),
                ];
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        assert_eq!(win.debug_bounds("config-review").unwrap().size.height, px(32.));
        click(win, "config-review");
        let reply = |win: &mut VisualTestContext, response: V| {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    let request = ui.s.outbox.last().unwrap();
                    assert_eq!(request["args"][1], "/m/v1/config/check");
                    assert_eq!(request["args"][2]["text"], ui.s.field("config"));
                    assert!(!ui.s.outbox.iter().any(|q| q["args"][0] == "PUT"));
                    ui.s.receive(json!({"id":request["id"],"reply":response}));
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
        };
        assert!(win.debug_bounds("config-editor").is_none());
        assert!(win.debug_bounds("config-save").is_none());
        reply(win, json!({"ok":false,"error":"Unable to check"}));
        assert!(win.debug_bounds("config-save").is_none());
        click(win, "config-check");
        reply(
            win,
            json!({"ok":true,"value":{"valid":false,"problems":[{"at":"context","message":"Invalid"}],"diff":"+ 8192"}}),
        );
        assert!(win.debug_bounds("config-save").is_none());
        click(win, "config-edit");
        assert!(win.debug_bounds("config-editor").is_some());
        win.update(|w, app| {
            let ui = view.read(app);
            assert_eq!(ui.s.modal.as_deref(), Some("config"));
            assert!(ui.inputs["config"].read(app).focus_handle(app).is_focused(w));
            let draft: V = serde_json::from_str(ui.s.field("config")).unwrap();
            assert_eq!(draft["models"][0], json!({"alias":"demo","model":"demo.basalt","context":8192}));
        });
        click(win, "config-check");
        reply(win, json!({"ok":true,"value":{"valid":true,"diff":"- 2048\n+ 8192\n".repeat(60)}}));
        let diff = win.debug_bounds("config-diff").unwrap();
        let footer = win.debug_bounds("config-footer").unwrap();
        win.update(|w, app| {
            let ui = view.read(app);
            assert_eq!(ui.s.modal.as_deref(), Some("config-review"));
            assert!(!ui.inputs["config"].read(app).focus_handle(app).is_focused(w));
        });
        assert!(diff.bottom() < footer.top() && footer.bottom() < px(680.));
        click(win, "config-save");
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert_eq!(s.outbox.last().unwrap()["args"], json!(["PUT","/m/v1/config",{"text":s.field("config")}]));
            assert_eq!(s.outbox.iter().filter(|q| q["args"][0] == "PUT").count(), 1);
        });
    }
}
