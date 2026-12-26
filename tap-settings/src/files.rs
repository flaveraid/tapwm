//! The settings files of the three programs. Only what is changed here changes in them, so that
//! comments and everything else in them stay as they are.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};

use crate::gestures::{Doing, Slot};

/// The program that a setting is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Tapwm,
    Shell,
    Keyboard,
}

impl Which {
    pub const ALL: [Self; 3] = [Self::Tapwm, Self::Shell, Self::Keyboard];

    pub fn name(self) -> &'static str {
        match self {
            Self::Tapwm => "tapwm",
            Self::Shell => "tap-shell",
            Self::Keyboard => "tapboard",
        }
    }

    fn defaults(self) -> &'static str {
        match self {
            Self::Tapwm => include_str!("../../assets/config.toml"),
            Self::Shell => tap_shell::config::DEFAULT,
            Self::Keyboard => include_str!("../../tapboard/assets/config.toml"),
        }
    }
}

/// What a setting is set to.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Bool(bool),
    Number(f64),
    Text(String),
}

impl Val {
    fn read(item: &Item) -> Option<Self> {
        match item.as_value()? {
            Value::Boolean(value) => Some(Self::Bool(*value.value())),
            Value::Integer(value) => Some(Self::Number(*value.value() as f64)),
            Value::Float(value) => Some(Self::Number(*value.value())),
            Value::String(value) => Some(Self::Text(value.value().clone())),
            _ => None,
        }
    }

    /// Some numbers have to be whole ones, and those are written without a point.
    fn write(&self) -> Value {
        match self {
            Self::Bool(value) => (*value).into(),
            Self::Number(value) if value.fract() == 0.0 => (*value as i64).into(),
            Self::Number(value) => (*value).into(),
            Self::Text(value) => value.as_str().into(),
        }
    }
}

/// What a value is called now, if it comes from an older file.
fn renamed(which: Which, key: &str, value: Val) -> Val {
    let new = match (which, key, &value) {
        (Which::Tapwm, "on-screen-keyboard-auto", Val::Bool(true)) => "auto",
        (Which::Tapwm, "on-screen-keyboard-auto", Val::Bool(false)) => "never",
        (Which::Tapwm, "on-screen-keyboard-auto", Val::Text(old)) if old == "text-fields" => "tap",
        _ => return value,
    };
    Val::Text(new.into())
}

struct File {
    path: PathBuf,
    doc: DocumentMut,
    defaults: DocumentMut,
    /// Why the file cannot be used.
    problem: Option<String>,
}

impl File {
    fn new(which: Which, base: &Path) -> Self {
        let defaults = which.defaults().parse();
        let mut file = Self {
            path: base.join(which.name()).join("config.toml"),
            doc: DocumentMut::new(),
            defaults: defaults.expect("the built-in settings are valid"),
            problem: None,
        };
        file.load();
        file
    }

    fn load(&mut self) {
        let text = match fs::read_to_string(&self.path) {
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
            text => text.map_err(|err| err.to_string()),
        };
        let doc = text.and_then(|text| {
            let doc = text.parse::<DocumentMut>();
            doc.map_err(|err| err.to_string())
        });
        (self.doc, self.problem) = match doc {
            Ok(doc) => (doc, None),
            Err(problem) => (DocumentMut::new(), Some(problem)),
        };
    }

    /// Change the file. It is read again first, so that nothing is lost that something else has
    /// written to it meanwhile.
    fn edit(
        &mut self,
        change: impl FnOnce(&mut DocumentMut) -> Result<(), String>,
    ) -> Result<(), String> {
        self.load();
        if self.problem.is_some() {
            return Err(format!("There is a mistake in {}", self.path.display()));
        }
        let before = self.doc.to_string();
        let result = change(&mut self.doc);
        let text = self.doc.to_string();
        let result = result.and_then(|()| {
            if text == before {
                return Ok(());
            }
            save(&self.path, &text).map_err(|err| format!("{}: {err}", self.path.display()))
        });
        if result.is_err() {
            self.load();
        }
        result
    }
}

/// Replace a file as a whole, so that nobody ever reads half of it.
pub fn save(path: &Path, text: &str) -> std::io::Result<()> {
    // Some people keep their settings elsewhere, with a link to them here.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let new = dir.join(format!(".tap-settings-{}", std::process::id()));
    let written = fs::write(&new, text).and_then(|()| {
        if let Ok(about) = fs::metadata(&path) {
            fs::set_permissions(&new, about.permissions())?;
        }
        fs::rename(&new, &path)
    });
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}

fn find<'a>(doc: &'a DocumentMut, key: &str) -> Option<&'a Item> {
    let mut item = doc.as_item();
    for part in key.split('.') {
        item = item.as_table_like()?.get(part)?;
    }
    Some(item)
}

/// The table that a setting is in, which is added if it is missing, and its name there.
fn table_of<'a, 'b>(
    doc: &'a mut DocumentMut,
    key: &'b str,
) -> Result<(&'a mut dyn TableLike, &'b str), String> {
    let mut parts: Vec<&str> = key.split('.').collect();
    let name = parts.pop().unwrap_or_default();
    let mut table: &mut dyn TableLike = doc.as_table_mut();
    for part in parts {
        let new = || {
            let mut table = Table::new();
            // Without settings of its own, it needs no line for itself.
            table.set_implicit(true);
            Item::Table(table)
        };
        let item = table.entry(part).or_insert_with(new);
        let found = item.as_table_like_mut();
        table = found.ok_or(format!("{part} in the settings file is not a table"))?;
    }
    Ok((table, name))
}

/// Set something and keep the comment behind it.
fn put(table: &mut dyn TableLike, name: &str, mut value: Value) {
    match table.get_mut(name) {
        Some(Item::Value(old)) => {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        _ => {
            table.insert(name, Item::Value(value));
        }
    }
}

pub struct Files {
    pub base: PathBuf,
    files: [File; 3],
}

impl Files {
    /// `base` is the directory with those of all programs, such as `~/.config`.
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.to_path_buf(),
            files: Which::ALL.map(|which| File::new(which, base)),
        }
    }

    pub fn reload(&mut self) {
        self.files.iter_mut().for_each(File::load);
    }

    fn file(&self, which: Which) -> &File {
        &self.files[which as usize]
    }

    fn file_mut(&mut self, which: Which) -> &mut File {
        &mut self.files[which as usize]
    }

    pub fn dir(&self, which: Which) -> PathBuf {
        self.base.join(which.name())
    }

    /// Files that cannot be used, and why.
    pub fn problems(&self) -> impl Iterator<Item = (&Path, &str)> {
        let problem = |file: &'_ File| file.problem.is_some();
        let broken = self.files.iter().filter(move |file| problem(file));
        broken.map(|file| (&*file.path, file.problem.as_deref().unwrap_or_default()))
    }

    /// What a setting is set to, or its default. A key is a name with those of its tables in
    /// front, such as `touchpad.tap-to-click`.
    pub fn get(&self, which: Which, key: &str) -> Option<Val> {
        let file = self.file(which);
        let own = find(&file.doc, key).and_then(Val::read);
        let own = own.map(|value| renamed(which, key, value));
        own.or_else(|| self.default(which, key))
    }

    pub fn default(&self, which: Which, key: &str) -> Option<Val> {
        find(&self.file(which).defaults, key).and_then(Val::read)
    }

    /// Change a setting. Without a value, it is left to the program again.
    pub fn set(&mut self, which: Which, key: &str, value: Option<&Val>) -> Result<(), String> {
        let default = self.default(which, key);
        self.file_mut(which).edit(|doc| {
            let is_there = find(doc, key).is_some();
            let old = find(doc, key).and_then(Val::read);
            // What is not in the file is the default.
            let now = if is_there { old } else { default };
            match value {
                None if is_there => {
                    let (table, name) = table_of(doc, key)?;
                    table.remove(name);
                }
                Some(value) if now.as_ref() != Some(value) => {
                    let (table, name) = table_of(doc, key)?;
                    put(table, name, value.write());
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// Texts in a list, such as `startup`.
    pub fn list(&self, which: Which, key: &str) -> Vec<String> {
        let list = find(&self.file(which).doc, key).and_then(Item::as_array);
        let texts = list.into_iter().flatten();
        texts
            .map(|text| text.as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn edit_list(
        &mut self,
        which: Which,
        key: &str,
        change: impl FnOnce(&mut Array),
    ) -> Result<(), String> {
        self.file_mut(which).edit(|doc| {
            let (table, name) = table_of(doc, key)?;
            let item = table
                .entry(name)
                .or_insert_with(|| Item::Value(Array::new().into()));
            change(item.as_array_mut().ok_or(format!("{key} is not a list"))?);
            Ok(())
        })
    }

    pub fn add_to_list(&mut self, which: Which, key: &str, text: &str) -> Result<(), String> {
        self.edit_list(which, key, |list| {
            let mut value = Value::from(text);
            let last = list
                .iter()
                .last()
                .map(|last| last.decor().prefix().cloned());
            match last.flatten() {
                // Below the others if each has a line, but without their comments.
                Some(prefix) => {
                    let prefix = prefix.as_str().unwrap_or(" ");
                    let line = prefix.rfind('\n').map_or(prefix, |at| &prefix[at..]);
                    value.decor_mut().set_prefix(line);
                    list.push_formatted(value);
                }
                None => list.push(value),
            }
        })
    }

    /// Take out the texts that `goes` says.
    pub fn remove_from_list(
        &mut self,
        which: Which,
        key: &str,
        goes: impl Fn(&str) -> bool,
    ) -> Result<(), String> {
        if !self.list(which, key).iter().any(|text| goes(text)) {
            return Ok(());
        }
        self.edit_list(which, key, |list| {
            let at = |list: &Array| {
                let mut texts = list.iter();
                texts.position(|value| value.as_str().is_some_and(&goes))
            };
            while let Some(index) = at(list) {
                take(list, index);
            }
        })
    }

    /// Take out one that is at this place, unless the list has changed meanwhile.
    pub fn remove_startup(&mut self, index: usize, command: &str) -> Result<(), String> {
        self.edit_list(Which::Tapwm, "startup", |list| {
            if list.get(index).and_then(Value::as_str) == Some(command) {
                take(list, index);
            }
        })
    }

    /// Those of the defaults do again what they did, and the ones that were added do nothing.
    pub fn reset_gestures(&mut self) -> Result<(), String> {
        let wanted = self.default_gestures();
        self.reload();
        for (slot, _) in self.gestures() {
            // Those in regions are not on the page as a matter of course, so they stay.
            if slot.region.is_some() {
                continue;
            }
            let doing = wanted.iter().find(|(known, _)| *known == slot);
            let doing = doing.map_or(Doing::nothing(), |(_, doing)| doing.clone());
            self.set_gesture(&slot, &doing)?;
        }
        Ok(())
    }

    /// All gestures that do something or were turned off, the defaults first.
    pub fn gestures(&self) -> Vec<(Slot, Doing)> {
        let file = self.file(Which::Tapwm);
        gestures_in(&[&file.defaults, &file.doc])
    }

    /// Those that do something without any settings.
    pub fn default_gestures(&self) -> Vec<(Slot, Doing)> {
        gestures_in(&[&self.file(Which::Tapwm).defaults])
    }

    pub fn set_gesture(&mut self, slot: &Slot, doing: &Doing) -> Result<(), String> {
        let now = |files: &Self| {
            let all = files.gestures();
            let found = all.into_iter().find(|(known, _)| known == slot);
            found.map_or(Doing::nothing(), |(_, doing)| doing)
        };
        self.file_mut(Which::Tapwm).load();
        if now(self) == *doing {
            return Ok(());
        }
        self.file_mut(Which::Tapwm).edit(|doc| {
            let item = doc
                .entry("gesture")
                .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
            if !item.is_array_of_tables() {
                // They can be in one line as well.
                let old = std::mem::take(item);
                let tables = old.into_array_of_tables();
                *item = Item::ArrayOfTables(tables.map_err(|_| "gesture is not a list")?);
            }
            let tables = item.as_array_of_tables_mut().expect("it is one now");
            let is_it = |table: &Table| Slot::read(table).is_some_and(|(known, _)| known == *slot);
            // The last one counts.
            let found = tables.iter().enumerate().filter(|(_, table)| is_it(table));
            let index = found.map(|(index, _)| index).last();
            let table = match index {
                Some(index) => tables.get_mut(index).expect("it was found there"),
                None => {
                    tables.push(slot.table());
                    let last = tables.len() - 1;
                    tables.get_mut(last).expect("it was just added")
                }
            };
            let (name, other, value) = match doing {
                Doing::Action(action) => ("action", "run", action),
                Doing::Run(command) => ("run", "action", command),
            };
            table.remove(other);
            put(table, name, value.as_str().into());
            Ok(())
        })
    }
}

/// Remove something from a list. What comes first now goes where that was.
fn take(list: &mut Array, index: usize) {
    let taken = list.remove(index);
    let Some(first) = list.get_mut(0).filter(|_| index == 0) else {
        return;
    };
    let own = first.decor().prefix().and_then(|own| own.as_str());
    // If it has comments of its own, they stay with it.
    if own.is_none_or(|own| own.trim().is_empty()) {
        let prefix = taken.decor().prefix().and_then(|prefix| prefix.as_str());
        let prefix = prefix.map_or("", |prefix| {
            prefix.rfind('\n').map_or(prefix, |at| &prefix[at..])
        });
        first.decor_mut().set_prefix(prefix);
    }
}

/// The gestures in some files. The later ones go on top of the others.
fn gestures_in(docs: &[&DocumentMut]) -> Vec<(Slot, Doing)> {
    let mut all: Vec<(Slot, Doing)> = Vec::new();
    for doc in docs {
        let found = tables(doc.get("gesture"));
        for (slot, doing) in found.into_iter().filter_map(Slot::read) {
            match all.iter_mut().find(|(known, _)| *known == slot) {
                Some((_, known)) => *known = doing,
                None => all.push((slot, doing)),
            }
        }
    }
    all
}

fn tables(item: Option<&Item>) -> Vec<&dyn TableLike> {
    match item {
        Some(Item::ArrayOfTables(tables)) => tables.iter().map(|t| t as &dyn TableLike).collect(),
        Some(Item::Value(Value::Array(array))) => {
            let tables = array.iter().filter_map(Value::as_inline_table);
            tables.map(|t| t as &dyn TableLike).collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(text: &str) -> (tempfile::TempDir, Files, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tapwm/config.toml");
        if !text.is_empty() {
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
        }
        let files = Files::new(dir.path());
        (dir, files, path)
    }

    const TAPWM: Which = Which::Tapwm;

    #[test]
    fn a_change_leaves_the_rest_of_the_file_alone() {
        let text = "# Mine\nterminal = 'kitty' # the best\n\n[touchpad]\n# slow\n\
                    pointer-speed = 0.5  # half\n\n[[region]]\nname = 'a'\n";
        let (_dir, mut files, path) = files(text);
        let speed = "touchpad.pointer-speed";
        assert_eq!(files.get(TAPWM, speed), Some(Val::Number(0.5)));
        files.set(TAPWM, speed, Some(&Val::Number(-0.2))).unwrap();
        let text = text.replace("0.5", "-0.2");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        files
            .set(TAPWM, "separator-width", Some(&Val::Number(4.0)))
            .unwrap();
        let text = text.replace("the best\n", "the best\nseparator-width = 4\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn defaults_are_only_written_over_something_else() {
        let (_dir, mut files, path) = files("");
        let key = "animations.window-open.style";
        let zoom = Val::Text("zoom".into());
        assert_eq!(files.get(TAPWM, key), Some(zoom.clone()));
        files.set(TAPWM, key, Some(&zoom)).unwrap();
        assert!(!path.exists());
        files
            .set(TAPWM, key, Some(&Val::Text("fade".into())))
            .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, "[animations.window-open]\nstyle = \"fade\"\n");
        files.set(TAPWM, key, Some(&zoom)).unwrap();
        assert_eq!(files.get(TAPWM, key), Some(zoom));
        files.set(TAPWM, "scale", Some(&Val::Number(2.0))).unwrap();
        files.set(TAPWM, "scale", None).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("scale"));
    }

    #[test]
    fn values_of_older_files_are_understood() {
        let key = "on-screen-keyboard-auto";
        for (old, new) in [
            ("true", "auto"),
            ("false", "never"),
            ("'text-fields'", "tap"),
        ] {
            let (_dir, files, _) = files(&format!("{key} = {old}\n"));
            assert_eq!(files.get(TAPWM, key), Some(Val::Text(new.into())));
        }
    }

    #[test]
    fn a_file_with_a_mistake_is_not_touched() {
        let (_dir, mut files, path) = files("terminal = \n");
        assert_eq!(files.problems().count(), 1);
        let foot = Val::Text("kitty".into());
        assert!(files.set(TAPWM, "terminal", Some(&foot)).is_err());
        assert!(files.add_to_list(TAPWM, "startup", "x").is_err());
        assert!(files
            .set_gesture(&Slot::anywhere(3, "tap", ""), &Doing::Run("x".into()))
            .is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "terminal = \n");
        // Something else fixes it, and changes something meanwhile.
        fs::write(&path, "launcher = 'x'\n").unwrap();
        files.set(TAPWM, "terminal", Some(&foot)).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, "launcher = 'x'\nterminal = \"kitty\"\n");
    }

    #[test]
    fn links_to_settings_elsewhere_stay_links() {
        let (dir, mut files, path) = files("");
        let real = dir.path().join("real.toml");
        fs::write(&real, "scale = 1\n").unwrap();
        fs::create_dir(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        files.set(TAPWM, "scale", Some(&Val::Number(2.0))).unwrap();
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "scale = 2\n");
    }

    #[test]
    fn lists_keep_their_form() {
        let text = "startup = [\n    # the bar\n    \"tap-shell\",\n    \"mako\",\n]\n";
        let (_dir, mut files, path) = files(text);
        files.add_to_list(TAPWM, "startup", "a 'b'").unwrap();
        assert_eq!(files.list(TAPWM, "startup"), ["tap-shell", "mako", "a 'b'"]);
        let now = fs::read_to_string(&path).unwrap();
        assert_eq!(now, text.replace("mako\",\n", "mako\",\n    \"a 'b'\",\n"));
        files
            .remove_from_list(TAPWM, "startup", |text| text == "mako")
            .unwrap();
        assert_eq!(files.list(TAPWM, "startup"), ["tap-shell", "a 'b'"]);
        assert!(fs::read_to_string(&path).unwrap().contains("# the bar"));
    }

    #[test]
    fn a_list_in_one_line_stays_tidy() {
        let (_dir, mut files, path) = files("startup = [\"swaybg -i x\", \"mako\", \"b\"]\n");
        files.remove_startup(0, "mako").unwrap();
        files
            .remove_from_list(TAPWM, "startup", |text| text.starts_with("swaybg"))
            .unwrap();
        let now = fs::read_to_string(&path).unwrap();
        assert_eq!(now, "startup = [\"mako\", \"b\"]\n");
        files.remove_startup(0, "mako").unwrap();
        files.add_to_list(TAPWM, "startup", "c").unwrap();
        assert_eq!(files.list(TAPWM, "startup"), ["b", "c"]);
    }

    #[test]
    fn gestures_go_on_top_of_the_defaults() {
        let text = "[[gesture]] # mine\nfingers = 3\nswipe = 'down'\nrun = 'x' # y\n";
        let (_dir, mut files, path) = files(text);
        let down = Slot::anywhere(3, "swipe", "down");
        let doing = |files: &Files, slot: &Slot| {
            let all = files.gestures();
            all.into_iter().find(|(known, _)| known == slot).unwrap().1
        };
        assert_eq!(doing(&files, &down), Doing::Run("x".into()));
        let overview = Doing::Action("overview".into());
        files.set_gesture(&down, &overview).unwrap();
        assert_eq!(doing(&files, &down), overview);
        let now = fs::read_to_string(&path).unwrap();
        assert!(now.starts_with("[[gesture]] # mine\n") && !now.contains("run"));

        let up = Slot::anywhere(3, "swipe", "up");
        files.set_gesture(&up, &Doing::nothing()).unwrap();
        assert_eq!(doing(&files, &up), Doing::nothing());
        assert_eq!(
            files.gestures().len(),
            Files::new(Path::new("/nowhere")).gestures().len()
        );
    }

    #[test]
    fn gestures_go_back_to_the_defaults() {
        let (_dir, mut files, _) = files("");
        let defaults = files.gestures();
        let run = Doing::Run("x".into());
        let new = Slot::anywhere(3, "tap", "");
        let known = Slot::anywhere(3, "swipe", "down");
        let corner = Slot {
            region: Some("corner".into()),
            ..new.clone()
        };
        for slot in [&new, &known, &corner] {
            files.set_gesture(slot, &run).unwrap();
        }
        files.reset_gestures().unwrap();
        let added = [(new, Doing::nothing()), (corner, run)];
        assert_eq!(files.gestures(), [defaults, added.into()].concat());
    }

    #[test]
    fn gestures_in_one_line_work_as_well() {
        let (_dir, mut files, _) =
            files("gesture = [{ fingers = 3, tap = true, run = 'x' }]\nscale = 1\n");
        let tap = Slot::anywhere(3, "tap", "");
        files.set_gesture(&tap, &Doing::Run("y".into())).unwrap();
        files.reload();
        assert_eq!(files.problems().count(), 0);
        let found = files.gestures().into_iter().find(|(slot, _)| *slot == tap);
        assert_eq!(found.unwrap().1, Doing::Run("y".into()));
        assert_eq!(files.get(TAPWM, "scale"), Some(Val::Number(1.0)));
    }
}
