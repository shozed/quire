//! What a page does when it is scrolled past its top or bottom: it gives way a little, and springs
//! back. GPUI stops dead there.
//!
//! The numbers are those of AppKit's own scroll views, measured, so that it feels like the sidebar
//! next to it. As there, a wheel that turns in steps does not stretch anything.

use std::time::Instant;

use gpui::{
    App, InteractiveElement, Pixels, ScrollHandle, ScrollWheelEvent, TouchPhase, Window, point, px,
};

/// How much of the way the fingers go past the edge the page goes with them, to begin with.
const GIVE: f32 = 0.0745;
/// How fast it comes back.
const SPRING: f32 = 12.5;
/// How much of its speed a page takes past the edge when it runs into it.
const CARRY: f32 = 0.31;
/// After so many seconds without an event, what comes next is another movement.
const PAUSE: f32 = 0.1;

/// Has `act` told of the wheel over `element`, for `Bounce::wheel`.
pub fn on_wheel<E: InteractiveElement>(
    element: E,
    act: impl Fn(&ScrollWheelEvent, &mut Window, &mut App) + 'static,
) -> E {
    element.on_scroll_wheel(act)
}

#[derive(Default)]
pub struct Bounce {
    /// Whether there are fingers on the trackpad. What comes without them is the page rolling on.
    held: bool,
    /// How far the fingers have gone past the edge.
    pull: f32,
    spring: Option<Spring>,
    /// It has bounced already, and what is still to come of the same movement does nothing.
    spent: bool,
    speed: f32,
    last: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Spring {
    since: Instant,
    from: f32,
    speed: f32,
    /// The fingers have only just let go, perhaps with a push that is still to come.
    fresh: bool,
}

/// One event, and where the page would be after it if it had no end.
struct Turn {
    phase: TouchPhase,
    delta: f32,
    offset: f32,
    /// How far down the page goes.
    most: f32,
    /// The height of what can be seen of it.
    height: f32,
    now: Instant,
}

impl Spring {
    fn at(&self, now: Instant) -> f32 {
        let time = (now - self.since).as_secs_f32();
        (self.from + CARRY * self.speed * time) * (-SPRING * time).exp()
    }

    fn is_over(&self, now: Instant) -> bool {
        // It sets out from nothing when a page runs into the edge.
        (now - self.since).as_secs_f32() * SPRING > 1. && self.at(now).abs() < 0.5
    }
}

/// How far the page goes for fingers that have gone this far. It gives less and less.
fn stretched(pull: f32, height: f32) -> f32 {
    pull.signum() * height * (1. - 1. / (GIVE * pull.abs() / height + 1.))
}

/// The other way around.
fn pulled(stretch: f32, height: f32) -> f32 {
    stretch * height / (GIVE * (height - stretch.abs()).max(1.))
}

impl Bounce {
    /// To be called after GPUI has moved the page, which it does before `on_scroll_wheel` of the same
    /// element. Whether there is something new to draw.
    pub fn wheel(&mut self, event: &ScrollWheelEvent, scroll: &ScrollHandle) -> bool {
        if !event.delta.precise() {
            return false;
        }
        let offset = scroll.offset();
        let edge = self.follow(&Turn {
            phase: event.touch_phase,
            delta: event.delta.pixel_delta(px(0.)).y.into(),
            offset: offset.y.into(),
            most: scroll.max_offset().y.max(px(0.)).into(),
            height: f32::from(scroll.bounds().size.height).max(1.),
            now: Instant::now(),
        });
        scroll.set_offset(point(offset.x, px(edge)));
        self.pull != 0. || self.spring.is_some()
    }

    /// How far to draw the page from where it belongs, down or, if less than nothing, up. While that
    /// changes by itself, the view being drawn is drawn again.
    pub fn stretch(&mut self, height: Pixels, window: &Window) -> Pixels {
        let now = Instant::now();
        self.spring = self.spring.filter(|spring| !spring.is_over(now));
        if self.spring.is_some() {
            window.request_animation_frame();
        }
        px(self.at(f32::from(height).max(1.), now).round())
    }

    fn at(&self, height: f32, now: Instant) -> f32 {
        match self.spring {
            Some(spring) => spring.at(now),
            None => stretched(self.pull, height),
        }
    }

    /// Where the page is after `turn`, which is never past its ends.
    fn follow(&mut self, turn: &Turn) -> f32 {
        let apart = self
            .last
            .map_or(PAUSE, |last| (turn.now - last).as_secs_f32());
        self.last = Some(turn.now);
        if apart >= PAUSE {
            self.speed = 0.;
            self.spent = false;
        }
        if turn.phase == TouchPhase::Started {
            self.held = true;
            self.spent = false;
        }
        if turn.delta != 0. {
            // Events come at uneven times, and two at once would be endlessly fast.
            let speed = turn.delta / apart.clamp(0.004, 0.02);
            self.speed = if speed * self.speed > 0. {
                (speed + self.speed) / 2.
            } else {
                speed
            };
            // Fingers that only rest on the trackpad do not stop it.
            if let Some(spring) = self.spring.filter(|_| self.held) {
                self.pull = pulled(spring.at(turn.now), turn.height);
                self.spring = None;
            }
        }
        // What has been pulled out has to go back in before the page scrolls again.
        let wanted = turn.offset + self.pull;
        let edge = wanted.clamp(-turn.most, 0.);
        let past = wanted - edge;
        if self.held {
            self.pull = past;
        } else if past != 0. {
            self.run_into(past, turn.now);
        }
        if matches!(turn.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.held = false;
            let pull = std::mem::take(&mut self.pull);
            if pull != 0. {
                self.spring = Some(Spring {
                    since: turn.now,
                    from: stretched(pull, turn.height),
                    speed: 0.,
                    fresh: true,
                });
            }
        }
        edge
    }

    /// The page rolls on past the edge.
    fn run_into(&mut self, past: f32, now: Instant) {
        let from = match &mut self.spring {
            None if !self.spent => 0.,
            Some(spring) if spring.fresh && past * spring.from > 0. => spring.at(now),
            _ => return,
        };
        self.spent = true;
        self.spring = Some(Spring {
            since: now,
            from,
            speed: self.speed,
            fresh: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A page of 3000 points in a window of 600, and what is done to it every 8 ms.
    struct Page {
        bounce: Bounce,
        offset: f32,
        now: Instant,
    }

    impl Page {
        fn at(offset: f32) -> Self {
            Self {
                bounce: Bounce::default(),
                offset,
                now: Instant::now(),
            }
        }

        fn turn(&mut self, phase: TouchPhase, delta: f32) {
            self.now += Duration::from_millis(8);
            self.offset = self.bounce.follow(&Turn {
                phase,
                delta,
                offset: self.offset + delta,
                most: 2400.,
                height: 600.,
                now: self.now,
            });
        }

        fn drag(&mut self, times: usize, delta: f32) {
            self.turn(TouchPhase::Started, 0.);
            (0..times).for_each(|_| self.turn(TouchPhase::Moved, delta));
        }

        fn stretch(&self) -> f32 {
            self.bounce.at(600., self.now).round()
        }
    }

    #[test]
    fn gives_as_much_as_appkit() {
        for (times, delta, stretch) in [(100, 5., 35.), (40, 20., 54.)] {
            let mut page = Page::at(0.);
            page.drag(times, delta);
            assert_eq!((page.offset, page.stretch()), (0., stretch));
        }
    }

    #[test]
    fn goes_back_the_way_it_came() {
        let mut page = Page::at(-2390.);
        page.drag(10, -10.);
        assert_eq!(page.offset, -2400.);
        assert!(page.stretch() < 0.);
        (0..10).for_each(|_| page.turn(TouchPhase::Moved, 10.));
        assert_eq!((page.offset, page.stretch()), (-2390., 0.));
    }

    #[test]
    fn springs_back_when_let_go() {
        let mut page = Page::at(0.);
        page.drag(100, 5.);
        page.turn(TouchPhase::Ended, 0.);
        assert_eq!(page.stretch(), 35.);
        page.now += Duration::from_millis(500);
        assert_eq!(page.stretch(), 0.);
    }

    #[test]
    fn bounces_once_when_it_runs_into_the_edge() {
        let mut page = Page::at(-200.);
        page.drag(2, 20.);
        page.turn(TouchPhase::Ended, 0.);
        let mut most = 0f32;
        let mut turns = Vec::new();
        for step in 0..150 {
            page.turn(TouchPhase::Moved, 30. * 0.98f32.powi(step));
            most = most.max(page.stretch());
            turns.push(page.stretch());
        }
        assert!((25. ..45.).contains(&most), "{most}");
        // Down to rest while the rest of the movement still comes in, and not up again.
        let top = turns.iter().position(|at| *at == most).unwrap();
        assert!(turns[top..].windows(2).all(|two| two[1] <= two[0]));
        assert_eq!((page.offset, page.stretch()), (0., 0.));
    }

    #[test]
    fn is_caught_on_its_way_back() {
        let mut page = Page::at(0.);
        page.drag(100, 5.);
        page.turn(TouchPhase::Ended, 0.);
        page.now += Duration::from_millis(60);
        let before = page.stretch();
        page.drag(1, 1.);
        assert!((page.stretch() - before).abs() < 6.);
        assert!(page.bounce.spring.is_none());
    }
}
