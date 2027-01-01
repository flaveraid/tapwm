//! Icons and names, which are painted once and then kept.

use std::{
    collections::{HashMap, HashSet},
    ops::{Deref, DerefMut},
    rc::Rc,
    time::{Duration, Instant},
};

use tapdraw::{
    tidy,
    tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform},
    App, Font, Library, WindowIcon,
};
use tapui::labels::{swap, Label, LabelKey, Labels as Base, ENDS, TEXT, WEIGHT};

use super::{
    mix,
    sheet::{SHEET, SHEET_ENDS},
    BETWEEN, ICON_FOOT, NORMAL,
};
use crate::{
    config::{Color, Colors, Config, Icons},
    map::{Strip, Window},
    notices::Icon,
    sheet,
};

/// A title that is cut has to leave this much to read.
const LEAST_TITLE: f64 = 90.0;

pub(super) const HOME: &str = "Home";
pub(super) const SEARCH: &str = "Search apps";

/// An app, what it sent, size in pixels, and whether it is for the active window.
type PictureKey = (String, Option<WindowIcon>, u32, bool);

/// Icons and names, besides the text that `tapui` keeps. Shared by all screens.
pub struct Labels {
    base: Base,
    pub(super) icons: Icons,
    icon_theme: String,
    app_names: HashMap<String, String>,
    names: HashMap<LabelKey, Option<Label>>,
    /// Icons of notifications, by size.
    others: HashMap<(Icon, u32), Option<Rc<Pixmap>>>,
    /// Longest names that fit, by name and room.
    cut: HashMap<(String, i32), Option<String>>,
    /// The icons in the list of apps, by app and size. These stay, so that the list is whole at
    /// once when it shows again.
    listed: HashMap<(String, u32), Option<Rc<Pixmap>>>,
    /// The same in other sizes, by app, own size and new size. These do not stay for long.
    scaled: HashMap<(String, u32, u32), Option<Rc<Pixmap>>>,
    /// The icons on the bar.
    pictures: HashMap<PictureKey, Option<Rc<Pixmap>>>,
}

impl Deref for Labels {
    type Target = Base;

    fn deref(&self) -> &Base {
        &self.base
    }
}

impl DerefMut for Labels {
    fn deref_mut(&mut self) -> &mut Base {
        &mut self.base
    }
}

/// Whether an icon is a plain shape, by the name that such icons have in all themes. Programs are
/// expected to paint these in the color of their own text.
fn is_symbol(name: &str) -> bool {
    let name = name.strip_suffix(".svg").unwrap_or(name);
    name.ends_with("-symbolic")
}

/// Paint an icon with two colors, `dark` where it is darkest and `light` where it is lightest.
fn tint(icon: &mut Pixmap, dark: Color, light: Color) {
    let lightness = |pixel: &[u8]| {
        let [r, g, b, a] = [0, 1, 2, 3].map(|i| f64::from(pixel[i]));
        (0.3 * r + 0.59 * g + 0.11 * b) / a.max(1.0)
    };
    let (mut low, mut high) = (1.0_f64, 0.0_f64);
    for pixel in icon.data().chunks_exact(4).filter(|p| p[3] > 200) {
        low = low.min(lightness(pixel));
        high = high.max(lightness(pixel));
    }
    let range = high - low;
    for pixel in icon.data_mut().chunks_exact_mut(4) {
        let part = if range > 0.1 {
            (lightness(pixel) - low) / range
        } else {
            // It has one color only, as symbols do.
            1.0
        };
        let alpha = f64::from(pixel[3]) / 255.0;
        for (old, new) in pixel.iter_mut().zip(mix(dark, light, part)) {
            *old = (f64::from(new) * alpha).round() as u8;
        }
    }
}

impl Labels {
    /// `library` is where the apps are installed.
    pub fn new(config: &Config, library: &Library) -> Self {
        Self::with_colors(config, config.colors, library)
    }

    /// Like [`Self::new`], using an explicit resolved palette.
    pub fn with_colors(config: &Config, colors: Colors, library: &Library) -> Self {
        Self {
            base: Base::with_colors(colors, library),
            icons: config.icons,
            icon_theme: config.icon_theme.clone(),
            app_names: HashMap::new(),
            names: HashMap::new(),
            others: HashMap::new(),
            cut: HashMap::new(),
            listed: HashMap::new(),
            scaled: HashMap::new(),
            pictures: HashMap::new(),
        }
    }

    /// Give memory back until there is something new to paint. What the bar shows stays, so that
    /// a new minute does not read any files.
    pub fn rest(&mut self) {
        self.base.rest();
        self.others.clear();
        self.scaled.clear();
    }

    /// The width of a pill with this text.
    pub fn pill_width(&mut self, text: &str, scale: u32) -> f64 {
        let text = self.mark(text, NORMAL, scale);
        (text.map_or(0.0, |text| text.width) + 2.0 * ENDS).ceil()
    }

    pub(super) fn loose_icon(&mut self, icon: &Icon, size: f64, scale: u32) -> Option<Rc<Pixmap>> {
        let size = (size * f64::from(scale)).round() as u32;
        let key = (icon.clone(), size);
        if let Some(known) = self.others.get(&key) {
            return known.clone();
        }
        let theme = self.icon_theme.clone();
        let named = (!icon.name.is_empty())
            .then(|| self.painter().other_icon(&icon.name, &theme, size))
            .flatten();
        let mut painted = named.or_else(|| {
            let picture = icon.picture.as_ref()?;
            tapdraw::picture((picture.width, picture.height), &picture.pixels, size)
        });
        if let Some(painted) = &mut painted {
            if self.icons == Icons::Themed || is_symbol(&icon.name) {
                tint(painted, self.colors.piece, self.colors.text);
            }
            swap(painted);
        }
        let painted = painted.map(Rc::new);
        self.others.insert(key, painted.clone());
        painted
    }

    /// Forget what belongs to windows that are gone.
    pub fn keep<'a>(&mut self, strips: impl Iterator<Item = &'a Strip>) {
        let windows: Vec<&Window> = strips.flat_map(|strip| &strip.windows).collect();
        let is_app = |app: &str| windows.iter().any(|w| w.app_id == app);
        self.app_names.retain(|app, _| is_app(app));
        self.pictures.retain(|(app, sent, ..), _| {
            let mut windows = windows.iter();
            windows.any(|w| w.app_id == *app && w.icon == *sent)
        });
        self.cut
            .retain(|(title, _), _| windows.iter().any(|w| w.title == *title));
        let mut known: Vec<&String> = self.app_names.values().collect();
        known.extend(self.cut.values().flatten());
        self.names
            .retain(|(name, ..), _| [HOME, SEARCH].contains(&&**name) || known.contains(&name));
    }

    /// What to call the app of a window.
    pub(super) fn app_name(&mut self, window: &Window) -> String {
        if window.app_id.is_empty() {
            return window.title.clone();
        }
        if let Some(name) = self.app_names.get(&window.app_id) {
            return name.clone();
        }
        let known = self.painter().app_name(&window.app_id);
        let part = window.app_id.rsplit('.').next().unwrap_or_default();
        let name = tidy(known.as_deref().unwrap_or(part));
        self.app_names.insert(window.app_id.clone(), name.clone());
        name
    }

    pub(super) fn name(&mut self, name: &str, color: Color, scale: u32) -> Option<Label> {
        let key = (name.to_string(), color, scale);
        if let Some(label) = self.names.get(&key) {
            return label.clone();
        }
        let label = self.paint_name(name, NORMAL, color, scale);
        self.names.insert(key, label.clone());
        label
    }

    /// The title of a window for this much room, or the name of its app if too little of the
    /// title fits, or nothing.
    pub(super) fn title(&mut self, window: &Window, room: f64) -> Option<String> {
        let key = (window.title.clone(), room as i32);
        if let Some(known) = self.cut.get(&key) {
            return known.clone();
        }
        let app = self.app_name(window);
        let font = Font {
            size: TEXT,
            weight: WEIGHT,
            color: [0; 3],
        };
        let title = tidy(&window.title);
        let width = |labels: &mut Self, name: &str| {
            let text = labels.painter().fit(name, font, f64::INFINITY);
            text.map_or(f64::INFINITY, |text| text.width)
        };
        let whole = width(self, &title);
        let fitting = if whole <= room {
            Some(title)
        } else if room >= LEAST_TITLE {
            self.shorten(&title, font, (room, whole))
        } else {
            (width(self, &app) <= room).then_some(app)
        };
        self.cut.insert(key, fitting.clone());
        fitting
    }

    /// The width that a piece needs to show a name, for each window and then the empty screen.
    pub fn needs(&mut self, strip: &Strip, scale: u32) -> Vec<f64> {
        let mut names: Vec<_> = strip.windows.iter().map(|w| self.app_name(w)).collect();
        names.push(HOME.into());
        let color = self.colors.text;
        let widths = names.iter().map(|name| {
            let width = self
                .name(name, color, scale)
                .map_or(0.0, |label| label.width);
            width + ICON_FOOT + BETWEEN + 2.0 * ENDS
        });
        widths.collect()
    }

    /// The width that the menu of a window needs.
    pub fn sheet_width(&mut self, scale: u32) -> f64 {
        let label = self.name(sheet::LABEL, self.colors.text, scale);
        let width = label.map_or(0.0, |label| label.width);
        (width + 2.0 * SHEET_ENDS).ceil().max(SHEET)
    }

    /// Whether `listed_icon` has it at once.
    pub(super) fn has_listed_icon(&self, app_id: &str, size: f64, scale: u32) -> bool {
        let size = (size * f64::from(scale)).round() as u32;
        self.listed.contains_key(&(app_id.to_string(), size))
    }

    /// An icon for the list of apps.
    pub(super) fn listed_icon(
        &mut self,
        app_id: &str,
        size: f64,
        scale: u32,
    ) -> Option<Rc<Pixmap>> {
        let key = (app_id.to_string(), (size * f64::from(scale)).round() as u32);
        if let Some(icon) = self.listed.get(&key) {
            return icon.clone();
        }
        let icon = self.paint_icon(app_id, None, key.1, false).map(Rc::new);
        self.listed.insert(key, icon.clone());
        icon
    }

    /// The icon that `listed_icon` has in one size, scaled to another one. `None` means that this
    /// is not known yet, unless `may_paint` says to find out.
    pub(super) fn scaled_icon(
        &mut self,
        app_id: &str,
        (own, wanted): (f64, f64),
        scale: u32,
        may_paint: bool,
    ) -> Option<Option<Rc<Pixmap>>> {
        let pixels = |size: f64| (size * f64::from(scale)).round().max(1.0) as u32;
        let (own_pixels, side) = (pixels(own), pixels(wanted));
        if own_pixels == side {
            let is_known = self.has_listed_icon(app_id, own, scale);
            return (is_known || may_paint).then(|| self.listed_icon(app_id, own, scale));
        }
        let key = (app_id.to_string(), own_pixels, side);
        if let Some(icon) = self.scaled.get(&key) {
            return Some(icon.clone());
        }
        if !may_paint {
            return None;
        }
        self.wake();
        let icon = self.listed_icon(app_id, own, scale).and_then(|icon| {
            let mut scaled = Pixmap::new(side, side)?;
            let zoom = side as f32 / icon.height() as f32;
            let paint = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            let to = Transform::from_scale(zoom, zoom);
            scaled.draw_pixmap(0, 0, icon.as_ref().as_ref(), &paint, to, None);
            Some(Rc::new(scaled))
        });
        self.scaled.insert(key, icon.clone());
        Some(icon)
    }

    /// Have the icons of these apps ready, for as long as `patience` lasts. Returns whether all
    /// are there.
    pub fn prepare_listed(
        &mut self,
        apps: &[App],
        size: f64,
        scale: u32,
        patience: Duration,
    ) -> bool {
        let started = Instant::now();
        for app in apps {
            if !self.has_listed_icon(&app.id, size, scale) {
                if started.elapsed() >= patience {
                    return false;
                }
                self.listed_icon(&app.id, size, scale);
            }
        }
        true
    }

    pub fn forget_listed(&mut self) {
        self.listed.clear();
        self.scaled.clear();
    }

    /// Only keep the icons for a list of these apps, in these sizes.
    pub fn keep_listed(&mut self, apps: &[App], sizes: &[f64], scale: u32) {
        let pixels = |size: &f64| (size * f64::from(scale)).round() as u32;
        let sizes: Vec<u32> = sizes.iter().map(pixels).collect();
        let apps: HashSet<&str> = apps.iter().map(|app| app.id.as_str()).collect();
        self.listed
            .retain(|(app, of), _| sizes.contains(of) && apps.contains(app.as_str()));
    }

    /// The icon of an app, or of a window for which the app sent one.
    pub(super) fn icon(
        &mut self,
        (app_id, sent): (&str, Option<&WindowIcon>),
        size: f64,
        scale: u32,
        active: bool,
    ) -> Option<Rc<Pixmap>> {
        let size = (size * f64::from(scale)).round() as u32;
        let key = (app_id.to_string(), sent.cloned(), size, active);
        if let Some(icon) = self.pictures.get(&key) {
            return icon.clone();
        }
        let icon = self.paint_icon(app_id, sent, size, active).map(Rc::new);
        self.pictures.insert(key, icon.clone());
        icon
    }

    fn paint_icon(
        &mut self,
        app_id: &str,
        sent: Option<&WindowIcon>,
        size: u32,
        active: bool,
    ) -> Option<Pixmap> {
        let theme = self.icon_theme.clone();
        let mut icon = self.painter().window_icon(app_id, sent, &theme, size);
        if let Some(icon) = &mut icon {
            let colors = self.colors;
            match (self.icons, active) {
                (Icons::Color, _) => {}
                (_, false) => tint(icon, colors.piece, colors.text),
                (_, true) => tint(icon, colors.active_text, colors.active),
            }
            swap(icon);
        }
        icon
    }
}

#[cfg(test)]
mod tests {
    use tapui::{clock::Battery, labels::cut};

    use super::*;
    use crate::clock::Now;

    fn labels() -> Labels {
        Labels::new(&Config::default(), &Library::of(Vec::new()))
    }

    #[test]
    fn as_much_of_a_title_shows_as_there_is_room_for() {
        let mut labels = labels();
        let title = "Wiki: iiiiiiiiiiiiii and WWWWWWWWWWWW, about letters";
        let letters: Vec<char> = title.chars().collect();
        let font = Font {
            size: 14,
            weight: 600,
            color: [0; 3],
        };
        let width = |labels: &mut Labels, text: &str| {
            let text = labels.painter().fit(text, font, f64::INFINITY);
            text.unwrap().width
        };
        let whole = width(&mut labels, title);
        for room in [5.0, 40.0, 90.0, 150.0, 220.0, whole - 1.0] {
            let fits = |count: &usize| width(&mut labels, &cut(&letters, *count)) <= room;
            let count = (1..letters.len()).take_while(fits).last();
            let wanted = count.map(|count| cut(&letters, count));
            assert_eq!(labels.shorten(title, font, (room, whole)), wanted);
        }
    }

    #[test]
    fn the_clock_is_as_wide_at_any_time() {
        let mut labels = labels();
        let mut width = |time: &str, percent: u32, charging: bool| {
            let now = Now {
                time: time.into(),
                date: String::new(),
                battery: Some(Battery { percent, charging }),
            };
            labels.clock_width(&now, 2)
        };
        let twelve = width("11:11 AM", 11, false);
        assert_eq!(width("9:59 AM", 9, true), twelve);
        assert_eq!(width("10:00 PM", 100, false), twelve);
        let whole = width("11:11", 11, false);
        assert_eq!(width("8:08", 100, true), whole);
        assert_eq!(width("20:48", 5, false), whole);
    }

    #[test]
    fn a_new_minute_only_moves_what_changes() {
        let mut labels = labels();
        let mut places = |time| labels.steady(time, NORMAL, 1).0;
        let (before, after) = (places("11:11 PM"), places("12:48 PM"));
        assert_eq!(before.len(), 6);
        assert_eq!(before[5].0, "PM");
        let only_places = |parts: Vec<(String, f64)>| -> Vec<f64> {
            parts.into_iter().map(|(_, place)| place).collect()
        };
        assert_eq!(only_places(before), only_places(after));
    }

    #[test]
    fn icons_in_the_list_stay_for_the_next_time() {
        let mut labels = labels();
        let app = |id: &str| App {
            id: id.into(),
            ..App::default()
        };
        for (id, size) in [("a", 34.0), ("a", 28.0), ("gone", 34.0)] {
            labels.listed_icon(id, size, 2);
        }
        labels.keep(std::iter::empty());
        labels.keep_listed(&[app("a"), app("b")], &[34.0], 2);
        labels.rest();
        assert!(labels.has_listed_icon("a", 34.0, 2));
        assert!(!labels.has_listed_icon("a", 28.0, 2));
        assert!(!labels.has_listed_icon("gone", 34.0, 2));
        assert!(!labels.has_listed_icon("b", 34.0, 2));
    }

    #[test]
    fn icons_keep_their_colors_except_plain_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let icons = dir.path().join("icons/hicolor/scalable/apps");
        std::fs::create_dir_all(&icons).unwrap();
        let red = "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'>\
            <rect width='16' height='16' fill='#f00'/></svg>";
        for name in ["app", "wifi-symbolic"] {
            std::fs::write(icons.join(format!("{name}.svg")), red).unwrap();
        }
        let library = Library::of(vec![dir.path().into()]);
        // In the middle, in the order that the screen wants.
        let color = |icon: Option<Rc<Pixmap>>| {
            let pixel = icon.unwrap().pixel(8, 8).unwrap();
            [pixel.blue(), pixel.green(), pixel.red()]
        };
        let named = |name: String| Icon {
            name,
            ..Icon::default()
        };
        let path = icons.join("wifi-symbolic.svg").display().to_string();
        for (settings, is_themed) in [("", false), ("icons = 'themed'", true)] {
            let (config, _) = Config::parse(settings, "");
            let (own, text) = ([255, 0, 0], config.colors.text);
            let app = if is_themed { text } else { own };
            let mut labels = Labels::new(&config, &library);
            assert_eq!(color(labels.icon(("app", None), 16.0, 1, false)), app);
            assert_eq!(color(labels.listed_icon("app", 16.0, 1)), app);
            assert_eq!(color(labels.loose_icon(&named("app".into()), 16.0, 1)), app);
            for name in ["wifi-symbolic", &path] {
                let icon = labels.loose_icon(&named(name.into()), 16.0, 1);
                assert_eq!(color(icon), text, "{name}");
            }
        }
    }
}
