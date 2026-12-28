use super::*;

pub(super) struct Quick {
    desktop: Entity<Desktop>,
    mode: Popup,
    focus: FocusHandle,
}

impl Desktop {
    pub(super) fn popup(&mut self, mode: Popup, anchor: Bounds<Pixels>, cx: &mut Cx) {
        if self.pet.opening {
            return;
        }
        let toggle = self.pet.popup.is_some_and(|(m, _)| m == mode);
        self.pet.collapse(cx);
        if toggle {
            cx.notify();
            return;
        }
        let Some(area) = screen_at(anchor.center(), cx) else { return };
        let dimensions = if mode == Popup::Chat { size(px(360.), px(440.)) } else { size(px(212.), px(288.)) };
        let above = point(anchor.right() - dimensions.width, anchor.top() - dimensions.height);
        let origin = if above.y >= area.top() {
            above
        } else if anchor.bottom() + dimensions.height <= area.bottom() {
            point(above.x, anchor.bottom())
        } else if anchor.left() - area.left() >= dimensions.width {
            point(anchor.left() - dimensions.width, anchor.top())
        } else {
            point(anchor.right(), anchor.top())
        };
        let bounds = fit(origin, dimensions, area);
        let desktop = cx.entity();
        self.pet.opening = true;
        let opening = cx.open_window(options(bounds, false, false), move |w, cx| {
            w.set_window_title(if mode == Popup::Chat { "Ask Salty" } else { "Salty" });
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(w, cx);
                cx.observe(&desktop, |_, _, cx| cx.notify()).detach();
                let handle = w.window_handle();
                if mode == Popup::Menu {
                    cx.observe_window_activation(w, |_, w, _| {
                        if !w.is_window_active() {
                            w.remove_window();
                        }
                    })
                    .detach();
                }
                let owner = desktop.downgrade();
                cx.on_release(move |_, cx| {
                    let _ = owner.update(cx, |ui, cx| {
                        if ui.pet.popup.is_some_and(|(_, h)| h == handle) {
                            ui.pet.popup = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
                Quick { desktop, mode, focus }
            })
        });
        cx.spawn(async move |this, cx| {
            let result = opening.await;
            let _ = this.update(cx, |ui, cx| {
                ui.pet.opening = false;
                match result {
                    Ok(h) if ui.s.buddy.pet.enabled && ui.s.page.shell() => {
                        ui.pet.popup = Some((mode, h.into()));
                        if mode == Popup::Chat {
                            if ui.s.panel == Panel::Salty {
                                ui.s.panel = Panel::Closed;
                            }
                            ui.s.buddy.opening = false;
                            ui.s.greet_salty();
                            ui.s.focus = None;
                            ui.send_requests();
                            let focus = ui.inputs["salty"].focus_handle(cx);
                            cx.defer(move |cx| {
                                let _ = h.update(cx, |_, w, cx| focus.focus(w, cx));
                            });
                        }
                    }
                    Ok(h) => close(h.into(), cx),
                    Err(e) => ui.s.error = format!("Could not open Salty. {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn raise_main(&mut self, cx: &mut Cx, open: impl FnOnce(&mut State) + 'static) {
        self.pet.collapse(cx);
        let Some(main) = self.pet.main else { return };
        let desktop = cx.entity();
        cx.defer(move |cx| {
            let _ = main.update(cx, move |_, w, cx| {
                cx.activate(true);
                w.activate_window();
                desktop.update(cx, |ui, cx| {
                    open(&mut ui.s);
                    ui.sync(w, cx);
                });
            });
        });
    }

    fn menu_body(&self, cx: &Cx) -> Div {
        let p = self.s.buddy.pet;
        let mut menu = col().p(px(8.)).gap(px(2.));
        for (name, checked) in [
            ("Chat with Salty", false),
            ("Open Basalt", false),
            ("Pet Salty", false),
            ("Take a nap", false),
            ("Always on top", p.on_top),
            ("Wander", p.wander),
            ("Settings", false),
            ("Hide Salty", false),
        ] {
            if name == "Wander" && (self.pet.wayland || p.still || steps::reduce_motion())
                || name == "Always on top" && self.pet.layer_unavailable
            {
                continue;
            }
            menu = menu.child(
                row()
                    .measure(name, cx)
                    .id(name)
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(0x292b30)))
                    .child(label(name, 14., FG).flex_1())
                    .when(checked, |d| d.child(label("✓", 14., ACCENT)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.pet.collapse(cx);
                        match name {
                            "Open Basalt" => ui.raise_main(cx, |_| {}),
                            "Settings" => ui.raise_main(cx, |s| s.open_tab(ServerTab::About)),
                            "Always on top" => ui.s.change_pet(|p| p.on_top = !p.on_top),
                            "Wander" => ui.s.change_pet(|p| p.wander = !p.wander),
                            "Hide Salty" => ui.s.change_pet(|p| p.enabled = false),
                            _ => {
                                if let Some(h) = ui.pet.sprite.and_then(|h| h.downcast::<Pet>()) {
                                    cx.defer(move |cx| {
                                        let _ = h.update(cx, |pet, w, cx| pet.command(name, w, cx));
                                    });
                                }
                            }
                        }
                        ui.refresh_pet(cx);
                        cx.notify();
                    })),
            );
        }
        menu
    }

    fn quick_body(&self, w: &Window, cx: &Cx) -> Div {
        let model = self.s.model().to_owned();
        let header = row()
            .flex_none()
            .h(px(44.))
            .px(px(14.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(LINE))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
            .child(label("Salty", 15., FG).font_family("BasaltSemibold"))
            .child(label(model, 12., SECOND).flex_1().truncate())
            .child(
                label("Expand", 13., ACCENT)
                    .measure("expand-salty", cx)
                    .id("expand")
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.raise_main(cx, |s| {
                            if s.panel != Panel::Salty {
                                s.show_panel(Panel::Salty);
                            }
                        })
                    })),
            )
            .child(
                label("×", 20., FG)
                    .id("collapse")
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|ui, _, _, cx| ui.pet.collapse(cx))),
            );
        col()
            .size_full()
            .child(header)
            .child(self.conversation(true, w, cx))
            .when(self.s.modal.as_deref() == Some("select-menu"), |d| d.children(self.select_menu_view(cx)))
            .child(self.toast_layer(w, cx))
    }
}

impl Render for Quick {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.desktop.update(cx, |ui, cx| match self.mode {
            Popup::Chat if !ui.pet.chatting() => div(),
            Popup::Chat => ui.quick_body(w, cx),
            Popup::Menu => ui.menu_body(cx),
        });
        div()
            .size_full()
            .track_focus(&self.focus)
            .font_family("Geist")
            .text_color(rgb(FG))
            .bg(rgb(0x141517))
            .border_1()
            .border_color(rgb(0x38393d))
            .rounded(px(12.))
            .overflow_hidden()
            .capture_key_down(cx.listener(|quick, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    quick.desktop.update(cx, |ui, cx| ui.pet.collapse(cx));
                }
            }))
            .child(body)
    }
}
