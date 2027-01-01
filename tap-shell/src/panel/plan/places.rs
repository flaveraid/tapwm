//! Where everything goes on the panel.

use super::{Page, Place, Plan, Slider, Thing};
use crate::{map::Rect, sound::Kind};

/// Sizes for fingers, or for the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub width: f64,
    pub corner: f64,
    pub pad: f64,
    pub time: u32,
    header: f64,
    round: f64,
    title: f64,
    pub slider: f64,
    pub toggle: f64,
    gap: f64,
    heading: f64,
    note: f64,
    row: f64,
    grip: f64,
}

const TOUCH: Sizes = Sizes {
    width: 450.0,
    corner: 32.0,
    pad: 18.0,
    time: 34,
    header: 68.0,
    round: 46.0,
    title: 54.0,
    slider: 48.0,
    toggle: 60.0,
    gap: 10.0,
    heading: 34.0,
    note: 66.0,
    row: 56.0,
    grip: 38.0,
};
const MOUSE: Sizes = Sizes {
    width: 390.0,
    corner: 22.0,
    pad: 14.0,
    time: 28,
    header: 56.0,
    round: 36.0,
    title: 44.0,
    slider: 38.0,
    toggle: 42.0,
    gap: 8.0,
    heading: 28.0,
    note: 60.0,
    row: 44.0,
    grip: 14.0,
};

/// How wide the symbol on a slider is, for each pixel of its height.
pub const SYMBOL_PART: f64 = 1.16;
const SIDE: f64 = 10.0;
const BACK: f64 = 44.0;
pub(super) const NOTE_GAP: f64 = 6.0;
pub(super) const ABOVE_AND_BELOW: f64 = 70.0;

/// Where everything goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Places {
    pub height: f64,
    pub header: Rect,
    pub things: Vec<(Thing, Rect)>,
    pub notes: Option<Rect>,
    /// What shows of the notifications list below its heading. The rest is cut off.
    pub list: Rect,
    whole: f64,
    /// Non-empty on the power page.
    pub title: Rect,
}

impl Places {
    /// How far the list can go.
    pub(super) fn most(&self) -> f64 {
        (self.whole - self.list.h).max(0.0)
    }
}

impl Plan {
    pub fn sizes(&self) -> Sizes {
        match self.place {
            Place::Top => TOUCH,
            Place::Corner { is_dense: true } => MOUSE,
            Place::Corner { is_dense: false } => Sizes {
                grip: TOUCH.pad,
                ..TOUCH
            },
        }
    }

    pub fn width(&self) -> f64 {
        let most = (self.screen.0 - 2.0 * SIDE).max(200.0);
        self.sizes().width.min(most)
    }

    pub fn left(&self, x: f64) -> f64 {
        let most = (self.screen.0 - self.width() - SIDE).max(SIDE);
        (x - self.width() / 2.0).clamp(SIDE, most)
    }

    pub fn places(&self) -> Places {
        match self.opened {
            Page::Home => self.home(),
            Page::Power => self.power(),
        }
    }

    /// What is between the sides of the panel, from the top down.
    fn column(&self) -> Rect {
        let pad = self.sizes().pad;
        Rect {
            x: pad,
            y: pad,
            w: self.width() - 2.0 * pad,
            h: 0.0,
        }
    }

    fn home(&self) -> Places {
        let sizes = self.sizes();
        let column = self.column();
        let mut places = Places {
            header: Rect {
                h: sizes.header,
                ..column
            },
            ..Places::default()
        };
        if !self.deeds().is_empty() {
            let power = Rect {
                x: column.right() - sizes.round,
                y: column.y - 2.0,
                w: sizes.round,
                h: sizes.round,
            };
            places.things.push((Thing::PowerMenu, power));
            places.header.w = power.x - sizes.gap - column.x;
        }
        let mut y = column.y + sizes.header;
        let row = Rect {
            h: sizes.slider,
            ..column
        };
        let sound = [Kind::Output, Kind::Input].map(Slider::Volume);
        for slider in [Slider::Brightness].into_iter().chain(sound) {
            y = self.slider(slider, Rect { y, ..row }, &mut places.things);
        }
        y = self.toggles(Rect { y, ..column }, &mut places.things);
        y = self.notes(Rect { y, ..column }, &mut places);
        self.finish(places, y - sizes.gap)
    }

    /// A slider, and what it can be for if there is a choice. Returns where it ends.
    fn slider(&self, slider: Slider, row: Rect, things: &mut Vec<(Thing, Rect)>) -> f64 {
        let choices = self.status.choices(slider);
        if !choices.iter().any(|choice| choice.is_active) {
            return row.y;
        }
        let gap = self.sizes().gap;
        let end = row.y + row.h + gap;
        if choices.len() < 2 {
            things.push((Thing::Slider(slider), row));
            return end;
        }
        let w = row.w - row.h;
        things.push((Thing::Slider(slider), Rect { w, ..row }));
        let button = Rect {
            x: row.x + w,
            w: row.h,
            ..row
        };
        things.push((Thing::Choices(slider), button));
        if self.listed != Some(slider) {
            return end;
        }
        let mut y = end;
        for choice in choices {
            things.push((Thing::Choice(slider, choice.id), Rect { y, ..row }));
            y += row.h;
        }
        y + gap
    }

    /// Two in a row, from the top of `column` down. Returns where they end.
    fn toggles(&self, column: Rect, things: &mut Vec<(Thing, Rect)>) -> f64 {
        let (sizes, status) = (self.sizes(), &self.status);
        let can_rotate = !status.keyboard && status.can_rotate;
        let has_keys = !status.keyboard && status.show_keys.is_some();
        let toggles = [
            (Thing::Wifi, status.wifi.is_some()),
            (Thing::Bluetooth, status.bluetooth.is_some()),
            (Thing::Quiet, status.notes.is_some()),
            (Thing::Rotation, can_rotate),
            (Thing::ShowKeys, has_keys),
            (Thing::Profile, status.profiles.is_some()),
        ];
        let toggles: Vec<Thing> = toggles
            .into_iter()
            .filter(|(_, is_there)| *is_there)
            .map(|(thing, _)| thing)
            .collect();
        let mut y = column.y;
        for pair in toggles.chunks(2) {
            let count = pair.len() as f64;
            let w = (column.w - (count - 1.0) * sizes.gap) / count;
            for (index, thing) in pair.iter().enumerate() {
                let place = Rect {
                    x: column.x + index as f64 * (w + sizes.gap),
                    y,
                    w,
                    h: sizes.toggle,
                };
                things.push((*thing, place));
            }
            y += sizes.toggle + sizes.gap;
        }
        y
    }

    /// The notifications with their heading, from the top of `column` down. Returns where they
    /// end.
    fn notes(&self, column: Rect, places: &mut Places) -> f64 {
        let sizes = self.sizes();
        let Some(notes) = &self.status.notes else {
            return column.y;
        };
        places.notes = Some(Rect {
            h: sizes.heading,
            ..column
        });
        if !notes.is_empty() {
            let w = 84.0;
            let clear = Rect {
                x: column.right() - w,
                y: column.y + 1.0,
                w,
                h: sizes.heading - 4.0,
            };
            places.things.push((Thing::Clear, clear));
        }
        let y = column.y + sizes.heading;
        let step = sizes.note + NOTE_GAP;
        let whole = notes.len() as f64 * step;
        let most = self.screen.1 - ABOVE_AND_BELOW - sizes.grip - y;
        let shown = whole.min(most.max(2.0 * step));
        places.whole = whole;
        places.list = Rect {
            y,
            h: shown,
            ..column
        };
        let scroll = self.scroll.offset().clamp(0.0, whole - shown);
        for (index, line) in notes.iter().enumerate() {
            let top = y + index as f64 * step - scroll;
            if top + step > y && top < y + shown {
                let place = Rect {
                    y: top,
                    h: sizes.note,
                    ..column
                };
                places.things.push((Thing::Note(line.note.id), place));
            }
        }
        if notes.is_empty() {
            y
        } else {
            y + shown + sizes.gap - NOTE_GAP
        }
    }

    fn power(&self) -> Places {
        let sizes = self.sizes();
        let column = self.column();
        let header = Rect {
            h: sizes.title - sizes.gap,
            ..column
        };
        let mut places = Places {
            title: Rect {
                x: header.x + BACK + 4.0,
                w: header.w - BACK - 4.0,
                ..header
            },
            ..Places::default()
        };
        places
            .things
            .push((Thing::Back, Rect { w: BACK, ..header }));
        let mut y = column.y + sizes.title;
        for deed in self.deeds() {
            let row = Rect {
                y,
                h: sizes.row,
                ..column
            };
            places.things.push((Thing::Deed(deed), row));
            y += sizes.row;
        }
        self.finish(places, y)
    }

    /// Everything ends at `y`, except for the grip.
    fn finish(&self, mut places: Places, y: f64) -> Places {
        let grip = Rect {
            x: 0.0,
            y,
            w: self.width(),
            h: self.sizes().grip,
        };
        if !self.is_corner() {
            places.things.push((Thing::Grip, grip));
        }
        places.height = y + grip.h;
        places
    }
}
