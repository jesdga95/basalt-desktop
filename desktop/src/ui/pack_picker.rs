//! The version picker: a model's versions with their fit on this machine, size, and Recommended / Installed / In use,
//! one button that downloads the selected version or makes it the model's. The approved design is
//! ~/agent/brand/prototypes/proto-quantpicker.
use super::{
    model_list::{READS_SSD, SPILL, experts_line, fit_description},
    panels::file_size,
    settings_view::model_disk,
    shell::*,
    *,
};
use basalt_desktop::{
    fit::restart_warning,
    versions::{Action, Row, label as version_label},
};

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x74777e;
const ICON: u32 = 0x5f6268;
const CARD2: u32 = 0x1e1f23;

/// A plan in the Models list's words, and where its experts past the cards are.
fn fit_words(plan: &V) -> (String, u32, Option<String>) {
    let (word, title, color) = fit_description(plan);
    let word = match color {
        GREEN if title.starts_with("Fits across ") => "Across GPUs".to_owned(),
        GREEN => "Fits on GPU".to_owned(),
        WARN if restart_warning(plan).is_none() => "Experts in RAM".to_owned(),
        SPILL => READS_SSD.to_owned(),
        RED => "Too large".to_owned(),
        _ => word,
    };
    (word, color, experts_line(plan))
}

/// The machine the versions are planned on: its cards, their memory, the RAM and the models folder's free space.
fn machine_line(s: &State) -> String {
    let gpus = list(&s.hardware["gpus"]);
    let names: Vec<&str> =
        gpus.iter().map(|g| text(&g["name"]).trim_start_matches("NVIDIA ").trim_start_matches("GeForce ")).collect();
    let cards = match names.as_slice() {
        [] => String::new(),
        [one, rest @ ..] if rest.iter().all(|n| n == one) && !rest.is_empty() => format!("{}× {one}", names.len()),
        _ => names.join(" + "),
    };
    let gib = |mib: f64| format!("{:.0} GB", mib / 1024.);
    let vram: f64 = gpus.iter().map(|g| number(&g["vram_mib"])).sum();
    let mut parts = vec![cards];
    if vram > 0. {
        parts.push(format!("{} VRAM", gib(vram)));
    }
    if let Some(ram) = s.hardware["ram_total_mib"].as_f64() {
        parts.push(format!("{} RAM", gib(ram)));
    }
    if let Some(free) = free_bytes(s) {
        parts.push(format!("{} free", file_size(free)));
    }
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn free_bytes(s: &State) -> Option<f64> {
    model_disk(s)["free_mib"].as_f64().map(|n| n * 1048576.)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Face {
    Word,
    Hexagon,
    Icon(&'static str),
}

/// What stands beside a version's name: its state, then the recommendation. The word is an icon's tooltip.
fn marks(r: &Row, recommended: bool) -> Vec<(&'static str, Face, u32)> {
    let state = if r.downloading {
        Some(("Downloading", Face::Word, SOFT))
    } else if r.in_use {
        Some(("In use", Face::Hexagon, GREEN))
    } else if r.local.is_some() {
        Some(("Installed", Face::Icon("disk"), GREEN))
    } else {
        None
    };
    state.into_iter().chain(recommended.then_some(("Recommended", Face::Icon("star"), ACCENT))).collect()
}

/// Every icon takes the same width, so the star stays in place when an installed version comes into use.
fn mark(i: usize, (word, face, color): (&'static str, Face, u32), cx: &Cx) -> AnyElement {
    let slot = row().flex_none().size(px(15.)).justify_center();
    let slot = match face {
        Face::Word => return label(word, 12.5, color).into_any_element(),
        Face::Hexagon => slot.child(steps::status_hexagon(color)),
        Face::Icon(name) => slot.child(icon(name).size(px(15.)).text_color(rgb(color))),
    };
    slot.measure(format!("version-{i}-{word}"), cx)
        .id((word, i))
        .tooltip(move |_, cx| cx.new(|_| Tip(word.into())).into())
        .into_any_element()
}

fn button(symbol: Option<&'static str>, title: String, enabled: bool) -> Div {
    let ink = if enabled { 0x111111 } else { DIM };
    row()
        .flex_none()
        .h(px(38.))
        .px(px(18.))
        .gap(px(8.))
        .rounded(px(8.))
        .bg(rgb(if enabled { ACCENT } else { CARD2 }))
        .when(enabled, |d| d.hover(|d| d.bg(rgb(0xff8a52))))
        .when_some(symbol, |d, symbol| d.child(icon(symbol).size(px(16.)).text_color(rgb(ink))))
        .child(label(title, 14., ink).font_family("BasaltMedium"))
}

impl Desktop {
    pub(super) fn version_picker(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let id = s.versions.model.clone();
        let name = s.catalog(&id)["name"].as_str().unwrap_or(&id).to_owned();
        let rows = s.version_rows();
        let all: Vec<&str> = rows.iter().map(|r| r.file.as_str()).collect();
        let recommended = s.recommended_version();
        let head = row()
            .flex_none()
            .items_start()
            .gap(px(12.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(label(name, 19., INK).line_height(px(24.7)).font_family("BasaltSemibold"))
                    .child(
                        row()
                            .mt(px(4.))
                            .gap(px(7.))
                            .child(icon("server").size(px(14.)).text_color(rgb(ICON)))
                            .child(label(machine_line(s), 13., SOFT).truncate()),
                    ),
            )
            .child(icon_button(cx, "versions-close", "x", "Close", |s| s.close_versions()).mt(px(-4.)).mr(px(-6.)));
        let columns = row()
            .flex_none()
            .mt(px(18.))
            .mb(px(4.))
            .px(px(12.))
            .gap(px(14.))
            .child(div().w(px(20.)).flex_none())
            .child(label("Version", 12.5, DIM).flex_1())
            .child(label("Fit", 12.5, DIM).w(px(216.)).flex_none())
            .child(label("Size", 12.5, DIM).w(px(70.)).flex_none().text_right());
        let first_open = rows.iter().position(|r| r.answer.is_none());
        let mut list = scroll("versions-list")
            .flex_initial()
            .min_h_0()
            .gap(px(2.))
            .mx(px(-6.))
            .px(px(6.))
            .measure("versions-list", cx);
        if s.versions.files.is_null() && s.error.is_empty() {
            list = list.child(
                row()
                    .gap(px(10.))
                    .py(px(14.))
                    .px(px(12.))
                    .child(steps::small_spinner(self.started.elapsed().as_secs_f32()))
                    .child(label("Reading the versions…", 14., SOFT)),
            );
        }
        for (i, r) in rows.iter().enumerate() {
            let on = r.file == s.versions.chosen;
            let (title, tag) = version_label(&r.file, &all);
            let marks = marks(r, recommended.as_deref() == Some(r.file.as_str()));
            let fit = match r.answer {
                Some(plan) => {
                    let (word, color, sub) = fit_words(plan);
                    col()
                        .gap(px(1.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(steps::status_hexagon(color))
                                .child(label(word, 13., SOFT).line_height(px(19.5))),
                        )
                        .when_some(sub, |d, sub| d.child(label(sub, 12., DIM).line_height(px(16.))))
                }
                None if first_open == Some(i) => col().child(
                    row()
                        .gap(px(8.))
                        .child(steps::pulsing_hexagon(WARN, 10., 11.))
                        .child(label("Measuring…", 13., SOFT).line_height(px(19.5))),
                ),
                None => col().child(label("Queued", 13., DIM).line_height(px(19.5))),
            };
            let file = r.file.clone();
            let line = row()
                .w_full()
                .px(px(12.))
                .py(px(7.))
                .gap(px(14.))
                .rounded(px(8.))
                .when(on, |d| d.bg(rgb(CARD2)))
                .when(!on, |d| d.hover(|d| d.bg(rgb(0x1c1d21))))
                .child(
                    row()
                        .w(px(20.))
                        .flex_none()
                        .justify_center()
                        .when(on, |d| d.child(icon("check").size(px(17.)).text_color(rgb(ACCENT)))),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            row()
                                .gap(px(12.))
                                .child(label(title.clone(), 15., INK).font_family("BasaltMedium").line_height(px(22.)))
                                .when(!marks.is_empty(), |d| {
                                    d.child(row().gap(px(9.)).children(marks.into_iter().map(|m| mark(i, m, cx))))
                                }),
                        )
                        .when(tag != title, |d| {
                            d.child(label(tag, 12., SOFT).font_family("Geist Mono").line_height(px(19.)).truncate())
                        }),
                )
                .child(fit.w(px(216.)).flex_none())
                .child(label(file_size(r.size), 14., SOFT).w(px(70.)).flex_none().text_right());
            let line = line.measure(format!("version-{i}"), cx);
            list = list.child(action(cx, ("version", i), line, move |s| s.choose_version(&file)));
        }
        let free = free_bytes(s);
        let button = |symbol, title, enabled| button(symbol, title, enabled).measure("version-button", cx);
        let footer = match s.version_action(free) {
            Action::Download(n) => {
                action(cx, "version-act", button(Some("down"), format!("Download {}", file_size(n)), true), move |s| {
                    s.act_on_version(free)
                })
                .into_any_element()
            }
            Action::Use => action(cx, "version-act", button(Some("use"), "Use this version".into(), true), move |s| {
                s.act_on_version(free)
            })
            .into_any_element(),
            Action::InUse => button(None, "In use".into(), false).into_any_element(),
            Action::Downloading => button(None, "Downloading".into(), false).into_any_element(),
            Action::TooLarge => button(None, "Too large".into(), false).into_any_element(),
            Action::NeedsFree(n) => button(None, format!("Needs {} free", file_size(n)), false).into_any_element(),
            Action::Wait => div().into_any_element(),
        };
        let card = dialog_frame(720.)
            .px(px(24.))
            .pt(px(22.))
            .pb(px(20.))
            .max_h(window.viewport_size().height * 0.94)
            .measure("versions-dialog", cx)
            .on_mouse_down_out(cx.listener(|ui, _, w, cx| {
                ui.s.close_versions();
                ui.sync(w, cx)
            }))
            .child(head)
            .child(columns)
            .child(list)
            .when(!s.error.is_empty(), |d| d.child(label(s.error.clone(), 14., RED).mt(px(10.))))
            .child(row().flex_none().justify_end().mt(px(16.)).child(footer));
        dialog_layer(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{Page, json, window_tests::window},
        ACCENT, Face, GREEN, Row, SOFT, marks,
    };
    use gpui::{TestAppContext, px, size};

    const QUANTS: [(&str, u64); 11] = [
        ("UD-IQ1_S", 70),
        ("UD-IQ1_M", 72),
        ("UD-IQ2_XS", 80),
        ("UD-IQ3_XXS", 88),
        ("UD-IQ4_XS", 98),
        ("UD-Q4_K_XL", 115),
        ("NVFP4-DQ6_K", 132),
        ("NVFP4-DQ8", 132),
        ("UD-Q5_K_XL", 162),
        ("UD-Q6_K_XL", 173),
        ("Q8_0", 192),
    ];

    #[gpui::test]
    fn the_picker_lists_every_version_inside_the_window_and_downloads_the_chosen_one(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Models);
        let files: Vec<String> = QUANTS.iter().map(|(q, _)| format!("Qwen3.8-FN-{q}.basalt")).collect();
        for (width, height) in [(1280., 800.), (1000., 680.)] {
            win.simulate_resize(size(px(width), px(height)));
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    let s = &mut ui.s;
                    s.hardware =
                        json!({"gpus":[{"name":"NVIDIA GeForce RTX 5090","vram_mib":32607}],"ram_total_mib":65536});
                    s.models = json!({"catalog":{"models":[{"id":"Qwen3.8-Flash-Next","name":"Qwen3.8 Flash-Next",
                        "repo":"o/fn","packs":files}]},"local":[]});
                    s.versions.model = "Qwen3.8-Flash-Next".into();
                    s.versions.files = json!(
                        QUANTS
                            .iter()
                            .zip(&files)
                            .map(|((_, gb), f)| json!({"file":f,"size":gb * 1_000_000_000}))
                            .collect::<Vec<_>>()
                    );
                    s.versions.chosen = files[2].clone();
                    for ((_, gb), f) in QUANTS.iter().zip(&files) {
                        let off = (gb - 30) * 10;
                        let plan = if *gb > 90 {
                            json!({"error":"","memory":{"verdict":"no","cards":[{"role":"main"}]}})
                        } else {
                            json!({"error":"","memory":{"verdict":"ram","cards":[{"role":"main"}],
                                "experts":{"total":gb * 10,"bytes":gb * 1_000_000_000},
                                "host":{"experts":off,"expert_bytes":off * 100_000_000,"total":0,"available":1}}})
                        };
                        s.versions.answers.insert(f.clone(), plan);
                    }
                    s.modal = Some(basalt_desktop::versions::MODAL.into());
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            let card = win.debug_bounds("versions-dialog").expect("the dialog");
            let button = win.debug_bounds("version-button").expect("the button");
            let first = win.debug_bounds("version-0").expect("the first version");
            assert!(card.top() >= px(0.) && card.bottom() <= px(height), "{width}: the dialog fits the window");
            assert_eq!(card.size.width, px(720.), "{width}");
            assert_eq!(card.right() - button.right(), px(24.), "{width}: the button sits at the card's padding");
            assert_eq!(first.left() - card.left(), px(24.), "{width}: rows align with the header");
            assert!(button.bottom() <= card.bottom() - px(19.), "{width}: the button stays visible");
            // the list scrolls inside the card: it never pushes the button out
            let list = win.debug_bounds("versions-list").expect("the list");
            assert!(list.bottom() <= button.top() - px(16.), "{width}");
            let third = win.debug_bounds("version-3").expect("a version").center();
            win.simulate_click(third, Default::default());
            win.run_until_parked();
            win.update(|_, app| assert_eq!(view.read(app).s.versions.chosen, files[3], "{width}"));
        }
        win.update(|_, app| view.update(app, |ui, _| ui.s.outbox.clear()));
        let button = win.debug_bounds("version-button").expect("the button").center();
        win.simulate_click(button, Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert!(s.modal.is_none(), "the download closes the picker");
            assert_eq!(s.outbox[0]["args"], json!(["GET", "/m/v1/models/files?repo=o%2Ffn"]));
        });
    }

    #[gpui::test]
    fn a_versions_state_and_the_recommendation_are_icons_with_the_word_in_their_tooltip(cx: &mut TestAppContext) {
        let row = |local, in_use, downloading| Row {
            file: "M-Q8_0.basalt".into(),
            size: 1.,
            local,
            in_use,
            downloading,
            answer: None,
        };
        let here = json!({});
        let in_use = ("In use", Face::Hexagon, GREEN);
        let installed = ("Installed", Face::Icon("disk"), GREEN);
        let star = ("Recommended", Face::Icon("star"), ACCENT);
        assert_eq!(marks(&row(None, false, false), false), []);
        assert_eq!(marks(&row(None, false, false), true), [star]);
        assert_eq!(marks(&row(Some(&here), false, false), true), [installed, star]);
        assert_eq!(marks(&row(Some(&here), true, false), true), [in_use, star]);
        assert_eq!(marks(&row(None, false, true), false), [("Downloading", Face::Word, SOFT)]);

        let files = ["Qwen3.8-FN-NVFP4-DQ6_K.basalt", "Qwen3.8-FN-NVFP4-DQ8.basalt", "Qwen3.8-FN-Q8_0.basalt"];
        let path = |f: &str| format!("/m/{f}");
        let mut before = None;
        for (used, state, hidden, hover) in [
            (files[0], "version-0-In use", "version-0-Installed", "version-0-In use"),
            (files[1], "version-0-Installed", "version-0-In use", "version-0-Installed"),
            (files[1], "version-0-Installed", "version-0-In use", "version-0-Recommended"),
        ] {
            // debug_bounds keeps what earlier frames drew, so each case has a window of its own
            let (view, win) = window(cx, Page::Models);
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    let s = &mut ui.s;
                    s.models = json!({"catalog":{"models":[{"id":"Qwen3.8-Flash-Next","name":"Qwen3.8 Flash-Next",
                        "repo":"o/fn","packs":files}]},"local":files[..2].iter().map(|f|
                        json!({"model":"Qwen3.8-Flash-Next","file":f,"path":path(f)})).collect::<Vec<_>>()});
                    s.config = json!({"text":json!({"models":[{"alias":"q","model":path(used)}]}).to_string()});
                    s.server = json!({"state":"running"});
                    s.frame = json!({"engine":{"model":path(used)},"models":[{"id":"q","status":{"value":"loaded"}}]});
                    s.versions.model = "Qwen3.8-Flash-Next".into();
                    s.versions.files = json!(files.map(|f| json!({"file":f,"size":1_000_000_000})));
                    s.versions.chosen = files[0].into();
                    s.versions.answers.insert(files[0].into(), json!({"error":"","recommended":files[0]}));
                    s.modal = Some(basalt_desktop::versions::MODAL.into());
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            let state = win.debug_bounds(state).expect(state);
            let star = win.debug_bounds("version-0-Recommended").expect("the star");
            let line = win.debug_bounds("version-0").expect("the row");
            assert_eq!(star.left() - state.right(), px(9.));
            assert_eq!((star.size, star.center().y), (state.size, state.center().y));
            assert_eq!(*before.get_or_insert((state, star, line)), (state, star, line), "nothing shifts");
            for absent in [hidden, "version-1-Recommended", "version-2-Installed", "version-2-In use", "tooltip"] {
                assert!(win.debug_bounds(absent).is_none(), "{hover}: {absent}");
            }
            let at = win.debug_bounds(hover).expect(hover).center();
            win.simulate_mouse_move(at, None, Default::default());
            win.executor().advance_clock(std::time::Duration::from_secs(1));
            win.run_until_parked();
            assert!(win.debug_bounds("tooltip").is_some(), "{hover}: the icon has a tooltip");
        }
    }
}
