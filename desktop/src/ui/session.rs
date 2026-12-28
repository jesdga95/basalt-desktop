use super::*;

impl Desktop {
    pub(super) fn new(window: &mut Window, cx: &mut Cx) -> Self {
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
}
