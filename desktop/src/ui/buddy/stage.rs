//! Where the window has room for Salty: written down while the window is laid out, read when he is placed.
use super::*;
use std::cell::Cell;

/// The free space above a text field he needs, and his own height, in picture pixels.
pub(super) const ROOM: i32 = 66;
pub(super) const TALL: i32 = 48;
/// The height of the picture in the panel's empty chat.
const SLOT: f32 = 132.;

/// A text field, what lies on top of it, and how wide the chat around it is.
#[derive(Clone, Copy)]
struct Field {
    top: Pixels,
    body: Bounds<Pixels>,
    chat: f32,
}
#[derive(Default)]
pub(in super::super) struct Stage {
    main: Cell<Option<Field>>,
    panel: Cell<Option<Field>>,
    slot: Cell<Option<Bounds<Pixels>>>,
    /// He stands on the text fields, so the chats leave him room.
    room: Cell<bool>,
    /// How far the field he fell on is pushed down, in logical pixels.
    pub(super) push: Cell<Option<(Place, Pixels)>>,
}
impl Stage {
    pub fn clear(&self) {
        self.main.set(None);
        self.panel.set(None);
        self.slot.set(None);
    }
    /// True when it changed.
    pub(super) fn set_room(&self, room: bool) -> bool {
        self.room.replace(room) != room
    }
    /// The space below the last message.
    pub fn below(&self, window: &Window) -> Pixels {
        let scale = window.scale_factor();
        px(if self.room.get() { (ROOM * small(scale)) as f32 / scale } else { 12. })
    }
    /// The picture's place in the panel's empty chat.
    pub fn slot(self: &Rc<Self>) -> impl IntoElement + use<> {
        let stage = self.clone();
        canvas(move |bounds, _, _| stage.slot.set(Some(bounds)), |_, _, _, _| {}).size(px(SLOT)).flex_none()
    }
    /// A bare line of text above a field: it ends where he starts.
    pub fn beside_him(&self, salty: bool, line: Stateful<Div>) -> Stateful<Div> {
        line.when(self.room.get(), |d| d.max_w(relative(if salty { 0.7 } else { 0.42 })))
    }
    /// Wraps the text field in a chat `width` wide. He stands on the `card` docked on it, if there is one.
    pub fn field(self: &Rc<Self>, salty: bool, width: f32, card: bool, field: Div) -> impl IntoElement + use<> {
        let stage = self.clone();
        let field = field.on_children_prepainted(move |bounds, _, _| {
            let Some(body) = bounds.last() else { return };
            let top = if card { bounds[0] } else { *body };
            let at = Field { top: top.top(), body: *body, chat: width };
            if salty { &stage.panel } else { &stage.main }.set(Some(at));
        });
        let place = if salty { Place::Field } else { Place::Main };
        let down = self.push.get().filter(|(on, _)| *on == place).map_or(px(0.), |(_, by)| by);
        Pushed { child: field.into_any_element(), down }
    }
    pub(super) fn ledge(&self, place: Place, scale: f32) -> Option<Ledge> {
        let snap = |p: Pixels| (f32::from(p) * scale).round() as i32;
        if place == Place::Panel {
            let slot = self.slot.get()?;
            let k = (SLOT * scale / 46.).round().max(1.) as i32;
            // his staff stands out to the left, so his feet are a little right of the middle
            let x = snap(slot.center().x) + 3 * k;
            return Some(Ledge { k, top: snap(slot.bottom()), from: x, to: x, ..Default::default() });
        }
        let field = if place == Place::Field { self.panel.get() } else { self.main.get() }?;
        let k = small(scale);
        let (left, right) = (snap(field.body.left()), snap(field.body.right()));
        let corner = (14. * scale).round() as i32;
        let margin = ((field.chat - f32::from(field.body.size.width)) / 2. * scale) as i32;
        Some(Ledge {
            k,
            top: snap(field.top),
            from: left + corner + 22 * k,
            to: (right - corner - 26 * k).max(left + corner + 22 * k),
            left,
            right,
            ground: snap(field.body.bottom()),
            beside: (place == Place::Main && margin >= 60 * k).then(|| right + (margin / 2).min(46 * k)),
        })
    }
}
/// How large a picture pixel is on the text fields, in screen pixels.
fn small(scale: f32) -> i32 {
    scale.round().max(1.) as i32
}

/// What he can stand on, in screen pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Ledge {
    pub k: i32,
    pub top: i32,
    /// Where his feet can be.
    pub from: i32,
    pub to: i32,
    pub left: i32,
    pub right: i32,
    /// The lower edge of the text field, and his place on that height beside it.
    pub ground: i32,
    pub beside: Option<i32>,
}
impl Ledge {
    pub fn at(&self, part: f32) -> f32 {
        self.from as f32 + part * (self.to - self.from) as f32
    }
    pub fn part(&self, x: f32) -> f32 {
        ((x - self.from as f32) / (self.to - self.from).max(1) as f32).clamp(0., 1.)
    }
}

/// Draws an element lower than it is laid out. Clicks and the caret go with it.
struct Pushed {
    child: AnyElement,
    down: Pixels,
}
impl Element for Pushed {
    type RequestLayoutState = ();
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
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_offset(point(px(0.), self.down), |window| self.child.prepaint(window, cx));
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
