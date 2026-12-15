use super::*;
use basalt_desktop::engine::{download_fraction, job_label, version};

pub(super) fn versions(s: &State, cx: &Cx) -> Div {
    let installed = list(&s.engine["installed"]);
    let mut all: Vec<_> = list(s.data("/m/v1/engine/releases")).iter().collect();
    for v in installed {
        if !all.iter().any(|r| r["tag"] == v["tag"]) {
            all.push(v);
        }
    }
    all.sort_by_cached_key(|v| std::cmp::Reverse(version(text(&v["tag"]))));
    let loading = s.data("versions-loading") == true;
    let title = row()
        .flex_none()
        .mt(px(26.))
        .h(px(21.7))
        .mb(px(4.))
        .gap(px(5.))
        .child(fact("Versions", SOFT))
        .when(loading, |d| d.child(row().size(px(26.)).justify_center().child(steps::pulsing_hexagon(WARN, 12., 13.))))
        .when(!loading, |d| {
            d.child(
                icon_button(cx, "engine-refresh-versions", "redo", "Refresh versions", |s| s.load_versions(true))
                    .size(px(26.))
                    .debug_selector(|| "engine-refresh-versions".into()),
            )
        });
    let mut section = col().flex_none().child(title);
    if s.engine.is_null() {
        return section.child(fact("Reading the installed engines", DIM).py(px(12.)));
    }
    let keep = s.engine["keep"].as_u64().unwrap_or(2);
    let mut versions = rows().measure("engine-versions", cx);
    if all.is_empty() {
        versions = versions.child(
            fact(if loading { "Asking GitHub for releases" } else { "No releases available." }, DIM).py(px(12.)),
        );
    }
    let switching = s.switching();
    for (i, release) in all.into_iter().enumerate() {
        let tag = text(&release["tag"]);
        let local = installed.iter().find(|p| p["tag"] == tag);
        let status = Status::for_release(s, release, local.is_some());
        let can_switch = status.actionable() && !switching;
        let info = details(release, local.is_some(), s.engine["previous"] == tag);
        let title = row()
            .gap(px(9.))
            .min_w_0()
            .child(pages::line_name(format!("Basalt {tag}")))
            .when_some(Verification::for_release(release, local), |d, verification| d.child(verification.chip()));
        let summary = status.error().unwrap_or(&info).to_owned();
        let description = row()
            .w_full()
            .min_w_0()
            .child(ellipsized(summary.clone(), "Geist", 13., if status.error().is_some() { 0xf38d7f } else { SOFT }))
            .id("details")
            .when(!summary.is_empty(), |d| d.tooltip(move |_, cx| cx.new(|_| Tip(summary.clone().into())).into()));
        let mut card = pages::line_card()
            .when(s.engine["active"] == tag, |d| d.bg(rgb(SELECTED)))
            .child(col().flex_1().min_w_0().child(title).child(description))
            .child(status.indicator(i, tag, switching, cx));
        if let Some(fraction) = status.progress() {
            let track = div()
                .w_full()
                .flex_none()
                .h(px(3.))
                .rounded(px(2.))
                .overflow_hidden()
                .bg(rgb(0x35363b))
                .measure("engine-progress", cx)
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction as f32))
                        .rounded(px(2.))
                        .bg(rgb(ACCENT))
                        .measure("engine-progress-fill", cx),
                );
            card = col()
                .w_full()
                .flex_none()
                .rounded(px(10.))
                .bg(rgb(CARD))
                .px(px(18.))
                .py(px(17.5))
                .gap(px(10.))
                .child(card.p_0().min_h(px(43.4)))
                .child(track);
        }
        let card = card.measure(format!("engine-version-{i}"), cx);
        let id = ("version", i);
        versions = versions.child(if can_switch {
            let tag = tag.to_owned();
            action(cx, id, card.group("version-row").hover(|d| d.bg(rgb(SELECTED))), move |s| s.switch_version(&tag))
        } else {
            card.id(id)
        });
    }
    let count = installed.len();
    let noun = if keep == 1 { "version" } else { "versions" };
    let policy = format!(
        "{count} installed. Switch between them without a download. Basalt keeps the current version and up to {keep} previous {noun}."
    );
    section = section.child(label(policy, 14., DIM).line_height(px(21.7)).pb(px(12.))).child(versions);
    if !switching && let Some(previous) = s.engine["previous"].as_str().filter(|p| !p.is_empty()) {
        section = section.child(row().mt(px(22.)).child(page_action(
            cx,
            "engine-previous",
            page_button(format!("Go back to {previous}"), INK).hover(|d| d.border_color(rgb(0x404146))),
            State::previous_engine,
        )));
    }
    section
}

fn details(release: &V, installed: bool, previous: bool) -> String {
    let mut facts = vec![];
    if let Some(date) = release["date"].as_str().filter(|d| !d.is_empty()) {
        facts.push(date.chars().take(10).collect());
    }
    if installed {
        facts.push("installed".into());
    } else if let Some(size) = release["pick"]["size"].as_f64() {
        facts.push(panels::file_size(size));
    }
    if previous {
        facts.push("previous".into());
    }
    if let Some(notes) = release["notes"].as_str().filter(|v| !v.is_empty()) {
        facts.push(notes.to_owned());
    }
    facts.join(" · ")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verification {
    Verified,
    Legacy,
    NoRecord,
}

impl Verification {
    fn for_release(release: &V, installed: Option<&V>) -> Option<Self> {
        if release["unverified"] == true {
            return Some(Self::Legacy);
        }
        installed.map(|local| if local["verified"] == true { Self::Verified } else { Self::NoRecord })
    }

    fn chip(self) -> Stateful<Div> {
        let tip = match self {
            Self::Verified => "Basalt verified the signed manifest, archive size and SHA-256 at install time.",
            Self::Legacy => "This release predates signed manifests.",
            Self::NoRecord => "No signed verification was recorded for this installation.",
        };
        let (word, ink, bg, border) = if self == Self::Verified {
            ("VERIFIED", 0x91d5a4, 0x20322b, 0x325140)
        } else {
            ("UNVERIFIED", 0xadb0b8, 0x25262b, 0x393b42)
        };
        row()
            .flex_none()
            .h(px(18.))
            .px(px(6.))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(bg))
            .child(label(word, 10., ink).font_family("BasaltSemibold").line_height(px(10.)))
            .id("verification")
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Status<'a> {
    Running,
    Stopped,
    Installed,
    Download,
    Busy(&'a V),
    Pending(&'static str),
    Unavailable(&'a str),
    Failed(&'a str),
}

impl<'a> Status<'a> {
    fn for_release(s: &'a State, release: &'a V, installed: bool) -> Self {
        let tag = text(&release["tag"]);
        let switch = s.data(&format!("job/switch-{tag}"));
        let install = s.data(&format!("job/engine-{tag}"));
        // The nested installer carries byte counts and more specific steps.
        if install["state"] == "running" {
            return Self::Busy(install);
        }
        if switch["state"] == "running" {
            return Self::Busy(switch);
        }
        if s.data("switch-busy") == tag {
            return Self::Pending("Switching versions");
        }
        if s.engine["active"] == tag {
            return match text(&s.server["state"]) {
                "starting" => Self::Pending("Starting the engine"),
                "stopping" => Self::Pending("Stopping the engine"),
                "stopped" | "failed" => Self::Stopped,
                "running" if s.server["engine"].as_str().is_none_or(|id| id == tag) => Self::Running,
                "" if s.engine["running"] == tag => Self::Running,
                _ => Self::Stopped,
            };
        }
        if !installed && !release["pick"].is_object() {
            return Self::Unavailable(release["problems"][0].as_str().unwrap_or("No build for this server"));
        }
        if switch["state"] == "failed" {
            return Self::Failed(switch["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("Switch failed."));
        }
        if installed { Self::Installed } else { Self::Download }
    }
    fn actionable(self) -> bool {
        matches!(self, Self::Installed | Self::Download | Self::Failed(_))
    }
    fn progress(self) -> Option<f64> {
        if let Self::Busy(job) = self { download_fraction(job) } else { None }
    }
    fn error(self) -> Option<&'a str> {
        if let Self::Failed(error) = self { Some(error) } else { None }
    }
    fn tip(self, tag: &str) -> String {
        match self {
            Self::Running => "Running on this server".into(),
            Self::Stopped => "Current version · Engine stopped".into(),
            Self::Installed => format!("Switch to Basalt {tag}"),
            Self::Download => format!("Download and switch to Basalt {tag}"),
            Self::Busy(job) => job_label(job),
            Self::Pending(phase) => phase.into(),
            Self::Unavailable(reason) => reason.into(),
            Self::Failed(_) => format!("Retry switch to Basalt {tag}"),
        }
    }
    fn indicator(self, i: usize, tag: &str, switching: bool, cx: &Cx) -> Stateful<Div> {
        let disabled = self.actionable() && switching;
        let tip = if disabled { "Another switch is in progress".to_owned() } else { self.tip(tag) };
        let color = match self {
            Self::Running => GREEN,
            Self::Failed(_) => RED,
            Self::Stopped | Self::Unavailable(_) => 0x81848b,
            _ => 0x676a72,
        };
        let outline = matches!(self, Self::Stopped | Self::Download | Self::Unavailable(_));
        let mark = row()
            .justify_center()
            .flex_none()
            .w(px(36.))
            .h(px(32.))
            .rounded(px(8.))
            .text_color(rgb(color))
            .when(self.actionable(), |d| d.measure(format!("engine-switch-{i}"), cx))
            .when(disabled, |d| d.opacity(0.34))
            .when(matches!(self, Self::Unavailable(_)), |d| d.opacity(0.42))
            .when(self.actionable() && !disabled, |d| {
                d.group_hover("version-row", |d| {
                    d.bg(rgb(0x2e2f35)).text_color(rgb(if self.error().is_some() { RED } else { INK }))
                })
            })
            .child(if matches!(self, Self::Busy(_) | Self::Pending(_)) {
                steps::pulsing_hexagon(WARN, 12., 13.)
            } else {
                steps::control_hexagon(12., 13., outline).into_any_element()
            });
        row()
            .flex_none()
            .when_some(self.progress(), |d, fraction| {
                d.child(label(format!("{}%", (fraction * 100.).floor()), 13., SOFT).font_family("BasaltMedium"))
            })
            .child(mark)
            .id("status")
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone().into())).into())
    }
}

#[cfg(test)]
mod tests {
    use super::{State, Status, V, Verification, details, json};

    #[test]
    fn only_an_installed_copy_can_earn_a_verified_chip() {
        let signed = json!({"tag":"v0.8.0","unverified":false});
        assert_eq!(Verification::for_release(&signed, None), None);
        let local = json!({"tag":"v0.8.0","verified":true});
        assert_eq!(Verification::for_release(&signed, Some(&local)), Some(Verification::Verified));
        assert_eq!(Verification::for_release(&local, Some(&local)), Some(Verification::Verified));
        for record in [json!({"verified":false}), json!({})] {
            assert_eq!(Verification::for_release(&signed, Some(&record)), Some(Verification::NoRecord));
        }
        let old = json!({"unverified":true,"date":"2026-12-11T00:00:00Z","notes":"Release notes"});
        assert_eq!(Verification::for_release(&old, None), Some(Verification::Legacy));
        assert_eq!(details(&old, true, true), "2026-12-11 · installed · previous · Release notes");
    }

    #[test]
    fn the_current_hex_tracks_the_live_server_even_when_the_cached_engine_lags() {
        let mut s = State::default();
        let release = json!({"tag":"v0.8.0"});
        s.engine = json!({"active":"v0.8.0","running":"v0.8.0"});
        for (state, expected) in [
            ("running", Status::Running),
            ("starting", Status::Pending("Starting the engine")),
            ("stopping", Status::Pending("Stopping the engine")),
            ("stopped", Status::Stopped),
        ] {
            s.server = json!({"state":state,"engine":"v0.8.0"});
            let status = Status::for_release(&s, &release, true);
            assert_eq!(status, expected);
            assert!(!status.actionable());
        }
        s.engine["active"] = json!("v0.7.3");
        assert_eq!(Status::for_release(&s, &release, true), Status::Installed);
        assert!(!Status::for_release(&s, &release, false).actionable());
        assert_eq!(Status::for_release(&s, &json!({"tag":"v0.8.0","pick":{}}), false), Status::Download);
    }

    #[test]
    fn nested_download_then_switch_failure_and_retry() {
        let mut s = State::default();
        let target = json!({"tag":"v0.8.0","pick":{"size":100}});
        let status = |s: &State| Status::for_release(s, &target, false).tip("v0.8.0");
        let event = |s: &mut State, job: V| s.receive(json!({"event":"stream:message","data":job}));
        s.switch_version("v0.8.0");
        s.confirm_switch();
        assert!(s.switching());
        assert_eq!(status(&s), "Switching versions");
        s.receive(json!({"id":s.outbox[0]["id"],"reply":{"ok":true,"value":{"job":"switch-v0.8.0"}}}));
        event(&mut s, json!({"id":"switch-v0.8.0","type":"job","step":"download","state":"running"}));
        assert_eq!(status(&s), "Downloading");
        for (done, expected) in [(0, 0.), (64, 0.64), (101, 1.)] {
            event(
                &mut s,
                json!({"id":"engine-v0.8.0","type":"job","step":"download","state":"running","done":done,"total":100}),
            );
            assert_eq!(Status::for_release(&s, &target, false).progress(), Some(expected));
        }
        event(&mut s, json!({"id":"switch-v0.8.0","type":"job","state":"failed","error":"Download failed"}));
        assert!(!s.switching());
        assert_eq!(Status::for_release(&s, &target, false), Status::Failed("Download failed"));
        s.switch_version("v0.8.0");
        assert_eq!(status(&s), "Retry switch to Basalt v0.8.0");
        s.confirm_switch();
        for (step, expected) in [
            ("check", "Checking the configuration"),
            ("stop", "Stopping the engine"),
            ("swap", "Switching versions"),
            ("start", "Starting the engine"),
            ("health", "Waiting for the engine"),
        ] {
            event(&mut s, json!({"id":"switch-v0.8.0","type":"job","kind":"switch","state":"running","step":step}));
            assert_eq!(status(&s), expected);
        }
    }
}
