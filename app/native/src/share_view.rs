use super::{pages::line, shell::*, *};
use basalt_desktop::sharing::{base, examples, mask};

fn copy(id: impl Into<ElementId>, title: &str, value: String) -> Stateful<Div> {
    control("copy", title.to_owned())
        .id(id)
        .cursor_pointer()
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.clone())))
}
fn toggle(cx: &Cx, key: &'static str, title: &str, hint: &str, on: bool) -> Div {
    line(title.to_owned(), hint.to_owned()).child(action(
        cx,
        key,
        control(if on { "check" } else { "" }, if on { "On" } else { "Off" }),
        move |s| s.toggle_share(key),
    ))
}
fn expand(cx: &Cx, key: &'static str, title: &str, on: bool) -> Stateful<Div> {
    action(cx, key, control(if on { "down" } else { "chev" }, title.to_owned()), move |s| {
        s.cache.insert(key.into(), json!(!on));
    })
}
impl Desktop {
    pub fn share_section(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let sh = s.sharing();
        let Some(on) = sh["share_api"].as_bool() else { return div() };
        let mut body = section().child(head("API")).child(toggle(
            cx,
            "share_api",
            "Share the API on my network",
            "Apps on other computers can use this server’s models through the OpenAI and Anthropic APIs.",
            on,
        ));
        if s.data("share-saving") == true {
            return body.child(label("Saving…", 14., SOFT));
        }
        if !on {
            return body.child(label("Only this computer’s Basalt app can reach the engine.", 14., SOFT));
        }
        let port = sh["share_port"].as_u64().unwrap_or_default();
        body = body.child(line("Port", format!("Apps connect on port {port}")).child(button(
            cx,
            "Change port",
            State::share_port,
        )));
        let addresses = list(&sh["addresses"]);
        let url = addresses.first().map(|a| base(text(&a["address"]), port));
        if let Some(u) = &url {
            let openai = format!("{u}/v1");
            body = body
                .child(line("OpenAI", openai.clone()).child(copy("copy-openai", "", openai)))
                .child(line("Anthropic", u.clone()).child(copy("copy-anthropic", "", u.clone())));
        } else {
            body = body.child(label("This computer has no private network address to share on.", 14., SOFT))
        }
        let models = list(&sh["models"]);
        if !models.is_empty() {
            body = body.child(label("Model names", 15., FG)).child(row().flex_wrap().children(
                models.iter().enumerate().map(|(i, m)| copy(("share-model", i), text(m), text(m).to_owned())),
            ))
        }
        let require = sh["share_key"] == true;
        let key = sh["key"].as_str().filter(|_| require);
        let visible = s.data("share-visible") == true;
        if let Some(k) = key {
            body = body.child(
                line("API key", if visible { k.into() } else { mask(k) })
                    .child(button(cx, if visible { "Hide" } else { "Show" }, move |s| {
                        s.cache.insert("share-visible".into(), json!(!visible));
                    }))
                    .child(copy("copy-key", "Copy", k.into()))
                    .child(button(cx, "Regenerate", State::ask_regenerate)),
            );
        }
        body = body.child(toggle(
            cx,
            "share_key",
            "Require a key",
            if require { "Apps send the key above." } else { "Apps connect without a key." },
            require,
        ));
        if !require {
            body = body.child(label("Anyone on your network can use this server’s models.", 14., ACCENT))
        }
        if addresses.len() > 1 {
            let open = s.data("share-more") == true;
            body = body.child(expand(cx, "share-more", "Other addresses", open));
            if open {
                for (i, a) in addresses.iter().enumerate().skip(1) {
                    let name = if a["kind"] == "tailscale" { "Tailscale" } else { text(&a["interface"]) };
                    let u = format!("{}/v1", base(text(&a["address"]), port));
                    body = body.child(line(name.to_owned(), u.clone()).child(copy(("other-address", i), "", u)));
                }
            }
        }
        if let Some(url) = url {
            let open = s.data("share-examples") == true;
            body = body.child(expand(cx, "share-examples", "Use it from…", open));
            if open {
                let model = sh["models"][0].as_str().unwrap_or("model");
                let masked = key.map(mask);
                let display = examples(&url, model, if visible { key } else { masked.as_deref() });
                for ((name, raw), (_, shown)) in examples(&url, model, key).into_iter().zip(display) {
                    body = body
                        .child(row().justify_between().child(label(name, 15., FG)).child(copy(name, "Copy", raw)))
                        .child(code_block(&shown));
                }
            }
        }
        body.when(s.data("/m/v1/machine")["os"] == "windows", |d| {
            d.child(label("Windows may ask to allow Basalt through the firewall.", 14., SOFT))
        })
    }
    pub fn share_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let (title, content, yes, save): (&str, Div, &'static str, fn(&mut State)) = if mode == "share-port" {
            (
                "API port",
                section()
                    .child(label("Choose a port from 1024 to 65535. The engine restarts if running.", 14., SOFT))
                    .child(self.field("share-port")),
                "Save",
                State::save_share_port,
            )
        } else {
            (
                "Regenerate the key?",
                section().child(label("Apps using the old key stop working until you paste the new one.", 14., FG)),
                "Regenerate",
                State::regenerate_share_key,
            )
        };
        (
            title.into(),
            content.child(
                row()
                    .justify_end()
                    .gap(px(10.))
                    .child(button(cx, "Cancel", |s| s.modal = None))
                    .child(button(cx, yes, save)),
            ),
        )
    }
}
