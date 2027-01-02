//! What he does, as one task that plays his animations. Every wait can be cut short, and every animation is left
//! through its own frames back to standing.
use super::*;
use async_channel::{Receiver, Sender};
use basalt_desktop::buddy::trip::DEEP;
use futures_util::future::{Either, select};
use rand::random;

/// Tells the running act that something changed: wind up, or only look again.
#[derive(Default)]
pub(super) struct Cue {
    over: Cell<bool>,
    bell: std::cell::RefCell<Option<Sender<()>>>,
}
impl Cue {
    pub fn nudge(&self) {
        if let Some(bell) = &*self.bell.borrow() {
            let _ = bell.try_send(());
        }
    }
}

/// The act is over: he starts again with what fits now.
struct Stop;
type Go = Result<(), Stop>;

enum Length {
    Once,
    Cycles(usize),
    Frames(usize),
}
use Length::*;

/// Asleep from then on when nothing happens.
const BEDTIME: Duration = Duration::from_secs(180);

struct Act {
    him: WeakEntity<Buddy>,
    cx: AsyncApp,
    art: Rc<Sprites>,
    cue: Rc<Cue>,
    bell: Receiver<()>,
}

impl Buddy {
    /// Starts what he does now, from the beginning.
    pub(super) fn live(&mut self, cx: &mut Context<Self>) {
        // the hand has him, or he falls out of it: that ends by itself
        if self.press.held {
            return;
        }
        self.life = None;
        cx.notify();
        let Some(place) = self.place.filter(|_| self.trip.is_none()) else { return };
        if self.unseen && self.moves() {
            self.trip = Some(Trip::arrive(self.site(place)));
            return;
        }
        if !self.moves() {
            self.shown = self.pose();
            return;
        }
        let (ring, bell) = async_channel::bounded(1);
        self.cue = Rc::new(Cue { over: Cell::new(false), bell: std::cell::RefCell::new(Some(ring)) });
        let (art, cue) = (self.art.clone(), self.cue.clone());
        self.life = Some(cx.spawn(async move |him, cx| {
            let act = Act { him, cx: cx.clone(), art, cue, bell };
            while let Ok(true) = act.with(|him, _| him.moves()) {
                act.cue.over.set(false);
                let _ = act.scene().await;
                // one frame at least, so that an act that has nothing to do cannot spin
                act.cx.background_executor().timer(Duration::from_millis(16)).await;
            }
            let _ = act.with(|him, cx| {
                him.stop();
                him.live(cx);
            });
        }));
    }
    /// He winds up what he does and starts what fits now.
    pub(super) fn wake(&mut self, cx: &mut Context<Self>) {
        if self.life.is_none() {
            return self.live(cx);
        }
        self.cue.over.set(true);
        self.cue.nudge();
    }
    pub(super) fn play(&mut self, act: &'static str, cx: &mut Context<Self>) {
        if self.trip.is_none() && self.moves() {
            self.next = Some(act);
            self.mind.wake(cx.background_executor().now());
            self.wake(cx);
        }
    }
    /// The still picture for his mood, for when nothing may move.
    fn pose(&self) -> usize {
        let (clip, at) = match self.mind.mood() {
            _ if self.big() => ("idle", 0),
            Mood::Idle | Mood::Typing => ("idle", 0),
            Mood::Hello => ("hello", 30),
            Mood::Send | Mood::Run => ("cast", 20),
            Mood::Load => ("load", 40),
            Mood::Think => ("think", 12),
            Mood::Read => ("read", 10),
            Mood::Search => ("search", 10),
            Mood::Write => ("scribe", 40),
            Mood::Waiting => ("ask", 10),
            Mood::Done => ("bow", 18),
            Mood::Failed => ("cold", 10),
            Mood::Sleep => ("sleep", 10),
        };
        self.art.clip(clip).body[at]
    }
    /// Where his eyes go while he stands.
    fn gaze(&self, now: Instant) -> (i8, i8) {
        let recent = |at: Instant, ms: u64| now.saturating_duration_since(at) < Duration::from_millis(ms);
        let side = |d: f32, near: f32| if d.abs() < near { 0 } else { d.signum() as i8 };
        let k = self.k as f32;
        if self.glance.is_some_and(|at| recent(at, 1800)) {
            return (-1, 0);
        }
        if let Some((x, at)) = self.caret
            && recent(at, 2500)
            && self.at == At::Edge
        {
            return (side(x - self.x, 18. * k), 1);
        }
        if let Some((to, at)) = self.mouse {
            let (dx, dy) = (to.x - self.x, to.y - (self.y - 22. * k));
            if recent(at, 4000) && dx.hypot(dy) < if self.big() { 110. } else { 220. } * k {
                return (side(dx, 22. * k), side(dy, 22. * k));
            }
        }
        (0, 0)
    }
}

impl Act {
    fn with<R>(&self, f: impl FnOnce(&mut Buddy, &mut Context<Buddy>) -> R) -> Result<R, Stop> {
        self.him.update(&mut self.cx.clone(), f).map_err(|_| Stop)
    }
    fn now(&self) -> Instant {
        self.cx.background_executor().now()
    }
    fn show(&self, frame: usize) -> Go {
        self.with(|him, cx| {
            if std::mem::replace(&mut him.shown, frame) != frame {
                cx.notify();
            }
        })
    }
    fn stand_still(&self) -> Go {
        self.show(self.art.clip("idle").body[0])
    }
    async fn frame(&self, fps: f32) -> Go {
        self.cx.background_executor().timer(Duration::from_secs_f32(1. / fps)).await;
        // the system may ask for less motion at any time
        if self.with(|him, _| him.moves())? { Ok(()) } else { Err(Stop) }
    }
    /// Waits, or less long when somebody rings.
    async fn nap(&self, time: Duration) {
        let timer = self.cx.background_executor().timer(time);
        if let Either::Right((Err(_), timer)) = select(timer, Box::pin(self.bell.recv())).await {
            timer.await;
        }
    }
    fn check(&self) -> Go {
        if self.cue.over.get() { Err(Stop) } else { Ok(()) }
    }

    async fn play(&self, name: &str, length: Length) -> Go {
        self.play_with(name, length, |_| ()).await
    }
    async fn play_with(&self, name: &str, length: Length, each: impl Fn(&mut Buddy)) -> Go {
        let clip = self.art.clip(name);
        let len = clip.body.len();
        let step = async |frame: usize| {
            self.with(|him, cx| {
                him.shown = frame;
                each(him);
                cx.notify();
            })?;
            self.frame(clip.fps).await
        };
        for &frame in &clip.enter {
            step(frame).await?;
        }
        // a walk counts its first steps, everything else its cycles
        let (mut done, total) = match length {
            Once => (0, len),
            Cycles(n) => (0, n * len),
            Frames(n) => (clip.enter.len(), n),
        };
        let mut i = clip.start;
        loop {
            let at = i % len;
            if clip.exit > 0 && at.is_multiple_of(clip.exit) {
                let ends = done >= total && !clip.once;
                if ends || self.cue.over.get() && (!clip.once || at > 0) {
                    for &frame in clip.leave.get(at / clip.exit).into_iter().flatten() {
                        self.show(frame)?;
                        self.frame(16.).await?;
                    }
                    self.stand_still()?;
                    return self.check();
                }
            }
            if done >= total && (clip.once || clip.exit == 0) {
                self.stand_still()?;
                return self.check();
            }
            step(clip.body[at]).await?;
            (i, done) = (i + 1, done + 1);
        }
    }
    /// Stands until `until`, with eyes that follow and a blink now and then. The rest is one still picture.
    async fn stand(&self, until: impl Fn(&Buddy) -> Instant) -> Go {
        let blinks = || Duration::from_millis(3000 + (random::<f32>() * 4000.) as u64);
        let (mut eyes, mut blink) = ((0, 0), self.now() + blinks());
        self.stand_still()?;
        loop {
            let (to, end) = self.with(|him, cx| (him.gaze(cx.background_executor().now()), until(him)))?;
            let now = self.now();
            if now >= end || self.cue.over.get() {
                break;
            }
            if to != eyes {
                for &frame in &self.art.look(to)[..3] {
                    self.show(frame)?;
                    self.frame(16.).await?;
                }
                eyes = to;
            } else if now >= blink {
                self.show(self.art.look(eyes)[3])?;
                self.frame(8.).await?;
                self.show(self.art.look(eyes)[2])?;
                blink = now + blinks();
            }
            let look_again = if eyes == (0, 0) { Duration::from_secs(60) } else { Duration::from_millis(500) };
            let wait = end.min(blink).saturating_duration_since(self.now()).min(look_again);
            self.nap(wait + Duration::from_millis(1)).await;
        }
        if eyes != (0, 0) {
            self.show(self.art.look(eyes)[0])?;
            self.frame(16.).await?;
            self.stand_still()?;
        }
        self.check()
    }
    async fn stand_for(&self, ms: u64) -> Go {
        let end = self.now() + Duration::from_millis(ms);
        self.stand(|_| end).await
    }
    async fn for_ever(&self, clips: &[(&str, usize)]) -> Go {
        loop {
            for &(name, cycles) in clips {
                self.play(name, Cycles(cycles)).await?;
            }
        }
    }

    /// What he does now.
    async fn scene(&self) -> Go {
        let landing = self.with(|him, _| std::mem::take(&mut him.landing))?;
        if landing {
            self.play("land", Once).await?;
        }
        let (big, away, at, sink) = self.with(|him, _| (him.big(), him.away, him.at, him.sink))?;
        if big {
            if let Some(act) = self.with(|him, _| him.next.take())? {
                return self.play(act, Once).await;
            }
            return self.panel().await;
        }
        // what he did last may have been cut short anywhere on the way
        if at == At::Air {
            self.fall().await?;
        }
        let at = self.with(|him, _| him.at)?;
        let mood = self.with(|him, _| him.mind.mood())?;
        if away {
            if at != At::Beside {
                self.go_beside().await?;
            }
            if self.with(|him, _| him.at)? == At::Edge {
                // no room beside the text field: he waits until the text has gone up again
                loop {
                    self.nap(Duration::from_secs(3600)).await;
                    self.check()?;
                }
            }
        } else if sink > 0. || at == At::Slip {
            self.climb().await?;
        } else if at == At::Beside {
            let calm = matches!(mood, Mood::Idle | Mood::Typing | Mood::Sleep | Mood::Done | Mood::Hello);
            let stays = self.with(|him, _| him.lounge)?.is_some_and(|end| end > self.now());
            if !stays || !calm {
                self.climb().await?;
            }
        }
        self.check()?;
        if let Some(act) = self.with(|him, _| him.next.take())? {
            return self.small(act).await;
        }
        self.mood(mood).await
    }
    async fn mood(&self, mood: Mood) -> Go {
        match mood {
            Mood::Idle => self.idle().await,
            Mood::Typing => {
                self.stand(|him| him.caret.map_or(him.mind.since(), |(_, at)| at) + Duration::from_millis(2600))
                    .await?;
                self.over(mood)
            }
            Mood::Send => {
                self.play("cast", Cycles(1)).await?;
                self.stand_for(600_000).await
            }
            Mood::Load => {
                self.play("charge", Cycles(1)).await?;
                self.for_ever(&[("load", 4), ("charge", 1)]).await
            }
            Mood::Think => self.for_ever(&[("think", 2), ("ponder", 2)]).await,
            Mood::Read => self.for_ever(&[("read", 1000)]).await,
            Mood::Search => self.for_ever(&[("search", 1000)]).await,
            Mood::Write => self.for_ever(&[("scribe", 1000)]).await,
            Mood::Run => self.for_ever(&[("cast", 1000)]).await,
            Mood::Waiting => self.wait_for_ok().await,
            Mood::Done => {
                self.play("hattoss", Once).await?;
                self.over(mood)
            }
            Mood::Failed => {
                self.play("cold", Cycles(3)).await?;
                self.stand_for(18_000).await?;
                self.over(mood)
            }
            Mood::Hello => {
                self.stand_for(350).await?;
                self.play("hello", Once).await?;
                let desktop = self.with(|him, _| him.desktop.clone())?;
                let ended = self.over(mood);
                let first = desktop.update(&mut self.cx.clone(), |ui, _| {
                    let first = !ui.s.buddy.met;
                    ui.s.meet_buddy();
                    first
                });
                if first.unwrap_or_default() {
                    self.with(|him, cx| him.say("Hi, I’m Salty. Click me if you need a hand.", cx))?;
                }
                ended
            }
            Mood::Sleep => self.sleep().await,
        }
    }
    fn over(&self, mood: Mood) -> Go {
        self.with(|him, cx| {
            him.mind.over(mood);
            him.feel(cx);
        })?;
        Err(Stop)
    }
    /// He asks once, then less and less often.
    async fn wait_for_ok(&self) -> Go {
        self.play("wave", Cycles(1)).await?;
        self.play("ask", Cycles(2)).await?;
        for gap in [6, 12, 24].into_iter().chain(std::iter::repeat(48)) {
            self.stand_for(gap * 1000).await?;
            if gap == 12 {
                self.with(|him, cx| him.say("This one waits for your OK.", cx))?;
            }
            self.play(if gap == 24 { "wave" } else { "ask" }, Cycles(1)).await?;
        }
        Ok(())
    }
    async fn idle(&self) -> Go {
        let mut last = "";
        loop {
            self.stand_for(7000 + (random::<f32>() * 7000.) as u64).await?;
            if self.with(|him, _| him.at == At::Beside && !him.away)? && self.lounged()? {
                return Err(Stop);
            }
            self.play("idle", Cycles(1)).await?;
            let since = self.with(|him, _| him.mind.since())?;
            if self.now().saturating_duration_since(since) > BEDTIME {
                return self.with(|him, cx| him.mind.sleep(cx.background_executor().now()));
            }
            if random::<f32>() < 0.3 {
                let act = self.with(|him, _| him.pastime(last))?;
                last = act;
                self.small(act).await?;
            }
        }
    }
    fn lounged(&self) -> Result<bool, Stop> {
        let now = self.now();
        self.with(|him, _| him.lounge.is_none_or(|end| end <= now))
    }
    async fn sleep(&self) -> Go {
        let asleep = async {
            self.play("yawn", Once).await?;
            let clip = self.art.clip("sleep");
            for frame in
                clip.enter.iter().chain(clip.body.iter().cycle().skip(clip.start).take(4 * clip.body.len() + 14))
            {
                self.show(*frame)?;
                self.frame(clip.fps).await?;
                self.check()?;
            }
            // from here on he is one still picture
            loop {
                self.nap(Duration::from_secs(3600)).await;
                self.check()?;
            }
        };
        let slept: Go = asleep.await;
        self.cue.over.set(false);
        self.play("stretch", Once).await?;
        slept
    }
    /// In the panel's empty chat: hello once, then calm.
    async fn panel(&self) -> Go {
        if !self.with(|him, _| std::mem::replace(&mut him.greeted, true))? {
            self.stand_for(90).await?;
            self.play("hello", Once).await?;
        }
        let acts = ["sway", "relight", "firefly", "bow"];
        loop {
            self.stand_for(6000 + (random::<f32>() * 6000.) as u64).await?;
            self.play("idle", Cycles(1)).await?;
            if random::<f32>() < 0.35 {
                self.play(acts[(random::<f32>() * 4.) as usize % 4], Cycles(1)).await?;
            }
        }
    }

    async fn small(&self, act: &str) -> Go {
        match act {
            "walk" => {
                let x = self.with(|him, _| {
                    let ledge = him.ledge?;
                    let far = (60. + random::<f32>() * 110.) * ledge.k as f32;
                    let there = him.x + if random() { far } else { -far };
                    // he keeps to the right half, away from where people read and write
                    let keeps = (ledge.at(0.45)..=ledge.at(1.)).contains(&there);
                    Some(if keeps { there } else { 2. * him.x - there }.clamp(ledge.from as f32, ledge.to as f32))
                })?;
                match x {
                    Some(x) => self.walk(x).await,
                    None => Ok(()),
                }
            }
            "peek" => self.peek().await,
            "hop" => self.hop().await,
            "dizzy" => self.play(act, Frames(24)).await,
            _ => self.play(act, Cycles(1)).await,
        }
    }
    /// His feet stay where they touch the ground: the step is as long as the picture says.
    async fn walk(&self, to: f32) -> Go {
        let (x, k) = self.with(|him, _| (him.x, him.k as f32))?;
        let steps = ((to - x).abs() / (9. * k)).round() as usize;
        if steps == 0 {
            return Ok(());
        }
        let (name, by) = if to < x { ("walk-left", -1.5 * k) } else { ("walk-right", 1.5 * k) };
        self.play_with(name, Frames(steps * 6), |him| {
            him.x += by;
            if let Some(ledge) = him.ledge.filter(|_| him.at == At::Edge) {
                *him.rest() = ledge.part(him.x);
            }
        })
        .await
    }
    async fn sink_to(&self, depth: f32, frames: usize) -> Go {
        let from = self.with(|him, _| him.sink)?;
        for i in 1..=frames {
            self.with(|him, cx| {
                him.sink = from + (depth - from) * i as f32 / frames as f32;
                cx.notify();
            })?;
            self.frame(24.).await?;
        }
        Ok(())
    }
    /// Down behind the text field and out next to it, where there is room. On his way already, he goes on.
    async fn go_beside(&self) -> Go {
        self.with(|him, _| him.hush())?;
        self.stand_still()?;
        if self.with(|him, _| him.at)? == At::Edge {
            self.sink_to(DEEP, 4).await?;
        }
        let to = self.with(|him, _| {
            let ledge = him.ledge?;
            let to = ledge.beside? as f32;
            if him.at == At::Slip {
                return Some(to);
            }
            let k = 9. * ledge.k as f32;
            let steps = ((to - ledge.right as f32 + 26. * ledge.k as f32) / k).round().max(1.);
            (him.at, him.sink, him.x, him.y) = (At::Slip, 0., to - steps * k, ledge.ground as f32);
            Some(to)
        })?;
        if let Some(to) = to {
            self.walk(to).await.or_else(|_| self.with(|_, _| ()))?;
            self.with(|him, _| him.at = At::Beside)?;
        }
        Ok(())
    }
    /// Back up to the edge, from beside the text field or from behind it.
    async fn climb(&self) -> Go {
        let behind = self.with(|him, _| {
            let behind = matches!(him.at, At::Beside | At::Slip);
            if behind {
                him.at = At::Slip;
            }
            behind
        })?;
        if behind {
            let to = self.with(|him, _| him.ledge.map_or(him.x, |l| (l.right - 28 * l.k) as f32))?;
            self.cue.over.set(false);
            self.walk(to).await.or_else(|_| self.with(|_, _| ()))?;
            self.with(|him, cx| {
                (him.at, him.sink) = (At::Edge, DEEP);
                *him.rest() = 0.94;
                cx.notify();
            })?;
        }
        self.stand_still()?;
        self.sink_to(15., 5).await?;
        self.frame(3.).await?;
        self.sink_to(0., 5).await
    }
    async fn peek(&self) -> Go {
        self.sink_to(DEEP, 6).await?;
        self.frame(2.).await?;
        self.sink_to(15., 6).await?;
        let clip = self.art.clip("peek");
        for i in 0..2 * clip.body.len() {
            if i % 12 == 0 && self.cue.over.get() {
                break;
            }
            self.show(clip.body[i % clip.body.len()])?;
            self.frame(clip.fps).await?;
        }
        self.stand_still()?;
        self.sink_to(0., 6).await?;
        self.check()
    }
    /// Off the end of the text field and down beside it.
    async fn hop(&self) -> Go {
        let Some((ledge, to)) = self.with(|him, _| him.ledge.and_then(|l| Some((l, l.beside? as f32))))? else {
            return Ok(());
        };
        self.walk(ledge.to as f32).await?;
        self.with(|him, _| him.at = At::Air)?;
        let (leap, from) = (self.art.clip("leap"), self.with(|him, _| him.x)?);
        for (i, &frame) in leap.body.iter().enumerate() {
            let part = i.saturating_sub(8) as f32 / (leap.body.len() - 9) as f32;
            self.with(|him, _| him.x = from + (to - from) * 0.7 * part)?;
            self.show(frame)?;
            self.frame(leap.fps).await?;
        }
        self.with(|him, _| him.y -= 6. * ledge.k as f32)?;
        self.fall().await?;
        self.play("land", Once).await
    }
    /// Out of the air down beside the text field, or back onto it where there is no room.
    async fn fall(&self) -> Go {
        let Some((ledge, to)) = self.with(|him, _| him.ledge.and_then(|l| Some((l, l.beside? as f32))))? else {
            return self.with(|him, _| him.at = At::Edge);
        };
        let (fall, k) = (self.art.clip("fall"), ledge.k as f32);
        let (from, top) = self.with(|him, _| (him.x, him.y))?;
        let high = ledge.ground as f32 - top;
        let frames = (high / k / 1.1).sqrt().round().max(2.) as usize;
        for i in 1..=frames {
            let part = i as f32 / frames as f32;
            self.with(|him, cx| {
                (him.x, him.y) = (from + (to - from) * part, top + high * part * part);
                cx.notify();
            })?;
            self.show(fall.body[i % fall.body.len()])?;
            self.frame(24.).await?;
        }
        let end = self.now() + Duration::from_secs(25);
        self.with(|him, _| (him.at, him.lounge) = (At::Beside, Some(end)))
    }
}

impl Buddy {
    /// A small thing to do while nothing happens, not the `last` one again.
    fn pastime(&self, last: &str) -> &'static str {
        let mut acts = vec!["sway", "relight", "firefly"];
        if self.at == At::Edge && !self.stays {
            acts.push("peek");
            if self.place == Some(Place::Main) {
                acts.extend(["walk", "walk"]);
                if self.ledge.is_some_and(|l| l.beside.is_some()) {
                    acts.push("hop");
                }
            }
        }
        acts.retain(|act| *act != last);
        acts[(random::<f32>() * acts.len() as f32) as usize % acts.len()]
    }
}
