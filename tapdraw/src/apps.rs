//! Lists the apps that are installed, and says how to start them.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::icons::{own_lines, read_text, Entry, Library};

/// Directories in directories are only looked at this far down.
const DEEPEST: usize = 6;

/// An app that can be started.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    /// The name of its file without the end, which most apps give their windows as well.
    pub id: String,
    pub name: String,
    /// What else it can be found by: what kind of app it is, and keywords.
    pub words: String,
    /// The kinds of app that it is, each with a semicolon after it.
    pub categories: String,
    /// What its windows may be called instead.
    pub class: Option<String>,
    /// The program and what to tell it.
    pub command: Vec<String>,
    /// It is for a terminal.
    pub terminal: bool,
    /// Where to start it, if that matters.
    pub dir: Option<PathBuf>,
}

impl App {
    /// Whether a window that says that it is from `app_id` is from this app.
    pub fn is_called(&self, app_id: &str) -> bool {
        let class = self.class.as_deref().unwrap_or_default();
        let is_it = |name: &str| !name.is_empty() && name.eq_ignore_ascii_case(app_id);
        is_it(&self.id) || is_it(class)
    }
}

/// What one of these files says, for a desktop that calls itself by one of `desktops`.
/// `None` if it is not an app to show in a list.
fn parse(id: &str, path: &Path, text: &str, library: &Library, desktops: &[&str]) -> Option<App> {
    let name = Entry::parse(text, library.languages()).name?;
    let mut app = App {
        id: id.into(),
        name,
        ..App::default()
    };
    let mut exec = None;
    let mut is_app = false;
    let is_ours = |value: &str| value.split(';').any(|name| desktops.contains(&name));
    for (key, value) in own_lines(text) {
        let is_true = value == "true";
        match key {
            "Type" => is_app = value == "Application",
            "Hidden" | "NoDisplay" if is_true => return None,
            "OnlyShowIn" if !is_ours(value) => return None,
            "NotShowIn" if is_ours(value) => return None,
            "TryExec" if !is_installed(value) => return None,
            "Terminal" => app.terminal = is_true,
            "Path" => app.dir = Some(value.into()).filter(|path: &PathBuf| path.is_absolute()),
            "Exec" => exec = Some(value),
            "Categories" => app.categories = value.into(),
            "StartupWMClass" => app.class = Some(value.into()),
            _ => {
                let key = key.split('[').next().unwrap_or_default();
                if ["GenericName", "Keywords"].contains(&key) {
                    app.words.extend([value, ";"]);
                }
            }
        }
    }
    app.command = command(exec?, &app.name, path)?;
    is_app.then_some(app)
}

/// Whether this program is there, by its name or its path.
fn is_installed(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    let path = env::var_os("PATH").unwrap_or_default();
    let found = env::split_paths(&path).any(|dir| dir.join(program).is_file());
    found
}

/// Take the value of `Exec` apart, without the places for files to open.
fn command(exec: &str, name: &str, path: &Path) -> Option<Vec<String>> {
    // The file has its own way to write some characters, before the quotes count.
    let mut text = String::new();
    let mut letters = exec.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '\\' => match letters.next()? {
                's' => text.push(' '),
                'n' => text.push('\n'),
                't' => text.push('\t'),
                'r' => text.push('\r'),
                '\\' => text.push('\\'),
                other => text.extend(['\\', other]),
            },
            letter => text.push(letter),
        }
    }
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut is_quoted = false;
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                is_quoted = !is_quoted;
                word.get_or_insert_default();
            }
            '\\' if is_quoted => word.get_or_insert_default().push(letters.next()?),
            ' ' | '\t' | '\n' if !is_quoted => words.extend(word.take()),
            '%' => match letters.next()? {
                '%' => word.get_or_insert_default().push('%'),
                'c' => word.get_or_insert_default().push_str(name),
                'k' => word
                    .get_or_insert_default()
                    .push_str(&path.to_string_lossy()),
                _ => {}
            },
            letter => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    let is_whole = !is_quoted && words.first().is_some_and(|program| !program.is_empty());
    is_whole.then_some(words)
}

/// All files of apps below `dir`, with what the apps are called.
fn files(dir: &Path, before: &str, depth: usize, found: &mut Vec<(String, PathBuf)>) {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    for path in entries.map(|entry| entry.path()) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Some(name) = name.strip_suffix(".desktop") {
            found.push((format!("{before}{name}"), path));
        } else if depth < DEEPEST && path.is_dir() {
            files(&path, &format!("{before}{name}-"), depth + 1, found);
        }
    }
}

impl Library {
    /// One that only looks in these directories, best first.
    pub fn of(data: Vec<PathBuf>) -> Self {
        Self::new(data, None, Vec::new())
    }

    /// All apps to choose from, by their names.
    pub fn apps(&self) -> Vec<App> {
        let desktops = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let desktops: Vec<&str> = desktops
            .split(':')
            .filter(|name| !name.is_empty())
            .collect();
        let found = self.app_files().into_iter();
        let mut apps: Vec<App> = found
            .filter_map(|(id, path)| parse(&id, &path, &read_text(&path)?, self, &desktops))
            .collect();
        apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        apps
    }

    /// The files of all apps, with what these are called. One in a better place counts, even if
    /// that only hides the app.
    fn app_files(&self) -> Vec<(String, PathBuf)> {
        let mut found = Vec::new();
        for dir in self.app_dirs() {
            files(&dir, "", 0, &mut found);
        }
        let mut seen = HashSet::new();
        found.retain(|(id, _)| seen.insert(id.clone()));
        found
    }

    /// Whether windows that say that they are from `app_id` are those of a terminal. This counts
    /// apps that are not in a list as well.
    pub fn is_terminal(&self, app_id: &str) -> bool {
        self.app_files().into_iter().any(|(id, path)| {
            let text = read_text(&path).unwrap_or_default();
            let is_kind = |value: &str| value.split(';').any(|kind| kind == "TerminalEmulator");
            let mut app = App {
                id,
                ..App::default()
            };
            let mut is_terminal = false;
            for (key, value) in own_lines(&text) {
                match key {
                    "Categories" => is_terminal = is_kind(value),
                    "StartupWMClass" => app.class = Some(value.into()),
                    _ => {}
                }
            }
            is_terminal && app.is_called(app_id)
        })
    }

    /// Changes when apps come or go, for telling whether to look again.
    pub fn apps_changed(&self) -> Vec<Option<SystemTime>> {
        self.app_dirs()
            .map(|dir| fs::metadata(dir).ok()?.modified().ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken_apart(exec: &str) -> Option<Vec<String>> {
        command(exec, "My App", Path::new("/a/b.desktop"))
    }

    #[test]
    fn commands_are_taken_apart_as_the_standard_says() {
        for (exec, wanted) in [
            ("firefox %u", &["firefox"][..]),
            ("app --open=%F -x", &["app", "--open=", "-x"]),
            (
                r#""/opt/My App/run" --name %c"#,
                &["/opt/My App/run", "--name", "My App"],
            ),
            (
                r#"sh -c "echo \\"a b\\" \\$HOME""#,
                &["sh", "-c", r#"echo "a b" $HOME"#],
            ),
            ("app 100%% %k \"\"", &["app", "100%", "/a/b.desktop", ""]),
            (r"app a\sb", &["app", "a", "b"]),
        ] {
            assert_eq!(taken_apart(exec).unwrap(), wanted, "{exec}");
        }
        for exec in ["", "  ", "app \"open", "app %", "\"\" x"] {
            assert_eq!(taken_apart(exec), None, "{exec}");
        }
    }

    fn write(base: &Path, name: &str, rest: &str) {
        let path = base.join("applications").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = format!("[Desktop Entry]\nType=Application\nExec=run\n{rest}\n");
        fs::write(path, text).unwrap();
    }

    #[test]
    fn terminals_say_what_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let (own, shared) = (dir.path().join("own"), dir.path().join("shared"));
        let kinds = "Name=x\nCategories=System;TerminalEmulator;";
        write(&shared, "foot.desktop", kinds);
        write(
            &shared,
            "hidden.desktop",
            &format!("{kinds}\nNoDisplay=true"),
        );
        write(
            &shared,
            "x.desktop",
            &format!("{kinds}\nStartupWMClass=Term"),
        );
        write(
            &shared,
            "editor.desktop",
            "Name=TerminalEmulator\nCategories=Development;",
        );
        write(&shared, "own.desktop", kinds);
        write(&own, "own.desktop", "Name=x\nCategories=Office;");
        let library = Library::of(vec![own, shared]);
        for (app_id, wanted) in [
            ("foot", true),
            ("Foot", true),
            ("hidden", true),
            ("term", true),
            ("editor", false),
            ("own", false),
            ("unknown", false),
            ("", false),
        ] {
            assert_eq!(library.is_terminal(app_id), wanted, "{app_id}");
        }
    }

    #[test]
    fn the_list_has_what_people_can_start() {
        let dir = tempfile::tempdir().unwrap();
        let (own, shared) = (dir.path().join("own"), dir.path().join("shared"));
        write(
            &shared,
            "b.desktop",
            "Name=beta\nKeywords=Mail;Post;\nCategories=Network;Email;\nStartupWMClass=Beta Mail\n[Other]\nHidden=true",
        );
        write(&shared, "a.desktop", "Name=Alpha\nTerminal=true");
        write(&shared, "kde/c.desktop", "Name=Gamma");
        write(&shared, "gone.desktop", "Name=Gone");
        write(&own, "gone.desktop", "Name=Gone\nHidden=true");
        write(&shared, "no.desktop", "Name=No\nNoDisplay=true");
        write(&shared, "only.desktop", "Name=Only\nOnlyShowIn=Elsewhere;");
        write(&shared, "try.desktop", "Name=Try\nTryExec=surely-not-there");
        write(&shared, "link.desktop", "Name=Link\nType=Link");
        write(&shared, "nameless.desktop", "Icon=x");
        let library = Library::of(vec![own.clone(), shared]);
        let before = library.apps_changed();
        let apps = library.apps();
        let ids: Vec<&str> = apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "kde-c"]);
        assert!(apps[0].terminal && !apps[1].terminal);
        assert_eq!(apps[1].words, "Mail;Post;;");
        assert_eq!(apps[1].categories, "Network;Email;");
        assert!(apps[1].is_called("B") && apps[1].is_called("beta mail"));
        assert!(!apps[0].is_called("b") && !apps[0].is_called(""));
        assert_eq!(library.apps_changed(), before);
    }
}
