//! What an app says about its tray icon.

use std::collections::HashMap;

use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use super::{owner::Owner, Turn};

/// Pictures larger than this are not for a tray.
const LARGEST: i32 = 512;
/// The smallest picture that is large enough is the best one.
const ENOUGH: i32 = 64;
/// Longer names are cut.
const LONGEST_NAME: usize = 200;

/// Everything about an object on D-Bus, by name.
pub type Properties = HashMap<String, OwnedValue>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    /// The app has nothing to tell.
    Passive,
    #[default]
    Active,
    NeedsAttention,
}

/// A picture that came over D-Bus.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and alpha, not multiplied.
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Icon {
    /// In the icon theme, or the path of a file. May be empty.
    pub name: String,
    /// Another directory to look for it.
    pub theme_path: String,
    /// For when there is no such icon.
    pub picture: Option<Picture>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Item {
    /// Its address on D-Bus.
    pub key: String,
    pub title: String,
    pub status: Status,
    pub icon: Icon,
    pub has_menu: bool,
    pub owner: Owner,
    /// Where the menu is.
    pub(super) menu: Option<OwnedObjectPath>,
    /// It has nothing but a menu.
    pub(super) only_menu: bool,
    /// It is made with libappindicator, which adds properties of its own.
    pub(super) is_indicator: bool,
}

impl Item {
    /// A click on it can only open its menu.
    pub fn is_only_menu(&self) -> bool {
        self.only_menu && self.has_menu
    }

    /// The number and the direction that tell the app how far the wheel turned. The protocol does
    /// not say what they mean, and apps do not agree: those with libappindicator count steps down
    /// and to the right, others take what Plasma sends, which is the other way around, and 120
    /// for each step.
    pub(super) fn scroll(&self, turn: Turn) -> (i32, &'static str) {
        let unit = if self.is_indicator { 1 } else { -120 };
        let way = if turn.is_sideways {
            "horizontal"
        } else {
            "vertical"
        };
        (turn.steps * unit, way)
    }

    pub(super) fn new(key: &str, owner: &Owner, properties: &Properties) -> Self {
        let text = |name: &str| text(properties, name);
        let id = text("Id");
        let status = match text("Status").as_str() {
            "Passive" => Status::Passive,
            "NeedsAttention" => Status::NeedsAttention,
            _ => Status::Active,
        };
        let icon = |prefix: &str| Icon {
            name: text(&format!("{prefix}IconName")),
            theme_path: text("IconThemePath"),
            picture: properties
                .get(&format!("{prefix}IconPixmap"))
                .and_then(|pictures| best_picture(pictures)),
        };
        let is_there = |icon: &Icon| !icon.name.is_empty() || icon.picture.is_some();
        let urgent = Some(icon("Attention"));
        let urgent = urgent.filter(|icon| status == Status::NeedsAttention && is_there(icon));
        let menu = properties
            .get("Menu")
            .and_then(|menu| ObjectPath::try_from(&**menu).ok())
            // This is how some apps say that they have none.
            .filter(|path| !["/", "/NO_DBUSMENU"].contains(&path.as_str()))
            .map(OwnedObjectPath::from);
        let only_menu = properties
            .get("ItemIsMenu")
            .and_then(|value| bool::try_from(&**value).ok());
        let title = [text("Title"), tooltip(properties), id.clone()];
        Self {
            key: key.into(),
            title: title
                .into_iter()
                .find(|t| !t.trim().is_empty())
                .unwrap_or_default(),
            status,
            icon: urgent.unwrap_or_else(|| icon("")),
            has_menu: menu.is_some(),
            owner: Owner {
                id,
                ..owner.clone()
            },
            menu,
            only_menu: only_menu.unwrap_or_default(),
            is_indicator: properties.contains_key("XAyatanaLabel"),
        }
    }
}

pub(super) fn text(properties: &Properties, name: &str) -> String {
    let value = properties.get(name);
    let text = value.and_then(|value| <&str>::try_from(&**value).ok());
    text.unwrap_or_default()
        .chars()
        .take(LONGEST_NAME)
        .collect()
}

/// The heading of a tooltip, which also has an icon and a text.
fn tooltip(properties: &Properties) -> String {
    let Some(Value::Structure(parts)) = properties.get("ToolTip").map(|value| &**value) else {
        return String::new();
    };
    let title = parts.fields().get(2);
    let title = title.and_then(|title| <&str>::try_from(title).ok());
    title
        .unwrap_or_default()
        .chars()
        .take(LONGEST_NAME)
        .collect()
}

/// Choose from pictures of several sizes, given as width, height and ARGB in network order.
fn best_picture(pictures: &Value) -> Option<Picture> {
    let Value::Array(pictures) = pictures else {
        return None;
    };
    let valid = pictures.iter().filter_map(|picture| {
        let Value::Structure(picture) = picture else {
            return None;
        };
        let [Value::I32(width), Value::I32(height), Value::Array(bytes)] = picture.fields() else {
            return None;
        };
        let is_size = |size: &i32| (1..=LARGEST).contains(size);
        let fits = is_size(width) && is_size(height) && bytes.len() as i32 == width * height * 4;
        fits.then_some((*width, *height, bytes))
    });
    let (width, height, bytes) = valid.min_by_key(|(width, height, _)| {
        let size = *width.min(height);
        // Large enough ones first, with the smallest of them in front, then the largest.
        (size < ENOUGH, (size - ENOUGH).abs())
    })?;
    let bytes: Vec<u8> = bytes
        .iter()
        .map(|byte| u8::try_from(byte).ok())
        .collect::<Option<_>>()?;
    let pixels = bytes
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[1], pixel[2], pixel[3], pixel[0]])
        .collect();
    Some(Picture {
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn properties(all: Vec<(&str, Value<'static>)>) -> Properties {
        let own = |(name, value): (&str, Value<'static>)| {
            (name.to_string(), OwnedValue::try_from(value).unwrap())
        };
        all.into_iter().map(own).collect()
    }

    fn picture(size: i32, len: i32) -> (i32, i32, Vec<u8>) {
        (size, size, [0xff, 1, 2, 3].repeat((len * len) as usize))
    }

    #[test]
    fn apps_get_the_wheel_in_the_way_that_they_expect() {
        let owner = Owner::default();
        let plain = Item::new("a/b", &owner, &properties(vec![]));
        let label = vec![("XAyatanaLabel", Value::from(""))];
        let indicator = Item::new("a/b", &owner, &properties(label));
        let up = Turn {
            steps: -2,
            is_sideways: false,
        };
        assert_eq!(plain.scroll(up), (240, "vertical"));
        assert_eq!(indicator.scroll(up), (-2, "vertical"));
        let right = Turn {
            steps: 1,
            is_sideways: true,
        };
        assert_eq!(plain.scroll(right), (-120, "horizontal"));
        assert_eq!(indicator.scroll(right), (1, "horizontal"));
    }

    #[test]
    fn an_app_can_leave_out_almost_everything() {
        let item = Item::new("a/b", &Owner::default(), &properties(vec![]));
        assert_eq!(item.status, Status::Active);
        assert!(!item.has_menu && item.title.is_empty());

        let named = properties(vec![
            ("Id", "steam".into()),
            ("Title", " ".into()),
            ("Status", "Passive".into()),
            ("Menu", ObjectPath::try_from("/NO_DBUSMENU").unwrap().into()),
        ]);
        let item = Item::new("a/b", &Owner::default(), &named);
        assert_eq!((item.title.as_str(), item.has_menu), ("steam", false));
        assert_eq!(item.status, Status::Passive);
        assert_eq!(item.owner.id, "steam");
    }

    #[test]
    fn the_best_picture_is_large_enough_and_valid() {
        let sizes = vec![
            picture(16, 16),
            picture(128, 128),
            picture(64, 64),
            // These have too few pixels, or a size that makes no sense.
            picture(65, 3),
            picture(-1, 1),
            picture(i32::MAX, 1),
        ];
        let best = best_picture(&Value::from(sizes)).unwrap();
        assert_eq!((best.width, best.height), (64, 64));
        assert_eq!(best.pixels[..4], [1, 2, 3, 0xff]);

        let small = best_picture(&Value::from(vec![picture(16, 16), picture(22, 22)]));
        assert_eq!(small.unwrap().width, 22);
        assert_eq!(best_picture(&Value::from("no")), None);
    }

    #[test]
    fn an_icon_can_ask_for_attention() {
        let mut all = properties(vec![
            ("Id", "chat".into()),
            ("Status", "NeedsAttention".into()),
            ("IconName", "chat".into()),
        ]);
        let name = |all: &Properties| Item::new("a/b", &Owner::default(), all).icon.name;
        assert_eq!(name(&all), "chat");
        let new = OwnedValue::try_from(Value::from("chat-new")).unwrap();
        all.insert("AttentionIconName".into(), new);
        assert_eq!(name(&all), "chat-new");
    }
}
