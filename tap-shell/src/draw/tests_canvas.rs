use std::{rc::Rc, time::Duration};

use tapdraw::{App, Library};

use super::*;
use crate::{
    config::Config,
    draw::Labels,
    home::{Home, Pin},
};

type Pos = (f64, f64);

fn dot(canvas: &mut Canvas, y: f32, color: Ink) {
    let mut path = PathBuilder::new();
    path.push_circle(20.0, y, 5.0);
    canvas.fill(path.finish(), color);
}

#[test]
fn only_what_differs_is_painted() {
    let red = Ink::from_rgba8(255, 0, 0, 255);
    let mut canvas = Canvas::new(40.0, 400.0, 1);
    let mut paint = |ys: &[f32]| {
        canvas.describe(|canvas| ys.iter().for_each(|y| dot(canvas, *y, red)));
        canvas.paint()
    };
    let rows = |start, end| Rows { start, end };
    assert_eq!(paint(&[50.0, 200.0]), [rows(0, 400)]);
    assert_eq!(paint(&[50.0, 200.0]), []);
    // It moves, something comes before it, and both are gone.
    assert_eq!(paint(&[50.0, 300.0]), [rows(194, 206), rows(294, 306)]);
    assert_eq!(paint(&[100.0, 50.0, 300.0]), [rows(94, 106)]);
    assert_eq!(paint(&[300.0]), [rows(44, 56), rows(94, 106)]);
    // In another order, something else can be on top.
    assert_eq!(paint(&[300.0, 100.0]), [rows(94, 106)]);
    assert_ne!(paint(&[100.0, 300.0]), []);
}

#[test]
fn a_picture_stays_known_without_its_memory() {
    let mut canvas = Canvas::new(40.0, 40.0, 1);
    let draw = |canvas: &mut Canvas| dot(canvas, 20.0, Ink::WHITE);
    assert!(canvas.describe(draw));
    canvas.paint();
    canvas.rest();
    assert!(!canvas.describe(draw) && !canvas.has_pixels());
    assert!(canvas.describe(|canvas| dot(canvas, 21.0, Ink::WHITE)));
    // The rest of it is gone, so it has to be whole.
    assert_eq!(canvas.paint(), [Rows { start: 0, end: 40 }]);
}

/// Follow a finger, where each picture is made from the last one, and compare these with
/// pictures that are painted from nothing. Returns the part of the rows that was painted.
fn follow(from: Pos, hold: bool, ways: &[Pos]) -> f64 {
    let names = ["Browser", "Chess", "Draw", "Go", "Mail", "Paint", "Write"];
    let apps = names
        .iter()
        .zip(["Network;", "Game;", "Graphics;"].iter().cycle());
    let apps = apps.map(|(name, categories)| App {
        id: name.to_string(),
        name: name.to_string(),
        categories: categories.to_string(),
        ..App::default()
    });
    let app = |name: &str| Pin::App(name.into());
    let pair = Pin::Pair(["Go".into(), "Mail".into()]);
    let pins = vec![app("Browser"), app("Draw"), pair, app("Paint")];
    let mut home = Home::new(
        Rc::new(apps.collect()),
        Rc::new(pins),
        Rc::new(crate::home::Layout::default()),
    );
    home.set_room((1368.0, 856.0));
    home.set_recents(vec![(1, "now".into()), (2, "1 min".into())]);

    let mut labels = Labels::new(&Config::default(), &Library::of(Vec::new()));
    let mut canvas = Canvas::new(1368.0, 856.0, 1);
    let mut whole = Canvas::new(1368.0, 856.0, 1);
    let since = Duration::from_secs(1);
    home.down(0, from, 0.0, since);
    assert_eq!(home.wait(since * 2), hold);
    let mut is_first = true;
    let (mut at, mut painted, mut pictures) = (from, 0, 0);
    for to in ways {
        for step in 1..=6 {
            let part = f64::from(step) / 6.0;
            let pos = (at.0 + (to.0 - at.0) * part, at.1 + (to.1 - at.1) * part);
            home.motion(0, pos, 0.0);
            let places = home.places();
            // Until all names are there.
            let mut is_whole = false;
            while !is_whole {
                whole.paint_anew(|canvas| is_whole = canvas.home(&mut labels, &home, &places));
            }
            canvas.describe(|canvas| {
                canvas.home(&mut labels, &home, &places);
            });
            let rows = canvas.paint();
            if !is_first {
                painted += rows.iter().map(|rows| rows.end - rows.start).sum::<u32>();
                pictures += 1;
            }
            is_first = false;
            // Curves get slightly other edges where a part of the picture cuts them.
            let pairs = canvas.pixels().iter().zip(whole.pixels());
            let off = pairs.map(|(a, b)| a.abs_diff(*b)).filter(|off| *off > 2);
            let off: Vec<u8> = off.collect();
            let most = off.iter().max().copied().unwrap_or(0);
            let what = format!("{} by {most} at {pos:?}, painted {rows:?}", off.len());
            assert!(most < 120 && off.len() < 3000, "{what}");
        }
        at = *to;
    }
    f64::from(painted) / f64::from(pictures) / 856.0
}

#[test]
fn a_fan_that_is_painted_in_parts_is_whole() {
    let start = (684.0, 820.0);
    let ways = [(560.0, 700.0), (640.0, 560.0), start, (820.0, 640.0)];
    let part = follow(start, false, &ways);
    assert!(part < 0.35, "{part}");
    // Until the first places are forgotten.
    let ways = [(700.0, 780.0), (670.0, 790.0)].repeat(9);
    let part = follow(start, false, &ways);
    assert!(part < 0.15, "{part}");
}

#[test]
fn a_carried_app_that_is_painted_in_parts_is_whole() {
    let ways = [(300.0, 280.0), (900.0, 280.0), (700.0, 640.0)];
    let part = follow((230.0, 230.0), true, &ways);
    assert!(part < 0.45, "{part}");
}
