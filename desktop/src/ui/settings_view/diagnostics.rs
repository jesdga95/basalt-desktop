//! The clipboard gets only the fields displayed in the report. Keep logs and machine identifiers out.
use super::*;

fn version_number(value: &V) -> String {
    let raw = text(value);
    let digits = raw.strip_prefix('v').unwrap_or(raw);
    if digits.len() <= 32 && digits.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        raw.to_owned()
    } else {
        "Unknown".into()
    }
}

fn memory(value: &V) -> String {
    value.as_u64().map_or_else(|| "Unknown".into(), |n| format!("{n} MiB"))
}

fn report(s: &State) -> Vec<(String, String)> {
    let machine = s.data("/m/v1/machine");
    let state = match text(&s.server["state"]) {
        v @ ("starting" | "running" | "stopping" | "stopped" | "failed") => v,
        _ => "Unknown",
    };
    let connection = if s.connected { "Connected" } else { "Disconnected" };
    let mut fields = vec![
        ("Desktop".into(), format!("{} · {}", env!("CARGO_PKG_VERSION"), platform())),
        ("Manager connection".into(), connection.into()),
        ("Manager version".into(), version_number(&s.data("/m/v1/hello")["version"])),
        ("Agent version".into(), version_number(&s.data("/a/v1/hello")["version"])),
        ("Engine version".into(), version_number(&s.engine["active"])),
        ("Engine state".into(), state.into()),
        ("Driver".into(), version_number(&machine["driver"])),
        ("CUDA".into(), version_number(&machine["cuda"])),
        ("System memory".into(), memory(&machine["ram_mib"])),
        ("Free model storage".into(), memory(&model_disk(s)["free_mib"])),
        (
            "Unfinished downloads".into(),
            if s.models.is_null() { "Unknown".into() } else { s.unfinished().0.to_string() },
        ),
    ];
    let cards = &s.hardware["gpus"];
    fields.push(("Detected GPUs".into(), cards.as_array().map_or_else(|| "Unknown".into(), |v| v.len().to_string())));
    for (i, gpu) in list(cards).iter().enumerate() {
        fields.push((
            format!("GPU {} memory", i + 1),
            format!("{} used of {}", memory(&gpu["used_mib"]), memory(&gpu["vram_mib"])),
        ));
    }
    fields
}

pub(super) fn page(s: &State, cx: &Cx) -> Div {
    let fields = report(s);
    let summary = fields.iter().map(|(k, v)| format!("{k}  {v}")).collect::<Vec<_>>().join("\n");
    let mut page = col()
        .gap(px(12.))
        .child(row().gap(px(10.)).flex_wrap().child(pages::section_title("System report").flex_1()).child(
            face("Copy report").id("copy-report").cursor_pointer().on_click(cx.listener(move |ui, _, _, cx| {
                ui.copy_text(summary.clone(), "Report copied.", cx);
            })),
        ))
        .child(label("Only the rows below are copied. Logs, paths and chat content stay private.", 13., SOFT))
        .children(fields.into_iter().map(|(name, value)| {
            row().gap(px(10.)).flex_wrap().child(label(name, 14., SOFT).flex_1()).child(label(value, 14., INK))
        }));
    if !s.connected {
        page = page.child(label("Disconnected. Hardware and engine details may be out of date.", 13., WARN));
    }
    if s.server["state"] == "failed" {
        page = page.child(label("The engine failed to start. Check the last log lines for the cause.", 14., WARN));
    }
    page.child(
        row()
            .gap(px(10.))
            .flex_wrap()
            .child(action(cx, "diagnostic-log", face("Engine log"), |s| s.open_tab(ServerTab::Log)))
            .child(action(cx, "diagnostic-hardware", face("Hardware"), |s| s.open_tab(ServerTab::Hardware)))
            .child(action(cx, "diagnostic-downloads", face("Downloads"), |s| s.open_tab(ServerTab::Downloads))),
    )
}

#[cfg(test)]
mod tests {
    use super::{State, report};
    use serde_json::json;

    #[test]
    fn report_excludes_identifiers_logs_and_untrusted_strings() {
        let mut s = State::default();
        s.cache.insert("/m/v1/hello".into(), json!({"version":"0.3.1","name":"private","fingerprint":"private"}));
        s.cache
            .insert("/m/v1/machine".into(), json!({"driver":"570.01","cuda":"12.8\nprivate","problems":["private"]}));
        s.engine = json!({"active":"v1.2.3","path":"private"});
        s.server = json!({"state":"failed","log":"private"});
        s.hardware = json!({"gpus":[{"name":"private","used_mib":42,"vram_mib":1000}],"disk":{"mount":"private"}});
        let fields: std::collections::HashMap<_, _> = report(&s).into_iter().collect();
        assert!(!format!("{fields:?}").contains("private"));
        assert_eq!(fields["GPU 1 memory"], "42 MiB used of 1000 MiB");
        assert_eq!(fields["Manager version"], "0.3.1");
        assert_eq!(fields["CUDA"], "Unknown");
        assert_eq!(fields["Engine version"], "v1.2.3");
        assert_eq!(fields["Unfinished downloads"], "Unknown");
    }
}
