use super::*;
use crate::ui::{pages, shell::toggle_switch};

impl Desktop {
    pub(in crate::ui) fn pet_settings(&self, cx: &Cx) -> Div {
        let p = self.s.buddy.pet;
        let switch = |id: &'static str, name, detail, on, set: fn(&mut PetSettings)| {
            action(
                cx,
                id,
                row()
                    .measure(id, cx)
                    .py(px(12.))
                    .gap(px(12.))
                    .child(pages::line_text(name, detail))
                    .child(toggle_switch(on, false)),
                move |s| s.change_pet(set),
            )
        };
        let mut body = pages::card().px(px(20.)).child(switch(
            "desktop-salty",
            "Show Salty on the desktop",
            "Click to chat, drag to move or right-click for options",
            p.enabled,
            |p| p.enabled = !p.enabled,
        ));
        if p.enabled {
            let mut sizes = row().gap(px(3.));
            for (i, name) in [(1, "Small"), (2, "Medium"), (3, "Large")] {
                sizes = sizes.child(action(
                    cx,
                    name,
                    label(name, 13., if p.size == i { FG } else { SECOND })
                        .px(px(10.))
                        .py(px(6.))
                        .when(i == p.size, |d| d.font_family("BasaltSemibold"))
                        .measure(name, cx),
                    move |s| s.change_pet(|p| p.size = i),
                ));
            }
            body = body
                .child(row().justify_between().py(px(8.)).child(pages::line_name("Size")).child(sizes))
                .when(!self.pet.layer_unavailable, |d| {
                    d.child(switch("pet-top", "Always on top", "Keep Salty above other windows", p.on_top, |p| {
                        p.on_top = !p.on_top
                    }))
                })
                .when(self.pet.layer_unavailable, |d| {
                    d.child(pages::line_detail("Wayland manages window placement on this desktop."))
                })
                .child(switch(
                    "pet-bubbles",
                    "Activity bubbles",
                    "Show what Salty is doing without showing messages",
                    p.bubbles,
                    |p| p.bubbles = !p.bubbles,
                ))
                .child(switch("pet-still", "Reduce motion", "Use still poses for each activity", p.still, |p| {
                    p.still = !p.still
                }))
                .when(!self.pet.wayland && !p.still && !steps::reduce_motion(), |d| {
                    d.child(switch("pet-walk", "Wander", "Take short walks when idle", p.wander, |p| {
                        p.wander = !p.wander
                    }))
                })
                .when(!self.pet.wayland || p.on_top && !self.pet.layer_unavailable, |d| {
                    d.child(label("Reset position", 14., ACCENT).py(px(12.)).id("pet-reset").cursor_pointer().on_click(
                        cx.listener(|ui, _, w, cx| {
                            ui.pet.config = None;
                            ui.s.change_pet(|p| p.origin = None);
                            ui.sync(w, cx);
                        }),
                    ))
                });
        }
        col().gap(px(12.)).child(pages::section_title("Desktop Salty")).child(body)
    }
}
