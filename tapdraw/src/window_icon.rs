//! An icon that an app sent for one of its windows.

use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

use resvg::tiny_skia::Pixmap;

use crate::{icons::is_plain, shrink};

/// No file can have a longer name.
const LONGEST_NAME: usize = 255;

/// The name of an icon in the theme, a picture, or both. Copies are cheap and equal, but the same
/// icon sent again is another one.
#[derive(Debug, Clone)]
pub struct WindowIcon(Arc<Sent>);

#[derive(Debug)]
struct Sent {
    name: String,
    picture: Option<Pixmap>,
}

impl WindowIcon {
    /// Width and height of the largest picture that is kept, in pixels.
    pub const SIDE: u32 = 256;

    /// Returns `None` if nothing of it is of use. A name cannot be a path, because apps may not
    /// have any file shown.
    pub fn new(name: &str, picture: Option<Pixmap>) -> Option<Self> {
        let is_name = is_plain(name) && name.len() <= LONGEST_NAME;
        let name = if is_name { name } else { "" };
        let picture = picture.and_then(|picture| {
            if picture.width().max(picture.height()) > Self::SIDE {
                shrink(picture, Self::SIDE)
            } else {
                Some(picture)
            }
        });
        let sent = Sent {
            name: name.into(),
            picture,
        };
        (is_name || sent.picture.is_some()).then(|| Self(Arc::new(sent)))
    }

    /// Empty if there is none.
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn picture(&self) -> Option<&Pixmap> {
        self.0.picture.as_ref()
    }
}

impl PartialEq for WindowIcon {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for WindowIcon {}

impl Hash for WindowIcon {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}
