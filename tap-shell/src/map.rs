//! The bar as a map of the strip: where the piece for each window goes.
//!
//! This is plain arithmetic, so it can be tested on its own. All lengths are in logical
//! pixels.

use crate::{pills::Pill, progress::Progress, protocol::tapwm_bar_v1::ShowKeys};

/// A place on the bar's surface.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

/// A window on the strip.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Window {
    pub id: u32,
    pub page: usize,
    pub width: i32,
    pub height: i32,
    /// Which one it is from.
    pub process: Option<u32>,
    pub app_id: String,
    pub title: String,
    /// Its app has an icon in the tray.
    pub in_tray: bool,
    /// Its app wants to be looked at.
    pub attention: bool,
    /// How far it is with something that takes a while.
    pub progress: Option<Progress>,
}

/// What tapwm says about the strip.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Strip {
    pub windows: Vec<Window>,
    /// Without the empty one at the end.
    pub pages: usize,
    pub focus: usize,
    pub active: u32,
    pub page_width: f64,
    pub height: f64,
    /// Space below them, in logical pixels.
    pub below: f64,
    pub keyboard: bool,
    pub rotation_locked: bool,
    /// When the on-screen keyboard comes up by itself. `None` if there is none.
    pub show_keys: Option<ShowKeys>,
    /// In pages.
    pub position: f64,
}

impl Strip {
    pub fn on_page(&self, page: usize) -> impl Iterator<Item = &Window> {
        self.windows.iter().filter(move |w| w.page == page)
    }

    /// All windows, with whether someone is at them: they are on the page that shows.
    pub fn in_use(&self) -> impl Iterator<Item = (&Window, bool)> {
        self.windows.iter().map(|w| (w, w.page == self.focus))
    }

    fn count(&self, page: usize) -> f64 {
        self.on_page(page).count().max(1) as f64
    }
}

/// Space between the pieces, and between two windows on a page.
const GAP: f64 = 8.0;
const PAIR_GAP: f64 = 2.0;
/// Space between the shortcuts and the map, so that these are not taken for windows.
const APART: f64 = 24.0;
/// The most of the width that shortcuts can take from the map.
const MOST_PILLS: f64 = 0.7;
/// Space at the sides of the screen.
pub const SIDE: f64 = 14.0;
/// How much wider the piece of the active window is than others, in pieces.
const EXTRA: f64 = 0.9;
const EXTRA_OPEN: f64 = 0.6;
/// No piece gets narrower than this so that a name fits elsewhere.
const NARROWEST: f64 = 26.0;
/// How much of a page either of two windows can take on the bar.
const SHARES: (f64, f64) = (0.4, 0.6);

/// Height of the strip along the edge that windows leave to the bar.
pub const RESERVED: f64 = 44.0;
/// Height of the pictures' cards, and of the search field above them.
pub const CARD: f64 = 158.0;
pub const SEARCH: f64 = 48.0;
const SEARCH_GAP: f64 = 12.0;
const SEARCH_WIDTH: f64 = 420.0;
/// Inside a card: the space around the picture, and the height of the name below it.
pub const RIM: f64 = 6.0;
pub const FOOT: f64 = 34.0;
/// How much more windows have to leave free while the bar is larger.
pub const ROOM_GROWN: i32 = 32;
pub const ROOM_OPEN: i32 = 194;

/// The state of the bar, where everything can be on its way to something else.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Look {
    /// Size of the surface.
    pub width: f64,
    pub height: f64,
    pub desktop: bool,
    /// From 0 for a thin bar to 1 for one that fingers slide on.
    pub grown: f64,
    /// From 0 to 1 for one with previews.
    pub open: f64,
    /// How far from the middle it is.
    pub shift: f64,
    /// Width of the clock in the corner, or 0 without one.
    pub clock: f64,
    /// Whether there is a button for the on-screen keyboard, to the left of the clock.
    pub keys: bool,
    /// How many tray icons are pinned, which are to the left of that.
    pub tray: usize,
    /// Width of the shortcuts on the left, and how much of them there is to see.
    pub pills: f64,
    pub pills_shown: f64,
    /// How many pieces there are, from `units`. With few, the bar is short. 0 is for no limit.
    pub units: f64,
    /// The width of a piece that all names fit on, in desktop mode.
    pub need: f64,
}

/// The most that a piece takes of the width: at rest, for fingers that slide, with previews,
/// and in desktop mode.
const WIDEST: f64 = 76.0;
const WIDEST_GROWN: f64 = 116.0;
const WIDEST_OPEN: f64 = 230.0;
const WIDEST_DESKTOP: (f64, f64) = (130.0, 260.0);

/// The width of the button for the on-screen keyboard.
const KEYS: f64 = 44.0;
/// The width of a tray icon, which are all in one pill.
const TRAY: f64 = 40.0;
/// The most of the width that tray icons can take from the map.
const MOST_TRAY: f64 = 0.25;

/// How many pieces a bar has room for, where that of the active window counts for more.
pub fn units(strip: &Strip) -> f64 {
    let count: f64 = (0..=strip.pages).map(|page| strip.count(page)).sum();
    count + EXTRA
}

/// The width of a piece on which each of these names fits, also next to another on its page.
pub fn widest_need(strip: &Strip, needs: &[f64]) -> f64 {
    let has_pair = (0..strip.pages).any(|page| strip.count(page) > 1.0);
    let part = if has_pair { 2.0 * SHARES.0 } else { 1.0 };
    needs.iter().copied().fold(0.0, f64::max) / part
}

/// The piece for a window, or for the empty screen at the end.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub page: usize,
    /// Which of `Strip::windows` it is.
    pub window: Option<usize>,
    pub place: Rect,
    /// Whether there is one of the same page on that side.
    pub joined: (bool, bool),
    /// From 0 to 1 for the page that is showing.
    pub glow: f64,
    /// How much of its name shows.
    pub name: f64,
}

fn mix(a: f64, b: f64, part: f64) -> f64 {
    a + (b - a) * part
}

/// The width of a map with pieces that are this wide.
fn map_of(look: &Look, piece: f64) -> f64 {
    if look.units > 0.0 {
        look.units * (piece + GAP)
    } else {
        f64::INFINITY
    }
}

/// The width of a piece in desktop mode, if there is space for it.
fn desktop_piece(look: &Look) -> f64 {
    look.need.clamp(WIDEST_DESKTOP.0, WIDEST_DESKTOP.1)
}

/// The width between the sides of the screen, and how much of that the right corner takes.
fn widths(look: &Look) -> (f64, f64) {
    let most = (look.width - 2.0 * SIDE).max(1.0);
    let beside = corner(look).iter().map(|(_, width, gap)| width + gap).sum();
    (most, beside)
}

/// How wide the shortcuts can be. The map leaves them all that it does not need for small pieces,
/// and at least half of the space. The second one is for when they cannot get shorter.
pub fn room_for_pills(look: &Look) -> (f64, f64) {
    let (most, beside) = widths(look);
    let free = (most - beside).max(0.0);
    let least = if look.desktop {
        desktop_piece(look)
    } else {
        NARROWEST
    };
    let room = free - map_of(look, least).min(free / 2.0) - APART;
    let most = free * MOST_PILLS - APART;
    (room.max(0.0), most.max(room).max(0.0))
}

/// The width of these shortcuts together.
pub fn pills_width(pills: &[Pill]) -> f64 {
    let all: f64 = pills.iter().map(|pill| pill.width + GAP).sum();
    (all - GAP).max(0.0)
}

/// Where the whole map goes.
pub fn frame(look: &Look) -> Rect {
    let up_to = |piece: f64| map_of(look, piece);
    let (most, beside) = widths(look);
    let left = if look.pills > 0.0 {
        (look.pills + APART) * look.pills_shown
    } else {
        0.0
    };
    let free = (most - beside - left).max(1.0);
    let (rest, grown) = if look.desktop {
        let width = free.min(1100.0).min(up_to(desktop_piece(look)));
        let same = (width, 34.0, 5.0);
        (same, same)
    } else {
        (
            (
                (0.84 * look.width).min(460.0).min(free).min(up_to(WIDEST)),
                24.0,
                10.0,
            ),
            (most.min(640.0).min(up_to(WIDEST_GROWN)), 54.0, 10.0),
        )
    };
    let open = (most.min(900.0).min(up_to(WIDEST_OPEN)), CARD, 10.0);
    let part = |a: f64, b: f64, c: f64| mix(mix(a, b, look.grown), c, look.open);
    let w = part(rest.0, grown.0, open.0);
    let h = part(rest.1, grown.1, open.1);
    let below = part(rest.2, grown.2, open.2);
    let reach = ((most - w) / 2.0).max(0.0);
    let x = (look.width - w) / 2.0 + look.shift.clamp(-reach, reach);
    // Where it is supposed to be, unless what is in the corners needs that place.
    let there = x.min(look.width - SIDE - beside - w).max(SIDE + left);
    Rect {
        x: mix(x, there, corner_shown(look)),
        y: look.height - below - h,
        w,
        h,
    }
}

/// What is in the corners beside the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    /// The time and the battery.
    Clock,
    /// The button for the on-screen keyboard.
    Keys,
    /// One of the tray icons that are pinned.
    Tray(usize),
    /// One of the shortcuts, which are on the left.
    Pill(usize),
}

/// What the right corner has, from the right, how wide that is, and the gap to its left.
fn corner(look: &Look) -> Vec<(Corner, f64, f64)> {
    let keys = if look.keys { KEYS } else { 0.0 };
    let mut all = vec![(Corner::Clock, look.clock, GAP), (Corner::Keys, keys, GAP)];
    all.retain(|(_, width, _)| *width > 0.0);
    // The first ones count if there is no room for all.
    let most = (look.width * MOST_TRAY / TRAY) as usize;
    let tray = (0..look.tray.min(most)).rev();
    all.extend(tray.map(|index| {
        let gap = if index == 0 { GAP } else { 0.0 };
        (Corner::Tray(index), TRAY, gap)
    }));
    all
}

/// How much of the corners there is to see. They make way for previews, and for a bar that grows.
pub fn corner_shown(look: &Look) -> f64 {
    let grown = if look.desktop { 0.0 } else { look.grown };
    ((1.0 - look.open) * (1.0 - grown)).clamp(0.0, 1.0)
}

/// Where the things in the corners are, which are as high as the bar.
pub fn corners(look: &Look, pills: &[Pill]) -> Vec<(Corner, Rect)> {
    if corner_shown(look) <= 0.0 {
        return Vec::new();
    }
    let (h, below) = if look.desktop {
        (34.0, 5.0)
    } else {
        (24.0, 10.0)
    };
    let y = look.height - below - h;
    let mut right = look.width - SIDE;
    let place = |(what, w, gap)| {
        let x = right - w;
        right = x - gap;
        (what, Rect { x, y, w, h })
    };
    let mut all: Vec<_> = corner(look).into_iter().map(place).collect();
    if look.pills_shown > 0.0 {
        let mut x = SIDE;
        all.extend(pills.iter().enumerate().map(|(index, pill)| {
            let place = Rect {
                x,
                y,
                w: pill.width,
                h,
            };
            x = place.right() + GAP;
            (Corner::Pill(index), place)
        }));
    }
    all
}

/// The pill that all tray icons among these are in.
pub fn tray(corners: &[(Corner, Rect)]) -> Option<Rect> {
    let is_tray = |(what, _): &&(Corner, Rect)| matches!(what, Corner::Tray(_));
    let mut icons = corners.iter().filter(is_tray).map(|(_, place)| *place);
    let last = icons.next()?;
    let first = icons.next_back().unwrap_or(last);
    let w = last.right() - first.x;
    Some(Rect { w, ..first })
}

/// Where the clock is.
pub fn clock(look: &Look) -> Option<Rect> {
    let mut all = corners(look, &[]).into_iter();
    all.find_map(|(what, place)| (what == Corner::Clock).then_some(place))
}

/// How far the bar can go to a finger at `x`.
pub fn shift_to(look: &Look, x: f64, open: bool) -> f64 {
    let there = Look {
        grown: 1.0,
        open: if open { 1.0 } else { 0.0 },
        shift: 0.0,
        ..*look
    };
    let reach = ((look.width - 2.0 * SIDE - frame(&there).w) / 2.0).max(0.0);
    (x - look.width / 2.0).clamp(-reach, reach)
}

/// The search field above the pieces while the previews are open.
pub fn search(look: &Look) -> Rect {
    let map = frame(look);
    let w = SEARCH_WIDTH.min(map.w);
    Rect {
        x: map.x + (map.w - w) / 2.0,
        y: map.y - SEARCH_GAP - SEARCH,
        w,
        h: SEARCH,
    }
}

/// The button for the menu of a window, on its card.
pub fn menu_button(card: Rect) -> Option<Rect> {
    /// Narrower ones have no space for it.
    const LEAST: f64 = 110.0;
    (card.w >= LEAST).then_some(Rect {
        x: card.right() - FOOT,
        y: card.y + card.h - FOOT,
        w: FOOT,
        h: FOOT,
    })
}

/// How the width is divided.
struct Shares {
    /// Pieces in all.
    units: f64,
    /// What each page gets on top while it is showing.
    extra: Vec<f64>,
    /// All names fit.
    every: bool,
    /// Whether the name of the active window on each page fits then.
    fits: Vec<bool>,
}

/// The part of its page that a window gets, in pieces.
fn half(strip: &Strip, window: usize) -> f64 {
    let this = &strip.windows[window];
    // They have the same width or the same height.
    let size = |window: &Window| f64::from(window.width) * f64::from(window.height);
    let all: f64 = strip.on_page(this.page).map(size).sum();
    if strip.count(this.page) < 2.0 || all <= 0.0 {
        return 1.0;
    }
    2.0 * (size(this) / all).clamp(SHARES.0, SHARES.1)
}

/// The window that counts on a page.
fn main_window(strip: &Strip, page: usize) -> Option<usize> {
    let mut on_page = (0..strip.windows.len()).filter(|i| strip.windows[*i].page == page);
    let first = on_page.clone().next();
    on_page
        .find(|i| strip.windows[*i].id == strip.active)
        .or(first)
}

/// `needs` are the widths that pieces need for a name, with that of the empty screen last.
fn divide(strip: &Strip, needs: &[f64], look: &Look, width: f64) -> Shares {
    let pages = strip.pages + 1;
    let room = width - pages as f64 * GAP;
    let units: f64 = (0..pages).map(|page| strip.count(page)).sum();
    let least = if look.open > 0.5 { EXTRA_OPEN } else { EXTRA };
    let need = |window: Option<usize>| {
        let last = needs.last().copied().unwrap_or_default();
        window.map_or(last, |w| needs.get(w).copied().unwrap_or_default())
    };
    let part = |window: Option<usize>| window.map_or(1.0, |window| half(strip, window));
    let windows = (0..strip.windows.len()).map(Some).chain([None]);
    let every = (look.desktop || look.open > 0.5)
        && windows
            .into_iter()
            .all(|w| part(w) * room / (units + least) >= need(w));
    let mut fits = Vec::new();
    let extra = (0..pages)
        .map(|page| {
            let main = main_window(strip, page);
            let (need, part) = (need(main), part(main));
            let wanted = (need * units - part * room) / (room - need);
            let ok = need < room && room / (units + wanted.max(least)) >= NARROWEST;
            fits.push(every || ok);
            if ok && !every {
                wanted.max(least)
            } else {
                least
            }
        })
        .collect();
    Shares {
        units,
        extra,
        every,
        fits,
    }
}

/// All pieces from left to right.
pub fn pieces(strip: &Strip, needs: &[f64], look: &Look) -> Vec<Piece> {
    let map = frame(look);
    let shares = divide(strip, needs, look, map.w);
    let glow = |page: usize| (1.0 - (page as f64 - strip.position).abs()).clamp(0.0, 1.0);
    let weight = |page: usize| strip.count(page) + shares.extra[page] * glow(page);
    let pages = strip.pages + 1;
    let total: f64 = (0..pages).map(weight).sum();
    let unit = (map.w - strip.pages as f64 * GAP).max(0.0) / total;
    let mut x = map.x;
    let mut all = Vec::new();
    for page in 0..pages {
        let (glow, wide) = (glow(page), weight(page) * unit);
        let main = main_window(strip, page);
        let name = |window: Option<usize>| match (shares.every, window == main) {
            (true, _) => 1.0,
            (false, true) if shares.fits[page] => ((glow - 0.5) * 2.0).max(0.0),
            _ => 0.0,
        };
        let windows: Vec<_> = (0..strip.windows.len())
            .filter(|i| strip.windows[*i].page == page)
            .map(Some)
            .collect();
        let windows = if windows.is_empty() {
            vec![None]
        } else {
            windows
        };
        let last = windows.len() - 1;
        let part = |window: Option<usize>| {
            let extra = if window == main {
                shares.extra[page] * glow
            } else {
                0.0
            };
            window.map_or(1.0, |window| half(strip, window)) + extra
        };
        let parts: f64 = windows.iter().map(|w| part(*w)).sum();
        let mut left = x;
        for (side, window) in windows.into_iter().enumerate() {
            let w = (wide - PAIR_GAP * last as f64) * part(window) / parts;
            all.push(Piece {
                page,
                window,
                place: Rect {
                    x: left,
                    w: w.max(1.0),
                    ..map
                },
                joined: (side > 0, side < last),
                glow,
                name: name(window),
            });
            left += w + PAIR_GAP;
        }
        x += wide + GAP;
    }
    all
}

/// Where on the strip a finger at `x` points to, in pages. The active piece is wider than
/// others, which this takes into account, so that the piece under the finger is the active one.
pub fn pointed_at(strip: &Strip, needs: &[f64], look: &Look, x: f64) -> f64 {
    let map = frame(look);
    let shares = divide(strip, needs, look, map.w);
    let at = (x - map.x) / map.w.max(1.0);
    let mut before = 0.0;
    let mut last = None;
    for page in 0..=strip.pages {
        let (count, extra) = (strip.count(page), shares.extra[page]);
        let middle = (before + (count + extra) / 2.0) / (shares.units + extra);
        if at <= middle {
            return match last {
                None => 0.0,
                Some(last) => page as f64 - 1.0 + (at - last) / (middle - last),
            };
        }
        last = Some(middle);
        before += count;
    }
    strip.pages as f64
}

/// The piece at a place. The space between them belongs to the nearest one.
pub fn piece_at(pieces: &[Piece], (x, y): (f64, f64)) -> Option<usize> {
    pieces.iter().position(|piece| {
        let Rect { y: top, h, .. } = piece.place;
        (piece.place.x - GAP / 2.0..piece.place.right() + GAP / 2.0).contains(&x)
            && (top - 4.0..top + h + 16.0).contains(&y)
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::pills::Face;

    /// Windows on these pages.
    pub fn strip(pages: &[usize]) -> Strip {
        let windows = pages.iter().enumerate().map(|(index, page)| Window {
            id: index as u32 + 1,
            page: *page,
            width: 600,
            height: 868,
            ..Window::default()
        });
        Strip {
            windows: windows.collect(),
            pages: pages.last().map_or(0, |page| page + 1),
            active: 1,
            page_width: 1368.0,
            height: 868.0,
            ..Strip::default()
        }
    }

    pub fn look() -> Look {
        Look {
            width: 1368.0,
            height: RESERVED,
            ..Look::default()
        }
    }

    #[test]
    fn pieces_fill_the_bar_without_overlap() {
        for (desktop, open) in [(false, 0.0), (true, 0.0), (false, 1.0), (false, 0.4)] {
            let look = Look {
                desktop,
                open,
                ..look()
            };
            for position in [0.0, 0.5, 2.0, 3.7] {
                let mut strip = strip(&[0, 1, 1, 2, 3]);
                strip.position = position;
                let pieces = pieces(&strip, &[120.0; 6], &look);
                assert_eq!(pieces.len(), 6);
                let map = frame(&look);
                assert!((pieces[0].place.x - map.x).abs() < 0.01);
                assert!((pieces[5].place.right() - map.right()).abs() < 0.01);
                for pair in pieces.windows(2) {
                    let space = pair[1].place.x - pair[0].place.right();
                    let same = pair[0].page == pair[1].page;
                    assert!((space - if same { PAIR_GAP } else { GAP }).abs() < 0.01);
                    assert_eq!(pair[0].joined.1, same);
                }
                assert_eq!(pieces[1].glow, pieces[2].glow);
            }
        }
    }

    #[test]
    fn the_corner_gets_a_place_of_its_own() {
        for (desktop, width) in [true, false]
            .into_iter()
            .flat_map(|desktop| [500.0, 800.0, 1368.0, 2560.0].map(|width| (desktop, width)))
        {
            // Also while the bar is still where a finger was.
            for (shift, clock, keys) in [
                (0.0, 130.0, false),
                (400.0, 130.0, false),
                (400.0, 0.0, true),
                (400.0, 130.0, true),
            ] {
                let look = Look {
                    width,
                    desktop,
                    shift,
                    clock,
                    keys,
                    ..look()
                };
                let map = frame(&look);
                let corners = corners(&look, &[]);
                assert_eq!(corners.len(), usize::from(clock > 0.0) + usize::from(keys));
                assert_eq!(corners[0].1.right(), width - SIDE);
                let mut end = width;
                for (_, place) in corners {
                    assert!(place.right() < end);
                    assert_eq!((place.y, place.h), (map.y, map.h));
                    end = place.x;
                }
                assert!(map.x >= SIDE && map.right() < end);
            }
        }
        // Tray icons go to the left of these in one pill, in order, as far as there is room.
        assert_eq!(tray(&corners(&look(), &[])), None);
        for (width, count) in [(1368.0, 1), (1368.0, 8), (912.0, 5), (500.0, 3)] {
            let look = Look {
                width,
                tray: if count == 1 { 1 } else { 9 },
                keys: true,
                ..look()
            };
            let corners = corners(&look, &[]);
            let icons: Vec<_> = corners[1..].iter().rev().map(|(what, _)| *what).collect();
            assert_eq!(icons, (0..count).map(Corner::Tray).collect::<Vec<_>>());
            let pill = tray(&corners).unwrap();
            assert_eq!(pill.w, count as f64 * TRAY);
            assert_eq!(pill.right() + GAP, corners[0].1.x);
            assert!(frame(&look).right() + GAP <= pill.x);
        }
        // Shortcuts are on the other side, and the map gives way to them.
        for (desktop, width, units) in [
            (false, 1368.0, 2.9),
            (false, 912.0, 5.9),
            (false, 912.0, 20.9),
            (true, 1368.0, 9.9),
            (true, 1368.0, 1.9),
        ] {
            let mut look = Look {
                width,
                desktop,
                keys: true,
                units,
                need: 150.0,
                ..look()
            };
            let free = frame(&look);
            let pill = |width| Pill {
                shortcut: String::new(),
                face: Face::Text(String::new()),
                width,
                works: true,
            };
            let (room, _) = room_for_pills(&look);
            assert!(room > 0.3 * width);
            let pills = [pill(room / 2.0), pill(room / 2.0 - GAP)];
            look.pills = pills_width(&pills);
            look.pills_shown = 1.0;
            let map = frame(&look);
            let mut end = 0.0;
            let corners = corners(&look, &pills);
            for (_, place) in &corners[1..] {
                assert!(place.x > end);
                end = place.right();
            }
            assert_eq!(corners.len(), 3);
            assert!(map.x >= end + GAP && map.right() < corners[0].1.x);
            assert!(map.w >= (units * NARROWEST).min(0.4 * width), "{map:?}");
            // On the way to Home, all of that is undone.
            look.pills_shown = 0.0;
            assert_eq!(frame(&look), free);
        }
        // Fingers need the whole width for a slide.
        let look = Look {
            clock: 130.0,
            keys: true,
            grown: 1.0,
            ..look()
        };
        assert_eq!(corners(&look, &[]), []);
        let without = Look {
            clock: 0.0,
            keys: false,
            ..look
        };
        assert_eq!(frame(&look), frame(&without));
    }

    #[test]
    fn only_the_active_window_has_a_name_when_it_is_crowded() {
        let look = Look {
            desktop: true,
            ..look()
        };
        let few = pieces(&strip(&[0, 1, 2]), &[120.0; 4], &look);
        assert!(few.iter().all(|piece| piece.name == 1.0));
        let pages: Vec<_> = (0..14).collect();
        let many = pieces(&strip(&pages), &[120.0; 15], &look);
        let named: Vec<_> = many.iter().map(|piece| piece.name).collect();
        assert_eq!(named[0], 1.0);
        assert!(named[1..].iter().all(|name| *name == 0.0));
        assert!(many[0].place.w >= 119.0, "{:?}", many[0].place);
        // Without room for even that, there are only icons.
        let pages: Vec<_> = (0..60).collect();
        let packed = pieces(&strip(&pages), &[120.0; 61], &look);
        assert!(packed.iter().all(|piece| piece.name == 0.0));
    }

    #[test]
    fn the_piece_under_the_finger_becomes_the_active_one() {
        let look = Look {
            grown: 1.0,
            ..look()
        };
        let needs = [120.0; 6];
        let mut strip = strip(&[0, 1, 1, 2, 3]);
        let map = frame(&look);
        for step in 0..=20 {
            let x = map.x + map.w * f64::from(step) / 20.0;
            strip.position = pointed_at(&strip, &needs, &look, x);
            let pieces = pieces(&strip, &needs, &look);
            let hit = piece_at(&pieces, (x.min(map.right() - 1.0), map.y + 1.0)).unwrap();
            assert!(pieces[hit].glow >= 0.45, "{step} {:?}", pieces[hit]);
        }
        assert_eq!(pointed_at(&strip, &needs, &look, 0.0), 0.0);
        assert_eq!(pointed_at(&strip, &needs, &look, 1368.0), 4.0);
    }

    #[test]
    fn the_bar_goes_to_the_finger_and_stays_on_the_screen() {
        let look = look();
        assert_eq!(shift_to(&look, 684.0, false), 0.0);
        for x in [0.0, 1368.0] {
            let there = Look {
                grown: 1.0,
                shift: shift_to(&look, x, false),
                ..look
            };
            let map = frame(&there);
            assert!(map.x >= SIDE - 0.01 && map.right() <= 1368.0 - SIDE + 0.01);
            assert!((map.x - x).abs() < 20.0 || (map.right() - x).abs() < 20.0);
        }
    }

    #[test]
    fn a_few_windows_get_a_short_bar_that_still_has_their_names() {
        let width = |count: usize, desktop: bool| {
            let strip = strip(&(0..count).collect::<Vec<_>>());
            let mut needs = vec![110.0; count];
            needs.push(170.0);
            let look = Look {
                desktop,
                units: units(&strip),
                need: widest_need(&strip, &needs),
                ..look()
            };
            let pieces = pieces(&strip, &needs, &look);
            assert!(!desktop || count > 4 || pieces.iter().all(|piece| piece.name == 1.0));
            frame(&look).w
        };
        for desktop in [false, true] {
            assert!(width(1, desktop) < width(2, desktop));
            assert!(width(1, desktop) < 0.6 * width(20, desktop));
        }
        assert_eq!((width(20, false), width(20, true)), (460.0, 1100.0));
    }

    #[test]
    fn nothing_is_left_without_windows() {
        let pieces = pieces(&strip(&[]), &[80.0], &look());
        assert_eq!(pieces.len(), 1);
        assert_eq!((pieces[0].window, pieces[0].name), (None, 1.0));
    }
}
