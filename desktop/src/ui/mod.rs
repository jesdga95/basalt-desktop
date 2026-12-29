mod agent_view;
mod ask_cards;
mod attachments;
mod bench_view;
mod buddy;
mod caption;
mod card_view;
mod cards;
mod changes_panel;
mod code;
mod composer_view;
mod config_view;
mod conversation;
mod dialog;
mod engine_view;
mod fields_view;
mod file_image;
mod fit_view;
#[cfg(any(test, debug_assertions))]
mod frames;
mod input;
mod jobs_view;
mod kept;
#[cfg(target_os = "linux")]
mod linux_frame;
mod markdown;
mod model_editor;
mod model_list;
mod overlays;
mod pack_picker;
mod pages;
mod panels;
mod picker_view;
#[cfg(target_os = "macos")]
mod preview;
mod queue_view;
mod replies;
mod rows;
mod select;
mod settings_view;
mod share_view;
mod shell;
mod sidebar;
mod start_view;
mod step_row;
mod steps;
mod streaming;
mod transcript;
mod tray;
mod uninstall_view;
mod welcome;
mod wrapped;
mod writing_view;
use basalt_desktop::{
    onboarding::{ASK, CODES},
    picker::PickerRow,
    state::{list, *},
};
use dialog::*;
use gpui::{prelude::*, *};
use input::{Input, InputEvent};
use serde_json::{Value as V, json};
use std::{borrow::Cow, collections::HashMap, rc::Rc, sync::Arc, time::Instant};
type Cx<'a> = Context<'a, Desktop>;
pub(crate) struct Desktop {
    #[cfg(target_os = "macos")]
    preview: preview::Slot,
    host: Option<basalt_desktop::host::Session>,
    pub(crate) s: State,
    source: Entity<Input>,
    file_image: file_image::Slot,
    thought_clocks: [replies::ThoughtClock; 2],
    streams: [streaming::Stream; 2],
    writing: writing_view::Live,
    frame_pending: bool,
    /// Counts the changes of the state, for what is worked out once per change and drawn many times.
    changes: u64,
    tree: kept::Kept<Vec<panels::TreeRow>>,
    log: kept::Kept<engine_view::Log>,
    diffs: kept::Kept<code::Diff>,
    model_rows: kept::Kept<Vec<model_list::Place>>,
    picker_rows: kept::Kept<Vec<PickerRow>>,
    model_heights: rows::Heights,
    /// The staged files, the other changed files and the history.
    git_heights: [rows::Heights; 3],
    focus: FocusHandle,
    /// The question or the plan above the message box.
    ask_focus: FocusHandle,
    focused_modal: Option<String>,
    /// Where a press on a chat surface landed, by pane; a release that stays
    /// put focuses that pane's composer, one that travelled selects text.
    chat_press: [Option<Point<Pixels>>; 2],
    /// The files an `@` offers.
    mentions: ScrollHandle,
    selecting: [select::Selecting; 2],
    /// A frame is asked for that scrolls while text is selected past the edge.
    select_scrolls: bool,
    /// Which conversation the menu of a right click is for, and where it opened.
    select_menu: Option<(bool, Point<Pixels>)>,
    sidebar_keys: sidebar::Keys,
    pub(crate) transcripts: [ScrollHandle; 2],
    engine_log: ScrollHandle,
    pub(crate) settings_scroll: ScrollHandle,
    card: card_view::Card,
    preview_timer: Option<(std::time::Instant, Task<()>)>,
    bench_clock: Option<Task<()>>,
    recheck: Option<Task<()>>,
    settings_clock: Option<Task<()>>,
    notifications: overlays::Notifications,
    /// Salty on the text fields, and where they are.
    buddy: Option<Entity<buddy::Buddy>>,
    stage: Rc<buddy::Stage>,
    art: Arc<RenderImage>,
    logo: Arc<RenderImage>,
    inputs: HashMap<&'static str, Entity<Input>>,
}
/// Whoever closes the window asks this first: commands in the background end with the app.
struct Closing(WeakEntity<Desktop>);
impl Global for Closing {}
fn may_close(window: &mut Window, cx: &mut App) -> bool {
    let Some(desktop) = cx.try_global::<Closing>().map(|c| c.0.clone()) else { return true };
    let asked = desktop.update(cx, |ui, cx| {
        let free = ui.s.may_quit();
        if !free {
            ui.sync(window, cx)
        }
        free
    });
    asked.unwrap_or(true)
}
const FIELDS: &[(&str, &str)] = &[
    ("branch-name", "topic"),
    ("agent-rounds", "0 for no limit"),
    ("agent-prompt", "Instructions for the agent"),
    ("share-port", "Port"),
    ("cache-limit", "MiB"),
    ("engine-keep", "0 to 50"),
    ("model-context", ""),
    ("address", "192.168.1.40 or server.local"),
    ("target", "admin@server.local"),
    ("options", "-p 2222 -i ~/.ssh/server"),
    ("code0", ""),
    ("code1", ""),
    ("code2", ""),
    ("edit-message", "Edit your question"),
    ("edit-salty", "Edit your question"),
    ("message", "Message Basalt"),
    ("salty", "Ask Salty"),
    ("config", ""),
    ("settings-draft", ""),
    ("log-search", "Search the log"),
    ("settings-keep", ""),
    ("settings-port", ""),
    ("conversation-cache-mib", ""),
    ("conversation-cache-disk-mib", ""),
    ("reason", "Reason, optional"),
    ("salty-reason", "Reason, optional"),
    ("prefix", "Command prefix"),
    ("salty-prefix", "Command prefix"),
    ("commit", "Commit message"),
    ("path", "Path"),
    ("search", "Search models"),
    ("query", "Search chats"),
    ("filter", "Filter"),
    ("rename", ""),
];
impl Desktop {
    fn new(window: &mut Window, cx: &mut Cx) -> Self {
        let mut ui = Self::build(window, cx);
        let Some(profile) = basalt_desktop::host::profile() else {
            ui.s.error = "Could not locate the desktop data folder.".into();
            return ui;
        };
        let host = match basalt_desktop::host::Session::start(profile.clone(), Box::new(basalt_desktop::host::System)) {
            Ok(h) => h,
            Err(e) => {
                ui.s.error = format!("Could not start desktop services. {}", basalt_desktop::host::message(&e));
                return ui;
            }
        };
        cx.set_global(Closing(cx.weak_entity()));
        window.on_window_should_close(cx, may_close);
        tray::start(window, cx);
        let updates = host.updates.clone();
        let quit = host.quit();
        App::on_app_quit(cx, move |_| {
            quit.stop_local();
            if let Err(e) = updates.apply() {
                eprintln!("Could not install Desktop update: {e:#}");
            }
            async {}
        })
        .detach();
        ui.s.manual_updates = profile.join("manual-updates").exists();
        ui.s.watch_updates();
        let rx = host.events.clone();
        ui.host = Some(host);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(packet) = rx.recv().await {
                if this.update_in(cx, |ui, w, cx| ui.receive_packet(packet, w, cx)).is_err() {
                    return;
                }
            }
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
        ui.s.load_composer(profile.join("composer.json"));
        if let Err(e) = ui.s.bench.load(profile.join("benchmark.json")) {
            ui.s.error = e;
        }
        ui.s.begin();
        ui.sync(window, cx);
        ui
    }
    pub(crate) fn build(window: &mut Window, cx: &mut Cx) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut inputs = HashMap::new();
        for &(key, hint) in FIELDS {
            let field = cx.new(|cx| {
                let mut input = Input::new(cx);
                input.set_multiline(matches!(
                    key,
                    "agent-prompt" | "edit-message" | "edit-salty" | "message" | "salty" | "config"
                ));
                if CODES.contains(&key) {
                    input.replace_on_paste();
                }
                input.set_mono(
                    matches!(
                        key,
                        "branch-name"
                            | "prefix"
                            | "salty-prefix"
                            | "target"
                            | "address"
                            | "config"
                            | "path"
                            | "options"
                    ) || CODES.contains(&key),
                );
                input.set_font_size(if CODES.contains(&key) {
                    22.
                } else if matches!(key, "config" | "filter") {
                    13.
                } else {
                    15.
                });
                if matches!(key, "rename" | "search" | "log-search" | "model-context") {
                    input.set_font_size(14.);
                    input.set_row_limits(1, 1, 21.);
                }
                if key == "agent-prompt" {
                    input.newline_on_enter();
                    input.set_font_size(14.);
                    input.set_row_limits(4, 8, 21.);
                }
                if settings_view::is_number(key) || key == "agent-rounds" {
                    input.set_font_size(13.);
                    input.set_row_limits(1, 1, 20.);
                    input.align_right();
                }
                if key == "settings-draft" {
                    input.code_editor("json");
                    input.set_font_size(13.5);
                    input.set_row_limits(1, 16, 23.);
                }
                if key == "commit" {
                    input.newline_on_enter();
                    input.set_font_size(14.);
                    input.set_row_limits(2, 2, 21.);
                }
                if key == "message" {
                    input.set_row_limits(1, 9, 22.5);
                    input.recalls();
                }
                if key == "salty" {
                    input.set_font_size(14.);
                    input.set_row_limits(1, 4, 20.)
                }
                if key == "model-context" {
                    input.placeholder(
                        format!(
                            "Default ({})",
                            basalt_desktop::fit::context(basalt_desktop::fit::DEFAULT_CONTEXT as f64)
                        ),
                        cx,
                    );
                } else {
                    input.placeholder(hint, cx);
                }
                input
            });
            cx.subscribe_in(&field, window, move |ui, field, ev: &InputEvent, w, cx| {
                match ev {
                    InputEvent::PasteImage(image) => {
                        if key == "message" {
                            ui.s.paste_image(&image.bytes)
                        }
                    }
                    InputEvent::Changed => {
                        let value = field.read(cx).text().to_owned();
                        if let Some(i) = CODES.iter().position(|k| *k == key) {
                            ui.s.code(i, &value)
                        } else {
                            ui.s.fields.insert(key, value);
                            if key == "message" {
                                ui.s.recalled = None;
                                ui.s.mention_typed(field.read(cx).before_caret().unwrap_or_default());
                            }
                            if settings_view::is_number(key) {
                                ui.s.cache.remove(&format!("error-{key}"));
                                ui.s.cache.insert(format!("typing-{key}"), json!(true));
                            }
                            if key == "settings-draft" {
                                ui.settings_edited(w, cx);
                            }
                            if key == "model-context"
                                && let Some(rev) = ui.s.queue_model_preview()
                            {
                                cx.spawn_in(w, async move |this, cx| {
                                    cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                                    let _ = this.update_in(cx, |ui, w, cx| {
                                        ui.s.preview_if_current(rev);
                                        ui.sync(w, cx)
                                    });
                                })
                                .detach();
                            }
                            if key == "message" {
                                let typed = ui.s.draft_typed();
                                cx.spawn_in(w, async move |this, cx| {
                                    cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                                    let _ = this.update_in(cx, |ui, w, cx| {
                                        ui.s.keep_draft_if(typed);
                                        if !ui.s.outbox.is_empty() {
                                            ui.sync(w, cx)
                                        }
                                    });
                                })
                                .detach();
                            }
                            if let Some(buddy) = ui.buddy.as_ref().filter(|_| matches!(key, "message" | "salty")) {
                                let caret = field.read(cx).caret_x();
                                buddy.update(cx, |b, cx| b.typed(key == "salty", caret, w.scale_factor(), cx));
                            }
                            if key == "filter" {
                                ui.s.reset_filter_cursor();
                            }
                            if key == "query" {
                                ui.s.find_chats()
                            }
                        }
                    }
                    InputEvent::Moved => ui.s.mention_typed(field.read(cx).before_caret().unwrap_or_default()),
                    InputEvent::Pick => return ui.pick_mention(ui.s.mention.pick, w, cx),
                    InputEvent::Recall { older } => {
                        if let Some(value) = ui.s.recall(*older) {
                            ui.s.fields.insert(key, value.clone());
                            field.update(cx, |input, cx| input.show_recalled(value, cx));
                        }
                    }
                    InputEvent::LongPaste(value) => ui.s.paste_long(value.clone()),
                    InputEvent::UndoPaste => {
                        let back = ui.s.unpaste();
                        field.update(cx, |input, cx| match back {
                            Some(value) => input.insert(&value, cx),
                            None => input.history(false, cx),
                        });
                        ui.took_text(key, cx);
                    }
                    InputEvent::Submit if settings_view::is_number(key) => ui.s.commit_setting(key),
                    InputEvent::Escape if settings_view::is_number(key) => {
                        ui.s.revert_setting(key);
                        ui.sync(w, cx);
                        field.update(cx, |input, cx| input.select_all(cx));
                    }
                    InputEvent::Submit => match key {
                        "edit-message" | "edit-salty" => ui.s.submit_edit(key == "edit-salty"),
                        "message" | "salty" => ui.s.send(key == "salty"),
                        "reason" | "prefix" | "salty-reason" | "salty-prefix" => ui.s.submit_approval_field(key),
                        "rename" => ui.s.confirm_chat_action(),
                        "query" => ui.s.open_result(ui.s.search.selected),
                        "filter" => ui.s.picker_enter(),
                        "path" => ui.s.browse(ui.s.field(key).into()),
                        "branch-name" => ui.s.create_branch(),
                        "agent-rounds" | "agent-prompt" => ui.s.save_agent_edit(),
                        "share-port" => ui.s.save_share_port(),
                        "cache-limit" => ui.s.review_limit(),
                        "engine-keep" => ui.s.save_keep(),
                        "model-context" => ui.s.save_model(),
                        "config" => ui.s.check_config(),
                        _ => ui.s.advance(),
                    },
                    InputEvent::Escape if key == "message" && ui.s.mention_open() => ui.s.close_mention(),
                    InputEvent::Escape if key == "edit-message" || key == "edit-salty" => {
                        ui.s.cancel_edit(key == "edit-salty")
                    }
                    InputEvent::Escape if matches!(key, "salty" | "message") && ui.s.conv(key == "salty").streaming => {
                        ui.s.stop(key == "salty")
                    }
                    InputEvent::Escape => ui.back(),
                    InputEvent::Navigate(down) if key == "message" => {
                        ui.s.mention_step(*down);
                        ui.mentions.scroll_to_item(ui.s.mention.pick);
                    }
                    InputEvent::Navigate(down) => {
                        if key == "filter" {
                            ui.s.picker_step(*down);
                        }
                        if key == "query" {
                            ui.s.search.step(*down)
                        }
                    }
                    InputEvent::EmptyBackspace => {
                        if let Some(i) = CODES.iter().position(|k| *k == key)
                            && i > 0
                        {
                            ui.s.focus = Some(CODES[i - 1])
                        }
                    }
                    InputEvent::Tab(true) if key == "message" => ui.s.next_mode(),
                    InputEvent::Tab(false) if key == "message" => {
                        if ui.s.asks() {
                            ui.ask_focus.focus(w, cx);
                        }
                    }
                    InputEvent::Tab(reverse) if key == "rename" => ui.dialog_tab(*reverse, w, cx),
                    InputEvent::Tab(reverse) => {
                        let keys = match key {
                            "target" | "options" => &["target", "options"][..],
                            _ => &CODES[..],
                        };
                        if let Some(i) = keys.iter().position(|k| *k == key) {
                            ui.s.focus = Some(keys[(i + if *reverse { keys.len() - 1 } else { 1 }) % keys.len()])
                        }
                    }
                }
                ui.sync(w, cx)
            })
            .detach();
            if settings_view::is_number(key) {
                cx.on_blur(&field.read(cx).focus_handle(cx), window, move |ui, w, cx| {
                    ui.s.commit_setting(key);
                    ui.sync(w, cx);
                })
                .detach();
            }
            if key == "agent-rounds" {
                cx.on_blur(&field.read(cx).focus_handle(cx), window, |ui, w, cx| {
                    if ui.s.modal.as_deref() == Some("agent-edit") && ui.s.data("agent-key") != "system_prompt" {
                        ui.s.save_agent_edit();
                        ui.sync(w, cx)
                    }
                })
                .detach();
            }
            inputs.insert(key, field);
        }
        let ask_focus = cx.focus_handle();
        cx.on_focus(&ask_focus, window, |ui, _, cx| ui.card_focused(true, cx)).detach();
        cx.on_blur(&ask_focus, window, |ui, _, cx| ui.card_focused(false, cx)).detach();
        let source = cx.new(Input::source);
        let s = State::default();
        let selecting = [select::Selecting::new(cx).with_files(&s, cx), select::Selecting::new(cx)];
        let artwork = |format, bytes: &[u8]| {
            Image::from_bytes(format, bytes.to_vec()).to_image_data(cx.svg_renderer()).expect("embedded artwork")
        };
        Self {
            #[cfg(target_os = "macos")]
            preview: Default::default(),
            source,
            file_image: Default::default(),
            thought_clocks: Default::default(),
            streams: Default::default(),
            writing: Default::default(),
            frame_pending: false,
            changes: 0,
            tree: Default::default(),
            log: Default::default(),
            diffs: Default::default(),
            model_rows: Default::default(),
            picker_rows: Default::default(),
            model_heights: Default::default(),
            git_heights: Default::default(),
            host: None,
            s,
            inputs,
            transcripts: Default::default(),
            engine_log: Default::default(),
            settings_scroll: Default::default(),
            card: Default::default(),
            preview_timer: None,
            bench_clock: None,
            recheck: None,
            settings_clock: None,
            focus,
            ask_focus,
            focused_modal: None,
            chat_press: [None, None],
            mentions: Default::default(),
            selecting,
            select_scrolls: false,
            select_menu: None,
            sidebar_keys: sidebar::Keys::new(cx),
            notifications: Default::default(),
            buddy: None,
            stage: Default::default(),
            art: artwork(ImageFormat::Png, include_bytes!("../../assets/contours.png")),
            logo: artwork(ImageFormat::Png, include_bytes!("../../assets/brand/mark-128.png")),
        }
    }
    pub(crate) fn sync(&mut self, w: &mut Window, cx: &mut Cx) {
        #[cfg(any(test, debug_assertions))]
        let started = Instant::now();
        self.apply(w, cx);
        #[cfg(any(test, debug_assertions))]
        frames::synced(started);
    }
    fn apply(&mut self, w: &mut Window, cx: &mut Cx) {
        self.frame_pending = false;
        self.changes += 1;
        self.observe_streams(cx);
        for (index, clock) in self.thought_clocks.iter_mut().enumerate() {
            clock.observe(&mut self.s, index == 1);
        }
        self.sync_file(w.scale_factor(), cx);
        self.sync_writing(w.scale_factor(), cx);
        self.sync_toast(cx);
        self.inputs["commit"].update(cx, |i, cx| i.placeholder(self.s.commit_hint(), cx));
        self.inputs["message"].update(cx, |i, cx| {
            i.placeholder(self.s.message_hint(), cx);
            i.set_menu(self.s.mention_open());
            i.set_long_paste(self.s.long_paste());
        });
        self.sync_settings_clock(w, cx);
        self.sync_setting_numbers();
        for (&k, e) in &self.inputs {
            let val = self.s.field(k);
            if e.read(cx).text() != val {
                e.update(cx, |i, cx| i.set_text(val, cx));
            }
        }
        self.sync_sidebar(w, cx);
        if self.focused_modal != self.s.modal {
            self.focused_modal = self.s.modal.clone();
            if self.s.focus.is_none()
                && !matches!(
                    self.s.modal.as_deref(),
                    Some(
                        "delete-chat"
                            | "chat-options"
                            | "remove-project"
                            | "project-options"
                            | "switch"
                            | "engine-confirm"
                            | "bench-confirm"
                            | "bench-failed"
                            | "bench-running"
                            | "select-menu"
                    )
                )
            {
                self.focus.focus(w, cx)
            }
        }
        self.sync_asking(w, cx);
        if let Some(k) = self.s.focus.take()
            && let Some(e) = self.inputs.get(k)
        {
            e.focus_handle(cx).focus(w, cx);
            if matches!(k, "rename" | "agent-rounds") {
                e.update(cx, |i, cx| i.select_all(cx));
            }
        }
        self.sync_card(cx);
        if let Some(t) = self.s.editor.pending_since {
            if self.preview_timer.as_ref().is_none_or(|p| p.0 != t) {
                self.preview_timer = Some((
                    t,
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }),
                ));
            }
        } else {
            self.preview_timer = None;
        }
        if self.s.bench.started.is_none() {
            self.bench_clock = None;
        } else if self.bench_clock.is_none() {
            self.bench_clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
        if !self.s.needs_recheck() {
            self.recheck = None;
        } else if self.recheck.is_none() {
            self.recheck = Some(cx.spawn_in(w, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                let _ = this.update_in(cx, |ui, w, cx| {
                    ui.s.recheck();
                    ui.sync(w, cx)
                });
            }));
        }
        if let Some(buddy) = &self.buddy {
            buddy.update(cx, |buddy, cx| buddy.observe(&self.s, cx));
        }
        if self.s.quit {
            cx.quit();
            return;
        }
        self.send_requests();
        cx.notify()
    }
    fn send_requests(&mut self) {
        if let Some(host) = &self.host {
            for packet in self.s.outbox.drain(..) {
                if host.requests.try_send(packet).is_err() {
                    self.s.error = "Desktop services stopped. Restart Basalt.".into();
                    break;
                }
            }
        }
    }
    fn back(&mut self) {
        use Page::*;
        let s = &mut self.s;
        if s.modal.as_deref().is_some_and(|m| m.starts_with("bench-")) {
            s.close_benchmark();
            return;
        }
        if s.cache.remove("field-menu").is_some() {
            return;
        }
        if s.modal.as_deref() == Some("agent-edit") {
            s.modal = Some("agent-settings".into());
            s.error.clear();
            return;
        }
        if s.modal.as_deref() == Some("model-settings") {
            s.close_model();
            return;
        }
        if s.modal.as_deref() == Some("uninstall") {
            s.close_uninstall();
            return;
        }
        if s.modal.is_some() {
            dismiss_dialog(s);
            return;
        }
        if s.menu {
            s.menu = false;
            return;
        }
        match s.page {
            Machines => s.leave_machines(),
            Ssh | Address => s.go(Machines),
            Pair => s.go(if s.setup.manual { Address } else { Machines }),
            Choose => s.go(Welcome),
            Install if !s.setup.busy => s.go(Ssh),
            _ if s.page.shell() => s.show_panel(Panel::Closed),
            _ => {}
        }
    }
    /// The panel opens in a moment: what is typed until then goes to its field.
    fn type_ahead(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let m = e.keystroke.modifiers;
        if !self.s.buddy.opening || m.control || m.platform || e.keystroke.key == "escape" {
            return;
        }
        cx.stop_propagation();
        self.s.type_ahead(&e.keystroke.key, e.keystroke.key_char.as_deref());
        self.sync(w, cx);
    }
    fn keyboard(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        if self.sidebar_key(e, w, cx) {
            cx.stop_propagation();
            self.sync(w, cx);
            return;
        }
        let m = e.keystroke.modifiers;
        let shortcut = (m.platform || m.control)
            && !m.shift
            && !m.alt
            && self.s.page.shell()
            && matches!(self.s.modal.as_deref(), None | Some("chat-options" | "project-options"));
        match e.keystroke.key.as_str() {
            "q" if quits(&m) => {
                if self.s.may_quit() {
                    cx.quit()
                }
            }
            "k" if shortcut => {
                self.s.menu = false;
                self.s.switcher()
            }
            "b" if shortcut => self.s.toggle_sidebar(),
            "escape" => self.back(),
            "enter" if !self.s.page.shell() => self.s.advance(),
            _ => return,
        }
        self.sync(w, cx)
    }
    fn field(&self, key: &'static str) -> Div {
        div()
            .w_full()
            .min_w_0()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(LINE))
            .px(px(13.))
            .py(px(10.))
            .bg(rgba(0x151a1fd1))
            .child(self.inputs[key].clone())
    }
}
/// Whether Q with these keys quits: Cmd on a Mac, and Ctrl on Linux, where desktops keep the Super key for themselves.
fn quits(m: &gpui::Modifiers) -> bool {
    m.platform || (cfg!(target_os = "linux") && m.control && !m.shift && !m.alt)
}
impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        #[cfg(any(test, debug_assertions))]
        let started = Instant::now();
        tally("draws", 1);
        #[cfg(target_os = "macos")]
        self.reconcile_preview();
        if self.s.modal.is_some() && self.s.picks.opening.is_some_and(|t| t.elapsed().as_millis() < 200) {
            w.request_animation_frame();
        }
        self.stage.clear();
        let shell = self.s.page.shell();
        let body = if shell { self.shell(w, cx) } else { self.welcome(w, cx) };
        // Pages with a top bar carry the caption buttons in it; the others get a standalone strip.
        let body = if (cfg!(windows) || linux_csd(w)) && !shell {
            col().size_full().child(caption::strip(w.is_maximized(), BG)).child(body.flex_1().min_h_0().h_auto())
        } else {
            body
        };
        let root = div()
            .size_full()
            .track_focus(&self.focus)
            .font_family("Geist")
            .text_color(rgb(FG))
            .bg(rgb(BG))
            .capture_any_mouse_down(cx.listener(Self::mouse_sidebar))
            .capture_key_up(cx.listener(Self::sidebar_key_up))
            .capture_key_down(cx.listener(Self::type_ahead))
            .on_key_down(cx.listener(Self::keyboard))
            .on_action(cx.listener(|ui, _: &input::Copy, _, cx| ui.copy_selected(false, cx)))
            .on_action(cx.listener(|ui, _: &select::CopyMarkdown, _, cx| ui.copy_selected(true, cx)))
            .child(body)
            .children(linux_edges(w));
        #[cfg(any(test, debug_assertions))]
        let root = frames::probe(started, root);
        root
    }
}
/// Counts work done for a frame, in tests and debug builds.
fn tally(_what: &'static str, _n: usize) {
    #[cfg(any(test, debug_assertions))]
    frames::count(_what, _n);
}
/// Linux window whose frame Basalt draws itself (client-side decorations): it gets the Windows caption buttons.
fn linux_csd(_window: &Window) -> bool {
    #[cfg(target_os = "linux")]
    return linux_frame::client(_window).is_some();
    #[cfg(not(target_os = "linux"))]
    false
}
/// Resize bands for a Linux window with client-side decorations.
fn linux_edges(_window: &Window) -> Option<Div> {
    #[cfg(target_os = "linux")]
    return linux_frame::edges(_window);
    #[cfg(not(target_os = "linux"))]
    None
}
// Test windows can observe final layout without approximating text advances in a headless font system.
#[cfg(debug_assertions)]
pub(crate) struct LayoutObserver(pub fn(&str, Bounds<Pixels>));
#[cfg(debug_assertions)]
impl Global for LayoutObserver {}
trait Measure: InteractiveElement + ParentElement {
    fn measure(self, name: impl Into<SharedString>, _cx: &App) -> Self {
        #[cfg(debug_assertions)]
        if let Some(observer) = _cx.try_global::<LayoutObserver>() {
            let report = observer.0;
            let name = name.into();
            return self.child(canvas(move |bounds, _, _| report(&name, bounds), |_, _, _, _| {}).absolute().inset_0());
        }
        self.debug_selector(|| name.into().to_string())
    }
}
impl<T: InteractiveElement + ParentElement> Measure for T {}
fn action(cx: &Cx, id: impl Into<ElementId>, d: Div, a: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    let id = id.into();
    #[cfg(debug_assertions)]
    let d = if let ElementId::Name(name) = &id
        && cx.try_global::<LayoutObserver>().is_some()
    {
        d.measure(name.clone(), cx)
    } else {
        d
    };
    // A press on a button is not a press on the surface behind it: the chat
    // transcript focuses its composer on a press there, and a button's click
    // must not bubble up to that handler.
    d.id(id).cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(
        move |ui, _, w, cx| {
            a(&mut ui.s);
            ui.sync(w, cx)
        },
    ))
}
const BG: u32 = 0x0e1114;
const FG: u32 = 0xe9ecee;
const SECOND: u32 = 0x9aa4ad;
const MUTED: u32 = 0x7d8790;
const ACCENT: u32 = 0xff7a3d;
const LINE: u32 = 0x28313a;
fn col() -> Div {
    div().flex().flex_col()
}
fn row() -> Div {
    div().flex().items_center()
}
fn label(s: impl Into<SharedString>, size: f32, c: u32) -> Div {
    tally("labels", 1);
    div().text_size(px(size)).line_height(px(size * 1.5)).text_color(rgb(c)).child(s.into())
}
fn card() -> Div {
    row().w_full().justify_between().bg(rgba(0x151a1fd1)).rounded(px(8.)).border_1().border_color(rgb(LINE))
}
pub(crate) fn default_window_size() -> Size<Pixels> {
    size(px(1280.), px(800.))
}
fn main_titlebar() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("Basalt".into()),
        // On Windows the transparent title bar also hides the native caption buttons: `caption` draws them.
        appears_transparent: true,
        traffic_light_position: Some(point(px(18.), px(20.))),
    }
}
pub(crate) fn run(raises: Option<async_channel::Receiver<basalt_desktop::host::Raise>>) {
    #[cfg(target_os = "linux")]
    basalt_desktop::launcher::check_at_startup();
    launch(default_window_size(), true, move |window, cx| {
        // a second start of Basalt asks for this window
        if let Some(raises) = raises {
            cx.spawn_in(window, async move |_, cx| {
                while let Ok(raise) = raises.recv().await {
                    let shown = cx.update(tray::show);
                    if shown.is_err() {
                        return;
                    }
                    raise.done();
                }
            })
            .detach();
        }
        Desktop::new(window, cx)
    })
}
/// The window of a start that found another Basalt open which does not answer. It starts no session.
pub(crate) fn still_open() {
    launch(default_window_size(), true, |window, cx| {
        let mut ui = Desktop::build(window, cx);
        ui.s.page = Page::StillOpen;
        ui
    })
}
pub(crate) fn launch(
    dimensions: Size<Pixels>,
    activate: bool,
    build: impl FnOnce(&mut Window, &mut Cx) -> Desktop + 'static,
) {
    gpui_platform::application().with_assets(Icons).run(move |cx: &mut App| {
        input::bindings(cx);
        select::bindings(cx);
        cx.set_cursor_hide_mode(CursorHideMode::Never);
        // Colour-fringed (subpixel) text is the default on Windows and Linux; Basalt is drawn in greyscale everywhere.
        cx.set_text_rendering_mode(TextRenderingMode::Grayscale);

        cx.text_system()
            .add_fonts(vec![
                Cow::Borrowed(include_bytes!("../../assets/geist.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/geist-mono.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/display.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/medium.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/semibold.ttf")),
            ])
            .expect("Embedded Geist fonts");

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, dimensions, cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(640.))),
                titlebar: Some(main_titlebar()),
                // Battery saving modes would otherwise halve the frame rate; the display's own rate is the limit.
                low_power_frame_interval: None,
                // Compositors draw the frame where they can; GPUI reports a client frame where they cannot (GNOME).
                #[cfg(target_os = "linux")]
                window_decorations: Some(WindowDecorations::Server),
                // The Wayland app_id and X11 WM_CLASS, which docks match to com.basaltllm.desktop.desktop for the
                // name and icon. It is the macOS bundle identifier too.
                #[cfg(target_os = "linux")]
                app_id: Some("com.basaltllm.desktop".into()),
                ..Default::default()
            },
            |window, cx| {
                let desktop = cx.new(|cx| build(window, cx));
                cx.new(|cx| buddy::Root::new(desktop, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            if let Err(e) = window.await {
                eprintln!("{}", no_window(&e.to_string()));
                std::process::exit(1);
            }
            if activate {
                cx.update(|cx| cx.activate(true));
            }
        })
        .detach();
    });
}
/// What the person reads when Basalt cannot open its window, which is nearly always a session without a screen
/// (SSH without a display, a service, a container). The cause follows in brackets.
fn no_window(cause: &str) -> String {
    format!(
        "Basalt needs a graphical desktop to open its window, and this session has none. Start it from the \
         desktop of the computer, not from a remote shell or a service. ({cause})"
    )
}
struct Icons;
impl AssetSource for Icons {
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let data: Option<&'static str> = include!(concat!(env!("OUT_DIR"), "/icons.rs"));
        Ok(data.map(|s| Cow::Borrowed(s.as_bytes())))
    }
}
#[cfg(test)]
mod no_window_tests {
    #[test]
    fn a_missing_screen_is_explained_and_keeps_the_cause() {
        let text = super::no_window("cannot open windows while headless");
        assert!(text.starts_with("Basalt needs a graphical desktop"), "{text}");
        assert!(text.ends_with("(cannot open windows while headless)"), "{text}");
    }
    #[test]
    fn ctrl_q_quits_on_linux_and_cmd_q_on_a_mac() {
        use gpui::Modifiers;
        let linux = cfg!(target_os = "linux");
        assert!(super::quits(&Modifiers { platform: true, ..Default::default() }));
        assert_eq!(super::quits(&Modifiers { control: true, ..Default::default() }), linux);
        assert!(!super::quits(&Modifiers { control: true, shift: true, ..Default::default() }));
        assert!(!super::quits(&Modifiers::default()));
    }
}
#[cfg(test)]
mod asking_tests;
#[cfg(test)]
mod caption_tests;
#[cfg(test)]
mod composer_tests;
#[cfg(all(test, target_os = "linux"))]
mod linux_frame_tests;
#[cfg(test)]
#[path = "../../tests/support/scenes.rs"]
mod parity_scenes;
#[cfg(test)]
mod project_tests;
#[cfg(test)]
mod scroll_tests;
#[cfg(test)]
mod server_page_tests;
#[cfg(test)]
mod sidebar_tests;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod window_tests;
#[cfg(test)]
mod writing_tests;
