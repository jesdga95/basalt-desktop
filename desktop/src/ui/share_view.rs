use super::{
    pages::line,
    settings_view::{empty, face, heading, rows},
    shell::*,
    *,
};
use basalt_desktop::sharing::{base, examples, mask};

fn copy(cx: &Cx, id: impl Into<ElementId>, view: Div, value: String) -> Stateful<Div> {
    let id = id.into();
    let view = if let ElementId::Name(name) = &id { view.measure(name.clone(), cx) } else { view };
    view.id(id).cursor_pointer().tooltip(|_, cx| cx.new(|_| Tip("Copy".into())).into()).on_click(cx.listener(
        move |ui, _, _, cx| {
            ui.copy_text(value.clone(), "Copied.", cx);
        },
    ))
}
fn copy_icon() -> Div {
    sidebar::icon_control("copy", 36., 36., 17., HOVER)
}
fn url_row(cx: &Cx, id: impl Into<ElementId>, name: &str, detail: &str, url: String) -> Div {
    pages::line_card()
        .child(
            col()
                .flex_1()
                .min_w_0()
                .child(pages::line_name(name.to_owned()))
                .child(label(url.clone(), 13., SOFT).font_family("Geist Mono").truncate())
                .when(detail != "Base URL", |d| d.child(label(detail.to_owned(), 12., MUTED))),
        )
        .child(copy(cx, id, copy_icon(), url))
}
fn toggle(cx: &Cx, saving: Option<&str>, key: &'static str, title: &str, hint: &str, on: bool) -> Stateful<Div> {
    let row = line(title.to_owned(), hint.to_owned()).child(toggle_switch(on, saving == Some(key)));
    if saving.is_some() {
        return row.measure(key, cx).id(key);
    }
    action(cx, key, row, move |s| s.toggle_share(key))
}
fn expand(cx: &Cx, key: &'static str, title: &'static str, on: bool) -> Stateful<Div> {
    action(
        cx,
        key,
        label(title, 13., SOFT).mt(px(6.)).px(px(2.)).py(px(10.)).hover(|d| d.text_color(rgb(0xe9eaec))),
        move |s| {
            s.cache.insert(key.into(), json!(!on));
        },
    )
}
impl Desktop {
    pub fn share_section(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let sh = s.sharing();
        let Some(on) = sh["share_api"].as_bool() else { return empty("Checking API access…") };
        let section = col().flex_none();
        let saving = s.share_saving();
        let mut body = rows().child(toggle(
            cx,
            saving,
            "share_api",
            "Share the API on my network",
            "Apps on other computers can use this server's models through the OpenAI and Anthropic APIs.",
            on,
        ));
        if !on {
            return section.child(body).child(empty("Only this computer's Basalt app can reach the engine."));
        }
        let port = sh["share_port"].as_u64().unwrap_or_default();
        let mut connection = vec![
            line("Port", "Where apps connect")
                .when(saving == Some("share_port") && s.modal.is_none(), |d| d.child(steps::save_indicator(SOFT)))
                .child(self.setting_number("settings-port", 72., cx)),
        ];
        let addresses = list(&sh["addresses"]);
        let url = addresses.first().map(|a| base(text(&a["address"]), port));
        if let Some(u) = &url {
            let openai = format!("{u}/v1");
            connection.push(url_row(cx, "copy-openai", "OpenAI", "Base URL", openai));
            connection.push(url_row(cx, "copy-anthropic", "Anthropic", "Base URL", u.clone()));
        } else {
            connection.push(empty("This computer has no private network address to share on."))
        }
        let models = list(&sh["models"]);
        if !models.is_empty() {
            connection.push(line("Model names", "Put one in the client's model field.").child(
                row().max_w(relative(0.6)).gap(px(6.)).flex_wrap().children(models.iter().enumerate().map(|(i, m)| {
                    copy(
                        cx,
                        ("share-model", i),
                        label(text(m).to_owned(), 12.5, SOFT)
                            .font_family("Geist Mono")
                            .rounded(px(7.))
                            .bg(rgb(0x1e1f23))
                            .hover(|d| d.bg(rgb(HOVER)))
                            .py(px(4.))
                            .px(px(10.)),
                        text(m).to_owned(),
                    )
                })),
            ));
        }
        body = body.child(heading("Connection")).child(pages::card_rows(connection));
        if addresses.len() > 1 {
            let open = s.data("share-more") == true;
            body = body.child(expand(cx, "share-more", "Other addresses", open));
            if open {
                for (i, a) in addresses.iter().enumerate().skip(1) {
                    let name = if a["kind"] == "tailscale" { "Tailscale" } else { text(&a["interface"]) };
                    let u = format!("{}/v1", base(text(&a["address"]), port));
                    body = body.child(url_row(cx, ("other-address", i), name, "OpenAI base URL", u));
                }
            }
        }
        let require = sh["share_key"] == true;
        let key = sh["key"].as_str().filter(|_| require);
        let visible = s.data("share-visible") == true;
        let mut auth = pages::card().px(px(20.)).child(
            toggle(
                cx,
                saving,
                "share_key",
                "Require a key",
                if require { "Apps send this key with each request." } else { "Apps connect without a key." },
                require,
            )
            .when(key.is_none(), |d| d.border_b_0()),
        );
        if let Some(k) = key {
            auth = auth.child(
                line("API key", "Clients send it as their API key.")
                    .border_b_0()
                    .child(
                        label(if visible { k.to_owned() } else { mask(k) }, 13., 0xe9eaec)
                            .font_family("Geist Mono")
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(action(cx, "share-visible", face(if visible { "Hide" } else { "Show" }), move |s| {
                                s.cache.insert("share-visible".into(), json!(!visible));
                            }))
                            .child(copy(cx, "copy-key", copy_icon(), k.into()))
                            .child(action(cx, "share-rotate", face("Regenerate"), State::ask_regenerate)),
                    ),
            );
        }
        body = body.child(heading("Authentication")).child(auth);
        if let Some(url) = url {
            let open = s.data("share-examples") == true;
            body = body.child(expand(cx, "share-examples", "Use it from…", open));
            if open {
                let model = sh["models"][0].as_str().unwrap_or("model");
                let masked = key.map(mask);
                let display = examples(&url, model, masked.as_deref());
                for ((name, raw), (_, shown)) in examples(&url, model, key).into_iter().zip(display) {
                    body = body.child(
                        col()
                            .bg(rgb(CARD))
                            .rounded(px(10.))
                            .py(px(12.))
                            .px(px(18.))
                            .child(
                                row()
                                    .justify_between()
                                    .child(label(name, 15., FG).font_family("BasaltMedium"))
                                    .child(copy(cx, name, copy_icon(), raw)),
                            )
                            .child(label(shown, 13., SOFT).mt(px(6.)).font_family("Geist Mono").whitespace_normal()),
                    );
                }
            }
        }
        section
            .child(body)
            .when(!require, |d| {
                d.child(label("Anyone on your network can use this server's models.", 14., 0xd9a35a).mt(px(8.)))
            })
            .when(s.data("/m/v1/machine")["os"] == "windows", |d| {
                d.child(empty("Windows may ask to allow Basalt through the firewall."))
            })
    }
    pub(super) fn share_dialog(&self, mode: &str) -> DialogPrompt {
        let prompt = if mode == "share-port" {
            DialogPrompt::new(
                "API port",
                "Choose a port from 1024 to 65535. The engine restarts if running.",
                "Save",
                State::save_share_port,
            )
            .child(self.field("share-port"))
        } else {
            DialogPrompt::new(
                "Regenerate the key?",
                "Apps using the old key stop working until you paste the new one.",
                "Regenerate",
                State::regenerate_share_key,
            )
            .destructive()
        };
        prompt.saving(self.s.share_saving().is_some())
    }
}
