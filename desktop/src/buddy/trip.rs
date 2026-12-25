//! His way from one place to another: he sinks through a hexagon where he stands and rises out of one where he will
//! stand, and never moves sideways. A small simulation instead of a film: at every step it asks whether this is still
//! his place, so a change of mind turns him round wherever he is.
use super::Place;

/// A place to stand, in screen pixels, and how large a picture pixel is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    pub place: Place,
    pub x: i32,
    pub y: i32,
    pub k: i32,
    /// The text of the chat has taken his room.
    pub taken: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// He taps his staff and the hexagon opens.
    Tap,
    Sink,
    /// Out of sight.
    Gone,
    /// The hexagon opens where he will come up.
    Wait,
    Rise,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// He is out of sight and the window may change.
    Gone,
    /// He stands again after coming up.
    Landed,
    /// He never left.
    Stayed,
    /// He has no place to come up.
    Away,
}

/// How deep he goes, in picture pixels: taller than he is.
pub const DEEP: f32 = 52.;
/// The time from the tap until he is out of sight, in seconds.
const LEAVE: f32 = 0.12;
const TAP: f32 = LEAVE * 0.36;
const PULL: f32 = 2. * (DEEP + 1.) / (LEAVE * 0.62 * LEAVE * 0.62);
const WAIT: f32 = 0.055;
const JUMP: f32 = 570.;
const FALL: f32 = 2900.;

#[derive(Debug)]
pub struct Trip {
    pub phase: Phase,
    pub site: Site,
    /// His feet above the ground, in picture pixels.
    pub height: f32,
    speed: f32,
    pub time: f32,
    /// He was half behind the text field, so he goes down there without a hexagon.
    pub behind: bool,
    /// Something waits until he is gone.
    pub leaving: bool,
}
impl Trip {
    /// From where he stands, `sunk` picture pixels behind the edge.
    pub fn leave(site: Site, sunk: f32, asleep: bool) -> Self {
        let phase = if sunk > 0. || asleep { Phase::Sink } else { Phase::Tap };
        Self { phase, site, height: -sunk, speed: 0., time: 0., behind: sunk > 0., leaving: false }
    }
    /// Out of nowhere.
    pub fn arrive(site: Site) -> Self {
        Self { phase: Phase::Gone, site, height: -DEEP, speed: 0., time: 0., behind: false, leaving: false }
    }
    /// The window he was in is closed: he is simply gone.
    pub fn vanish(&mut self) {
        *self = Self { leaving: false, ..Self::arrive(self.site) };
    }
    /// The hexagon in his floor is open or opens.
    pub fn open(&self) -> bool {
        match self.phase {
            Phase::Tap => self.time > TAP * 0.3,
            Phase::Sink => !self.behind && self.height > 6. - DEEP,
            Phase::Gone => false,
            Phase::Wait => true,
            Phase::Rise => !self.behind && (self.speed >= 0. || self.height >= 2.),
        }
    }
    pub fn seen(&self) -> bool {
        matches!(self.phase, Phase::Tap | Phase::Sink | Phase::Rise)
    }
    /// How far the tap is, 0 to 1.
    pub fn tap(&self) -> f32 {
        self.time / TAP
    }
    /// One step of `dt` seconds. `home` is where he belongs now.
    pub fn step(&mut self, dt: f32, home: Option<Site>) -> Option<Event> {
        self.time += dt;
        let stays = !self.leaving && home.is_some_and(|h| h.place == self.site.place && !h.taken);
        if let Some(home) = home.filter(|_| stays && self.phase != Phase::Gone) {
            // the window was resized or the text field grew: he stays on it
            self.site = home;
        }
        match self.phase {
            Phase::Tap if stays => return Some(Event::Stayed),
            Phase::Tap if self.time >= TAP => self.enter(Phase::Sink),
            Phase::Tap => {}
            Phase::Sink if stays => {
                self.speed = (2. * FALL * (4. - self.height)).sqrt().max(150.);
                self.phase = Phase::Rise;
            }
            Phase::Sink => {
                self.speed -= PULL * dt;
                self.height += self.speed * dt;
                if self.height <= -DEEP {
                    self.enter(Phase::Gone);
                    self.behind = false;
                    self.leaving = false;
                    return Some(Event::Gone);
                }
            }
            Phase::Gone => {
                let Some(home) = home.filter(|h| !h.taken) else { return Some(Event::Away) };
                self.site = home;
                self.height = -DEEP;
                self.enter(Phase::Wait);
            }
            Phase::Wait if !stays => self.enter(Phase::Gone),
            Phase::Wait if self.time > WAIT => {
                self.enter(Phase::Rise);
                self.speed = JUMP;
            }
            Phase::Wait => {}
            // the big one goes with the panel's empty chat
            Phase::Rise if !stays && self.site.place == Place::Panel && !self.leaving => self.vanish(),
            Phase::Rise if !stays => {
                self.speed = self.speed.min(0.);
                self.phase = Phase::Sink;
            }
            Phase::Rise => {
                self.speed -= FALL * dt;
                self.height += self.speed * dt;
                if self.speed < 0. && self.height <= 0. {
                    return Some(Event::Landed);
                }
            }
        }
        None
    }
    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.time = 0.;
        self.speed = 0.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DT: f32 = 1. / 240.;
    fn site(place: Place, x: i32) -> Site {
        Site { place, x, y: 600, k: 1, taken: false }
    }
    /// Runs until an event; every x he is seen at has to be `x`.
    fn run(trip: &mut Trip, home: Option<Site>, x: i32) -> (Event, f32) {
        for i in 1..1000 {
            let event = trip.step(DT, home);
            assert!(!trip.seen() || trip.site.x == x, "seen at {} instead of {x}", trip.site.x);
            if let Some(event) = event {
                return (event, i as f32 * DT);
            }
        }
        panic!("the trip does not end: {trip:?}")
    }
    #[test]
    fn he_sinks_on_the_spot_in_the_time_the_panel_waits_and_comes_up_where_he_belongs() {
        let (main, panel) = (site(Place::Main, 900), site(Place::Panel, 1100));
        let mut trip = Trip::leave(main, 0., false);
        trip.leaving = true;
        let (event, after) = run(&mut trip, Some(main), 900);
        assert_eq!(event, Event::Gone);
        assert!((0.1..=0.13).contains(&after), "{after}");
        let (event, after) = run(&mut trip, Some(panel), 1100);
        assert_eq!(event, Event::Landed);
        assert!(after < 0.4, "{after}");
        assert_eq!(trip.site, panel);
    }
    #[test]
    fn a_change_of_mind_keeps_him_or_brings_him_back_up() {
        let main = site(Place::Main, 900);
        let mut trip = Trip::leave(main, 0., false);
        trip.leaving = true;
        trip.step(DT, Some(main));
        trip.leaving = false;
        assert_eq!(trip.step(DT, Some(main)), Some(Event::Stayed));

        let mut trip = Trip::leave(main, 0., false);
        trip.leaving = true;
        while trip.height > -20. {
            assert_eq!(trip.step(DT, Some(main)), None);
        }
        trip.leaving = false;
        assert_eq!(run(&mut trip, Some(main), 900).0, Event::Landed);
    }
    #[test]
    fn the_window_changing_under_way_takes_him_to_the_new_place() {
        let (panel, field, main) = (site(Place::Panel, 1100), site(Place::Field, 1200), site(Place::Main, 900));
        // the first question is sent, then the panel is closed, while he comes up
        let mut trip = Trip::arrive(panel);
        while trip.phase != Phase::Rise {
            trip.step(DT, Some(panel));
        }
        trip.step(DT, Some(field));
        assert_eq!(trip.phase, Phase::Gone);
        while trip.phase != Phase::Rise {
            trip.step(DT, Some(field));
        }
        trip.vanish();
        assert_eq!(run(&mut trip, Some(main), 900).0, Event::Landed);
        // hidden, or the text has taken his room
        let mut trip = Trip::arrive(main);
        assert_eq!(trip.step(DT, None), Some(Event::Away));
        let taken = Site { taken: true, ..main };
        assert_eq!(Trip::arrive(main).step(DT, Some(taken)), Some(Event::Away));
    }
}
