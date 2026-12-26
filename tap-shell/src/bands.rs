//! A list that scrolls without being painted anew.
//!
//! It is cut into bands, each with a surface of its own on top of the one that it belongs to.
//! A band is painted once, when it comes close, and tapwm only has to show it in another place
//! after that.

use std::error::Error;

use wayland_client::{
    protocol::{wl_buffer::WlBuffer, wl_subsurface::WlSubsurface, wl_surface::WlSurface},
    QueueHandle,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use crate::{
    buffers::Buffers,
    draw::Canvas,
    map::Rect,
    wayland::{Globals, State},
};

/// The height of a band in logical pixels.
const BAND: usize = 256;
/// Bands only go to whole logical pixels, but the list also stops between them. So each band
/// repeats a little of the next one, to leave no gap.
const OVERLAP: usize = 1;

/// Something in a list, with its place from where the list begins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row<T> {
    pub what: T,
    pub place: Rect,
    /// It stands out.
    pub is_lit: bool,
}

/// The part of a band that shows: its upper end in the list's area, its height, and where that
/// begins in the band.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cut {
    top: i32,
    height: i32,
    from: f64,
}

fn cut(index: usize, scroll: f64, height: f64) -> Option<Cut> {
    let top = (index * BAND) as f64 - scroll;
    let start = top.ceil().max(0.0);
    let end = (top + BAND as f64).ceil().min(height);
    (end > start).then_some(Cut {
        top: start as i32,
        height: (end - start) as i32,
        from: start - top,
    })
}

/// What a band was painted from.
#[derive(Debug, PartialEq)]
struct Painted<T> {
    index: usize,
    rows: Vec<Row<T>>,
    /// Changes with all that the rows do not tell.
    version: u64,
    is_whole: bool,
}

struct Band<T> {
    surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: WpViewport,
    buffers: Buffers,
    painted: Option<Painted<T>>,
    /// The compositor does not have the newest picture.
    is_fresh: bool,
    /// Where it shows, and what of it.
    shown: Option<(i32, Cut)>,
}

impl<T> Band<T> {
    fn new(parent: &WlSurface, globals: &Globals, qh: &QueueHandle<State>) -> Self {
        let surface = globals.compositor.create_surface(qh, ());
        let subsurface = globals
            .subcompositor
            .get_subsurface(&surface, parent, qh, ());
        // Fingers are for the surface below.
        let nothing = globals.compositor.create_region(qh, ());
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        Self {
            viewport: globals.viewporter.get_viewport(&surface, qh, ()),
            surface,
            subsurface,
            buffers: Buffers::default(),
            painted: None,
            is_fresh: false,
            shown: None,
        }
    }

    fn index(&self) -> Option<usize> {
        self.painted.as_ref().map(|painted| painted.index)
    }

    /// Returns whether that changes anything.
    fn hide(&mut self) -> bool {
        let was_shown = self.shown.take().is_some();
        if was_shown {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            // It has to be handed over again the next time.
            self.is_fresh = true;
        }
        was_shown
    }

    fn destroy(&self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
        self.buffers.destroy();
    }
}

/// What is in the list.
pub struct List<'a, T> {
    /// Where it shows on the surface below, in whole logical pixels.
    pub area: Rect,
    pub scroll: f64,
    /// All rows, from the top of the list.
    pub rows: &'a [Row<T>],
    pub version: u64,
    /// It moves, so what comes next should be ready.
    pub is_moving: bool,
}

/// What showing a list did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Shown {
    /// The surface below has to be committed.
    pub is_new: bool,
    /// Something is missing that comes with the next frame.
    pub is_partial: bool,
}

pub struct Bands<T> {
    bands: Vec<Band<T>>,
    canvas: Option<Canvas>,
    /// The width and the scale that they were painted for.
    size: (u32, u32),
}

impl<T> Default for Bands<T> {
    fn default() -> Self {
        Self {
            bands: Vec::new(),
            canvas: None,
            size: (0, 0),
        }
    }
}

impl<T: Copy + PartialEq> Bands<T> {
    pub fn buffer_released(&mut self, buffer: &WlBuffer) {
        for band in &mut self.bands {
            band.buffers.released(buffer);
        }
    }

    pub fn has_canvas(&self) -> bool {
        self.canvas.is_some()
    }

    /// Have the list show in its place. `paint` puts rows on a canvas that begins this far down
    /// the list, and returns whether it had time for all.
    pub fn show(
        &mut self,
        list: &List<T>,
        (parent, scale, id): (&WlSurface, u32, u32),
        globals: &Globals,
        qh: &QueueHandle<State>,
        mut paint: impl FnMut(&mut Canvas, &[Row<T>], f64) -> bool,
    ) -> Result<Shown, Box<dyn Error>> {
        let mut result = Shown::default();
        let size = (list.area.w as u32, scale);
        if self.size != size {
            self.forget();
            self.size = size;
        }
        // To whole pixels of the picture, so that it stays sharp.
        let scroll = (list.scroll * f64::from(scale)).round() / f64::from(scale);
        let height = list.area.h.floor();
        let end = list.rows.iter().map(|row| row.place.y + row.place.h);
        let count = (end.fold(0.0, f64::max) / BAND as f64).ceil() as usize;
        let first = ((scroll / BAND as f64).floor().max(0.0) as usize).min(count);
        let last = (((scroll + height) / BAND as f64).ceil().max(0.0) as usize).min(count);
        let near = first.saturating_sub(1)..(last + 1).min(count);

        let is_far = |band: &Band<T>| band.index().is_none_or(|index| !near.contains(&index));
        for band in &mut self.bands {
            let shows = |index| (first..last).contains(&index);
            if !band.index().is_some_and(shows) {
                result.is_new |= band.hide();
            }
        }
        let visible = (first..last).map(|index| (index, true));
        let others = near.clone().filter(|index| !(first..last).contains(index));
        let others = others.filter(|_| list.is_moving);
        let mut may_prepare = true;
        for (index, shows) in visible.chain(others.map(|index| (index, false))) {
            let top = (index * BAND) as f64;
            let bottom = top + (BAND + OVERLAP) as f64;
            let is_on = |row: &&Row<T>| row.place.y < bottom && row.place.y + row.place.h > top;
            let rows: Vec<Row<T>> = list.rows.iter().filter(is_on).copied().collect();
            let mut place = self.bands.iter().position(|b| b.index() == Some(index));
            let is_current = place.is_some_and(|place| {
                let painted = self.bands[place].painted.as_ref();
                painted.is_some_and(|p| p.is_whole && p.version == list.version && p.rows == rows)
            });
            if !is_current && (shows || may_prepare) {
                // One of those that do not show is enough for a frame.
                may_prepare &= shows;
                let at = match place.or_else(|| self.bands.iter().position(is_far)) {
                    Some(at) => at,
                    None => {
                        self.bands.push(Band::new(parent, globals, qh));
                        self.bands.len() - 1
                    }
                };
                place = Some(at);
                let height = (BAND + OVERLAP) as f64;
                let new = || Canvas::new(list.area.w, height, scale);
                let canvas = self.canvas.get_or_insert_with(new);
                let band = &mut self.bands[at];
                let free = band.buffers.free(canvas.size(), id, &globals.shm, qh)?;
                let Some(buffer) = free else {
                    result.is_partial = true;
                    continue;
                };
                // It last had another band.
                let mut is_whole = false;
                let changed = canvas.paint_anew(|canvas| is_whole = paint(canvas, &rows, top));
                result.is_partial |= !is_whole;
                band.buffers.prepare(buffer, canvas, &changed)?;
                band.is_fresh = true;
                band.painted = Some(Painted {
                    index,
                    rows,
                    version: list.version,
                    is_whole,
                });
            }
            if !shows {
                continue;
            }
            let (Some(place), Some(cut)) = (place, cut(index, scroll, height)) else {
                continue;
            };
            let band = &mut self.bands[place];
            let at = (list.area.x as i32, cut);
            if band.shown == Some(at) && !band.is_fresh {
                continue;
            }
            let (width, height) = (list.area.w as i32, cut.height);
            if std::mem::take(&mut band.is_fresh) {
                let buffer = band.buffers.last();
                let (scale, whole) = (scale as i32, (BAND + OVERLAP) as i32);
                band.surface.set_buffer_scale(scale);
                band.surface.attach(buffer.as_ref(), 0, 0);
                let (across, down) = (width * scale, whole * scale);
                band.surface.damage_buffer(0, 0, across, down);
            }
            let source = (f64::from(width), f64::from(height));
            band.viewport.set_source(0.0, cut.from, source.0, source.1);
            band.viewport.set_destination(width, height);
            let y = list.area.y as i32 + cut.top;
            band.subsurface.set_position(at.0, y);
            band.surface.commit();
            band.shown = Some(at);
            result.is_new = true;
        }
        Ok(result)
    }

    /// Show nothing. Returns whether that changes anything.
    pub fn hide(&mut self) -> bool {
        let hidden = self.bands.iter_mut().map(Band::hide);
        hidden.fold(false, |any, hidden| any | hidden)
    }

    /// Only keep what shows, until something moves again.
    pub fn rest(&mut self) {
        self.canvas = None;
        self.bands.retain(|band| {
            let stays = band.shown.is_some();
            if !stays {
                band.destroy();
            }
            stays
        });
        for band in &mut self.bands {
            band.buffers.keep_last();
        }
    }

    /// Paint everything anew the next time.
    pub fn forget(&mut self) {
        self.canvas = None;
        self.destroy();
        self.bands.clear();
    }

    pub fn destroy(&self) {
        self.bands.iter().for_each(Band::destroy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_leave_no_gap_and_do_not_overlap() {
        for step in 0..3000 {
            let scroll = f64::from(step) / 2.0;
            let mut next = 0;
            for index in 0..20 {
                let Some(cut) = cut(index, scroll, 700.0) else {
                    continue;
                };
                assert_eq!(cut.top, next, "at {scroll}");
                next = cut.top + cut.height;
                // It shows what belongs there.
                let shown = (index * BAND) as f64 + cut.from;
                assert_eq!(shown, scroll + f64::from(cut.top));
                let end = cut.from + f64::from(cut.height);
                assert!(cut.from >= 0.0 && end <= (BAND + OVERLAP) as f64);
            }
            assert_eq!(next, 700, "at {scroll}");
        }
    }
}
