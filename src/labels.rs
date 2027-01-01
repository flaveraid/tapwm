//! The icons and names below the windows in the overview, the names of monitors there, and what
//! is on the buttons.
//!
//! Finding and painting them takes a while, so a thread does that while the overview is
//! open. When it closes, the thread ends and with it the fonts that it has loaded.

use std::{collections::HashMap, sync::mpsc};

use serde::Deserialize;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{element::memory::MemoryRenderBuffer, Color32F},
    },
    desktop::Window,
    reexports::calloop::{
        channel::{self, Event, Sender},
        RegistrationToken,
    },
    utils::{Logical, Size, Transform as Turn},
};
use tapdraw::{
    tidy,
    tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform},
    Font, Library, Painter, WindowIcon,
};
use tracing::warn;

use crate::{
    colors::Colors,
    monitors::{monitor_name, MonitorId},
    overview_buttons::{self, Button},
    state::{app_id, window_title, App},
    window_icon::window_icon,
};

/// Space inside the dark shape, at its ends and between the icon and the name.
const PADDING: f64 = 4.0;
const ENDS: f64 = 10.0;
/// Space between a window and what is below it.
pub const GAP: f64 = 6.0;
/// How dark the shape behind the name is.
const SHAPE_ALPHA: f32 = 0.6;

/// Which name to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Names {
    /// What the window is called, such as the page in a browser.
    Title,
    App,
    None,
}

/// The settings of the overview.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Style {
    pub icons: bool,
    pub names: Names,
    /// In logical pixels.
    pub icon_size: u32,
    pub text_size: u32,
    /// Empty for the one that GTK apps use.
    pub icon_theme: String,
    /// Those to pair windows and to split pairs.
    pub buttons: bool,
}

/// The same as in the built-in settings file, for a table that leaves some out.
impl Default for Style {
    fn default() -> Self {
        Self {
            icons: true,
            names: Names::Title,
            icon_size: 24,
            text_size: 14,
            icon_theme: String::new(),
            buttons: true,
        }
    }
}

impl Style {
    /// Put numbers that are out of range back to their defaults.
    pub fn check(&mut self, problems: &mut Vec<String>) {
        let default = Self::default();
        let numbers = [
            ("icon-size", &mut self.icon_size, default.icon_size, 8, 128),
            ("text-size", &mut self.text_size, default.text_size, 6, 64),
        ];
        for (name, value, default, low, high) in numbers {
            if !(low..=high).contains(value) {
                problems.push(format!("{name} must be from {low} to {high}, not {value}"));
                *value = default;
            }
        }
    }

    fn shows_names(&self) -> bool {
        self.names != Names::None
    }

    fn height(&self) -> f64 {
        let icon = if self.icons { self.icon_size } else { 0 };
        // Letters reach above and below the size.
        let text = if self.shows_names() {
            f64::from(self.text_size) * 1.4
        } else {
            0.0
        };
        (text.max(icon.into()) + 2.0 * PADDING).ceil()
    }

    /// The room that this takes below a window, which is 0 if there is nothing to show.
    pub fn room(&self) -> f64 {
        if self.icons || self.shows_names() {
            self.height() + 2.0 * GAP
        } else {
            0.0
        }
    }

    /// The same in the row, where there can be buttons as well.
    pub fn room_in_row(&self) -> f64 {
        let buttons = if self.buttons {
            overview_buttons::ROOM
        } else {
            0.0
        };
        self.room() + buttons
    }
}

/// The shape behind a text, and the text on it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    height: f64,
    /// Space at the ends.
    ends: f64,
    fill: Color32F,
    text: [u8; 3],
    weight: u32,
}

impl Shape {
    fn of_name(style: &Style) -> Self {
        Self {
            height: style.height(),
            ends: ENDS,
            fill: Color32F::new(0.0, 0.0, 0.0, SHAPE_ALPHA),
            text: [255; 3],
            weight: 400,
        }
    }

    /// In the color of the frame, with the text in that of the background, so that the text is as
    /// easy to read as the frame is to see.
    fn of_button(colors: &Colors) -> Self {
        let (frame, text) = (colors.frame, colors.background);
        Self {
            height: overview_buttons::HEIGHT,
            ends: overview_buttons::ENDS,
            fill: Color32F::new(frame.r(), frame.g(), frame.b(), 1.0),
            text: [text.r(), text.g(), text.b()].map(|part| (part * 255.0).round() as u8),
            weight: 600,
        }
    }
}

/// Everything that decides what a label looks like.
#[derive(Debug, Clone, PartialEq)]
struct Wanted {
    app_id: String,
    /// What the app sent for this window.
    icon: Option<WindowIcon>,
    title: String,
    /// The most room there is, in logical pixels.
    width: i32,
    scale: i32,
    style: Style,
    shape: Shape,
}

/// Something that a thread has painted.
#[derive(Debug)]
pub struct Picture {
    /// Blue, green, red and alpha.
    pixels: Vec<u8>,
    /// In pixels.
    size: (i32, i32),
}

impl Picture {
    pub fn new(canvas: Pixmap) -> Self {
        let size = (canvas.width() as i32, canvas.height() as i32);
        let mut pixels = canvas.take();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Self { pixels, size }
    }

    /// For the renderer. `scale` is the one that it was painted for.
    pub fn buffer(&self, scale: i32) -> MemoryRenderBuffer {
        MemoryRenderBuffer::from_slice(
            &self.pixels,
            Fourcc::Argb8888,
            self.size,
            scale,
            Turn::Normal,
            None,
        )
    }

    pub fn logical_size(&self, scale: i32) -> Size<i32, Logical> {
        (self.size.0 / scale, self.size.1 / scale).into()
    }
}

#[derive(Debug)]
pub struct Label {
    pub buffer: MemoryRenderBuffer,
    pub size: Size<i32, Logical>,
}

#[derive(Debug, Default)]
struct Slot {
    /// What was last asked for.
    asked: Option<Wanted>,
    /// The thread has not answered yet.
    waiting: bool,
    label: Option<Label>,
}

/// What a label is for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Named {
    Window(Window),
    Monitor(MonitorId),
    Button(Button),
}

#[derive(Debug)]
struct Worker {
    requests: mpsc::Sender<(Named, Wanted)>,
    source: RegistrationToken,
}

#[derive(Debug, Default)]
pub struct Labels {
    slots: HashMap<Named, Slot>,
    worker: Option<Worker>,
}

impl Labels {
    pub fn get(&self, named: &Named) -> Option<&Label> {
        self.slots.get(named)?.label.as_ref()
    }
}

impl App {
    /// The style for text without an icon, which shows whether or not the names of windows do.
    fn name_style(&self) -> Style {
        Style {
            icons: false,
            names: Names::Title,
            ..self.settings.config.overview.clone()
        }
    }

    /// The room that these take.
    pub fn name_room(&self) -> f64 {
        self.name_style().room()
    }

    /// Have labels made for what is in the overview of a screen, or stop if it is closed on all
    /// of them.
    pub fn update_labels(&mut self, id: MonitorId) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        let is_open_elsewhere = self
            .monitors
            .iter()
            .any(|other| other.id != id && other.overview.is_open());
        if is_open_elsewhere {
            return;
        }
        let style = &self.settings.config.overview;
        if !monitor.overview.is_open() {
            if let Some(worker) = self.labels.worker.take() {
                self.loop_handle.remove(worker.source);
                for slot in self.labels.slots.values_mut().filter(|slot| slot.waiting) {
                    *slot = Slot::default();
                }
            }
            if style.room_in_row() == 0.0 {
                self.labels.slots.clear();
            }
            return;
        }
        let has_labels = style.room() > 0.0;
        let scale = monitor.output.as_ref();
        let scale = scale.map_or(1, |output| output.current_scale().integer_scale());
        let items = monitor.overview.items().filter(|window| {
            has_labels
                && self
                    .monitors
                    .iter()
                    .any(|monitor| monitor.strip.page_of(window).is_some())
        });
        let windows = items.filter_map(|window| {
            let wanted = Wanted {
                app_id: app_id(window),
                icon: window_icon(window),
                title: window_title(window),
                width: monitor.overview.final_width(window)? as i32,
                scale,
                style: style.clone(),
                shape: Shape::of_name(style),
            };
            Some((Named::Window(window.clone()), wanted))
        });
        let name_style = self.name_style();
        let monitors = monitor.overview.zones().filter_map(|(other, area, _)| {
            let wanted = Wanted {
                app_id: String::new(),
                icon: None,
                title: monitor_name(self.monitors.output_of(other)?),
                width: area.size.w as i32,
                scale,
                style: name_style.clone(),
                shape: Shape::of_name(&name_style),
            };
            Some((Named::Monitor(other), wanted))
        });
        let buttons = Button::ALL.into_iter().filter(|_| style.buttons);
        let buttons = buttons.map(|button| {
            let wanted = Wanted {
                app_id: String::new(),
                icon: None,
                title: button.text().into(),
                width: monitor.output_size().w,
                scale,
                style: Style {
                    text_size: overview_buttons::TEXT,
                    ..name_style.clone()
                },
                shape: Shape::of_button(&self.settings.colors),
            };
            (Named::Button(button), wanted)
        });
        let all: Vec<_> = windows.chain(monitors).chain(buttons).collect();
        self.labels
            .slots
            .retain(|known, _| all.iter().any(|(named, _)| named == known));
        for (named, wanted) in all {
            let slot = self.labels.slots.entry(named.clone()).or_default();
            // One at a time, for apps that change their title all the time.
            if slot.waiting || slot.asked.as_ref() == Some(&wanted) {
                continue;
            }
            slot.asked = Some(wanted.clone());
            slot.waiting = true;
            self.ask(named, wanted);
        }
    }

    fn ask(&mut self, named: Named, wanted: Wanted) {
        if self.labels.worker.is_none() {
            self.labels.worker = self.start_worker();
        }
        if let Some(worker) = &self.labels.worker {
            // If the thread is gone, there is just no label.
            let _ = worker.requests.send((named, wanted));
        }
    }

    fn start_worker(&self) -> Option<Worker> {
        let (requests, inbox) = mpsc::channel();
        let (outbox, pictures) = channel::channel();
        let source = self
            .loop_handle
            .insert_source(pictures, |event, _, app| {
                if let Event::Msg((named, picture)) = event {
                    app.label_painted(&named, picture);
                }
            })
            .inspect_err(|err| warn!(%err, "cannot show names in the overview"))
            .ok()?;
        std::thread::spawn(move || work(&inbox, &outbox));
        Some(Worker { requests, source })
    }

    fn label_painted(&mut self, named: &Named, picture: Option<Picture>) {
        let Some(slot) = self.labels.slots.get_mut(named) else {
            return;
        };
        slot.waiting = false;
        let scale = slot.asked.as_ref().map_or(1, |asked| asked.scale);
        slot.label = picture.map(|picture| Label {
            buffer: picture.buffer(scale),
            size: picture.logical_size(scale),
        });
        self.monitors.redraw_overviews();
    }
}

type Request = (Named, Wanted);

/// What the thread does, until there is nobody to ask any more.
fn work(inbox: &mpsc::Receiver<Request>, outbox: &Sender<(Named, Option<Picture>)>) {
    let mut painter: Option<Painter> = None;
    for (named, wanted) in inbox {
        let painter = painter.get_or_insert_with(|| Painter::new(Library::system()));
        let picture = paint(painter, &wanted);
        if outbox.send((named, picture)).is_err() {
            return;
        }
    }
}

/// Returns `None` if there is nothing to show.
fn paint(painter: &mut Painter, wanted: &Wanted) -> Option<Picture> {
    let Wanted {
        style,
        scale,
        shape,
        ..
    } = wanted;
    let app_name = painter.app_name(&wanted.app_id);
    let factor = f64::from(*scale);
    let icon_size = style.icon_size * scale.unsigned_abs();
    let theme = &style.icon_theme;
    let icon = style
        .icons
        .then(|| painter.window_icon(&wanted.app_id, wanted.icon.as_ref(), theme, icon_size));
    let icon = icon.flatten();
    let height = shape.height;
    let icon_room = if icon.is_some() {
        f64::from(style.icon_size)
    } else {
        0.0
    };

    let names = match style.names {
        Names::Title => vec![Some(&wanted.title), app_name.as_ref(), Some(&wanted.app_id)],
        Names::App => vec![app_name.as_ref(), Some(&wanted.app_id)],
        Names::None => Vec::new(),
    };
    let mut names = names.into_iter().flatten().map(|name| tidy(name));
    let name = names.find(|name| !name.is_empty()).unwrap_or_default();
    let between = if icon.is_some() { PADDING * 1.5 } else { 0.0 };
    let room = f64::from(wanted.width) - 2.0 * shape.ends - icon_room - between;
    let text = if name.is_empty() {
        None
    } else {
        let font = Font {
            size: style.text_size,
            weight: shape.weight,
            color: shape.text,
        };
        painter.fit(&name, font, room)
    };
    if icon.is_none() && text.is_none() {
        return None;
    }

    let text_room = text.as_ref().map_or(0.0, |text| between + text.width);
    let ends = if text.is_some() { shape.ends } else { PADDING };
    // A whole number of logical pixels, so that it stays sharp.
    let width = (2.0 * ends + icon_room + text_room).ceil();
    let (w, h) = ((width * factor) as u32, (height * factor) as u32);
    let mut canvas = Pixmap::new(w, h)?;
    fill_shape(&mut canvas, shape.fill);
    if let Some(icon) = icon {
        let x = (ends * factor).round() as i32;
        let y = (h as i32 - icon.height() as i32) / 2;
        let paint = PixmapPaint::default();
        canvas.draw_pixmap(x, y, icon.as_ref(), &paint, Transform::identity(), None);
    }
    if let Some(text) = text {
        let x = ends + icon_room + between;
        // The middle of lowercase letters is what looks centred.
        let y = height / 2.0 + f64::from(style.text_size) * 0.35;
        text.draw(&mut canvas.as_mut(), x, y, factor);
    }
    Some(Picture::new(canvas))
}

/// Fill the picture with a shape that has round ends.
pub fn fill_shape(canvas: &mut Pixmap, color: Color32F) {
    let (w, h) = (canvas.width() as f32, canvas.height() as f32);
    let radius = h.min(w) / 2.0;
    let mut shape = PathBuilder::new();
    let circle = |x| Rect::from_xywh(x, h / 2.0 - radius, 2.0 * radius, 2.0 * radius);
    for end in [circle(0.0), circle(w - 2.0 * radius)]
        .into_iter()
        .flatten()
    {
        shape.push_oval(end);
    }
    if let Some(middle) = Rect::from_xywh(radius, h / 2.0 - radius, w - 2.0 * radius, 2.0 * radius)
    {
        shape.push_rect(middle);
    }
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    let color = Color::from_rgba(color.r(), color.g(), color.b(), color.a());
    paint.set_color(color.unwrap_or(Color::BLACK));
    if let Some(shape) = shape.finish() {
        canvas.fill_path(
            &shape,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(title: &str, width: i32) -> Wanted {
        let style = Style {
            icons: false,
            ..Style::default()
        };
        Wanted {
            app_id: "org.example.no-such-app".into(),
            icon: None,
            title: title.into(),
            width,
            scale: 2,
            shape: Shape::of_name(&style),
            style,
        }
    }

    #[test]
    fn names_are_cut_to_the_width_of_the_window() {
        let mut painter = Painter::new(Library::system());
        let short = paint(&mut painter, &wanted("Notes", 300)).unwrap();
        let long = "A name that is much too long to fit below a small window";
        let cut = paint(&mut painter, &wanted(long, 300)).unwrap();
        let whole = paint(&mut painter, &wanted(long, 2000)).unwrap();
        assert!(short.size.0 < cut.size.0 && cut.size.0 <= 600);
        assert!(whole.size.0 > 600);
        for picture in [short, cut, whole] {
            assert_eq!((picture.size.0 % 2, picture.size.1 % 2), (0, 0));
            assert_eq!(
                picture.pixels.len() as i32,
                picture.size.0 * picture.size.1 * 4
            );
            // There are white letters on it.
            assert!(picture.pixels.chunks_exact(4).any(|p| p == [255; 4]));
        }
        assert!(paint(&mut painter, &wanted(long, 30)).is_none());
    }

    #[test]
    fn odd_names_do_no_harm() {
        let mut painter = Painter::new(Library::system());
        let odd = "</text><image href='/etc/passwd'/> & \u{0}\u{1b}[31m\n\u{fffe}\u{202e}x";
        assert!(paint(&mut painter, &wanted(odd, 300)).is_some());
        // Without a title, there is the name that the app goes by.
        assert!(paint(&mut painter, &wanted("\n", 300)).is_some());
        assert!(paint(&mut painter, &wanted("", 300)).is_some());
    }

    #[test]
    fn nothing_to_show_takes_no_room() {
        let mut style = Style::default();
        assert!(style.room() > f64::from(style.icon_size));
        (style.icons, style.names) = (false, Names::None);
        assert_eq!(style.room(), 0.0);
    }
}
