//! Parts of the screen that have gestures of their own.

use toml_edit::{Table, TableLike, Value};

/// A place on the screen, in percent of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What a finger holds of an area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// All of it, so that it moves.
    Whole,
    /// These sides, across and down. At least one of them is there.
    Sides(Option<Side>, Option<Side>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Start,
    End,
}

/// A finger makes an area no smaller than this.
const SMALLEST: f64 = 5.0;

/// Where something begins and how long it is, after one side of it was dragged, or all of it.
fn drag((start, length): (f64, f64), side: Option<Side>, by: f64) -> (f64, f64) {
    let end = start + length;
    let to = |at: f64, least: f64, most: f64| (at + by).round().clamp(least, most.max(least));
    match side {
        None => (to(start, 0.0, (100.0 - length).floor()), length),
        Some(Side::Start) => {
            let start = to(start, 0.0, (end - SMALLEST).max(0.0));
            (start, end - start)
        }
        Some(Side::End) => (start, to(end, (start + SMALLEST).min(100.0), 100.0) - start),
    }
}

impl Area {
    /// For a new region: the top right corner.
    pub const CORNER: Self = Self {
        x: 80.0,
        y: 0.0,
        width: 20.0,
        height: 20.0,
    };

    /// After a finger that holds a part of it went this far, in percent of the screen.
    pub fn dragged(self, part: Part, (dx, dy): (f64, f64)) -> Self {
        let (mut across, mut down) = ((self.x, self.width), (self.y, self.height));
        // A side that stays where it is must not be rounded.
        match part {
            Part::Whole => {
                across = drag(across, None, dx);
                down = drag(down, None, dy);
            }
            Part::Sides(h, v) => {
                if h.is_some() {
                    across = drag(across, h, dx);
                }
                if v.is_some() {
                    down = drag(down, v, dy);
                }
            }
        }
        Self {
            x: across.0,
            y: down.0,
            width: across.1,
            height: down.1,
        }
    }

    /// The part at this place, for a finger that covers this much, all in percent of the screen.
    pub fn part_at(self, (x, y): (f64, f64), (wide, high): (f64, f64)) -> Option<Part> {
        let side = |at: f64, start: f64, length: f64, reach: f64| {
            // Most of a small one is there to move it.
            let inside = (reach / 2.0).min(length / 4.0);
            let end = start + length;
            if !(start - reach..=end + reach).contains(&at) {
                None
            } else if at < start + inside {
                Some(Some(Side::Start))
            } else if at > end - inside {
                Some(Some(Side::End))
            } else {
                Some(None)
            }
        };
        let across = side(x, self.x, self.width, wide)?;
        let down = side(y, self.y, self.height, high)?;
        Some(match (across, down) {
            (None, None) => Part::Whole,
            _ => Part::Sides(across, down),
        })
    }

    pub fn label(self) -> String {
        // Files can have more digits than anybody wants to see.
        let [x, y, w, h] = [self.x, self.y, self.width, self.height]
            .map(|value| format!("{}%", (value * 10.0).round() / 10.0));
        format!("{w} × {h} at {x}, {y}")
    }

    /// What the settings file calls its numbers.
    pub fn numbers(self) -> [(&'static str, f64); 4] {
        [
            ("x", self.x),
            ("y", self.y),
            ("width", self.width),
            ("height", self.height),
        ]
    }
}

/// An area with a name, by which gestures refer to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub name: String,
    pub area: Area,
}

impl Region {
    pub fn read(table: &dyn TableLike) -> Option<Self> {
        let number = |name: &str| {
            let value = table.get(name)?.as_value()?;
            let whole = || value.as_integer().map(|value| value as f64);
            value.as_float().or_else(whole)
        };
        Some(Self {
            name: table.get("name")?.as_str()?.into(),
            area: Area {
                x: number("x")?,
                y: number("y")?,
                width: number("width")?,
                height: number("height")?,
            },
        })
    }

    pub fn table(&self) -> Table {
        let mut table = Table::new();
        table["name"] = toml_edit::value(self.name.as_str());
        for (name, number) in self.area.numbers() {
            table[name] = toml_edit::Item::Value(write(number));
        }
        table
    }
}

/// Whole numbers are written without a point.
pub fn write(number: f64) -> Value {
    if number.fract() == 0.0 {
        (number as i64).into()
    } else {
        number.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Area = Area {
        x: 40.0,
        y: 20.0,
        width: 30.0,
        height: 33.3,
    };

    fn fits(area: Area) -> bool {
        let fits = |start: f64, size: f64| start >= 0.0 && size > 0.0 && start + size <= 100.0;
        fits(area.x, area.width) && fits(area.y, area.height)
    }

    #[test]
    fn a_finger_holds_a_side_a_corner_or_all_of_it() {
        let at = |x, y| AREA.part_at((x, y), (4.0, 6.0));
        let (start, end) = (Some(Side::Start), Some(Side::End));
        assert_eq!(at(55.0, 35.0), Some(Part::Whole));
        assert_eq!(at(38.0, 35.0), Some(Part::Sides(start, None)));
        assert_eq!(at(55.0, 51.0), Some(Part::Sides(None, end)));
        assert_eq!(at(71.0, 18.0), Some(Part::Sides(end, start)));
        assert_eq!(at(30.0, 35.0), None);
        let small = Area {
            width: 3.0,
            height: 3.0,
            ..AREA
        };
        assert_eq!(small.part_at((41.5, 21.5), (4.0, 6.0)), Some(Part::Whole));
    }

    #[test]
    fn it_stays_on_the_screen_and_keeps_a_size() {
        let sides = [None, Some(Side::Start), Some(Side::End)];
        let parts = sides.iter().flat_map(|h| sides.map(|v| (*h, v)));
        for (h, v) in parts {
            let part = match (h, v) {
                (None, None) => Part::Whole,
                _ => Part::Sides(h, v),
            };
            for by in [-200.0, -7.4, 0.0, 7.4, 200.0] {
                let area = AREA.dragged(part, (by, by));
                assert!(fits(area), "{part:?} by {by}: {area:?}");
                assert!(area.width >= SMALLEST && area.height >= SMALLEST);
            }
        }
        let moved = AREA.dragged(Part::Whole, (3.4, 200.0));
        assert_eq!((moved.x, moved.width, moved.height), (43.0, 30.0, 33.3));
        let wider = AREA.dragged(Part::Sides(Some(Side::End), None), (5.0, 9.0));
        assert_eq!(
            wider,
            Area {
                width: 35.0,
                ..AREA
            }
        );
    }

    #[test]
    fn a_region_reads_as_it_was_written() {
        let region = Region {
            name: "corner".into(),
            area: AREA,
        };
        assert_eq!(Region::read(&region.table()), Some(region.clone()));
        assert!(region.table().to_string().contains("x = 40\n"));
        assert_eq!(AREA.label(), "30% × 33.3% at 40%, 20%");
    }
}
