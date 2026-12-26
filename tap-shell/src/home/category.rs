//! What kind of app something is, from the categories that apps give themselves.

use serde::{Deserialize, Serialize};
use tapdraw::App;

/// The ones that people see. `Category::ALL` has their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Internet,
    Office,
    Media,
    Graphics,
    Games,
    Development,
    Education,
    System,
    Utilities,
    Other,
}

impl Category {
    pub const ALL: [Self; 10] = [
        Self::Internet,
        Self::Office,
        Self::Media,
        Self::Graphics,
        Self::Games,
        Self::Development,
        Self::Education,
        Self::System,
        Self::Utilities,
        Self::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Internet => "Internet",
            Self::Office => "Office",
            Self::Media => "Media",
            Self::Graphics => "Graphics",
            Self::Games => "Games",
            Self::Development => "Development",
            Self::Education => "Education",
            Self::System => "System",
            Self::Utilities => "Utilities",
            Self::Other => "Other",
        }
    }

    /// The names are from the menu specification of freedesktop.org. An app can have
    /// several, and the first of these that it has says the most about it.
    pub fn of(app: &App) -> Self {
        let kinds = [
            (Self::Games, &["Game"][..]),
            (Self::Development, &["Development"]),
            (Self::Graphics, &["Graphics"]),
            (Self::Office, &["Office"]),
            (Self::Media, &["AudioVideo", "Audio", "Video"]),
            (Self::Internet, &["Network"]),
            (Self::Education, &["Education", "Science"]),
            (Self::System, &["System", "Settings"]),
            (Self::Utilities, &["Utility"]),
        ];
        let has = |names: &[&str]| app.categories.split(';').any(|name| names.contains(&name));
        let found = kinds.into_iter().find(|(_, names)| has(names));
        found.map_or(Self::Other, |(category, _)| category)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_go_where_people_look_for_them() {
        for (categories, wanted) in [
            ("GNOME;GTK;Network;WebBrowser;", Category::Internet),
            ("Network;FileTransfer;Game;", Category::Games),
            ("TextEditor;Development;IDE;", Category::Development),
            ("GNOME;Settings;", Category::System),
            ("Qt;KDE;Utility;TextEditor", Category::Utilities),
            ("X-Something;", Category::Other),
            ("", Category::Other),
        ] {
            let app = App {
                categories: categories.into(),
                ..App::default()
            };
            assert_eq!(Category::of(&app), wanted, "{categories}");
        }
    }
}
