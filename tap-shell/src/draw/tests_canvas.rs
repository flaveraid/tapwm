use std::rc::Rc;

use tapdraw::{tiny_skia::Color as Ink, App, Library};

use super::*;
use crate::{
    config::Config,
    draw::Labels,
    finder::Finder,
    home::{Home, Thing},
};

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

#[test]
fn another_height_paints_as_a_new_canvas() {
    let draw = |canvas: &mut Canvas| dot(canvas, 30.0, Ink::WHITE);
    let mut canvas = Canvas::new(40.0, 40.0, 2);
    for height in [200.0, 60.0, 100.0] {
        canvas.describe(draw);
        canvas.paint();
        canvas.set_height(height);
        canvas.trim();
        assert!(canvas.describe(draw));
        let mut new = Canvas::new(40.0, height, 2);
        new.describe(draw);
        assert_eq!(canvas.paint(), new.paint());
        assert!(canvas.size() == new.size() && canvas.pixels() == new.pixels());
    }
}

#[test]
fn home_and_finder_draw_and_clip_directly() {
    let apps: Rc<Vec<App>> = Rc::new(
        (0..24)
            .map(|i| App {
                id: format!("app{i}"),
                name: format!("App {i}"),
                ..App::default()
            })
            .collect(),
    );
    let mut home = Home::new(apps.clone(), Rc::new(vec!["app0".into()]));
    home.set_room((800.0, 420.0));
    home.scroll.scroll_to(40.0, 40.0);
    let first_tile = home
        .places()
        .items
        .iter()
        .find_map(|(item, rect)| match item {
            crate::home::Item::Thing(Thing::App(0)) => Some(*rect),
            _ => None,
        });
    if let Some(rect) = first_tile {
        home.second_button((rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    }
    let mut labels = Labels::new(&Config::default(), &Library::of(Vec::new()));
    let mut canvas = Canvas::new(800.0, 420.0, 1);
    let places = home.places();
    let mut done = false;
    canvas.paint_anew(|canvas| done = canvas.home(&mut labels, &home, &places));
    assert!(done);
    // Pixels above the scrollable area outside the search bar must stay transparent.
    assert_eq!(canvas.pixels()[0..4], [0, 0, 0, 0]);

    let mut finder = Finder::new(apps, Vec::new(), true);
    finder.set_room((800.0, 420.0));
    let fplaces = finder.places();
    let mut fcanvas = Canvas::new(finder.width(), finder.height(), 1);
    fcanvas.paint_anew(|canvas| done = canvas.finder(&mut labels, &finder, &fplaces));
    assert!(done);
}
