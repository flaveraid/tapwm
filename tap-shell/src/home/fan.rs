//! The fan: put a finger down, slide to a category, on to an app, and let go.
//!
//! The categories are around the place where the finger landed, and always in the same order,
//! so that hands learn the way to an app.

use std::f64::consts::PI;

use super::Category;

/// Room for one of them, and least distance to the edges of the screen.
const ROOM: f64 = 70.0;
const EDGE: f64 = 40.0;
/// How far away the categories are, and apps from their category.
const NEAR: f64 = 170.0;
const FAR: f64 = 330.0;
const APPS_NEAR: f64 = 140.0;
const APPS_FAR: f64 = 260.0;
/// Between two rows of apps.
const ROW: f64 = 84.0;
/// Apps are on no more than this part of a circle.
const WIDEST: f64 = 2.4;
/// Parts of the way to a category: where it stands out, where its apps come, and where these
/// go again on the way back.
const HOT: f64 = 0.3;
const OPEN: f64 = 0.8;
const BACK: f64 = 0.32;
/// The same for an app.
const PICK: f64 = 0.42;
const LONGEST_TRAIL: usize = 90;

type Pos = (f64, f64);

/// Something around the finger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray<T> {
    pub what: T,
    pub at: Pos,
    /// Seen from where it belongs to.
    pub angle: f64,
}

#[derive(Debug, Clone)]
pub struct Fan {
    pub start: Pos,
    /// Where the finger was.
    pub trail: Vec<Pos>,
    room: Pos,
    kinds: Vec<(Category, Vec<usize>)>,
    pub categories: Vec<Ray<Category>>,
    /// How large a category can be.
    pub size: f64,
    reach: f64,
    /// The category that the finger points at.
    pub hot: Option<usize>,
    /// The one whose apps show.
    pub chosen: Option<usize>,
    /// By their places in the list of apps.
    pub apps: Vec<Ray<usize>>,
    /// The width of each.
    pub app_room: f64,
    apps_reach: f64,
    /// What starts when the finger lets go.
    pub pick: Option<usize>,
}

fn distance(a: Pos, b: Pos) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The way from one place to another, where 0 is to the right and half of `PI` is up.
fn angle(from: Pos, to: Pos) -> f64 {
    let angle = (from.1 - to.1).atan2(to.0 - from.0);
    // What is further down on the left stays on the left.
    if angle < -PI / 2.0 {
        angle + 2.0 * PI
    } else {
        angle
    }
}

/// The part of a circle that is between the sides of the screen, around `middle` if that is
/// given, and no more than `widest` of it.
fn part(x: f64, reach: f64, width: f64, middle: Option<f64>, widest: f64) -> (f64, f64) {
    let side = |x: f64| x.clamp(-1.0, 1.0).acos();
    let low = side((width - EDGE - x) / reach).max(0.04);
    let high = side((EDGE - x) / reach).min(PI - 0.04);
    let Some(middle) = middle else {
        return (low, high);
    };
    let half = (high - low).min(widest) / 2.0;
    // Not `clamp`, because these can be the wrong way around by a rounding error.
    let middle = middle.max(low + half).min(high - half);
    (middle - half, middle + half)
}

/// So many places on a part of a circle, from the left to the right.
fn spread(from: Pos, reach: f64, (low, high): (f64, f64), count: usize) -> Vec<(f64, Pos)> {
    let place = |index: usize| {
        let angle = match count {
            1 => (low + high) / 2.0,
            _ => high - (high - low) * index as f64 / (count - 1) as f64,
        };
        let at = (from.0 + angle.cos() * reach, from.1 - angle.sin() * reach);
        (angle, at)
    };
    (0..count).map(place).collect()
}

/// Around a place, as near as they fit. Returns the distance and the room for each as well.
fn around(
    from: Pos,
    count: usize,
    (near, far): (f64, f64),
    (width, middle, widest): (f64, Option<f64>, f64),
) -> (Vec<(f64, Pos)>, f64, f64) {
    let gap = |reach: f64| {
        let (low, high) = part(from.0, reach, width, middle, widest);
        match count {
            0 | 1 => ROOM,
            _ => 2.0 * reach * ((high - low) / (count - 1) as f64 / 2.0).sin(),
        }
    };
    let near = near.min(far);
    let steps = ((far - near) / 6.0) as usize;
    let mut best = (near, gap(near));
    for step in 1..=steps {
        if best.1 >= ROOM {
            break;
        }
        let reach = near + 6.0 * step as f64;
        if gap(reach) > best.1 + 0.5 {
            best = (reach, gap(reach));
        }
    }
    let on = part(from.0, best.0, width, middle, widest);
    (spread(from, best.0, on, count), best.0, best.1)
}

impl Fan {
    /// `kinds` has the apps of each category, and `room` is the size of the surface.
    pub fn new(start: Pos, room: Pos, kinds: Vec<(Category, Vec<usize>)>) -> Self {
        let far = FAR.min((start.1 - 60.0) * 0.56).max(60.0);
        let (places, reach, gap) = around(start, kinds.len(), (NEAR, far), (room.0, None, PI));
        let categories = kinds.iter().zip(places);
        let categories = categories.map(|((what, _), (angle, at))| Ray {
            what: *what,
            at,
            angle,
        });
        Self {
            start,
            trail: vec![start],
            room,
            categories: categories.collect(),
            kinds,
            size: (gap * 0.86).clamp(34.0, 64.0),
            reach,
            hot: None,
            chosen: None,
            apps: Vec::new(),
            app_room: ROOM,
            apps_reach: 0.0,
            pick: None,
        }
    }

    /// Whether no app is behind another one.
    pub fn is_one_row(&self) -> bool {
        let from = self.chosen.map(|chosen| self.categories[chosen].at);
        let far = |ray: &Ray<usize>| from.map_or(0.0, |from| distance(from, ray.at));
        self.apps.iter().all(|ray| far(ray) < self.apps_reach + 1.0)
    }

    pub fn motion(&mut self, pos: Pos) {
        self.trail.push(pos);
        if self.trail.len() > LONGEST_TRAIL {
            self.trail.remove(0);
        }
        let away = distance(self.start, pos);
        if self.chosen.is_some() && away < self.reach * BACK {
            self.chosen = None;
            self.apps.clear();
            self.pick = None;
        }
        if self.chosen.is_none() {
            let way = angle(self.start, pos);
            let off = |ray: &Ray<Category>| (ray.angle - way).abs();
            let rays = self.categories.iter().enumerate();
            let nearest = rays.min_by(|(_, a), (_, b)| off(a).total_cmp(&off(b)));
            self.hot = nearest
                .map(|(index, _)| index)
                .filter(|_| away > self.reach * HOT);
            if away > self.reach * OPEN {
                self.chosen = self.hot;
                self.show_apps();
            }
        }
        if let Some(category) = self.chosen {
            let is_out = distance(self.categories[category].at, pos) > self.apps_reach * PICK;
            let off = |ray: &&Ray<usize>| distance(ray.at, pos);
            let nearest = self.apps.iter().min_by(|a, b| off(a).total_cmp(&off(b)));
            self.pick = nearest.filter(|_| is_out).map(|ray| ray.what);
        }
    }

    /// Put the apps of the chosen category around it.
    fn show_apps(&mut self) {
        let Some(index) = self.chosen else { return };
        let (from, middle) = (self.categories[index].at, self.categories[index].angle);
        let apps = &self.kinds[index].1;
        let width = self.room.0;
        let far = APPS_FAR.min(from.1 - 50.0).max(60.0);
        let widest = WIDEST.min(0.63 * apps.len().saturating_sub(1) as f64);
        let sides = (width, Some(middle), widest);
        let (mut places, reach, gap) = around(from, apps.len(), (APPS_NEAR, far), sides);
        (self.apps_reach, self.app_room) = (reach, gap);
        if gap < ROOM - 6.0 {
            // There are too many for one row.
            places.clear();
            (self.apps_reach, self.app_room) = (APPS_NEAR.min(far), ROOM);
            let mut reach = self.apps_reach;
            while places.len() < apps.len() && reach < width.max(self.room.1) {
                let on = part(from.0, reach, width, Some(middle), WIDEST);
                let fit = ((on.1 - on.0) * reach / (ROOM + 6.0)) as usize + 1;
                let mut row = spread(from, reach, on, fit);
                row.retain(|(_, at)| at.1 > EDGE && at.1 < self.start.1 - 40.0);
                row.truncate(apps.len() - places.len());
                places.extend(row);
                reach += ROW;
            }
        }
        let apps = apps.iter().zip(places);
        let ray = |(what, (angle, at)): (&usize, _)| Ray {
            what: *what,
            at,
            angle,
        };
        self.apps = apps.map(ray).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM_ON_SCREEN: Pos = (1368.0, 850.0);

    fn fan(x: f64, counts: &[usize]) -> Fan {
        let kinds = counts.iter().zip(Category::ALL);
        let kinds = kinds.map(|(count, category)| (category, (0..*count).collect()));
        Fan::new((x, 810.0), ROOM_ON_SCREEN, kinds.collect())
    }

    /// Slide straight there.
    fn slide(fan: &mut Fan, to: Pos) {
        let from = *fan.trail.last().unwrap();
        for step in 1..=20 {
            let part = f64::from(step) / 20.0;
            fan.motion((
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            ));
        }
    }

    #[test]
    fn every_app_can_be_reached_from_everywhere() {
        for x in [20.0, 150.0, 684.0, 1200.0, 1348.0] {
            let counts = [5, 1, 9, 30, 2, 7];
            for (kind, count) in counts.iter().enumerate() {
                for app in 0..*count {
                    let mut fan = fan(x, &counts);
                    let at = fan.categories[kind].at;
                    slide(&mut fan, at);
                    assert_eq!((fan.chosen, fan.pick), (Some(kind), None));
                    assert_eq!(fan.apps.len(), *count, "from {x}");
                    let at = fan.apps[app].at;
                    assert!(at.0 > 30.0 && at.0 < 1338.0 && at.1 > 30.0, "{at:?}");
                    slide(&mut fan, at);
                    assert_eq!(fan.pick, Some(app), "{kind} from {x}");
                }
            }
        }
    }

    #[test]
    fn nothing_overlaps() {
        for x in [30.0, 684.0, 1338.0] {
            let mut fan = fan(x, &[30; 9]);
            let apart = |places: &[Pos]| {
                let pairs = places.iter().enumerate();
                let pairs = pairs.flat_map(|(index, a)| places[..index].iter().map(|b| (*a, *b)));
                pairs
                    .map(|(a, b)| distance(a, b))
                    .fold(f64::INFINITY, f64::min)
            };
            let categories: Vec<Pos> = fan.categories.iter().map(|ray| ray.at).collect();
            assert!(apart(&categories) >= fan.size, "from {x}");
            slide(&mut fan, categories[4]);
            let apps: Vec<Pos> = fan.apps.iter().map(|ray| ray.at).collect();
            assert!(apart(&apps) > 60.0, "{} from {x}", apart(&apps));
        }
    }

    #[test]
    fn the_way_back_leads_to_other_categories() {
        let mut fan = fan(684.0, &[3, 3, 3]);
        // The left one comes first.
        assert!(fan.categories[0].at.0 < fan.categories[2].at.0);
        slide(&mut fan, (684.0, 780.0));
        assert_eq!((fan.hot, fan.chosen), (None, None));
        let first = fan.categories[0].at;
        slide(&mut fan, first);
        assert_eq!(fan.chosen, Some(0));
        slide(&mut fan, (684.0, 800.0));
        assert_eq!((fan.chosen, fan.pick, fan.apps.len()), (None, None, 0));
        let last = fan.categories[2].at;
        slide(&mut fan, last);
        assert_eq!(fan.chosen, Some(2));
        assert!(fan.trail.len() <= LONGEST_TRAIL);
        // Without any apps, there is nothing around.
        let mut empty = self::fan(684.0, &[]);
        slide(&mut empty, first);
        assert_eq!(empty.pick, None);
    }
}
