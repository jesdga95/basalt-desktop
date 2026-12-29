//! Where a chat begins: the empty chat, the first folder, and the choice of the project it works in.
use super::{shell::*, *};

pub(super) fn project_path(path: &str) -> String {
    shorten_home(path, dirs::home_dir().as_deref().and_then(|h| h.to_str()))
}
/// A path under this user's own home folder written with `~`; any other path, such as `/Users/Shared/work` on a Mac
/// where home is `/Users/geoff`, is shown in full.
fn shorten_home(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(|h| h.trim_end_matches(['/', '\\'])).filter(|h| !h.is_empty()) else {
        return path.into();
    };
    match path.strip_prefix(home) {
        Some("") => "~".into(),
        Some(rest) if rest.starts_with(['/', '\\']) => format!("~{rest}"),
        _ => path.into(),
    }
}
fn folder_row(symbol: &'static str, title: &str, selected: bool) -> Div {
    let other = symbol != "folder";
    row()
        .relative()
        .gap(px(12.))
        .px(px(16.))
        .h(px(49.25))
        .flex_none()
        .rounded(px(10.))
        .bg(rgb(if selected { 0x1e1f23 } else { CARD }))
        .hover(|d| d.bg(rgb(0x1e1f23)))
        .when(selected, |d| {
            d.child(div().absolute().inset_0().border_1().border_color(rgba(0xff7a3d73)).rounded(px(10.)))
        })
        .child(icon(symbol).size(px(16.)).text_color(rgb(0x6c6f76)))
        .child(
            label(title.to_owned(), 15., if other { SOFT } else { 0xe9eaec })
                .line_height(px(23.25))
                .when(!other, |d| d.font_family("BasaltMedium").max_w(relative(0.5)))
                .flex_none()
                .truncate(),
        )
}
impl Desktop {
    pub(super) fn recent_folders(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let mut entries = list(&s.folders).iter().take(5).collect::<Vec<_>>();
        if s.chat.folder.is_object() && !entries.iter().any(|f| f["path"] == s.chat.folder["path"]) {
            entries.insert(0, &s.chat.folder);
        }
        col()
            .gap(px(6.))
            .children(entries.into_iter().enumerate().map(|(i, f)| {
                let path = text(&f["path"]).to_owned();
                let body = folder_row("folder", text(&f["name"]), s.chat.folder["path"] == path)
                    .when(i == 0, |d| d.measure("pick-first", cx))
                    .child(
                        label(project_path(&path), 13., 0x84878e)
                            .flex_1()
                            .text_right()
                            .min_w_0()
                            .font_family("Geist Mono")
                            .truncate(),
                    );
                action(cx, ("folder", i), body, move |s| s.move_to_folder(path.clone()))
            }))
            .child(action(cx, "pick-other", folder_row("plus", "Choose another folder", false), |s| s.picker("folder")))
    }
    pub(super) fn empty_chat(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let name = (!s.chat_model().is_empty()).then(|| engine_view::display_name(s, s.chat_model(), ""));
        let who = name.as_deref().unwrap_or("the model");
        let start = s.configured() && s.server["state"] != "running" && s.server["state"] != "starting";
        col()
            .w_full().max_w(px(520.)).flex_none()
            .child(label("What are we working on?",30.,0xe9eaec).measure("pick-title",cx).line_height(px(33.)).font_family("BasaltDisplay").text_center())
            // the composer has the project; without any, the first one is chosen here
            .when(list(&s.folders).is_empty() && !s.folders.is_null(), |d| {
                d.child(label(format!("Pick the folder {who} works in. It reads and edits files only there."), 15., SOFT).line_height(px(23.25)).measure("pick-sub",cx).text_center().mt(px(10.)).mb(px(28.)))
                    .child(action(cx, "pick-first", folder_row("fplus", "Choose a folder", false).measure("pick-first", cx), |s| s.picker("project")))
            })
            .when(s.chat_model().is_empty(), |d| {
                d.child(label(
                    if s.direct() {
                        "Waiting for the Basalt API. Desktop will reconnect automatically."
                    } else if start {
                        "The engine is not running. Start it here. You can type your first message while the model loads."
                    } else if s.model_coming() {
                        "The model is loading. Your first message goes as soon as it is ready."
                    } else {
                        "Pick a model in Models."
                    },
                    14.,
                    MUTED,
                ).text_center().mt(px(22.)).mb(px(12.)))
                .when(start, |d| d.child(row().justify_center().child(primary_button(cx, "Start the engine", State::start_engine))))
                .when(!s.direct() && !start && !s.model_coming(), |d| {
                    d.child(row().justify_center().child(primary_button(cx, "Open Models", |s| s.go(Page::Models))))
                })
            })
    }
    /// The composer's project button: every project, and a folder that is not one yet.
    pub(super) fn projects_menu(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let projects = s.groups().iter().filter(|g| !g.folder.is_null()).map(|g| {
            let id = text(&g.folder["id"]).to_owned();
            let current = s.chat.folder["id"] == id.as_str();
            let body = sidebar::menu_row("folder")
                .flex_none()
                .when(current, |d| d.bg(rgb(HOVER)))
                .child(label(text(&g.folder["name"]).to_owned(), 14., 0xe9eaec).line_height(px(21.7)).truncate())
                .when(!g.parent.is_empty(), |d| {
                    d.child(label(g.parent.clone(), 14., 0x84878e).line_height(px(21.7)).truncate())
                })
                .child(div().flex_1())
                .when(current, |d| d.child(icon("check").size(px(16.)).text_color(rgb(ACCENT))));
            let name = format!("choose-{id}");
            action(cx, SharedString::from(name.clone()), body, move |s| s.choose_project(&id))
                .debug_selector(move || name)
        });
        col()
            .child(scroll("projects-menu").flex_initial().max_h(px(280.)).gap(px(1.)).children(projects))
            .child(div().h(px(1.)).my(px(4.)).mx(px(2.)).bg(rgb(HOVER)).flex_none())
            .child(
                action(
                    cx,
                    "add-project-here",
                    sidebar::menu_row("fplus").child(label("Add a folder", 14., 0xe9eaec).line_height(px(21.7))),
                    |s| s.picker("project"),
                )
                .debug_selector(|| "add-project-here".into()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::shorten_home;
    #[test]
    fn only_the_users_own_home_becomes_a_tilde() {
        assert_eq!(shorten_home("/Users/geoff/work/app", Some("/Users/geoff")), "~/work/app");
        assert_eq!(shorten_home("/Users/geoff", Some("/Users/geoff/")), "~");
        assert_eq!(shorten_home("/Users/Shared/duckwerks", Some("/Users/geoff")), "/Users/Shared/duckwerks");
        assert_eq!(shorten_home("/Users/geoffrey/x", Some("/Users/geoff")), "/Users/geoffrey/x");
        assert_eq!(shorten_home("C:\\Users\\jo\\code", Some("C:\\Users\\jo")), "~\\code");
        assert_eq!(shorten_home("/srv/app", None), "/srv/app");
    }
}
