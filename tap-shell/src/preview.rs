//! The preview of the window that the mouse rests on: when it comes and goes, and where.

use std::time::Duration;

use crate::{
    draw::{self, HoverPlaces},
    map::{Look, Rect},
    motion::Spring,
};

/// How long the mouse has to rest on a piece for a preview, and how long that stays after.
const DELAY: Duration = Duration::from_millis(280);
const REST: Duration = Duration::from_millis(200);
/// How long until the preview goes along to another piece. The way to the cross on the
/// preview can lead over the next one.
const SWITCH: Duration = Duration::from_millis(90);

/// What the preview needs to know about the bar.
pub struct Scene<'a> {
    pub look: &'a Look,
    pub mouse: Option<(f64, f64)>,
    /// Nothing else is going on.
    pub may_show: bool,
}

/// What a click on the preview does with its window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Click {
    Close(u32),
    GoTo(u32),
}

#[derive(Default)]
pub struct Preview {
    /// The window whose piece the mouse rests on, and since when.
    pointed: Option<u32>,
    since: Duration,
    /// The window that shows.
    window: Option<u32>,
    /// The middle.
    x: Spring,
}

impl Preview {
    pub fn window(&self) -> Option<u32> {
        self.window
    }

    pub fn x(&self) -> f64 {
        self.x.now
    }

    pub fn places(&self, look: &Look) -> HoverPlaces {
        draw::hover_places(look, self.x.now)
    }

    /// The mouse is on the piece of this window now, or on none.
    pub fn point(&mut self, window: Option<u32>, now: Duration) {
        if self.pointed != window {
            self.pointed = window;
            self.since = now;
        }
    }

    /// Forget windows that are gone.
    pub fn keep(&mut self, is_there: impl Fn(&u32) -> bool) {
        self.window = self.window.filter(&is_there);
        self.pointed = self.pointed.filter(is_there);
    }

    pub fn hide(&mut self) {
        self.window = None;
    }

    /// The window that shows, if this is on its preview.
    pub fn at(&self, pos: (f64, f64), look: &Look) -> Option<u32> {
        self.window.filter(|_| self.places(look).card.contains(pos))
    }

    /// A button went down, which hides the preview wherever that was.
    pub fn click(&mut self, pos: (f64, f64), look: &Look, now: Duration) -> Option<Click> {
        let window = self.window?;
        let places = self.places(look);
        self.hide();
        self.since = now;
        if places.close.contains(pos) {
            return Some(Click::Close(window));
        }
        places.card.contains(pos).then_some(Click::GoTo(window))
    }

    // ---- Time ----

    /// When `due` has something if nothing else happens.
    pub fn deadline(&self, scene: &Scene) -> Option<Duration> {
        self.change(scene).map(|(time, _)| time)
    }

    /// What to show from now on, if that is something else.
    pub fn due(&self, now: Duration, scene: &Scene) -> Option<Option<u32>> {
        let (time, wanted) = self.change(scene)?;
        (now >= time).then_some(wanted)
    }

    /// `middle` is that of the window's piece.
    pub fn show(&mut self, window: Option<u32>, middle: Option<f64>) {
        let is_new = self.window.is_none();
        self.window = window;
        if let Some(x) = middle {
            self.x.to = x;
            if is_new {
                self.x.jump(x);
            }
        }
    }

    /// The preview that the mouse asks for, and when it is time for that.
    fn change(&self, scene: &Scene) -> Option<(Duration, Option<u32>)> {
        let may = scene.may_show;
        let wanted = self.pointed.filter(|_| may);
        if wanted == self.window || (wanted.is_none() && may && self.is_mouse_near(scene)) {
            return None;
        }
        let delay = match (self.window, wanted) {
            (None, _) => DELAY,
            (_, Some(_)) => SWITCH,
            _ if !may => Duration::ZERO,
            _ => REST,
        };
        Some((self.since + delay, wanted))
    }

    /// On the preview, or on the way there from the bar.
    fn is_mouse_near(&self, scene: &Scene) -> bool {
        let card = self.places(scene.look).card;
        let way = Rect {
            h: scene.look.height - card.y,
            ..card
        };
        self.window.is_some() && scene.mouse.is_some_and(|pos| way.contains(pos))
    }

    pub fn is_moving(&self) -> bool {
        self.x.is_moving()
    }

    pub fn tick(&mut self, passed: Duration) {
        self.x.tick(passed, 1.0, 0.4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tests::look;

    const START: Duration = Duration::from_secs(1);

    fn tall() -> Look {
        Look {
            height: 256.0,
            ..look()
        }
    }

    fn scene(look: &Look, mouse: (f64, f64)) -> Scene<'_> {
        Scene {
            look,
            mouse: Some(mouse),
            may_show: true,
        }
    }

    /// It shows the first window.
    fn shown() -> Preview {
        let mut preview = Preview::default();
        preview.point(Some(1), START);
        preview.show(Some(1), Some(500.0));
        preview
    }

    #[test]
    fn it_comes_after_a_rest_and_switches_faster() {
        let look = tall();
        let on_bar = scene(&look, (500.0, 250.0));
        let mut preview = Preview::default();
        assert_eq!(preview.deadline(&on_bar), None);
        preview.point(Some(1), START);
        // Moving on the same piece does not start over.
        preview.point(Some(1), START + DELAY / 2);
        assert_eq!(preview.deadline(&on_bar), Some(START + DELAY));
        assert_eq!(preview.due(START, &on_bar), None);
        assert_eq!(preview.due(START + DELAY, &on_bar), Some(Some(1)));
        preview.show(Some(1), Some(500.0));
        // The first one is there at once, and then it moves.
        assert_eq!((preview.x(), preview.is_moving()), (500.0, false));
        assert_eq!(preview.deadline(&on_bar), None);
        preview.point(Some(2), START);
        assert_eq!(preview.deadline(&on_bar), Some(START + SWITCH));
        preview.show(Some(2), Some(600.0));
        assert_eq!((preview.x(), preview.is_moving()), (500.0, true));
    }

    #[test]
    fn it_stays_while_the_mouse_is_on_it_or_on_the_way() {
        let look = tall();
        let mut preview = shown();
        let card = preview.places(&look).card;
        preview.point(None, START);
        for y in [card.y + 1.0, look.height - 1.0] {
            assert_eq!(preview.deadline(&scene(&look, (500.0, y))), None);
        }
        let away = scene(&look, (card.right() + 1.0, card.y));
        assert_eq!(preview.deadline(&away), Some(START + REST));
        assert_eq!(preview.due(START + REST, &away), Some(None));
        // It goes at once when something else begins.
        let busy = Scene {
            may_show: false,
            ..scene(&look, (500.0, card.y + 1.0))
        };
        assert_eq!(preview.due(START, &busy), Some(None));
    }

    #[test]
    fn a_click_hides_it() {
        let look = tall();
        let places = shown().places(&look);
        for (place, click) in [
            (places.close, Some(Click::Close(1))),
            (places.picture, Some(Click::GoTo(1))),
        ] {
            let mut preview = shown();
            let pos = (place.x + 1.0, place.y + 1.0);
            assert_eq!(preview.at(pos, &look), Some(1));
            assert_eq!(preview.click(pos, &look, START), click);
            assert_eq!(preview.window(), None);
        }
        let mut preview = shown();
        let beside = (places.card.x - 1.0, places.card.y);
        assert_eq!(preview.at(beside, &look), None);
        assert_eq!(preview.click(beside, &look, START), None);
        assert_eq!(preview.window(), None);
        assert_eq!(preview.click(beside, &look, START), None);
    }

    #[test]
    fn it_forgets_a_window_that_is_gone() {
        let look = tall();
        let mut preview = shown();
        preview.keep(|id| *id != 1);
        assert_eq!(preview.window(), None);
        assert_eq!(preview.deadline(&scene(&look, (500.0, 250.0))), None);
    }
}
