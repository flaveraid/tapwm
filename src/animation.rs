//! How things move and fade: the settings for it, and the arithmetic.
//!
//! Like the strip, this does not know about Wayland. Time is always passed in.

use std::time::Duration;

use serde::Deserialize;
use smithay::utils::{Logical, Point, Rectangle};

/// How much of its way a spring covers. With this, 99% are done when the time is up.
const SPRING_REACH: f64 = 6.4;
/// Longest animation that the settings allow, in milliseconds.
const LONGEST: u64 = 5000;
/// Size of a window that starts to zoom in, compared to its real size.
const SMALLEST: f64 = 0.8;
/// Duration of short linear fades such as touch dots and shortcut labels.
pub const FADE: Duration = Duration::from_millis(250);

/// Opacity for something that began fading at `started`, or `1.0` if it is not fading yet.
pub fn fade_alpha(started: Option<Duration>, now: Duration, duration: Duration) -> f64 {
    let Some(started) = started else {
        return 1.0;
    };
    let gone = now.saturating_sub(started).as_secs_f64() / duration.as_secs_f64();
    (1.0 - gone).max(0.0)
}

#[derive(Debug)]
struct Closing<T> {
    item: T,
    place: Rectangle<f64, Logical>,
    since: Duration,
}

/// Items that are gone but still shown while their close animation runs.
#[derive(Debug)]
pub struct ClosingList<T>(Vec<Closing<T>>);

impl<T> Default for ClosingList<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> ClosingList<T> {
    pub fn push(&mut self, item: T, place: Rectangle<f64, Logical>, since: Duration) {
        self.0.push(Closing { item, place, since });
    }

    pub fn remove(&mut self, item: &T)
    where
        T: PartialEq,
    {
        self.0.retain(|entry| entry.item != *item);
    }

    pub fn contains(&self, item: &T) -> bool
    where
        T: PartialEq,
    {
        self.0.iter().any(|entry| entry.item == *item)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn tick(&mut self, timing: Timing, now: Duration) {
        self.0.retain(|entry| !timing.is_over(entry.since, now));
    }

    pub fn iter(
        &self,
        timing: Timing,
        now: Duration,
    ) -> impl Iterator<Item = (&T, Rectangle<f64, Logical>, f64)> {
        self.0.iter().map(move |entry| {
            let gone = timing.progress(entry.since, now);
            (&entry.item, entry.place, 1.0 - gone)
        })
    }
}

/// How fast something is at which moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Curve {
    #[default]
    Linear,
    EaseOut,
    EaseInOut,
    Spring,
}

impl Curve {
    /// How far along something is when part `t` of the time has passed, both 0 to 1.
    fn at(self, t: f64) -> f64 {
        let spring = |x: f64| 1.0 - (1.0 + x) * (-x).exp();
        match self {
            Self::Linear => t,
            Self::EaseOut => 1.0 - (1.0 - t).powi(3),
            Self::EaseInOut if t < 0.5 => 4.0 * t.powi(3),
            Self::EaseInOut => 1.0 - 4.0 * (1.0 - t).powi(3),
            Self::Spring => spring(SPRING_REACH * t) / spring(SPRING_REACH),
        }
    }
}

/// What it looks like when something appears. It disappears the same way in reverse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    Fade,
    Zoom,
    Slide,
    #[default]
    None,
}

/// Duration and curve of a movement. The default is to be there at once.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Timing {
    pub duration: Duration,
    pub curve: Curve,
}

impl Timing {
    pub fn is_instant(&self) -> bool {
        self.duration.is_zero()
    }

    pub fn is_over(&self, start: Duration, now: Duration) -> bool {
        now.saturating_sub(start) >= self.duration
    }

    /// How far along something is that began at `start`, from 0 to 1.
    pub fn progress(&self, start: Duration, now: Duration) -> f64 {
        if self.is_over(start, now) {
            return 1.0;
        }
        let t = now.saturating_sub(start).as_secs_f64() / self.duration.as_secs_f64();
        self.curve.at(t)
    }

    /// Stiffness of a spring that takes this long.
    pub fn stiffness(&self) -> f64 {
        SPRING_REACH / self.duration.as_secs_f64().max(0.001)
    }
}

/// How something looks on its way in or out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub alpha: f32,
    pub zoom: f64,
    pub shift: Point<f64, Logical>,
}

impl Pose {
    pub const NORMAL: Self = Self {
        alpha: 1.0,
        zoom: 1.0,
        shift: Point::new(0.0, 0.0),
    };

    /// `shown` goes from 0 for not there yet to 1 for all there. `away` is how far it has
    /// to slide to be off the screen.
    pub fn new(style: Style, shown: f64, away: Point<f64, Logical>) -> Self {
        let hidden = 1.0 - shown;
        let mut pose = Self::NORMAL;
        match style {
            Style::Fade => pose.alpha = shown as f32,
            Style::Zoom => {
                pose.alpha = shown as f32;
                pose.zoom = 1.0 - (1.0 - SMALLEST) * hidden;
            }
            Style::Slide => pose.shift = away.upscale(hidden),
            Style::None => {}
        }
        pose
    }

    /// Where something goes that is normally at `place`.
    pub fn apply(&self, place: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
        let size = place.size.upscale(self.zoom);
        let rim = Point::from((place.size.w - size.w, place.size.h - size.h));
        Rectangle::new(place.loc + rim.downscale(2.0) + self.shift, size)
    }
}

/// The settings for one animation.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Animation {
    enabled: bool,
    timing: Timing,
    style: Style,
}

/// The `[animations]` table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Animations {
    enabled: bool,
    speed: f64,
    slide: Animation,
    split: Animation,
    window_open: Animation,
    window_close: Animation,
    overview: Animation,
    panel_open: Animation,
    panel_close: Animation,
    on_screen_keyboard: Animation,
    rotation: Animation,
}

/// Everything that can be animated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Slide,
    Split,
    WindowOpen,
    WindowClose,
    Overview,
    PanelOpen,
    PanelClose,
    OnScreenKeyboard,
    Rotation,
}

impl Animations {
    fn get(&self, kind: Kind) -> Option<&Animation> {
        let animation = match kind {
            Kind::Slide => &self.slide,
            Kind::Split => &self.split,
            Kind::WindowOpen => &self.window_open,
            Kind::WindowClose => &self.window_close,
            Kind::Overview => &self.overview,
            Kind::PanelOpen => &self.panel_open,
            Kind::PanelClose => &self.panel_close,
            Kind::OnScreenKeyboard => &self.on_screen_keyboard,
            Kind::Rotation => &self.rotation,
        };
        Some(animation).filter(|animation| self.enabled && animation.enabled)
    }

    /// With the speed taken into account. Instant for what is turned off.
    pub fn timing(&self, kind: Kind) -> Timing {
        let Some(animation) = self.get(kind) else {
            return Timing::default();
        };
        // Without a style there is nothing to wait for.
        if has_style(kind) && animation.style == Style::None {
            return Timing::default();
        }
        Timing {
            duration: animation.timing.duration.div_f64(self.speed.max(0.01)),
            curve: animation.timing.curve,
        }
    }

    pub fn style(&self, kind: Kind) -> Style {
        self.get(kind).map_or(Style::None, |a| a.style)
    }
}

fn has_style(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::WindowOpen | Kind::WindowClose | Kind::PanelOpen | Kind::PanelClose
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawAnimation {
    enabled: Option<bool>,
    duration: Option<u64>,
    curve: Option<Curve>,
    style: Option<Style>,
}

/// The table as it is in the file, where anything may be left out.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct RawAnimations {
    enabled: Option<bool>,
    speed: Option<f64>,
    slide: Option<RawAnimation>,
    split: Option<RawAnimation>,
    window_open: Option<RawAnimation>,
    window_close: Option<RawAnimation>,
    overview: Option<RawAnimation>,
    panel_open: Option<RawAnimation>,
    panel_close: Option<RawAnimation>,
    on_screen_keyboard: Option<RawAnimation>,
    rotation: Option<RawAnimation>,
}

impl Animations {
    /// Change what the file mentions, and note what is wrong with it.
    pub fn apply(&mut self, raw: RawAnimations, problems: &mut Vec<String>) {
        if let Some(enabled) = raw.enabled {
            self.enabled = enabled;
        }
        match raw.speed {
            Some(speed) if !(0.1..=10.0).contains(&speed) => {
                problems.push(format!(
                    "the speed of animations must be from 0.1 to 10, not {speed}"
                ));
            }
            Some(speed) => self.speed = speed,
            None => {}
        }
        let all = [
            ("slide", Kind::Slide, &mut self.slide, raw.slide),
            ("split", Kind::Split, &mut self.split, raw.split),
            (
                "window-open",
                Kind::WindowOpen,
                &mut self.window_open,
                raw.window_open,
            ),
            (
                "window-close",
                Kind::WindowClose,
                &mut self.window_close,
                raw.window_close,
            ),
            ("overview", Kind::Overview, &mut self.overview, raw.overview),
            (
                "panel-open",
                Kind::PanelOpen,
                &mut self.panel_open,
                raw.panel_open,
            ),
            (
                "panel-close",
                Kind::PanelClose,
                &mut self.panel_close,
                raw.panel_close,
            ),
            (
                "on-screen-keyboard",
                Kind::OnScreenKeyboard,
                &mut self.on_screen_keyboard,
                raw.on_screen_keyboard,
            ),
            ("rotation", Kind::Rotation, &mut self.rotation, raw.rotation),
        ];
        for (name, kind, animation, raw) in all {
            let Some(raw) = raw else { continue };
            if let Some(enabled) = raw.enabled {
                animation.enabled = enabled;
            }
            if let Some(curve) = raw.curve {
                animation.timing.curve = curve;
            }
            match raw.duration {
                Some(duration) if duration > LONGEST => problems.push(format!(
                    "the duration of {name} must be from 0 to {LONGEST} milliseconds, \
                     not {duration}"
                )),
                Some(duration) => animation.timing.duration = Duration::from_millis(duration),
                None => {}
            }
            match raw.style {
                Some(_) if !has_style(kind) => {
                    problems.push(format!("{name} has no style to choose"));
                }
                Some(style) => animation.style = style,
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_go_all_the_way_and_never_back() {
        use Curve::{EaseInOut, EaseOut, Linear, Spring};
        for curve in [Linear, EaseOut, EaseInOut, Spring] {
            assert!(curve.at(0.0).abs() < 1e-9, "{curve:?}");
            assert!((curve.at(1.0) - 1.0).abs() < 1e-9, "{curve:?}");
            let steps: Vec<f64> = (0..=100).map(|i| curve.at(f64::from(i) / 100.0)).collect();
            assert!(steps.windows(2).all(|w| w[0] <= w[1]), "{curve:?}");
        }
    }

    #[test]
    fn instant_is_over_at_once() {
        let now = Duration::from_secs(5);
        assert_eq!(Timing::default().progress(now, now), 1.0);
    }

    #[test]
    fn zooming_keeps_the_middle_in_place() {
        let place = Rectangle::new((100.0, 0.0).into(), (200.0, 100.0).into());
        let start = Pose::new(Style::Zoom, 0.0, Point::default());
        let small = Rectangle::new((120.0, 10.0).into(), (160.0, 80.0).into());
        assert_eq!(start.apply(place), small);
        let end = Pose::new(Style::Zoom, 1.0, Point::default());
        assert_eq!((end, end.apply(place)), (Pose::NORMAL, place));
        let away = Point::from((0.0, 50.0));
        let half = Pose::new(Style::Slide, 0.5, away).apply(place);
        assert_eq!(half.loc, Point::from((100.0, 25.0)));
    }
}
