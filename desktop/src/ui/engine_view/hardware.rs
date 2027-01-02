//! Live counters are shared by the compact overview and the full hardware tab.
use super::*;

pub(super) fn column_width(width: f32) -> f32 {
    if width >= 700. { (width - 40.) * 0.5 } else { width }
}
fn ratio(used: &V, total: &V) -> f64 {
    if number(total) > 0. { number(used) / number(total) } else { 0. }
}
pub(in super::super) fn memory(used: &V, total: &V) -> String {
    match (used.as_f64(), total.as_f64()) {
        (Some(a), Some(b)) if b > 0. => format!("{:.1} / {:.0} GB", a / 1024., b / 1024.),
        _ => "—".into(),
    }
}
fn reading(n: &V, unit: &str) -> String {
    n.as_f64().map_or_else(|| "—".into(), |n| format!("{n:.0}{unit}"))
}
fn small(value: impl Into<SharedString>) -> Div {
    label(value, 13., SOFT).truncate()
}
/// A card's name beside its memory, and the bar under them.
pub(in super::super) fn vram(g: &V) -> (Div, Div) {
    let used = &g["used_mib"];
    let total = &g["vram_mib"];
    let active = number(&g["engine_mib"]) > 0. || number(&g["util"]) > 0.;
    let name = fact(card_name(g).to_owned(), INK).font_family("BasaltMedium").flex_1().min_w_0();
    (
        row().gap(px(10.)).child(name).child(small(memory(used, total))),
        pages::meter(ratio(used, total), if active { ACCENT } else { 0x676970 }),
    )
}
fn gpu(g: &V, i: usize, compact: bool, cx: &Cx) -> Div {
    let used = &g["used_mib"];
    let total = &g["vram_mib"];
    let active = number(&g["engine_mib"]) > 0.;
    let body = col().gap(px(10.)).flex_none().measure(format!("engine-hardware-{i}"), cx);
    let id = format!("GPU {}", g["index"].as_u64().unwrap_or(i as u64));
    let util = reading(&g["util"], "%");
    let power = reading(&g["power_w"], " W");
    let temp = reading(&g["temp_c"], " °C");
    if compact {
        let busy = if g["util"] == 0 {
            "Idle".to_owned()
        } else if g["util"].is_number() {
            format!("{util} busy")
        } else {
            "Utilization unavailable".into()
        };
        let (name, meter) = vram(g);
        return body.py(px(12.)).border_b_1().border_color(rgba(0xffffff0d)).child(name).child(meter).child(
            row().justify_between().child(small(format!("{id} · {busy}"))).child(small(format!("{power}  ·  {temp}"))),
        );
    }
    let color = if active { GREEN } else { MUTED };
    let stats = row().justify_between().mt(px(8.)).children(
        [("Utilization", util), ("Power", power), ("Temperature", temp)].map(|(key, value)| {
            col().gap(px(4.)).child(small(key)).child(label(value, 19., FG).font_family("BasaltMedium"))
        }),
    );
    let name = fact(card_name(g).to_owned(), INK).font_family("BasaltMedium").flex_1().min_w_0();
    let meter = vram(g).1;
    body.child(row().gap(px(10.)).child(name).child(steps::status_hexagon(color)).child(label(id, 13., color)))
        .child(row().justify_between().child(small("VRAM")).child(small(memory(used, total))))
        .child(meter)
        .child(stats)
        .child(label(
            if g["engine_usage_unknown"] == true {
                "Engine memory unknown".into()
            } else if let Some(n) = g["engine_mib"].as_f64().filter(|v| *v > 0.) {
                format!("{:.1} GB held by the engine", n / 1024.)
            } else {
                "No engine memory allocated".into()
            },
            13.,
            SOFT,
        ))
}
pub(super) fn overview(s: &State, cx: &Cx) -> Div {
    let cards = list(&s.hardware["gpus"]);
    let text = match cards.len() {
        0 => "View system".to_owned(),
        1 => "1 GPU".into(),
        n => format!("{n} GPUs"),
    };
    col()
        .flex_none()
        .child(row().justify_between().child(pages::section_title("Hardware")).child(pages::tab_link(
            cx,
            "view-hardware",
            text,
            ServerTab::Hardware,
        )))
        .when(cards.is_empty(), |d| d.child(settings_view::empty("No graphics cards reported.")))
        .children(cards.iter().enumerate().map(|(i, g)| gpu(g, i, true, cx)))
}
pub(super) fn detail(s: &State, width: f32, cx: &Cx) -> Div {
    let h = &s.hardware;
    let cards = list(&h["gpus"]);
    let mut body = rows().measure("engine-hardware", cx);
    if !cards.is_empty() {
        let active = cards.iter().filter(|g| number(&g["engine_mib"]) > 0.).count();
        body = body
            .child(row().justify_between().child(pages::section_title("Graphics cards")).when(
                !cards.iter().any(|g| g["engine_usage_unknown"] == true)
                    && cards.iter().any(|g| g["engine_mib"].is_number()),
                |d| d.child(small(format!("{active} of {} in use", cards.len()))),
            ))
            .child(div().flex().flex_none().mt(px(22.)).mb(px(36.)).flex_wrap().gap(px(40.)).children(
                cards.iter().enumerate().map(|(i, g)| {
                    pages::card().p(px(20.)).w(px(column_width(width))).child(gpu(g, i, false, cx).w_full())
                }),
            ))
    }
    body.child(pages::section_title("System")).child(system(s))
}
pub(crate) fn system(s: &State) -> Div {
    let h = &s.hardware;
    let disk = &h["disk"];
    let m = s.data("/m/v1/machine");
    let settings = s.data("/m/v1/settings");
    let cpu = h["cpu"].as_str().filter(|v| !v.is_empty()).unwrap_or("CPU");
    rows()
        .when(m.is_object(), |d| {
            d.child(
                line("Graphics driver", format!("CUDA {}", m["cuda"].as_str().unwrap_or("unavailable")))
                    .child(fact(m["driver"].as_str().unwrap_or("Missing").to_owned(), SOFT)),
            )
        })
        .when(settings["engine_port"].is_number(), |d| {
            let wrapper = list(&settings["engine_wrapper"]).iter().map(text).collect::<Vec<_>>().join(" ");
            d.child(
                line(
                    "Engine endpoint",
                    if wrapper.is_empty() {
                        "Reached through the Manager".to_owned()
                    } else {
                        format!("Wrapped in {wrapper}")
                    },
                )
                .child(fact(format!("127.0.0.1:{}", settings["engine_port"]), SOFT)),
            )
        })
        .child(
            line(cpu.to_owned(), reading(&h["cores"], " cores")).child(fact(reading(&h["cpu_load"], "% busy"), SOFT)),
        )
        .child(
            line(
                "System memory",
                h["engine_ram_mib"]
                    .as_f64()
                    .map(|n| format!("{:.1} GB held by the engine", n / 1024.))
                    .unwrap_or_default(),
            )
            .child(fact(memory(&h["ram_used_mib"], &h["ram_total_mib"]), SOFT)),
        )
        .when(disk.is_object(), |d| {
            d.child(
                line("Models folder", format!("{} total", panels::file_size(number(&disk["total_mib"]) * 1048576.)))
                    .child(fact(format!("{} free", panels::file_size(number(&disk["free_mib"]) * 1048576.)), SOFT)),
            )
        })
}
pub(super) fn footer(s: &State, cx: &Cx) -> Div {
    let h = &s.hardware;
    let disk = &h["disk"];
    let mut strip = row().gap(px(28.)).flex_wrap();
    for (key, fraction, value, tab) in [
        ("CPU", number(&h["cpu_load"]) / 100., reading(&h["cpu_load"], "%"), ServerTab::Hardware),
        (
            "RAM",
            ratio(&h["ram_used_mib"], &h["ram_total_mib"]),
            memory(&h["ram_used_mib"], &h["ram_total_mib"]),
            ServerTab::Hardware,
        ),
        (
            "Disk",
            1. - ratio(&disk["free_mib"], &disk["total_mib"]),
            disk["free_mib"]
                .as_f64()
                .map_or_else(|| "—".to_owned(), |n| format!("{} free", panels::file_size(n * 1048576.))),
            ServerTab::Storage,
        ),
    ] {
        if value == "—" {
            continue;
        }
        let face = row()
            .flex_1()
            .min_w(px(182.))
            .gap(px(12.))
            .child(small(key))
            .child(div().flex_1().child(pages::meter(fraction, 0x66686f)))
            .child(label(value, 13., FG));
        strip = strip.child(action(cx, key, face, move |s| {
            if tab == ServerTab::Storage {
                s.open_tab(tab)
            } else {
                s.modal = Some("system-info".into());
            }
        }));
    }
    strip
}
