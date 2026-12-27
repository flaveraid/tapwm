//! A small label at the fingers that says which shortcut their gesture sent, because the app
//! may not show anything for it, such as when it copies.
//!
//! A thread paints it, as finding fonts and the names of apps takes a while. It starts with the
//! first label, and then keeps only the list of fonts.

use std::{sync::mpsc, time::Duration};

use smithay::{
    backend::renderer::{element::memory::MemoryRenderBuffer, Color32F},
    reexports::calloop::{
        channel::{self, Event, Sender},
        timer::{TimeoutAction, Timer},
    },
    utils::{Logical, Point, Size},
};
use tapdraw::{tidy, tiny_skia::Pixmap, Font, Library, Painter};
use tracing::warn;

use crate::{
    labels::{fill_shape, Picture},
    shortcuts::Outcome,
    state::App,
};

/// All in logical pixels.
const TITLE: u32 = 16;
const NOTE: u32 = 14;
const LINE: f64 = 1.25;
const PADDING: f64 = 10.0;
const ENDS: f64 = 20.0;
/// Space between the label and the edges of the screen.
const MARGIN: f64 = 12.0;
/// From the middle of the highest finger up to the label, so that the finger does not cover it.
const ABOVE: f64 = 46.0;

/// How long it stays, and then takes to fade.
const STAY: Duration = Duration::from_millis(1100);
const FADE: Duration = Duration::from_millis(250);

/// What to paint.
#[derive(Debug, Clone, PartialEq)]
struct Wanted {
    title: String,
    outcome: Outcome,
    /// The most room there is, in logical pixels.
    width: f64,
    scale: i32,
    shape: Color32F,
}

#[derive(Debug)]
struct Label {
    buffer: MemoryRenderBuffer,
    size: Size<i32, Logical>,
    /// When it began to fade.
    fading: Option<Duration>,
}

#[derive(Debug, Default)]
pub struct ShortcutLabel {
    worker: Option<mpsc::Sender<(u32, Wanted)>>,
    /// Counts the labels, so that a picture or a timer that comes too late does nothing.
    version: u32,
    /// The middle of the fingers, at the highest one.
    place: Point<f64, Logical>,
    label: Option<Label>,
}

impl ShortcutLabel {
    pub fn is_fading(&self) -> bool {
        self.label.as_ref().is_some_and(|l| l.fading.is_some())
    }

    /// Drop it once it has faded.
    pub fn tick(&mut self, now: Duration) {
        self.label.take_if(|label| label.alpha(now) <= 0.0);
    }
}

impl Label {
    fn alpha(&self, now: Duration) -> f64 {
        let Some(fading) = self.fading else {
            return 1.0;
        };
        let gone = now.saturating_sub(fading).as_secs_f64() / FADE.as_secs_f64();
        (1.0 - gone).max(0.0)
    }
}

impl App {
    /// Say at the fingers what became of a shortcut. `place` is the middle of them, at the
    /// highest one.
    pub fn show_shortcut_label(
        &mut self,
        shortcut: &str,
        outcome: Outcome,
        place: Point<f64, Logical>,
    ) {
        let Some(output) = &self.output else {
            return;
        };
        let title = match &outcome {
            // Keys without a name may be written in another way in the settings.
            Outcome::Sent(keys) if self.config.shortcut(shortcut).is_none() => keys.to_string(),
            _ => tidy(shortcut),
        };
        let wanted = Wanted {
            title,
            shape: match outcome {
                Outcome::Sent(_) => self.colors.frame,
                _ => self.colors.line,
            },
            outcome,
            width: f64::from(self.usable.size.w) - 2.0 * MARGIN,
            scale: output.current_scale().integer_scale(),
        };
        let shown = &mut self.shortcut_label;
        shown.version += 1;
        shown.place = place;
        let gone = shown.label.take().is_some();
        self.needs_redraw |= gone;
        let version = self.shortcut_label.version;
        if self.shortcut_label.worker.is_none() {
            self.shortcut_label.worker = self.start_label_worker();
        }
        if let Some(worker) = &self.shortcut_label.worker {
            // If the thread is gone, there is just no label.
            let _ = worker.send((version, wanted));
        }
    }

    fn start_label_worker(&self) -> Option<mpsc::Sender<(u32, Wanted)>> {
        let (requests, inbox) = mpsc::channel();
        let (outbox, pictures) = channel::channel();
        self.loop_handle
            .insert_source(pictures, |event, _, app| {
                if let Event::Msg((version, scale, picture)) = event {
                    app.shortcut_label_painted(version, scale, &picture);
                }
            })
            .inspect_err(|err| warn!(%err, "cannot show which shortcut was sent"))
            .ok()?;
        let library = self.terminals.library.clone();
        std::thread::spawn(move || work(&inbox, &outbox, library));
        Some(requests)
    }

    fn shortcut_label_painted(&mut self, version: u32, scale: i32, picture: &Picture) {
        if self.shortcut_label.version != version {
            return;
        }
        self.shortcut_label.label = Some(Label {
            buffer: picture.buffer(scale),
            size: picture.logical_size(scale),
            fading: None,
        });
        self.redraw_tablet();
        // Nothing has to be drawn until it fades.
        let timer = Timer::from_duration(STAY);
        let timer = self.loop_handle.insert_source(timer, move |_, _, app| {
            let now = app.now();
            if app.shortcut_label.version == version {
                if let Some(label) = &mut app.shortcut_label.label {
                    label.fading = Some(now);
                    app.redraw_tablet();
                }
            }
            TimeoutAction::Drop
        });
        if let Err(err) = timer {
            warn!(%err, "cannot show which shortcut was sent");
            self.shortcut_label.label = None;
        }
    }

    fn redraw_tablet(&mut self) {
        self.on(self.tablet, |app| app.needs_redraw = true);
    }

    /// The picture of the label, its top left corner, and how much of it there is to see.
    pub fn shown_shortcut_label(&self) -> Option<(&MemoryRenderBuffer, Point<f64, Logical>, f64)> {
        if self.here != self.tablet || self.lock.is_locked() {
            return None;
        }
        let label = self.shortcut_label.label.as_ref()?;
        let place = self.shortcut_label.place;
        let (size, room) = (label.size.to_f64(), self.usable.to_f64());
        let within = |at: f64, start: f64, room: f64, size: f64| {
            let last = start + room - size - MARGIN;
            at.min(last).max(start + MARGIN)
        };
        let x = within(place.x - size.w / 2.0, room.loc.x, room.size.w, size.w);
        let y = within(place.y - ABOVE - size.h, room.loc.y, room.size.h, size.h);
        Some((&label.buffer, (x, y).into(), label.alpha(self.now())))
    }
}

/// What the thread does, until there is nobody to ask any more.
fn work(
    inbox: &mpsc::Receiver<(u32, Wanted)>,
    outbox: &Sender<(u32, i32, Picture)>,
    library: Library,
) {
    let mut painter = Painter::new(library);
    for (version, wanted) in inbox {
        let picture = paint(&mut painter, &wanted);
        painter.rest();
        let Some(picture) = picture else { continue };
        if outbox.send((version, wanted.scale, picture)).is_err() {
            return;
        }
    }
}

/// The smaller text below the title.
fn note(painter: &mut Painter, wanted: &Wanted) -> String {
    match &wanted.outcome {
        Outcome::Sent(keys) => keys.to_string(),
        Outcome::NotIn(app_id) => {
            let name = painter.app_name(app_id).unwrap_or_else(|| app_id.clone());
            match tidy(&name).as_str() {
                "" => "Not available in this app".into(),
                name => format!("Not available in {name}"),
            }
        }
        Outcome::NoApp => "No app in use".into(),
        Outcome::NotReady => "Not ready yet, try again".into(),
        Outcome::NoKey => "Not on this keyboard layout".into(),
    }
}

/// Black or white, whichever is easier to read on this color.
fn ink(on: Color32F) -> [u8; 3] {
    let linear = |part: f32| part.powf(2.2);
    let light = 0.2126 * linear(on.r()) + 0.7152 * linear(on.g()) + 0.0722 * linear(on.b());
    // Contrast is the same with both at this point.
    if light > 0.179 {
        [0; 3]
    } else {
        [255; 3]
    }
}

/// Returns `None` if there is no font.
fn paint(painter: &mut Painter, wanted: &Wanted) -> Option<Picture> {
    let note = note(painter, wanted);
    let mut lines = vec![(wanted.title.as_str(), TITLE, 600)];
    if note != wanted.title {
        lines.push((&note, NOTE, 500));
    }
    let color = ink(wanted.shape);
    let room = wanted.width - 2.0 * ENDS;
    let mut y = PADDING;
    let mut texts = Vec::new();
    for (text, size, weight) in lines {
        let font = Font {
            size,
            weight,
            color,
        };
        let line = f64::from(size) * LINE;
        if let Some(text) = painter.fit(text, font, room) {
            // The middle of lowercase letters is what looks centred.
            texts.push((text, y + line / 2.0 + f64::from(size) * 0.35));
            y += line;
        }
    }
    let widest = texts.iter().map(|(text, _)| text.width).reduce(f64::max)?;
    // Whole numbers of logical pixels, so that it stays sharp.
    let (width, height) = ((widest + 2.0 * ENDS).ceil(), (y + PADDING).ceil());
    let zoom = f64::from(wanted.scale);
    let mut canvas = Pixmap::new((width * zoom) as u32, (height * zoom) as u32)?;
    fill_shape(&mut canvas, wanted.shape);
    for (text, y) in texts {
        let x = (width - text.width) / 2.0;
        text.draw(&mut canvas.as_mut(), x, y, zoom);
    }
    Some(Picture::new(canvas))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(title: &str, outcome: Outcome) -> Wanted {
        Wanted {
            title: title.into(),
            outcome,
            width: 500.0,
            scale: 2,
            shape: Color32F::new(0.9, 0.9, 0.9, 1.0),
        }
    }

    #[test]
    fn it_says_what_became_of_the_shortcut() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("applications");
        std::fs::create_dir(&apps).unwrap();
        let entry = "[Desktop Entry]\nName=Term\n";
        std::fs::write(apps.join("org.example.Term.desktop"), entry).unwrap();
        let mut painter = Painter::new(Library::of(vec![dir.path().into()]));
        let mut note = |outcome| note(&mut painter, &wanted("Copy", outcome));
        assert_eq!(note(Outcome::Sent("Ctrl+C".parse().unwrap())), "Ctrl+C");
        let not_in = |app_id: &str| Outcome::NotIn(app_id.into());
        assert_eq!(note(not_in("org.example.Term")), "Not available in Term");
        assert_eq!(note(not_in("other")), "Not available in other");
        assert_eq!(note(not_in("")), "Not available in this app");
    }

    #[test]
    fn keys_without_a_name_take_one_line() {
        let mut painter = Painter::new(Library::system());
        let sent = || Outcome::Sent("Ctrl+C".parse().unwrap());
        let named = paint(&mut painter, &wanted("Copy", sent())).unwrap();
        let keys = paint(&mut painter, &wanted("Ctrl+C", sent())).unwrap();
        assert!(keys.logical_size(2).h < named.logical_size(2).h);
        let long = "A name that is much too long to fit on the screen of a small tablet, even if \
                    it is turned to its long side";
        let long = paint(&mut painter, &wanted(long, sent())).unwrap();
        assert!(long.logical_size(2).w <= 500);
    }

    #[test]
    fn text_can_be_read_on_every_color() {
        assert_eq!(ink(Color32F::new(0.9, 0.9, 0.9, 1.0)), [0; 3]);
        assert_eq!(ink(Color32F::new(0.3, 0.3, 0.3, 1.0)), [255; 3]);
        // Pure green looks much lighter than pure blue.
        assert_eq!(ink(Color32F::new(0.0, 1.0, 0.0, 1.0)), [0; 3]);
        assert_eq!(ink(Color32F::new(0.0, 0.0, 1.0, 1.0)), [255; 3]);
    }
}
