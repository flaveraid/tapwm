//! Background worker thread for icon lookup, SVG/PNG decoding, tinting, and channel swapping.

use std::{os::fd::BorrowedFd, sync::mpsc};

use tapdraw::{tiny_skia::Pixmap, Library, Painter, WindowIcon};
use tapui::labels::swap;

use super::labels::{is_symbol, tint, PictureKey};
use crate::{
    bus,
    config::{Colors, Icons},
    notices::Icon,
};

/// Which icon caches received newly decoded entries.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct IconsReady {
    pub listed: bool,
    pub window: bool,
    pub loose: bool,
}

impl IconsReady {
    pub fn any(self) -> bool {
        self.listed || self.window || self.loose
    }
}

pub(super) enum IconJob {
    Listed {
        generation: u64,
        app_id: String,
        size: u32,
        theme: String,
        icons: Icons,
        colors: Colors,
    },
    Window {
        app_id: String,
        sent: Option<WindowIcon>,
        size: u32,
        active: bool,
        theme: String,
        icons: Icons,
        colors: Colors,
    },
    Loose {
        icon: Icon,
        size: u32,
        theme: String,
        icons: Icons,
        colors: Colors,
    },
    Rest,
}

pub(super) enum IconDone {
    Listed {
        generation: u64,
        key: (String, u32),
        icon: Option<Pixmap>,
    },
    Window {
        key: PictureKey,
        icon: Option<Pixmap>,
    },
    Loose {
        key: (Icon, u32),
        icon: Option<Pixmap>,
    },
}

pub(super) struct IconWorker {
    jobs: mpsc::Sender<IconJob>,
    done: bus::Inbox<IconDone>,
}

impl IconWorker {
    pub(super) fn start(library: Library) -> Option<Self> {
        let (outbox, done) = bus::channel().ok()?;
        let (jobs, inbox) = mpsc::channel();
        std::thread::Builder::new()
            .name("icons".into())
            .spawn(move || run_worker(library, inbox, outbox))
            .ok()?;
        Some(Self { jobs, done })
    }

    pub(super) fn fd(&self) -> BorrowedFd<'_> {
        use std::os::fd::AsFd;
        self.done.as_fd()
    }

    pub(super) fn send(&self, job: IconJob) {
        let _ = self.jobs.send(job);
    }

    pub(super) fn updates(&self) -> Vec<IconDone> {
        self.done.updates()
    }
}

fn finish_app_icon(icon: &mut Pixmap, icons: Icons, colors: Colors, active: bool) {
    match (icons, active) {
        (Icons::Color, _) => {}
        (_, false) => tint(icon, colors.piece, colors.text),
        (_, true) => tint(icon, colors.active_text, colors.active),
    }
    swap(icon);
}

fn run_worker(library: Library, inbox: mpsc::Receiver<IconJob>, outbox: bus::Outbox<IconDone>) {
    let mut painter = Painter::new(library);
    while let Ok(job) = inbox.recv() {
        let started = crate::trace::start();
        let result = match job {
            IconJob::Listed {
                generation,
                app_id,
                size,
                theme,
                icons,
                colors,
            } => {
                let mut icon = painter.window_icon(&app_id, None, &theme, size);
                if let Some(icon) = &mut icon {
                    finish_app_icon(icon, icons, colors, false);
                }
                crate::trace::icon("listed", &app_id, size, crate::trace::elapsed(started));
                IconDone::Listed {
                    generation,
                    key: (app_id, size),
                    icon,
                }
            }
            IconJob::Window {
                app_id,
                sent,
                size,
                active,
                theme,
                icons,
                colors,
            } => {
                let mut icon = painter.window_icon(&app_id, sent.as_ref(), &theme, size);
                if let Some(icon) = &mut icon {
                    finish_app_icon(icon, icons, colors, active);
                }
                crate::trace::icon("window", &app_id, size, crate::trace::elapsed(started));
                IconDone::Window {
                    key: (app_id, sent, size, active),
                    icon,
                }
            }
            IconJob::Loose {
                icon,
                size,
                theme,
                icons,
                colors,
            } => {
                let named = (!icon.name.is_empty())
                    .then(|| painter.other_icon(&icon.name, &theme, size))
                    .flatten();
                let mut painted = named.or_else(|| {
                    let picture = icon.picture.as_ref()?;
                    tapdraw::picture((picture.width, picture.height), &picture.pixels, size)
                });
                if let Some(painted) = &mut painted {
                    if icons == Icons::Themed || is_symbol(&icon.name) {
                        tint(painted, colors.piece, colors.text);
                    }
                    swap(painted);
                }
                crate::trace::icon("loose", &icon.name, size, crate::trace::elapsed(started));
                IconDone::Loose {
                    key: (icon, size),
                    icon: painted,
                }
            }
            IconJob::Rest => {
                painter.rest();
                continue;
            }
        };
        if !outbox.try_send(result) {
            break;
        }
    }
}
