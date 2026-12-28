//! Finds the name and the icon of an app in the files that it installed.
//!
//! This reads many small files, so it is not for the main loop.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

/// Larger files are not read. Real ones are far smaller.
const LARGEST: u64 = 4 << 20;
/// Themes to look in after the one that was asked for. All apps put their icons in the first.
const FALLBACK_THEMES: [&str; 3] = ["hicolor", "Adwaita", "breeze"];
/// For apps without an icon of their own.
const FALLBACK_ICON: &str = "application-x-executable";
/// Where icons are if a theme does not say.
const USUAL_SIZES: [u32; 9] = [16, 22, 24, 32, 48, 64, 128, 256, 512];

/// What an app says about itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub name: Option<String>,
    icon: Option<String>,
    /// What its windows may be called instead of the name of the file.
    class: Option<String>,
    /// The name of its program.
    program: Option<String>,
}

impl Entry {
    /// `languages` are the ones to prefer for the name, best first.
    pub(crate) fn parse(text: &str, languages: &[String]) -> Self {
        let mut entry = Self::default();
        // How good the name is that was found, where less is better.
        let mut best = usize::MAX;
        for (key, value) in own_lines(text) {
            match key {
                "Icon" => entry.icon = Some(value.into()),
                "StartupWMClass" => entry.class = Some(value.into()),
                "Exec" => {
                    let command = value.split_whitespace().next().unwrap_or_default();
                    let program = command.trim_matches('"').rsplit('/').next();
                    entry.program = program.map(Into::into);
                }
                key => {
                    let rank = if key == "Name" {
                        Some(languages.len())
                    } else {
                        let language = key.strip_prefix("Name[").and_then(|k| k.strip_suffix(']'));
                        language.and_then(|l| languages.iter().position(|wanted| wanted == l))
                    };
                    if let Some(rank) = rank.filter(|rank| *rank < best) {
                        best = rank;
                        entry.name = Some(value.into());
                    }
                }
            }
        }
        entry
    }
}

/// The keys and values in the file of an app that are about the app itself.
pub(crate) fn own_lines(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .filter(|(_, value)| !value.is_empty())
}

/// `de_CH.UTF-8` means `de_CH`, or else `de`.
fn languages(locale: &str) -> Vec<String> {
    let locale = locale.split(['.', '@']).next().unwrap_or_default();
    let language = locale.split('_').next().unwrap_or_default();
    let mut found = vec![locale.to_string()];
    if language != locale {
        found.push(language.into());
    }
    found.retain(|l| !l.is_empty() && l != "C" && l != "POSIX");
    found
}

/// A directory of a theme, for icons of about one size.
#[derive(Debug, Clone, PartialEq)]
struct Shelf {
    path: String,
    smallest: u32,
    largest: u32,
}

impl Shelf {
    /// How well this size fits, where less is better. Shrinking an icon looks better than
    /// stretching it.
    fn misfit(&self, size: u32) -> (bool, u32) {
        let missing = size.saturating_sub(self.largest);
        (missing > 0, missing.max(self.smallest.saturating_sub(size)))
    }
}

/// The themes to look in, in order, with their names.
pub(crate) struct Themes(Vec<(String, Theme)>);

/// The file `index.theme`.
#[derive(Debug, Default)]
struct Theme {
    shelves: Vec<Shelf>,
    parents: Vec<String>,
}

impl Theme {
    fn parse(text: &str) -> Self {
        let mut theme = Self::default();
        let mut section = "";
        let mut shelf: Option<(Shelf, bool)> = None;
        let mut size = 0;
        let mut factor = 1;
        // An extra section ends the last one.
        for line in text.lines().map(str::trim).chain(["[]"]) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                if let Some((mut done, scalable)) = shelf.take() {
                    if !scalable {
                        (done.smallest, done.largest) = (size, size);
                    }
                    done.smallest = done.smallest.saturating_mul(factor);
                    done.largest = done.largest.saturating_mul(factor);
                    theme.shelves.push(done);
                }
                section = name;
                (size, factor) = (0, 1);
                if section != "Icon Theme" && is_inside(section) {
                    let shelf_here = Shelf {
                        path: section.into(),
                        smallest: 0,
                        largest: 0,
                    };
                    shelf = Some((shelf_here, false));
                }
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            if section == "Icon Theme" {
                if key == "Inherits" {
                    theme.parents = value.split(',').map(|p| p.trim().into()).collect();
                }
            } else if let Some((shelf, scalable)) = &mut shelf {
                let number = value.parse().unwrap_or(0);
                match key {
                    "Size" => {
                        size = number;
                        if shelf.smallest == 0 {
                            shelf.smallest = number;
                        }
                        if shelf.largest == 0 {
                            shelf.largest = number;
                        }
                    }
                    "MinSize" => shelf.smallest = number,
                    "MaxSize" => shelf.largest = number,
                    "Scale" => factor = number.max(1),
                    "Type" => *scalable = value == "Scalable",
                    _ => {}
                }
            }
        }
        theme
    }

    /// For a theme without that file.
    fn usual() -> Self {
        let sized = USUAL_SIZES.iter().map(|size| Shelf {
            path: format!("{size}x{size}/apps"),
            smallest: *size,
            largest: *size,
        });
        let scalable = Shelf {
            path: "scalable/apps".into(),
            smallest: 1,
            largest: 512,
        };
        Self {
            shelves: sized.chain([scalable]).collect(),
            parents: Vec::new(),
        }
    }
}

/// Whether a name from elsewhere stays below the directory that it is added to.
fn is_inside(name: &str) -> bool {
    let plain = |part| matches!(part, std::path::Component::Normal(_));
    !name.is_empty() && Path::new(name).components().all(plain)
}

/// Whether a name is that of a file, without any directory.
fn is_plain(name: &str) -> bool {
    is_inside(name) && !name.contains('/')
}

fn read(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;

    // Reading from something else, such as a pipe, may never end.
    let about = fs::metadata(path).ok()?;
    if !about.is_file() || about.len() > LARGEST {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::with_capacity(about.len() as usize);
    file.take(LARGEST + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LARGEST).then_some(bytes)
}

pub(crate) fn read_text(path: &Path) -> Option<String> {
    Some(String::from_utf8_lossy(&read(path)?).into_owned())
}

/// Where apps and icons are installed.
#[derive(Debug, Clone)]
pub struct Library {
    /// Directories such as `/usr/share`, best first.
    data: Vec<PathBuf>,
    /// Where the user has settings.
    settings: Option<PathBuf>,
    languages: Vec<String>,
}

impl Library {
    pub(crate) fn new(
        data: Vec<PathBuf>,
        settings: Option<PathBuf>,
        languages: Vec<String>,
    ) -> Self {
        Self {
            data,
            settings,
            languages,
        }
    }

    pub(crate) fn languages(&self) -> &[String] {
        &self.languages
    }

    pub(crate) fn app_dirs(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.data.iter().map(|dir| dir.join("applications"))
    }

    /// The one of this system.
    pub fn system() -> Self {
        let path = |name: &str| {
            let value = env::var_os(name).map(PathBuf::from);
            value.filter(|path| path.is_absolute())
        };
        let home = path("HOME");
        let below_home = |rest: &str| Some(home.as_ref()?.join(rest));
        let own = path("XDG_DATA_HOME").or_else(|| below_home(".local/share"));
        let shared = env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty());
        let shared = shared.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let mut data: Vec<PathBuf> = own.iter().cloned().collect();
        data.extend(env::split_paths(&shared));
        // Flatpak adds these at login, but not every login runs its script.
        data.extend(own.map(|own| own.join("flatpak/exports/share")));
        data.push("/var/lib/flatpak/exports/share".into());
        let mut seen = HashSet::new();
        data.retain(|dir| dir.is_absolute() && seen.insert(dir.clone()));
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty()));
        let settings = path("XDG_CONFIG_HOME").or_else(|| below_home(".config"));
        Self::new(data, settings, languages(&locale.unwrap_or_default()))
    }

    /// What is known about the app that calls itself `app_id`.
    pub fn entry(&self, app_id: &str) -> Entry {
        if !is_plain(app_id) {
            return Entry::default();
        }
        let dirs = || self.app_dirs();
        let parse = |path: &Path| Some(Entry::parse(&read_text(path)?, &self.languages));
        let exact = dirs().find_map(|dir| parse(&dir.join(format!("{app_id}.desktop"))));
        if let Some(entry) = exact {
            return entry;
        }
        // Not every app gets its own name right.
        let is_it = |name: &Option<String>| {
            let name = name.as_deref();
            name.is_some_and(|name| name.eq_ignore_ascii_case(app_id))
        };
        let (mut by_class, mut by_program) = (None, None);
        for file in dirs().filter_map(|dir| fs::read_dir(dir).ok()).flatten() {
            let Ok(path) = file.map(|file| file.path()) else {
                continue;
            };
            if path.extension().is_none_or(|e| e != "desktop") {
                continue;
            }
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            if stem.eq_ignore_ascii_case(app_id) {
                return parse(&path).unwrap_or_default();
            }
            if by_class.is_some() {
                continue;
            }
            match parse(&path) {
                Some(entry) if is_it(&entry.class) => by_class = Some(entry),
                Some(entry) if by_program.is_none() && is_it(&entry.program) => {
                    by_program = Some(entry);
                }
                _ => {}
            }
        }
        by_class.or(by_program).unwrap_or_default()
    }

    /// The contents of the icon file for an app, and whether it is an SVG.
    pub(crate) fn icon(
        &self,
        app_id: &str,
        entry: &Entry,
        themes: &Themes,
        size: u32,
    ) -> Option<(Vec<u8>, bool)> {
        let names = [entry.icon.as_deref(), Some(app_id), Some(FALLBACK_ICON)];
        names.into_iter().flatten().find_map(|name| {
            let path = if name.starts_with('/') && entry.icon.as_deref() == Some(name) {
                PathBuf::from(name)
            } else {
                self.find(name, themes, size)?
            };
            let svg = path.extension().is_some_and(|e| e == "svg");
            Some((read(&path)?, svg))
        })
    }

    /// The same for an icon that does not belong to an app. `dir` can have it as well.
    pub(crate) fn other_icon(
        &self,
        name: &str,
        dir: &str,
        themes: &Themes,
        size: u32,
    ) -> Option<(Vec<u8>, bool)> {
        let is_svg = |path: &Path| path.extension().is_some_and(|e| e == "svg");
        if name.starts_with('/') {
            let path = Path::new(name);
            return Some((read(path)?, is_svg(path)));
        }
        if !is_plain(name) {
            return None;
        }
        let own = Some(Path::new(dir)).filter(|dir| dir.is_absolute());
        let own = own.and_then(|dir| {
            let files = ["svg", "png"].map(|kind| dir.join(format!("{name}.{kind}")));
            files.into_iter().find(|path| path.is_file())
        });
        let path = own.or_else(|| self.find(name, themes, size))?;
        Some((read(&path)?, is_svg(&path)))
    }

    /// The theme that is set for GTK apps.
    fn gtk_theme(&self) -> Option<String> {
        let settings = self.settings.as_ref()?;
        ["gtk-4.0", "gtk-3.0"].iter().find_map(|version| {
            let text = read_text(&settings.join(version).join("settings.ini"))?;
            let (_, theme) = text
                .lines()
                .filter_map(|line| line.split_once('='))
                .find(|(key, _)| key.trim() == "gtk-icon-theme-name")?;
            Some(theme.trim().trim_matches('"').to_string())
        })
    }

    /// Where to look for icons. `first` may be empty for the theme that GTK apps use.
    pub(crate) fn themes(&self, first: &str) -> Themes {
        let first = Some(first.to_string()).filter(|name| !name.is_empty());
        let mut names: Vec<String> = first.or_else(|| self.gtk_theme()).into_iter().collect();
        let mut themes: Vec<(String, Theme)> = Vec::new();
        let mut fallbacks = FALLBACK_THEMES.iter();
        loop {
            // Those that a theme builds on come before the fallbacks.
            let next = if names.is_empty() {
                fallbacks.next().map(|name| name.to_string())
            } else {
                Some(names.remove(0))
            };
            let Some(name) = next else {
                return Themes(themes);
            };
            if !is_plain(&name) || themes.iter().any(|(known, _)| *known == name) {
                continue;
            }
            let index = Path::new(&name).join("index.theme");
            let theme = self
                .icon_dirs()
                .find_map(|dir| read_text(&dir.join(&index)));
            let theme = theme.map_or_else(Theme::usual, |text| Theme::parse(&text));
            // `hicolor` stays behind everything that is more particular.
            let parents = theme.parents.iter().filter(|p| *p != FALLBACK_THEMES[0]);
            names.extend(parents.cloned());
            themes.push((name, theme));
        }
    }

    fn icon_dirs(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.data.iter().map(|dir| dir.join("icons"))
    }

    fn find(&self, name: &str, themes: &Themes, size: u32) -> Option<PathBuf> {
        if !is_plain(name) {
            return None;
        }
        let files = [format!("{name}.svg"), format!("{name}.png")];
        let in_theme = |(theme, index): &(String, Theme)| {
            let mut shelves: Vec<_> = index.shelves.iter().collect();
            shelves.sort_by_key(|shelf| shelf.misfit(size));
            shelves.into_iter().find_map(|shelf| {
                let places = self
                    .icon_dirs()
                    .map(|dir| dir.join(theme).join(&shelf.path));
                places
                    .flat_map(|place| files.iter().map(move |file| place.join(file)))
                    .find(|path| path.is_file())
            })
        };
        let loose = || {
            let dirs = self.data.iter().map(|dir| dir.join("pixmaps"));
            dirs.flat_map(|dir| files.iter().map(move |file| dir.join(file)))
                .find(|path| path.is_file())
        };
        themes.0.iter().find_map(in_theme).or_else(loose)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAPS: &str = "[Desktop Entry]\nName=Maps\nName[de]=Karten\nName[de_CH]=Charte\n\
        Icon=maps-icon\nStartupWMClass=Org.Maps\nExec=/usr/bin/gnome-maps %U\n\n[Desktop Action new]\nName=New Window\n";

    fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn library(dir: &Path) -> Library {
        Library {
            data: vec![dir.join("own"), dir.join("shared")],
            settings: Some(dir.join("settings")),
            languages: Vec::new(),
        }
    }

    #[test]
    fn names_follow_the_language() {
        for (locale, name) in [
            ("de_CH.UTF-8", "Charte"),
            ("de_AT.UTF-8", "Karten"),
            ("fr_FR", "Maps"),
            ("C.UTF-8", "Maps"),
            ("", "Maps"),
        ] {
            let entry = Entry::parse(MAPS, &languages(locale));
            assert_eq!(entry.name.as_deref(), Some(name), "{locale}");
            assert_eq!(entry.icon.as_deref(), Some("maps-icon"));
        }
    }

    #[test]
    fn apps_are_found_by_file_name_or_class() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(dir.path());
        write(dir.path(), "shared/applications/maps.desktop", MAPS);
        for app_id in ["maps", "MAPS", "org.maps", "gnome-maps"] {
            assert_eq!(library.entry(app_id).name.as_deref(), Some("Maps"));
        }
        for app_id in ["", "map", "../applications/maps", "/maps", ".."] {
            assert_eq!(library.entry(app_id), Entry::default(), "{app_id}");
        }
        // The user's own files go first.
        let own = "[Desktop Entry]\nName=My Maps";
        write(dir.path(), "own/applications/maps.desktop", own);
        assert_eq!(library.entry("maps").name.as_deref(), Some("My Maps"));
    }

    #[test]
    fn icons_come_from_the_theme_in_the_best_size() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(dir.path());
        let entry = Entry::parse(MAPS, &[]);
        let icon = |theme: &str, size| {
            let icon = library.icon("maps", &entry, &library.themes(theme), size);
            icon.map(|(bytes, svg)| (String::from_utf8(bytes).unwrap(), svg))
        };
        let is = |text: &str, svg| Some((text.to_string(), svg));
        assert_eq!(icon("", 48), None);

        write(dir.path(), "shared/pixmaps/maps-icon.png", "loose");
        assert_eq!(icon("", 48), is("loose", false));
        // Without an index, the usual directories count.
        for size in ["32x32", "128x128"] {
            let path = format!("shared/icons/hicolor/{size}/apps/maps-icon.png");
            write(dir.path(), &path, size);
        }
        assert_eq!(icon("", 24), is("32x32", false));
        assert_eq!(icon("", 48), is("128x128", false));
        assert_eq!(icon("", 512), is("128x128", false));

        let index = "[Icon Theme]\nInherits=base,hicolor\n[24/apps]\nSize=24\n";
        write(dir.path(), "own/icons/pretty/index.theme", index);
        let base = "[Icon Theme]\n[any]\nSize=64\nMinSize=8\nMaxSize=512\nType=Scalable\n\
            [../../..]\nSize=48\n";
        write(dir.path(), "shared/icons/base/index.theme", base);
        write(dir.path(), "shared/icons/base/any/maps-icon.svg", "base");
        assert_eq!(icon("pretty", 48), is("base", true));
        write(
            dir.path(),
            "shared/icons/pretty/24/apps/maps-icon.png",
            "24",
        );
        assert_eq!(icon("pretty", 48), is("24", false));
        // The one that GTK is set to is the default.
        let gtk = "[Settings]\ngtk-icon-theme-name=pretty\n";
        write(dir.path(), "settings/gtk-3.0/settings.ini", gtk);
        assert_eq!(icon("", 48), is("24", false));

        // Something else has none, but there is a general one.
        let other = library.icon("other", &Entry::default(), &library.themes(""), 48);
        assert_eq!(other, None);
        let general = "shared/icons/base/any/application-x-executable.svg";
        write(dir.path(), general, "general");
        let other = library.icon("other", &Entry::default(), &library.themes(""), 48);
        assert_eq!(other, Some((b"general".to_vec(), true)));
    }

    #[test]
    fn read_ignores_directories_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None);

        let ok = dir.path().join("ok");
        fs::write(&ok, vec![1; LARGEST as usize]).unwrap();
        assert_eq!(read(&ok).map(|bytes| bytes.len()), Some(LARGEST as usize));

        let too_large = dir.path().join("too_large");
        fs::write(&too_large, vec![1; LARGEST as usize + 1]).unwrap();
        assert_eq!(read(&too_large), None);
    }
}
