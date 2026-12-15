//! Machines: the paired list, Use this PC, pairing by code from the discovered list (or by address), and
//! installing the Manager over SSH against one of the machine's `~/.ssh/config` hosts.

use gpui::prelude::*;
use gpui::{div, px, Context, IntoElement, ParentElement, Styled, Window};
use serde_json::json;

use crate::app::{BasaltApp, Page};
use crate::model::MachineKind;
use crate::paths;
use crate::service::Cmd;
use crate::ssh::SshTarget;
use crate::theme;
use crate::views::{btn, heading, note, primary_btn, quiet_btn};

impl BasaltApp {
    /// Use this PC: start the bundled Manager here and pair with it through its owner secret.
    pub fn pair_local(&mut self, cx: &mut Context<BasaltApp>) {
        let Some(binary) = paths::binary_path("manager") else {
            self.toast("No bundled Manager binary was found. Package the app (resources/bin) or set BASALT_MANAGER_BIN to a build.", false);
            return;
        };
        self.busy("pair-local");
        let _ = self.cmd.send(Cmd::PairLocal { binary, name: paths::hostname() });
        cx.notify();
    }

    pub fn discover(&mut self, cx: &mut Context<BasaltApp>) {
        if self.discovering {
            return;
        }
        self.discovering = true;
        let _ = self.cmd.send(Cmd::Discover);
        cx.notify();
    }

    pub fn pair_lan(&mut self, host: String, port: u16, cx: &mut Context<BasaltApp>) {
        let code = self.lan_code.read(cx).content().trim().to_string();
        if code.is_empty() {
            self.toast("Type the code the box shows.", false);
            return;
        }
        let name = {
            let n = self.pair_name.read(cx).content().trim().to_string();
            if n.is_empty() {
                paths::hostname()
            } else {
                n
            }
        };
        self.busy("pair-lan");
        let _ = self.cmd.send(Cmd::PairLan { host, port, code, name });
        cx.notify();
    }

    pub fn pair_ssh(&mut self, cx: &mut Context<BasaltApp>) {
        let target = self.ssh_target.read(cx).content().trim().to_string();
        if target.is_empty() {
            self.toast("Type the ssh target (user@host or an ~/.ssh/config host).", false);
            return;
        }
        let args_text = self.ssh_args.read(cx).content().trim().to_string();
        let args: Vec<String> = args_text.split_whitespace().map(str::to_string).collect();
        let name = {
            let n = self.pair_name.read(cx).content().trim().to_string();
            if n.is_empty() {
                paths::hostname()
            } else {
                n
            }
        };
        let mut binaries: Vec<(String, String, std::path::PathBuf)> = Vec::new();
        for (os, arch) in [("linux", "x64"), ("linux", "arm64"), ("windows", "x64"), ("windows", "arm64")] {
            if let Some(p) = paths::bundled_for(os, arch, "manager") {
                binaries.push((os.to_string(), arch.to_string(), p));
            }
        }
        if binaries.is_empty() {
            self.toast("No bundled Manager builds were found (resources/bin). Package the app or set BASALT_MANAGER_BIN for the local machine.", false);
            return;
        }
        self.busy("pair-ssh");
        let _ = self.cmd.send(Cmd::PairSsh { target: SshTarget { target, args }, name, binaries });
        cx.notify();
    }

    pub fn remove_machine(&mut self, id: &str, cx: &mut Context<BasaltApp>) {
        if let Err(e) = self.store.remove(id) {
            self.toast(e, false);
            return;
        }
        let was_current = self.current.as_ref().is_some_and(|m| m.info.id == id);
        self.machines = self.store.list();
        if was_current {
            self.current = None;
            if let Some(next) = self.store.current() {
                self.select_machine(&next.id, cx);
            }
        }
        cx.notify();
    }
}

fn field(label: &str, editor: gpui::Entity<crate::editor::Editor>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_size(px(13.0)).text_color(theme::FG3).child(label.to_string()))
        .child(div().rounded_md().bg(theme::CARD).px(px(10.0)).py(px(7.0)).child(editor))
}

pub fn render(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col = crate::views::page_scroll("page-machines").child(heading("Machines")).child(note(
        "Pair a GPU box by LAN or SSH, or use this computer. Pairing by code proves the box's certificate.",
    ));

    // Paired machines.
    if app.machines.is_empty() {
        col = col.child(note("No machines paired yet."));
    }
    for m in app.machines.clone() {
        let is_current = app.current.as_ref().is_some_and(|c| c.info.id == m.id);
        let id = m.id.clone();
        let id_remove = m.id.clone();
        let peek = app.peeks.get(&m.id).cloned();
        let sub = match &peek {
            Some((state, model)) => {
                if model.is_empty() {
                    format!("{} · {}:{}", state, m.host, m.port)
                } else {
                    format!("{} · {} · {}:{}", state, model, m.host, m.port)
                }
            }
            None => format!("{}:{}", m.host, m.port),
        };
        let kind = match m.kind {
            MachineKind::Local => "this computer",
            MachineKind::Lan => "LAN",
            MachineKind::Ssh => "SSH",
        };
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .rounded_lg()
                .bg(if is_current { theme::CARD2 } else { theme::CARD })
                .px(px(14.0))
                .py(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .child(div().child(m.name.clone()))
                        .child(div().text_size(px(13.0)).text_color(theme::FG3).child(format!("{kind} · {sub}"))),
                )
                .when(!is_current, |d| {
                    d.child(
                        btn("sel-machine", "Use")
                            .on_click(cx.listener(move |this, _ev, _w, cx| this.select_machine(&id, cx))),
                    )
                })
                .child(quiet_btn("rm-machine", "Remove").on_click(cx.listener(move |this, _ev, _w, cx| {
                    if this.confirm.as_deref() == Some(format!("remove-machine:{}", id_remove).as_str()) {
                        this.confirm = None;
                        this.remove_machine(&id_remove.clone(), cx);
                    } else {
                        this.confirm = Some(format!("remove-machine:{}", id_remove));
                        this.toast("Press Remove again to forget this machine.", false);
                        cx.notify();
                    }
                }))),
        );
    }

    // Use this PC.
    let has_local = app.machines.iter().any(|m| m.kind == MachineKind::Local);
    col = col.child(heading("This computer"));
    if app.local_gpu == Some(false) {
        col = col.child(note("No NVIDIA GPU was found here (nvidia-smi lists none), so the engine cannot run on this computer. Pair a GPU box instead."));
    } else if has_local {
        col = col.child(note("This computer is paired and serves as a machine."));
    } else {
        col = col
            .child(note("Run the engine here: the app starts its bundled Manager on this computer and pairs with it."));
        col = col.child(
            div().flex().gap_2().child(
                primary_btn("pair-local", if app.is_busy("pair-local") { "Starting…" } else { "Use this PC" })
                    .on_click(cx.listener(|this, _ev, _w, cx| this.pair_local(cx))),
            ),
        );
    }

    // LAN discovery and pairing by code.
    col = col.child(heading("On the network"));
    col = col.child(note("Machines with LAN on announce themselves. Pick one, then type the code on its screen."));
    col = col.child(
        div().flex().gap_2().child(
            btn("discover", if app.discovering { "Looking…" } else { "Look for machines" })
                .on_click(cx.listener(|this, _ev, _w, cx| this.discover(cx))),
        ),
    );
    for f in app.discovered.clone() {
        let gpus = if f.gpus.is_empty() { String::new() } else { format!(" · {}", f.gpus.join(", ")) };
        let host = f.host.clone();
        let port = f.port;
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .rounded_lg()
                .bg(theme::CARD)
                .px(px(14.0))
                .py(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .child(div().child(format!("{}{}", f.name, gpus)))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(theme::FG3)
                                .child(format!("{}:{} · v{}", f.host, f.port, f.version)),
                        ),
                )
                .child(btn("pair-discovered", "Pair").on_click(cx.listener(move |this, _ev, _w, cx| {
                    this.pair_lan(host.clone(), port, cx);
                }))),
        );
    }
    let manual_host = app.page_data.get("lan-host").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let _ = manual_host;
    col = col.child(field("Host and port (by address, without discovering)", app.repo_url.clone()));
    col = col.child(div().flex().gap_2().child(quiet_btn("pair-address", "Pair by address").on_click(cx.listener(
        |this, _ev, _w, cx| {
            let text = this.repo_url.read(cx).content().trim().to_string();
            let (host, port) = match text.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(7443)),
                None => (text.clone(), 7443),
            };
            if host.is_empty() {
                this.toast("Type the box's address, like 192.168.1.20 or 192.168.1.20:7443.", false);
                return;
            }
            this.pair_lan(host, port, cx);
        },
    ))));
    col = col.child(field("Pairing code from the box", app.lan_code.clone()));
    col = col.child(field("This device's name", app.pair_name.clone()));
    col =
        col.child(note("Or pair by address: use a discovered machine above, or pair from Machines after discovering."));

    // SSH.
    col = col.child(heading("Over SSH"));
    col = col.child(note("The app installs the Manager with your own ssh and key, checks the upload, pairs inside the session, and tunnels to it. It downloads nothing."));
    let hosts = crate::ssh::list_ssh_hosts(&crate::paths::home_dir().join(".ssh").join("config"));
    if !hosts.is_empty() {
        let mut row = div().flex().flex_wrap().gap_1();
        for h in hosts {
            let h2 = h.clone();
            row = row.child(quiet_btn("ssh-host", h.clone()).on_click(cx.listener(move |this, _ev, _w, cx| {
                this.ssh_target.update(cx, |e, cx| e.set_content(&h2, cx));
            })));
        }
        col = col.child(row);
    }
    col = col.child(field("SSH target", app.ssh_target.clone()));
    col = col.child(field("Extra ssh arguments (optional)", app.ssh_args.clone()));
    col = col.child(
        div().flex().gap_2().child(
            primary_btn("pair-ssh", if app.is_busy("pair-ssh") { "Installing…" } else { "Install and pair over SSH" })
                .on_click(cx.listener(|this, _ev, _w, cx| this.pair_ssh(cx))),
        ),
    );
    col = col.child(
        quiet_btn("to-first", "Back to welcome").on_click(cx.listener(|this, _ev, _w, cx| this.go(Page::First, cx))),
    );
    #[allow(unused_variables)]
    let _ = json!({});
    col
}
