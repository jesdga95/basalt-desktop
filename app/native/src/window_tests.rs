use super::{CODES, Desktop, Page, input, json};
use gpui::{Entity, TestAppContext, VisualTestContext};
pub(super) fn window(cx: &mut TestAppContext, page: Page) -> (Entity<Desktop>, &mut VisualTestContext) {
    cx.update(input::bindings);
    let (view, cx) = cx.add_window_view(|w, cx| {
        let mut ui = Desktop::build(w, cx);
        ui.s.go(page);
        ui.sync(w, cx);
        ui
    });
    cx.run_until_parked();
    (view, cx)
}
#[gpui::test]
fn ssh_focus_order_and_clipboard(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Ssh);
    cx.simulate_keystrokes("a b c tab b o x");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.field("user"), "abc");
        assert_eq!(s.field("host"), "box");
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a cmd-c shift-tab cmd-a cmd-v"
    } else {
        "ctrl-a ctrl-c shift-tab ctrl-a ctrl-v"
    });
    cx.update(|_, app| assert_eq!(view.read(app).s.field("user"), "box"));
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| assert_eq!(view.read(app).s.page, Page::Machines));
}
#[gpui::test]
fn pairing_moves_between_groups(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Pair);
    cx.simulate_keystrokes("a b 3 d e 6 f g 9");
    cx.update(|_, app| assert_eq!(CODES.map(|k| view.read(app).s.field(k)), ["AB3", "DE6", "FG9"]));
}
#[gpui::test]
fn composer_accepts_newlines_and_toggles_sidebar(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.focus = Some("message");
            ui.sync(w, cx)
        })
    });
    cx.simulate_keystrokes("a shift-enter b");
    cx.update(|_, app| assert_eq!(view.read(app).s.field("message"), "a\nb"));
    cx.simulate_keystrokes("cmd-b");
    cx.update(|_, app| assert!(view.read(app).s.side_off));
}
#[gpui::test]
fn render_every_route(cx: &mut TestAppContext) {
    use Page::*;
    let (view, cx) = window(cx, Machines);
    for page in [
        Address, Ssh, Pair, Paired, Install, Checking, Welcome, Choose, Progress, Ready, Chat, Models, Engine, Settings,
    ] {
        cx.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.setup.choices = json!({"setups":[{"model":"test","speed_tps":50}]});
                ui.s.go(page);
                ui.sync(w, cx);
            })
        });
        cx.run_until_parked();
    }
}
#[gpui::test]
fn back_from_pairing_keeps_the_address(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Address);
    cx.simulate_keystrokes("b o x enter a b c backspace backspace");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.page, Page::Pair);
        assert_eq!(s.field("code0"), "AB");
    });
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.page, Page::Address);
        assert_eq!(s.field("address"), "box")
    });
}
#[gpui::test]
fn chat_switcher_uses_keyboard(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.simulate_keystrokes("ctrl-k a b");
    cx.update(|_, app| {
        view.update(app, |ui, cx| {
            assert_eq!(ui.s.field("query"), "ab");
            ui.s.search.hits = vec![json!({"id":"one","title":"One"})];
            cx.notify()
        })
    });
    cx.simulate_keystrokes("down");
    cx.update(|_, app| assert_eq!(view.read(app).s.search.selected, 1));
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| assert!(view.read(app).s.modal.is_none()));
}

#[gpui::test]
fn no_fit_and_completed_setups_require_an_explicit_choice(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Checking);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.setup.choices = json!({"setups":[{"model":"large","fit":"no","fit_note":"Too large"}]});
            ui.s.choose(0);
            assert_eq!(ui.s.page, Page::Choose);
            ui.sync(w, cx);
        })
    });
    cx.simulate_keystrokes("escape enter");
    cx.update(|w,app|view.update(app,|ui,cx|{
        assert_eq!(ui.s.page,Page::Welcome);
        assert!(!ui.s.setup.busy);
        ui.s.setup_update(json!({"state":"done","engine_only":true,"lanes":[{"label":"CUDA libraries","state":"done","detail":"Already installed"}]}));
        ui.sync(w,cx);
    }));
    cx.run_until_parked();
    cx.update(|_, app| assert_eq!(view.read(app).s.page, Page::Progress));
    cx.simulate_keystrokes("enter");
    cx.update(|_, app| assert_eq!(view.read(app).s.page, Page::Models));
}
#[gpui::test]
fn deny_only_submits_after_the_optional_reason(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "test".into();
            ui.s.agent_event(&json!({"type":"turns","chat":"test","from":0,"len":2,"turns":[
                {"role":"tool","pending":{"id":"first","kind":"edit","path":"demo.txt","diff":"-a\n+b"}},
                {"role":"tool","pending":{"id":"second","kind":"run","command":"echo test"}}
            ]}));
            ui.s.begin_denial(false, "first");
            assert!(ui.s.outbox.is_empty());
            ui.sync(w, cx);
        })
    });
    cx.simulate_keystrokes("n o enter");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.chat.approval.sending);
        assert_eq!(s.field("reason"), "no");
        assert_eq!(s.chat.approval.id, "first")
    });
}

#[gpui::test]
fn markdown_and_code_render_without_applying_a_suggestion(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w,app|view.update(app,|ui,cx|{
        let text="<think>planning</think>\n## Test\n\n**bold** and [site](https://example.com)\n\n~~~json\n{\"models\":[]}\n~~~\n\n| A | B |\n|---|---|\n| ✓ | β |";
        ui.s.chat.turns=vec![json!({"role":"assistant","content":text})];
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.page, Page::Chat);
        assert!(s.modal.is_none());
        assert!(s.field("config").is_empty());
    });
}

#[gpui::test]
fn paste_image_in_composer_keeps_draft_text(cx: &mut TestAppContext) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use gpui::{ClipboardItem, Image, ImageFormat};
    let (view, cx) = window(cx, Page::Chat);
    let png = STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
        .unwrap();
    cx.update(|w, app| {
        app.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)));
        view.update(app, |ui, cx| {
            ui.s.focus = Some("message");
            ui.sync(w, cx)
        })
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "h i cmd-v" } else { "h i ctrl-v" });
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.field("message"), "hi");
        assert_eq!(s.chat.files.len(), 1);
        assert_eq!(s.chat.files[0]["name"], "pasted image");
    });
}

#[gpui::test]
fn inline_edit_escape_preserves_the_composer(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.turns = vec![json!({"role":"user","content":"original"})];
            ui.s.fields.insert("message", "unsent".into());
            ui.s.begin_edit(false, 0);
            ui.sync(w, cx)
        })
    });
    cx.simulate_keystrokes("x");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.can_edit_send(false));
        assert_eq!(s.field("message"), "unsent");
    });
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.chat.edit, None);
        assert_eq!(s.field("message"), "unsent");
    });
}

#[gpui::test]
fn files_panel_expands_changed_files(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.folder = json!({"id":"folder"});
            ui.s.panel = super::Panel::Files;
            ui.s.cache.insert("tree".into(), json!({"entries":[{"dir":true,"path":"src"}]}));
            ui.s.cache.insert("tree/src".into(), json!({"entries":[{"path":"src/lib.rs"}]}));
            ui.s.cache.insert("git".into(), json!({"unstaged":[{"path":"src/lib.rs","added":3,"removed":2}]}));
            ui.s.toggle_dir("src".into());
            ui.sync(w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, app| assert_eq!(view.read(app).s.file_rows().len(), 2));
}

#[gpui::test]
fn changes_panel_keeps_both_sides_of_a_partially_staged_file(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.chat.folder=json!({"id":"folder"});
        ui.s.panel=super::Panel::Changes;
        ui.s.cache.insert("git".into(),json!({"branch":"main","staged":[{"path":"src/lib.rs","added":2}],"unstaged":[{"path":"src/lib.rs","removed":1}]}));
        for side in ["staged","unstaged"]{
            ui.s.toggle_diff(side,"src/lib.rs");
            ui.s.cache.insert(format!("diff/{side}/src/lib.rs"),json!({"diff":"-old\n+new"}));
        }
        ui.sync(w,cx);
    }));
    cx.run_until_parked();
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.diff_open("staged", "src/lib.rs"));
        assert!(s.diff_open("unstaged", "src/lib.rs"));
    });
}

#[gpui::test]
fn grouped_reply_renders_nested_steps_and_a_live_thought(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.chat.id="c".into();
        ui.s.chat.streaming=true;
        ui.s.chat.turns=vec![json!({"role":"user","content":"inspect"}),json!({"role":"assistant","content":"checking","tool_calls":[{"id":"a","function":{"name":"task","arguments":"{}"}}]}),json!({"role":"tool","tool_call_id":"a","content":"complete","steps":[{"call":{"function":{"name":"read","arguments":"{}"}},"res":{"content":"hello"}}]}),json!({"role":"assistant","content":"<think>look"})];
        ui.s.cache.insert("work/false/c/1".into(),json!(true));
        ui.s.cache.insert("work/false/c/1/1".into(),json!(true));
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    cx.update(|_, app| {
        view.update(app, |ui, cx| {
            assert_eq!(ui.transcript(false, cx).len(), 2);
            ui.s.answer_now();
            ui.s.answer_now();
            assert_eq!(ui.s.outbox.len(), 1);
            assert_eq!(ui.s.outbox[0]["args"][1], "/a/v1/chats/c/answer_now");
        })
    });
}

#[gpui::test]
fn keyboard_picker_filters_and_attaches_the_matching_file(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.modal = Some("attach".into());
            ui.s.fields.insert("path", "/demo".into());
            ui.s.cache.insert(
                "listing".into(),
                json!({"path":"/demo","entries":[{"kind":"file","name":"first"},{"kind":"file","name":"second"}]}),
            );
            ui.s.focus = Some("filter");
            ui.sync(w, cx)
        })
    });
    cx.simulate_keystrokes("s e c down");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.picks.cursor, Some(0));
        assert_eq!(s.picker_entries()[0]["name"], "second");
    });
    cx.simulate_keystrokes("enter");
    cx.update(|_, app| assert!(view.read(app).s.modal.is_none()));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn html_source_mode_keeps_the_page_inert_and_resets_on_file_change(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.folder = json!({"id":"folder"});
            ui.s.panel = super::Panel::Files;
            ui.s.fields.insert("view-path", "demo.HTML".into());
            ui.s.cache.insert("viewer".into(), json!({"text":"<button>Try</button>"}));
            ui.s.cache.insert("view-source".into(), json!(true));
            ui.sync(w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        view.update(app, |ui, _| {
            assert!(super::preview::html(&ui.s));
            ui.s.open_file("notes.txt".into());
            assert!(!super::preview::html(&ui.s));
            assert!(ui.s.data("view-source").is_null());
            assert!(ui.s.data("viewer").is_null());
        })
    });
}

#[gpui::test]
fn cancelling_a_partial_requires_confirmation_and_escape_keeps_it(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.models=json!({"catalog":{"models":[{"id":"demo","name":"Demo","repo":"org/demo","maxContext":8192}]},"paused":[{"file":"demo.basalt","done":4000000}]});
        ui.s.ask_cancel_pack("demo.basalt");
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    cx.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("cancel-pack")));
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert!(s.paused("demo.basalt"));
    });
}

#[gpui::test]
fn fit_dialog_uses_the_selected_plan_and_closes_without_loading(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.models=json!({"catalog":{"models":[{"name":"Fixture","id":"demo","repo":"test/demo","maxContext":65536}]}});
        ui.s.plans.answers.insert("demo".into(),json!({"memory":{"verdict":"ram","context":65536,"kv":"int8","cards":[{"device":0,"total":32000000000u64,"free":30000000000u64,"weights":12000000000u64,"used":16000000000u64}],"host":{"total":2048,"available":4096},"largest_context":{"int8":{"starts":65536,"fits":32768}}}}));
        ui.s.show_fit("demo");
        ui.sync(w,cx);
    }));
    cx.run_until_parked();
    cx.update(|_, app| assert_eq!(view.read(app).fit_dialog().0, "Fixture"));
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| assert!(view.read(app).s.modal.is_none()));
}

#[gpui::test]
fn pack_picker_accepts_only_basalt_files(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.modal=Some("server-pack".into());
        ui.s.fields.insert("path","/packs".into());
        ui.s.cache.insert("listing".into(),json!({"path":"/packs","entries":[{"kind":"file","name":"note.txt"},{"kind":"file","name":"model.basalt"}]}));
        ui.s.focus=Some("filter");
        ui.sync(w,cx);
    }));
    cx.simulate_keystrokes("down enter");
    cx.update(|_, app| assert!(view.read(app).s.picks.chosen.is_empty()));
    cx.simulate_keystrokes("down enter");
    cx.update(|_, app| assert!(view.read(app).s.picks.chosen.contains("model.basalt")));
}

#[gpui::test]
fn live_engine_draws_metrics_and_cancel_leaves_the_model_loaded(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Engine);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.server=json!({"state":"running"});
        ui.s.frame=json!({"models":[{"id":"fixture","status":{"value":"loaded"}}],"requests":[{"prompt_ms":500,"prompt_tokens":2048,"reused":512,"decode_tok_s":55},{"prompt_ms":200,"prompt_tokens":600,"decode_tok_s":22}],"slots":[{"state":"prefill","ctx_used":4096}]});
        ui.s.hardware=json!({"gpus":[{"name":"Fixture","util":42,"power_w":65,"temp_c":45,"used_mib":2048,"vram_mib":4096}],"cpu":"Test","cores":4});
        ui.s.engine=json!({"installed":[{"tag":"v1.2"},{"tag":"v1.10"}],"active":"v1.2"});
        ui.s.cache.insert("show-versions".into(),json!(true));
        ui.s.ask_engine("unload");
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    cx.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("engine-confirm")));
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert_eq!(s.model(), "fixture");
        assert!(s.data("engine-busy").is_null());
    });
}

#[gpui::test]
fn model_context_validation_and_cancel(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.models=json!({"local":[{"model":"tiny","path":"/tiny"}],"catalog":{"models":[{"id":"tiny","maxContext":8192,"name":"Tiny"}]}});
        ui.s.config=json!({"text":"{}"});
        ui.s.open_model("tiny");
        ui.sync(w,cx)
    }));
    cx.simulate_keystrokes("9 9 enter");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.error.contains("1,024"));
        assert!(!s.editor.saving);
    });
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| assert!(view.read(app).s.modal.is_none()));
}

#[gpui::test]
fn escape_from_rollback_sends_no_write(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Settings);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.cache.insert("saved".into(), json!({"id":"123","diff":"-old\n+new"}));
            ui.s.modal = Some("saved".into());
            ui.s.ask_rollback();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert!(s.data("config-busy").is_null());
    });
}

#[gpui::test]
fn settings_reject_invalid_retention_and_escape_cancels_revoke(cx: &mut TestAppContext) {
    use basalt_desktop::preferences::Removal;
    let (view, cx) = window(cx, Page::Settings);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.cache.insert(
                "/m/v1/settings".into(),
                json!({"engine_keep":3,"model_dirs":[{"path":"/fixture","writable":true}]}),
            );
            ui.s.cache.insert("/m/v1/devices".into(), json!([{"name":"Tablet","id":"demo"}]));
            ui.s.edit_keep();
            ui.sync(w, cx);
        })
    });
    cx.simulate_keystrokes("cmd-a 9 9 enter");
    cx.update(|_, app| assert!(view.read(app).s.error.contains("50")));
    cx.simulate_keystrokes("escape");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.ask_removal(Removal::Device(ui.s.data("/m/v1/devices")[0].clone()));
            ui.sync(w, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert!(s.data("settings-busy").is_null());
        assert_eq!(s.data("/m/v1/devices")[0]["name"], "Tablet");
    });
}

#[gpui::test]
fn salty_panel_has_its_own_composer_and_reset_keeps_the_project(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "work".into();
            ui.s.fields.insert("message", "draft".into());
            ui.s.machine = json!({"name":"Studio"});
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({"engine":{"model":"tiny"}});
            ui.s.show_panel(basalt_desktop::state::Panel::Salty);
            ui.s.cache.insert("salty-suggestions".into(), json!(["How is my server doing?", "What should I try?"]));
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("h i");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            assert_eq!(ui.s.field("salty"), "hi");
            ui.s.reset_salty();
            ui.sync(w, cx);
            assert_eq!(ui.s.field("salty"), "hi");
            assert_eq!(ui.s.field("message"), "draft");
            assert_eq!(ui.s.chat.id, "work");
        })
    });
}

#[gpui::test]
fn cache_limit_opens_the_config_for_review(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Settings);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.config = json!({"text":"{}"});
            ui.s.edit_limit("conversation-cache-mib");
            ui.sync(w, cx)
        })
    });
    cx.simulate_keystrokes("cmd-a 5 1 2 enter");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.modal.as_deref(), Some("config"));
        assert!(s.field("config").contains("512"));
        assert_eq!(s.config["text"], "{}");
    });
}

#[gpui::test]
fn model_menu_and_thinking_level_follow_the_selected_model(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.server=json!({"state":"running"});
        ui.s.frame=json!({"models":[{"id":"first","status":{"value":"loaded"}},{"id":"second","reasoning":{"supported_efforts":["high","none"]}}]});
        ui.s.modal=Some("plus".into());
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.pick_model("second");
            ui.s.modal = Some("think".into());
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.choose_composer("think", "high");
            ui.sync(w, cx);
            assert_eq!(ui.s.level_label(), "High");
            assert_eq!(ui.s.model(), "first");
            assert_eq!(ui.s.chat_model(), "second");
        })
    });
}

#[gpui::test]
fn agent_rounds_reject_invalid_values_and_escape_returns_to_settings(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.cache.insert("/a/v1/settings".into(),json!({"tool_rounds":0,"subagent_rounds":1,"command_timeout_s":300,"command_output_kb":16,"system_prompt":"test","read_agents_md":true}));
        ui.s.modal=Some("agent-settings".into());
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.edit_agent("tool_rounds");
            ui.sync(w, cx)
        })
    });
    cx.simulate_keystrokes("cmd-a 1 0 0 0 1 enter");
    cx.update(|_, app| assert!(view.read(app).s.error.contains("10,000")));
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("agent-settings")));
}

#[gpui::test]
fn context_indicators_use_each_conversations_token_count(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.frame = json!({"engine":{"max_context":1000}});
            ui.s.cache.insert("/a/v1/hello".into(), json!({"compact_at":0.8}));
            ui.s.chat.turns =
                vec![json!({"role":"assistant","content":"reply","usage":{"prompt":700,"completion":100}})];
            ui.s.salty.turns = vec![json!({"role":"assistant","content":"hi"})];
            ui.s.show_panel(basalt_desktop::state::Panel::Salty);
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.context_usage(false).unwrap().fraction(), 1.);
        assert!(!s.context_usage(true).unwrap().counted);
    })
}

#[gpui::test]
fn git_dialog_validates_branch_and_escape_cancels_discard(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.folder = json!({"id":"test"});
            ui.s.panel = basalt_desktop::state::Panel::Changes;
            ui.s.cache.insert("git".into(), json!({"branch":"main","unstaged":[{"path":"a","code":"U"}]}));
            ui.s.branches();
            ui.s.new_branch(None);
            ui.sync(w, cx)
        })
    });
    cx.simulate_keystrokes("a space b enter");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            assert!(ui.s.error.contains("name"));
            ui.s.ask_discard(Some("a"));
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert!(!s.project.changes.busy);
    });
}

#[gpui::test]
fn sharing_port_and_key_confirmation_can_be_cancelled(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Settings);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.cache.insert("/m/v1/share".into(),json!({"share_api":true,"share_port":8080,"share_key":true,"key":"fixture","models":["tiny"],"addresses":[{"address":"127.0.0.1"}]}));
        ui.s.cache.insert("share-examples".into(),json!(true));
        ui.s.share_port();
        ui.sync(w,cx)
    }));
    cx.simulate_keystrokes("cmd-a 8 0 enter");
    cx.update(|_, app| assert!(view.read(app).s.error.contains("1024")));
    cx.simulate_keystrokes("escape");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.ask_regenerate();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert!(s.data("share-saving").is_null());
        assert!(s.data("share-visible").is_null());
    });
}

#[gpui::test]
fn benchmark_confirm_and_escape_do_not_start_measurement(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({"engine":{"model":"tiny"}});
            ui.s.config = json!({"text":"{\"models\":[{\"alias\":\"tiny\",\"model\":\"/pack\"}]}"});
            ui.s.models = json!({"local":[{"path":"/pack","file":"pack.basalt"}]});
            ui.s.bench.result = json!({"model":"tiny","gpu":"Fixture","ready":true});
            ui.s.modal = Some("bench-confirm".into());
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert!(s.bench.started.is_none());
        assert!(s.bench.saved.is_null());
    });
}
#[gpui::test]
fn install_failure_leaves_space_below_retry(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Install);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.setup.steps = vec![json!({"step":"Find the bundled Manager","failed":true})];
            ui.s.error = "Could not prepare the Manager.".into();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    let actions = cx.debug_bounds("install-actions").unwrap();
    let error = cx.debug_bounds("setup-error").unwrap();
    assert!(error.top() - actions.bottom() >= gpui::px(18.));
}

#[gpui::test]
fn checking_then_wide_model_grid_keeps_selection_indices(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Checking);
    assert!(cx.debug_bounds("model-skeleton").is_some());
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.setup.choices=json!({"setups":[{"model":"a","speed_tps":30},{"model":"b","speed_tps":50},{"model":"c","speed_tps":40},{"model":"d","speed_tps":10},{"model":"e","fit":"no"}]});
        ui.s.go(Page::Choose);
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    let first = cx.debug_bounds("choice-1").unwrap();
    let second = cx.debug_bounds("choice-2").unwrap();
    let last = cx.debug_bounds("choice-4").unwrap();
    assert_eq!(first.origin.y, second.origin.y);
    assert!(second.origin.x > first.origin.x && last.origin.y > second.origin.y);
    assert_eq!(first.size.width, last.size.width);
    cx.simulate_click(second.center(), Default::default());
    cx.update(|_, app| assert_eq!(view.read(app).s.setup.pick, 2));
}

#[gpui::test]
fn remote_disk_shortcut_uses_mount_and_resets_search(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Settings);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.modal = Some("server-folder".into());
            ui.s.cache.insert(
                "places".into(),
                json!({"home":"/home/demo","disks":[{"mount":"/mnt/Fast Disk","label":"Fast Disk"}]}),
            );
            ui.s.fields.insert("filter", "stale".into());
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    let disk = cx.debug_bounds("disk-0").unwrap();
    cx.simulate_click(disk.center(), Default::default());
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.field("path"), "/mnt/Fast Disk");
        assert_eq!(s.field("filter"), "");
    });
}

#[gpui::test]
fn picker_keeps_frame_and_footer_fixed_during_navigation(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    let mut baseline = None;
    for phase in 0..6 {
        cx.update(|w,app|view.update(app,|ui,cx|{
            let s=&mut ui.s;
            match phase{
                0=>s.picker("server-pack"),
                1=>{s.fields.insert("path","/demo".into());s.cache.insert("listing".into(),json!({"path":"/demo","entries":[{"name":"packs","kind":"dir"}],"crumbs":[{"name":"demo","path":"/demo"}]}));},
                2=>{s.pick_row(0,false,false,false);assert_eq!(s.displayed_listing()["path"],"/demo");assert!(s.picker_entries().is_empty());assert!(s.picks.opening.is_some());},
                3=>s.picks.opening=Some(std::time::Instant::now()-std::time::Duration::from_secs(1)),
                4=>{s.picks.opening=None;s.cache.insert("listing".into(),json!({"path":"/demo/packs","entries":[],"parent":"/demo"}));},
                _=>s.error="Permission denied. ".repeat(14),
            }
            ui.sync(w,cx)
        }));
        cx.run_until_parked();
        let frame = cx.debug_bounds("file-picker").unwrap();
        let footer = cx.debug_bounds("picker-footer").unwrap();
        assert_eq!(baseline.get_or_insert((frame, footer)), &(frame, footer), "phase {phase}");
        if phase == 2 {
            assert!(cx.debug_bounds("entry-0").is_some())
        }
        if phase == 3 {
            assert!(cx.debug_bounds("picker-slow").is_some())
        }
    }
}
#[gpui::test]
fn model_rows_keep_actions_aligned_and_open_the_server_picker(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.models=json!({"catalog":{"models":[{"id":"a","name":"A","repo":"one"},{"id":"b","name":"Long name","repo":"two"}]}});
        ui.sync(w,cx)
    }));
    cx.run_until_parked();
    let first = cx.debug_bounds("get-0").unwrap();
    let second = cx.debug_bounds("get-1").unwrap();
    assert_eq!(first.origin.x, second.origin.x);
    assert!(second.origin.y > first.origin.y);
    let add = cx.debug_bounds("add-model-file").unwrap();
    cx.simulate_click(add.center(), Default::default());
    cx.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("server-pack")));
}

#[gpui::test]
fn shared_overlays_leave_the_composer_in_place(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    let trigger = cx.debug_bounds("menu-mode").unwrap();
    cx.simulate_click(trigger.center(), Default::default());
    cx.run_until_parked();
    let menu = cx.debug_bounds("popover").unwrap();
    assert!(menu.bottom() <= trigger.top());
    assert_eq!(menu.left(), trigger.left());
    cx.simulate_keystrokes("escape");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.notice = "Saved".into();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    let toast = cx.debug_bounds("toast").unwrap();
    assert_eq!(cx.debug_bounds("menu-mode").unwrap(), trigger);
    cx.simulate_click(toast.center(), Default::default());
    cx.update(|_, app| assert!(view.read(app).s.notice.is_empty()));
}
#[gpui::test]
fn salty_composer_starts_compact_and_grows_with_text(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    for (text, height) in [("", 44.), ("one\ntwo", 64.), ("one\ntwo\nthree\nfour", 104.), ("1\n2\n3\n4\n5", 104.)] {
        cx.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.panel = basalt_desktop::state::Panel::Salty;
                ui.s.fields.insert("salty", text.into());
                ui.sync(w, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("salty-composer").unwrap().size.height, gpui::px(height));
    }
}

#[gpui::test]
fn salty_reply_preserves_composer_and_reset(cx: &mut TestAppContext) {
    use super::Panel;
    use gpui::{px, size};
    let (view, cx) = window(cx, Page::Chat);
    for (width, height, panel_width) in [(1360., 860., 400.), (1000., 680., 360.), (960., 640., 360.)] {
        cx.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.fields.remove("salty");
                ui.sync(w, cx)
            })
        });
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        let toggle = cx.debug_bounds("Salty").unwrap();
        cx.simulate_click(toggle.center(), Default::default());
        cx.run_until_parked();
        let composer = cx.debug_bounds("salty-composer").unwrap();
        assert_eq!(composer.size.width, px(panel_width - 24.));
        assert_eq!(composer.bottom(), px(height - 12.));
        cx.update(|_, app| assert!(view.read(app).s.salty.turns.is_empty()));
        cx.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.salty.id = "salty".into();
                ui.s.salty.streaming = true;
                ui.s.agent_event(&json!({"chat":"salty","type":"turns","from":0,"len":2,"turns":[
                {"role":"user","content":"Question"},{"role":"assistant","content":"Reply"}]}));
                ui.sync(w, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("salty-composer").unwrap(), composer);
        cx.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.agent_event(&json!({"chat":"salty","type":"status","streaming":false}));
                ui.sync(w, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("salty-composer").unwrap(), composer);
        cx.simulate_input("one\ntwo\nthree\nfour");
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("salty-composer").unwrap().bottom(), composer.bottom());
        let draft = cx.debug_bounds("salty-composer").unwrap();
        let reset = cx.debug_bounds("new-salty").unwrap();
        cx.simulate_click(reset.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("salty-composer").unwrap(), draft);
        cx.update(|_, app| assert!(view.read(app).s.salty.turns.is_empty()));
        cx.simulate_keystrokes("escape");
        cx.update(|_, app| assert!(view.read(app).s.panel == Panel::Closed));
    }
}

#[gpui::test]
#[ignore = "Requires measured Electron events from the visual comparison runner"]
fn replay_salty(cx: &mut TestAppContext) {
    use super::{Panel, V};
    use gpui::{Focusable, point, px, size};
    let dir = std::path::PathBuf::from(std::env::var_os("PARITY_DIR").unwrap());
    let sizes: Vec<(u32, u32)> = serde_json::from_str(&std::env::var("PARITY_SIZES").unwrap()).unwrap();
    let fixture: V = serde_json::from_slice(&std::fs::read(dir.join("fixture.json")).unwrap()).unwrap();
    for (width, height) in sizes {
        let reference: V =
            serde_json::from_slice(&std::fs::read(dir.join(format!("{width}-reset-electron.json"))).unwrap()).unwrap();
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(width as f32), px(height as f32)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.machine = fixture["machine"].clone();
                ui.s.server = fixture["answers"]["/m/v1/server"].clone();
                ui.s.frame = fixture["frame"].clone();
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        for e in reference["events"].as_array().unwrap().iter().skip(1) {
            let position = || point(px(e["x"].as_f64().unwrap() as f32), px(e["y"].as_f64().unwrap() as f32));
            if let Some(sel) = e["click"].as_str() {
                win.simulate_click(position(), Default::default());
                win.update(|w, app| {
                    view.update(app, |ui, cx| {
                        assert!(ui.s.panel == Panel::Salty, "{sel} closed the drawer");
                        match sel {
                            "[data-p=salty]" => {
                                ui.s.cache.insert(
                                    "salty-suggestions".into(),
                                    fixture["answers"]["/a/v1/salty/suggest"]["suggestions"].clone(),
                                );
                            }
                            "#drawer [data-ask]" => {
                                assert_eq!(
                                    ui.s.salty.queued.as_ref().unwrap()["text"],
                                    fixture["exchange"][0]["content"]
                                );
                                ui.s.salty.queued = None;
                                ui.s.salty.id = "salty".into();
                            }
                            "#drawer textarea" => assert!(ui.inputs["salty"].read(cx).focus_handle(cx).is_focused(w)),
                            "#drawer [data-snew]" => {
                                assert!(ui.s.salty.turns.is_empty());
                                assert_eq!(ui.s.field("salty"), "one\ntwo\nthree\nfour");
                            }
                            _ => panic!("Unhandled click {sel}"),
                        }
                        ui.sync(w, cx);
                    })
                });
            } else if e["hover"].is_string() {
                win.simulate_mouse_move(position(), None, Default::default());
            } else if let Some(input) = e["input"].as_str() {
                win.simulate_input(input);
            } else {
                let turns = &fixture[if e["turns"] == 2 { "exchange" } else { "long" }];
                win.update(|w, app| {
                    view.update(app, |ui, cx| {
                        ui.s.agent_event(
                            &json!({"type":"turns","chat":"salty","from":0,"len":e["turns"],"turns":turns}),
                        );
                        ui.s.agent_event(&json!({"type":"status","chat":"salty","streaming":e["streaming"]}));
                        assert_eq!(ui.s.salty.turns.len(), turns.as_array().unwrap().len());
                        ui.sync(w, cx);
                    })
                });
            }
            win.run_until_parked();
            assert_eq!(win.debug_bounds("salty-composer").unwrap().bottom(), px(height as f32 - 12.));
        }
    }
}
