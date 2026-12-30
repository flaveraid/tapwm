//! What an app says in a notification.

use std::collections::HashMap;

use tapdraw::tidy;
use zbus::zvariant::{OwnedValue, Value};

use super::Owner;

/// Longer texts are cut.
const LONGEST: usize = 500;
/// Apps can send large pictures. This is all that ever shows.
const SIDE: u32 = 96;
/// Pictures larger than this are not looked at.
const LARGEST: i32 = 4096;
/// More buttons than this do not fit.
const MOST_ACTIONS: usize = 3;
/// What a tap on the notification itself does.
pub const DEFAULT: &str = "default";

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
    /// For when there is no such icon.
    pub picture: Option<Picture>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    /// It stays until someone has seen it.
    Critical,
}

/// A button, with the name that the app gave it and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    pub icon: Icon,
    pub owner: Owner,
    pub urgency: Urgency,
    pub actions: Vec<Action>,
    /// A tap on it means something to the app.
    pub has_default: bool,
    /// It is not worth keeping.
    pub transient: bool,
    /// It stays after an action.
    pub resident: bool,
    /// How long it should show, in milliseconds. Below 1, the app leaves that open.
    pub time: i32,
}

/// The arguments of the call `Notify`, except for the first two.
pub struct Message {
    pub icon: String,
    pub title: String,
    pub body: String,
    pub actions: Vec<String>,
    pub hints: HashMap<String, OwnedValue>,
    pub time: i32,
}

impl Note {
    pub fn new(id: u32, app: &str, message: &Message, owner: Owner) -> Self {
        let hints = &message.hints;
        let flag = |name: &str| {
            let hint = hints.get(name).map(|value| &**value);
            matches!(hint, Some(Value::Bool(true)))
        };
        let text = |name: &str| {
            let hint = hints.get(name);
            let text = hint.and_then(|value| <&str>::try_from(&**value).ok());
            text.map(str::to_string)
        };
        let entry = text("desktop-entry").unwrap_or_default();
        let entry = entry.strip_suffix(".desktop").unwrap_or(&entry);
        let mut actions = Vec::new();
        let mut has_default = false;
        for pair in message.actions.chunks_exact(2) {
            if pair[0] == DEFAULT {
                has_default = true;
            } else if actions.len() < MOST_ACTIONS && !pair[1].trim().is_empty() {
                actions.push(Action {
                    key: pair[0].clone(),
                    label: tidy(&pair[1]),
                });
            }
        }
        let urgency = hints.get("urgency").map(|value| &**value);
        let picture = ["image-data", "image_data", "icon_data"]
            .iter()
            .find_map(|name| picture(hints.get(*name)?));
        let path = text("image-path").or_else(|| text("image_path"));
        let name = path.unwrap_or_else(|| message.icon.clone());
        Self {
            id,
            app: tidy(app),
            title: plain(&message.title),
            body: plain(&message.body),
            icon: Icon {
                // A picture says more than the icon of the app.
                name: if picture.is_some() {
                    String::new()
                } else {
                    unescape(name.strip_prefix("file://").unwrap_or(&name))
                },
                picture,
            },
            owner: Owner {
                id: if entry.is_empty() { app } else { entry }.to_string(),
                ..owner
            },
            urgency: match urgency {
                Some(Value::U8(0)) => Urgency::Low,
                Some(Value::U8(2)) => Urgency::Critical,
                _ => Urgency::Normal,
            },
            actions,
            has_default,
            transient: flag("transient"),
            resident: flag("resident"),
            time: message.time,
        }
    }
}

/// `%20` in an address is a space.
fn unescape(path: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = path.as_bytes();
    while let Some((first, others)) = rest.split_first() {
        let code = others.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &others[2..];
            }
            None => {
                bytes.push(*first);
                rest = others;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| path.to_string())
}

/// Text without the few tags that are allowed in it, on one line.
fn plain(text: &str) -> String {
    const TAGS: [&str; 5] = ["b", "i", "u", "a", "img"];
    let text: String = text.chars().take(LONGEST).collect();
    let mut clean = String::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find('<') {
        clean.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find('>');
        let tag = end.map(|end| rest[1..end].trim_matches('/'));
        let name = tag.and_then(|tag| tag.split([' ', '/']).next());
        let name = name.unwrap_or_default().to_ascii_lowercase();
        match end {
            Some(end) if name == "br" || name == "p" => {
                clean.push(' ');
                rest = &rest[end + 1..];
            }
            Some(end) if TAGS.contains(&&*name) => rest = &rest[end + 1..],
            // Not everyone knows that it has to be written in another way.
            _ => {
                clean.push('<');
                rest = &rest[1..];
            }
        }
    }
    clean.push_str(rest);
    let clean = [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&#39;", "'"),
        // Last, as it can begin one of the others.
        ("&amp;", "&"),
    ]
    .iter()
    .fold(clean, |text, (code, letter)| text.replace(code, letter));
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Width, height, bytes in a row, whether it has alpha, bits in each part, parts, and those.
fn picture(value: &Value) -> Option<Picture> {
    let Value::Structure(parts) = value else {
        return None;
    };
    let [Value::I32(width), Value::I32(height), Value::I32(row), _, Value::I32(8), Value::I32(parts @ (3 | 4)), Value::Array(bytes)] =
        parts.fields()
    else {
        return None;
    };
    let is_size = |size: &i32| (1..=LARGEST).contains(size);
    if !is_size(width) || !is_size(height) || *row < width * parts {
        return None;
    }
    let bytes: Vec<u8> = bytes
        .iter()
        .map(|byte| u8::try_from(byte).ok())
        .collect::<Option<_>>()?;
    let (width, height) = (*width as usize, *height as usize);
    let (row, parts) = (*row as usize, *parts as usize);
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        // The last row may end early.
        for pixel in bytes.get(y * row..y * row + width * parts)?.chunks(parts) {
            let alpha = pixel.get(3).copied().unwrap_or(255);
            pixels.extend([pixel[0], pixel[1], pixel[2], alpha]);
        }
    }
    let small = tapdraw::picture((width as u32, height as u32), &pixels, SIDE)?;
    let pixels = small.pixels().iter().flat_map(|pixel| {
        let pixel = pixel.demultiply();
        [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
    });
    Some(Picture {
        width: SIDE,
        height: SIDE,
        pixels: pixels.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(hints: Vec<(&str, Value<'static>)>) -> Message {
        let own = |(name, value): (&str, Value<'static>)| {
            (name.to_string(), OwnedValue::try_from(value).unwrap())
        };
        Message {
            icon: String::new(),
            title: "Ada".into(),
            body: "Tea?".into(),
            actions: Vec::new(),
            hints: hints.into_iter().map(own).collect(),
            time: -1,
        }
    }

    fn note(message: &Message) -> Note {
        Note::new(1, "Chat", message, Owner::default())
    }

    #[test]
    fn tags_go_and_everything_else_stays() {
        assert_eq!(plain("a <b>bold</b>\n<i>word</i>"), "a bold word");
        assert_eq!(plain("one<br/>two &lt;3 &amp;lt;"), "one two <3 &lt;");
        assert_eq!(plain("1 < 2 > 0 <3"), "1 < 2 > 0 <3");
        assert_eq!(plain("<a href=\"x\">link</a> <"), "link <");
        assert_eq!(plain(&"é".repeat(9000)).chars().count(), LONGEST);
    }

    #[test]
    fn buttons_and_hints_are_read() {
        let mut message = message(vec![
            ("urgency", 2_u8.into()),
            ("transient", true.into()),
            ("desktop-entry", "org.example.Chat.desktop".into()),
            ("image-path", "file:///tmp/a%20b.png".into()),
        ]);
        let words = ["default", "Open", "reply", "Reply", "odd"];
        message.actions = words.map(String::from).into();
        let note = note(&message);
        assert!(note.has_default && note.transient && !note.resident);
        assert_eq!(note.actions.len(), 1);
        assert_eq!(note.actions[0].label, "Reply");
        assert_eq!(note.urgency, Urgency::Critical);
        assert_eq!(note.icon.name, "/tmp/a b.png");
        assert!(note.owner.has_window("org.example.Chat", None));
        assert!(!note.owner.has_window("com.other.Chat", None));
    }

    #[test]
    fn pictures_have_to_make_sense() {
        let picture = |width: i32, row: i32, bytes: usize| {
            let value = (width, 2, row, false, 8, 3, vec![7_u8; bytes]);
            note(&message(vec![("image-data", value.into())])).icon
        };
        // The last row does not need to be whole.
        let good = picture(2, 8, 14).picture.unwrap();
        assert_eq!((good.width, good.pixels.len()), (SIDE, 96 * 96 * 4));
        assert_eq!(good.pixels[48 * 96 * 4 + 200..][..4], [7, 7, 7, 255]);
        for (width, row, bytes) in [(2, 8, 13), (2, 3, 99), (-1, 8, 99), (i32::MAX, 8, 99)] {
            assert_eq!(picture(width, row, bytes).picture, None);
        }
    }
}
