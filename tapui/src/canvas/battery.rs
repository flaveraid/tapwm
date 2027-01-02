//! Battery indicator drawing helpers for [`Canvas`] (requires the `clock` feature).

use tapdraw::tiny_skia::PathBuilder;

use super::{rounded::add_rounded, Canvas};
use crate::{
    clock::{Battery, Now},
    labels::{ink, Labels, BATTERY, BETWEEN, BOLT, LOW, NORMAL},
    rect::Rect,
};

impl Canvas {
    /// The battery and how full it is, up to `right`.
    pub fn battery(&mut self, labels: &mut Labels, (right, y): (f64, f64), now: &Now, shown: f64) {
        let Some(battery) = now.battery else { return };
        let colors = labels.colors;
        let text = format!("{}%", battery.percent);
        let label = labels.text(&text, NORMAL, colors.text, self.scale);
        let width = label.as_ref().map_or(0.0, |label| label.width);
        if let Some(label) = label {
            let at = (right - width / 2.0, y);
            self.put(&label.picture, at, None, shown);
        }
        let x = right - width - BETWEEN - 2.0 - BATTERY.0;
        self.battery_symbol(labels, (x, y), battery, shown);
    }

    /// The battery without the number, from `x` on.
    pub fn battery_symbol(
        &mut self,
        labels: &mut Labels,
        (x, y): (f64, f64),
        battery: Battery,
        shown: f64,
    ) {
        let colors = labels.colors;
        let (w, h) = BATTERY;
        let outline = Rect {
            x: x + 0.75,
            y: y - h / 2.0 + 0.75,
            w: w - 1.5,
            h: h - 1.5,
        };
        self.stroke_rounded(outline, [3.5; 4], 1.5, ink(colors.text, 0.6 * shown));
        let level = Rect {
            x: x + 2.5,
            y: y - h / 2.0 + 2.5,
            w: ((w - 5.0) * f64::from(battery.percent) / 100.0).max(1.5),
            h: h - 5.0,
        };
        let knob = Rect {
            x: x + w + 0.75,
            y: y - 2.0,
            w: 1.75,
            h: 4.0,
        };
        let is_low = battery.percent <= LOW && !battery.charging;
        let color = if is_low { colors.active } else { colors.text };
        let mut path = PathBuilder::new();
        add_rounded(&mut path, level, [1.5; 4]);
        add_rounded(&mut path, knob, [0.8; 4]);
        self.fill(path.finish(), ink(color, shown));
        if battery.charging {
            let bolt = labels.symbol(BOLT, 15.0, colors.text, self.scale);
            if let Some(bolt) = bolt {
                // On the level it would not show, so it gets an edge.
                let mut round = PathBuilder::new();
                round.push_circle((x + w / 2.0) as f32, y as f32, 6.0);
                self.fill(round.finish(), ink(colors.piece, 0.8 * shown));
                self.put(&bolt, (x + w / 2.0, y), None, shown);
            }
        }
    }
}
