//! What a frame costs the UI thread: the time to build the tree, lay it out and paint it, and the work counted on the
//! way. Tests read it, and a debug build prints it once a second while `BASALT_FRAME_TIMES` is set.
use gpui::*;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::LazyLock,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Frame {
    pub render: Duration,
    pub layout: Duration,
    pub paint: Duration,
}

#[derive(Default)]
struct Recorder {
    sync: Duration,
    frame: Frame,
    counts: BTreeMap<&'static str, usize>,
    report: Report,
}

thread_local! {
    static RECORDER: RefCell<Recorder> = RefCell::default();
}

static PRINT: LazyLock<bool> = LazyLock::new(|| std::env::var_os("BASALT_FRAME_TIMES").is_some());

/// Adds `n` to the work counted under `what`.
pub(super) fn count(what: &'static str, n: usize) {
    RECORDER.with_borrow_mut(|r| *r.counts.entry(what).or_default() += n);
}

pub(super) fn synced(started: Instant) {
    RECORDER.with_borrow_mut(|r| r.sync += started.elapsed());
}

/// The last frame, and the sync time and counts since the previous call.
#[cfg(test)]
pub(super) fn take() -> (Duration, Frame, BTreeMap<&'static str, usize>) {
    RECORDER.with_borrow_mut(|r| (std::mem::take(&mut r.sync), r.frame, std::mem::take(&mut r.counts)))
}

/// One second of frames.
#[derive(Default)]
struct Report {
    since: Option<Instant>,
    last: Option<Instant>,
    work: Vec<Duration>,
    gaps: Vec<Duration>,
}

impl Report {
    fn add(&mut self, now: Instant, work: Duration) {
        // a pause between scrolls is not a slow frame
        if let Some(gap) = self.last.map(|t| now - t).filter(|g| *g < Duration::from_millis(100)) {
            self.gaps.push(gap);
        }
        self.last = Some(now);
        self.work.push(work);
        let since = *self.since.get_or_insert(now);
        if now - since < Duration::from_secs(1) {
            return;
        }
        let line = |times: &mut Vec<Duration>| {
            times.sort();
            let at = |q: f64| times.get(((times.len() as f64 - 1.) * q) as usize).map_or(0., |d| d.as_secs_f64() * 1e3);
            format!("median {:.2} p95 {:.2} worst {:.2} ms", at(0.5), at(0.95), at(1.))
        };
        eprintln!("frames {} | work {} | interval {}", self.work.len(), line(&mut self.work), line(&mut self.gaps));
        *self = Self { last: self.last, ..Default::default() };
    }
}

/// Times the window's content as GPUI builds, places and paints it.
pub(super) struct Probe {
    started: Instant,
    child: AnyElement,
}

pub(super) fn probe(started: Instant, child: impl IntoElement) -> Probe {
    Probe { started, child: child.into_any_element() }
}

impl IntoElement for Probe {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Probe {
    type RequestLayoutState = Instant;
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Instant) {
        let id = self.child.request_layout(window, cx);
        RECORDER.with_borrow_mut(|r| r.frame.render = self.started.elapsed());
        (id, Instant::now())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        built: &mut Instant,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
        RECORDER.with_borrow_mut(|r| r.frame.layout = built.elapsed());
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Instant,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let started = Instant::now();
        self.child.paint(window, cx);
        RECORDER.with_borrow_mut(|r| {
            r.frame.paint = started.elapsed();
            if *PRINT {
                let work = std::mem::take(&mut r.sync) + r.frame.render + r.frame.layout + r.frame.paint;
                r.report.add(Instant::now(), work);
            }
        });
    }
}
