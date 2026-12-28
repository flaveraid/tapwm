//! The settings files of the three programs. Only what is changed here changes in them, so that
//! comments and everything else in them stay as they are.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use tapdraw::settings::replace;
use toml_edit::{
    Array, ArrayOfTables, Document, DocumentMut, Item, RawString, Table, TableLike, Value,
};

use crate::{
    bindings::{self, KeyBinding},
    gestures::{Doing, Slot},
    regions::{self, Area, Region},
    shortcuts::{Choice, For, Shortcut},
};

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
            Self::Shell => tapui::config::DEFAULT,
            Self::Keyboard => tapui::keyboard::DEFAULT,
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

    fn write(&self) -> Value {
        match self {
            Self::Bool(value) => (*value).into(),
            Self::Number(value) => regions::write(*value),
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
            replace(&self.path, &text).map_err(|err| format!("{}: {err}", self.path.display()))
        });
        if result.is_err() {
            self.load();
        }
        result
    }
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

    /// Texts in a list, such as `startup`, or those of the default.
    pub fn list(&self, which: Which, key: &str) -> Vec<String> {
        let file = self.file(which);
        let list = find(&file.doc, key).or_else(|| find(&file.defaults, key));
        texts(list.and_then(Item::as_array))
    }

    pub fn default_list(&self, which: Which, key: &str) -> Vec<String> {
        texts(find(&self.file(which).defaults, key).and_then(Item::as_array))
    }

    fn edit_list(
        &mut self,
        which: Which,
        key: &str,
        change: impl FnOnce(&mut Array),
    ) -> Result<(), String> {
        let default: Array = self.default_list(which, key).into_iter().collect();
        self.file_mut(which).edit(|doc| {
            let (table, name) = table_of(doc, key)?;
            let item = table
                .entry(name)
                .or_insert_with(|| Item::Value(default.into()));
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
            // The first one of a line has nothing before it that could be copied.
            let is_apart = |prefix: &RawString| prefix.as_str().is_some_and(|p| !p.is_empty());
            match last.flatten().filter(is_apart) {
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
    pub fn remove_at(
        &mut self,
        which: Which,
        key: &str,
        index: usize,
        text: &str,
    ) -> Result<(), String> {
        self.edit_list(which, key, |list| {
            if list.get(index).and_then(Value::as_str) == Some(text) {
                take(list, index);
            }
        })
    }

    /// Write other texts into a list. Comments stay at their places.
    fn rewrite_list(&mut self, which: Which, key: &str, texts: &[String]) -> Result<(), String> {
        self.edit_list(which, key, |list| {
            for (value, text) in list.iter_mut().zip(texts) {
                let mut new = Value::from(text.as_str());
                *new.decor_mut() = value.decor().clone();
                *value = new;
            }
        })
    }

    /// Have another text at this place, unless the list has changed meanwhile.
    pub fn replace_at(
        &mut self,
        which: Which,
        key: &str,
        index: usize,
        (old, new): (&str, &str),
    ) -> Result<(), String> {
        self.file_mut(which).load();
        let mut texts = self.list(which, key);
        match texts.get_mut(index).filter(|text| *text == old) {
            Some(text) => *text = new.into(),
            None => return Ok(()),
        }
        self.rewrite_list(which, key, &texts)
    }

    /// Move a text to another place in its list.
    pub fn move_in_list(
        &mut self,
        which: Which,
        key: &str,
        (from, to): (usize, usize),
    ) -> Result<(), String> {
        self.file_mut(which).load();
        let mut texts = self.list(which, key);
        if from.max(to) >= texts.len() {
            return Ok(());
        }
        let text = texts.remove(from);
        texts.insert(to, text);
        self.rewrite_list(which, key, &texts)
    }

    /// Have the default list again.
    pub fn reset_list(&mut self, which: Which, key: &str) -> Result<(), String> {
        self.file_mut(which).edit(|doc| {
            if find(doc, key).is_some() {
                let (table, name) = table_of(doc, key)?;
                table.remove(name);
            }
            Ok(())
        })
    }

    /// Shortcuts with a name, the defaults first.
    pub fn shortcuts(&self) -> Vec<Shortcut> {
        let mut all = self.default_shortcuts();
        for own in shortcuts_in(&self.file(Which::Tapwm).doc) {
            match all.iter_mut().find(|known| known.name == own.name) {
                Some(known) => *known = own,
                None => all.push(own),
            }
        }
        all
    }

    pub fn shortcut(&self, name: &str) -> Option<Shortcut> {
        let mut all = self.shortcuts().into_iter();
        all.find(|shortcut| shortcut.name == name)
    }

    pub fn default_shortcuts(&self) -> Vec<Shortcut> {
        shortcuts_in(&self.file(Which::Tapwm).defaults)
    }

    /// Change the keys of a shortcut for some apps.
    pub fn set_keys(&mut self, name: &str, apps: &For, choice: Choice) -> Result<(), String> {
        self.file_mut(Which::Tapwm).load();
        let Some(old) = self.shortcut(name) else {
            return Ok(());
        };
        let mut new = old.clone();
        new.set(apps, choice);
        if new == old {
            return Ok(());
        }
        if self.default_shortcuts().contains(&new) {
            return self.reset_shortcut(name);
        }
        self.file_mut(Which::Tapwm).edit(|doc| {
            let tables = tables_mut(doc, "shortcut")?;
            let mut table = new.table();
            let Some(own) = tables.iter_mut().find(|own| is_text(*own, "name", name)) else {
                tables.push(table);
                return Ok(());
            };
            table.remove("name");
            for key in ["terminal", "apps"] {
                if !table.contains_key(key) {
                    own.remove(key);
                }
            }
            for (key, item) in table {
                if let Item::Value(value) = item {
                    // Those of single apps can be a table of their own.
                    if own.get(&key).is_some_and(|old| !old.is_value()) {
                        own.remove(&key);
                    }
                    put(own, &key, value);
                }
            }
            Ok(())
        })
    }

    /// Have the default keys of a shortcut again.
    pub fn reset_shortcut(&mut self, name: &str) -> Result<(), String> {
        self.file_mut(Which::Tapwm)
            .edit(|doc| remove_tables(doc, "shortcut", |table| is_text(table, "name", name)))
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
        let is_it = |table: &dyn TableLike| Slot::read(table).is_some_and(|(it, _)| it == *slot);
        let is_default = |(known, _): &(Slot, Doing)| known == slot;
        if *doing == Doing::nothing() && !self.default_gestures().iter().any(is_default) {
            // There is nothing to turn off, so it needs no line.
            return self
                .file_mut(Which::Tapwm)
                .edit(|doc| remove_tables(doc, "gesture", is_it));
        }
        self.file_mut(Which::Tapwm).load();
        if self
            .gestures()
            .iter()
            .any(|(it, now)| it == slot && now == doing)
        {
            return Ok(());
        }
        self.file_mut(Which::Tapwm).edit(|doc| {
            let tables = tables_mut(doc, "gesture")?;
            // The last one counts.
            let found = tables.iter().enumerate().filter(|(_, table)| is_it(*table));
            let index = found.map(|(index, _)| index).last();
            let table = match index {
                Some(index) => tables.get_mut(index).expect("it was found there"),
                None => {
                    tables.push(slot.table());
                    let last = tables.len() - 1;
                    tables.get_mut(last).expect("it was just added")
                }
            };
            let (name, value) = doing.written();
            for (other, _) in Doing::KINDS.iter().filter(|(kind, _)| *kind != name) {
                table.remove(other);
            }
            put(table, name, value.into());
            Ok(())
        })
    }

    /// All compositor `[[key]]` bindings, defaults first.
    pub fn key_bindings(&self) -> Vec<KeyBinding> {
        let file = self.file(Which::Tapwm);
        key_bindings_in(&[&file.defaults, &file.doc])
    }

    /// Default compositor `[[key]]` bindings from the built-in config.
    pub fn default_key_bindings(&self) -> Vec<KeyBinding> {
        key_bindings_in(&[&self.file(Which::Tapwm).defaults])
    }

    /// Set or override a compositor `[[key]]` binding.
    pub fn set_key_binding(&mut self, binding: &KeyBinding) -> Result<(), String> {
        self.file_mut(Which::Tapwm).load();
        let defaults = self.default_key_bindings();
        let default = defaults
            .iter()
            .find(|known| bindings::same_keys(&known.keys, &binding.keys));
        let is_it = |table: &dyn TableLike| {
            KeyBinding::read(table).is_some_and(|it| bindings::same_keys(&it.keys, &binding.keys))
        };
        if let Some(default) = default {
            if binding.matches(default) {
                return self.reset_key_binding(&binding.keys);
            }
        } else if binding.doing == Doing::nothing() && binding.when_locked.is_none() {
            return self.reset_key_binding(&binding.keys);
        }
        self.file_mut(Which::Tapwm).edit(|doc| {
            let tables = tables_mut(doc, "key")?;
            // The last one counts.
            let found = tables.iter().enumerate().filter(|(_, table)| is_it(*table));
            let index = found.map(|(index, _)| index).last();
            let table = match index {
                Some(index) => tables.get_mut(index).expect("it was found there"),
                None => {
                    tables.push(binding.table());
                    return Ok(());
                }
            };
            let (name, value) = binding.doing.written();
            for (other, _) in Doing::KINDS.iter().filter(|(kind, _)| *kind != name) {
                table.remove(other);
            }
            put(table, name, value.into());
            match binding.when_locked {
                Some(on) => put(table, "when-locked", on.into()),
                None => {
                    table.remove("when-locked");
                }
            }
            Ok(())
        })
    }

    /// Move a binding to different keys. Defaults left behind are disabled with `action = "none"`.
    pub fn rebind_key(&mut self, old: &str, new: &str) -> Result<(), String> {
        if bindings::same_keys(old, new) {
            return Ok(());
        }
        self.file_mut(Which::Tapwm).load();
        let Some(binding) = self
            .key_bindings()
            .into_iter()
            .find(|known| bindings::same_keys(&known.keys, old))
        else {
            return Ok(());
        };
        let is_default = self
            .default_key_bindings()
            .iter()
            .any(|known| bindings::same_keys(&known.keys, old));
        if is_default {
            self.set_key_binding(&KeyBinding {
                keys: old.into(),
                doing: Doing::nothing(),
                when_locked: None,
            })?;
        } else {
            self.reset_key_binding(old)?;
        }
        self.set_key_binding(&KeyBinding {
            keys: new.into(),
            doing: binding.doing,
            when_locked: binding.when_locked,
        })
    }

    /// Remove user `[[key]]` overrides for the given keys.
    pub fn reset_key_binding(&mut self, keys: &str) -> Result<(), String> {
        self.file_mut(Which::Tapwm).edit(|doc| {
            remove_tables(doc, "key", |table| {
                KeyBinding::read(table).is_some_and(|it| bindings::same_keys(&it.keys, keys))
            })
        })
    }

    /// Remove all user `[[key]]` overrides so every key uses its built-in default.
    pub fn reset_key_bindings(&mut self) -> Result<(), String> {
        self.file_mut(Which::Tapwm)
            .edit(|doc| remove_tables(doc, "key", |_| true))
    }

    pub fn regions(&self) -> Vec<Region> {
        let found = tables(self.file(Which::Tapwm).doc.get("region"));
        found.into_iter().filter_map(Region::read).collect()
    }

    /// Add one with a name that is still free.
    pub fn add_region(&mut self) -> Result<(), String> {
        self.file_mut(Which::Tapwm).load();
        let used = self.regions();
        let is_free = |name: &String| !used.iter().any(|region| region.name == *name);
        let mut names = (1..).map(|number| format!("Region {number}"));
        let region = Region {
            name: names.find(is_free).expect("there is always another number"),
            area: Area::CORNER,
        };
        self.file_mut(Which::Tapwm).edit(|doc| {
            tables_mut(doc, "region")?.push(region.table());
            Ok(())
        })
    }

    pub fn set_region(&mut self, name: &str, area: Area) -> Result<(), String> {
        self.file_mut(Which::Tapwm).edit(|doc| {
            let mut tables = tables_mut(doc, "region")?.iter_mut();
            if let Some(table) = tables.find(|table| is_text(*table, "name", name)) {
                for (name, number) in area.numbers() {
                    put(table, name, regions::write(number));
                }
            }
            Ok(())
        })
    }

    /// Its gestures stay with it.
    pub fn rename_region(&mut self, old: &str, new: &str) -> Result<(), String> {
        self.file_mut(Which::Tapwm).load();
        if old == new {
            return Ok(());
        }
        if self.regions().iter().any(|region| region.name == new) {
            return Err(format!("There is already a region called {new}."));
        }
        self.file_mut(Which::Tapwm).edit(|doc| {
            for (key, name) in [("region", "name"), ("gesture", "region")] {
                for table in tables_mut(doc, key)?.iter_mut() {
                    if is_text(table, name, old) {
                        put(table, name, new.into());
                    }
                }
            }
            Ok(())
        })
    }

    /// Remove one with its gestures, which mean nothing without it.
    pub fn remove_region(&mut self, name: &str) -> Result<(), String> {
        self.file_mut(Which::Tapwm).edit(|doc| {
            remove_tables(doc, "gesture", |table| is_text(table, "region", name))?;
            remove_tables(doc, "region", |table| is_text(table, "name", name))
        })
    }
}

fn texts(list: Option<&Array>) -> Vec<String> {
    let texts = list.into_iter().flatten();
    texts
        .map(|text| text.as_str().unwrap_or_default().to_string())
        .collect()
}

fn shortcuts_in(doc: &DocumentMut) -> Vec<Shortcut> {
    let found = tables(doc.get("shortcut")).into_iter();
    found.filter_map(Shortcut::read).collect()
}

fn is_text(table: &dyn TableLike, key: &str, text: &str) -> bool {
    table.get(key).and_then(Item::as_str) == Some(text)
}

/// A list of tables, which is added if it is missing.
fn tables_mut<'a>(doc: &'a mut DocumentMut, key: &str) -> Result<&'a mut ArrayOfTables, String> {
    let item = doc
        .entry(key)
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    if !item.is_array_of_tables() {
        // They can be in one line as well.
        let tables = std::mem::take(item).into_array_of_tables();
        *item = Item::ArrayOfTables(tables.map_err(|_| format!("{key} is not a list"))?);
    }
    Ok(item.as_array_of_tables_mut().expect("it is one now"))
}

/// Take tables out of a list. The comments above them stay, as those can be about more than that.
fn remove_tables(
    doc: &mut DocumentMut,
    key: &str,
    goes: impl Fn(&dyn TableLike) -> bool,
) -> Result<(), String> {
    if !tables(doc.get(key)).into_iter().any(&goes) {
        return Ok(());
    }
    let mut text = {
        tables_mut(doc, key)?;
        doc.to_string()
    };
    // Only a document that was just read knows where in the text its tables are.
    let read = Document::parse(text.clone()).map_err(|err| err.to_string())?;
    let list = read.get(key).and_then(Item::as_array_of_tables);
    let gone = list.into_iter().flatten().filter(|table| goes(*table));
    // That of a table is only its first line.
    let whole = |table: &Table| {
        let head = table.span()?;
        let values = table.iter().filter_map(|(_, item)| item.span());
        let end = values.map(|span| span.end).max();
        Some(head.start..end.unwrap_or(head.end))
    };
    let spans: Vec<_> = gone.filter_map(whole).collect();
    for span in spans.into_iter().rev() {
        // To the end of its last line, and with one of the empty lines around it.
        let rest = &text[span.end..];
        let mut end = span.end + rest.find('\n').map_or(rest.len(), |at| at + 1);
        let before = &text[..span.start];
        let is_apart = before.is_empty() || before.ends_with("\n\n");
        let mut start = span.start;
        if is_apart && text[end..].starts_with('\n') {
            end += 1;
        } else if is_apart && end == text.len() {
            start = before.trim_end_matches('\n').len();
            start += usize::from(start > 0);
        }
        text.replace_range(start..end, "");
    }
    *doc = text
        .parse()
        .map_err(|err: toml_edit::TomlError| err.to_string())?;
    Ok(())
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

/// The `[[key]]` bindings in some files. Later ones override earlier ones with the same keys.
fn key_bindings_in(docs: &[&DocumentMut]) -> Vec<KeyBinding> {
    let mut all: Vec<KeyBinding> = Vec::new();
    for doc in docs {
        let found = tables(doc.get("key"));
        for binding in found.into_iter().filter_map(KeyBinding::read) {
            match all
                .iter_mut()
                .find(|known| bindings::same_keys(&known.keys, &binding.keys))
            {
                Some(known) => {
                    known.doing = binding.doing;
                    known.when_locked = binding.when_locked;
                }
                None => all.push(binding),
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
    fn a_default_list_can_be_changed_in_every_way() {
        const KEY: &str = "shortcuts";
        let (_dir, mut files, _) = files("");
        let default = ["Copy", "Paste", "Undo"];
        assert_eq!(files.list(Which::Shell, KEY), default);
        files.move_in_list(Which::Shell, KEY, (2, 0)).unwrap();
        assert_eq!(files.list(Which::Shell, KEY), ["Undo", "Copy", "Paste"]);
        files.add_to_list(Which::Shell, KEY, "F5").unwrap();
        let new = ("Paste", "Esc");
        files.replace_at(Which::Shell, KEY, 1, new).unwrap();
        files.replace_at(Which::Shell, KEY, 2, new).unwrap();
        files.remove_at(Which::Shell, KEY, 1, "Copy").unwrap();
        assert_eq!(files.list(Which::Shell, KEY), ["Undo", "Esc", "F5"]);
        let text = fs::read_to_string(files.dir(Which::Shell).join("config.toml"));
        assert_eq!(text.unwrap(), "shortcuts = [\"Undo\", \"Esc\", \"F5\"]\n");
        files.reset_list(Which::Shell, KEY).unwrap();
        assert_eq!(files.list(Which::Shell, KEY), default);
    }

    #[test]
    fn keys_of_shortcuts_change_and_go_back() {
        let text = "[[shortcut]]\nname = 'Mine'\nkeys = 'F9' # x\n";
        let (_dir, mut files, path) = files(text);
        let find = |files: &Files, name: &str| {
            let all = files.shortcuts();
            all.into_iter().find(|known| known.name == name).unwrap()
        };
        let before = find(&files, "Copy");
        let set = |files: &mut Files, name: &str, apps: &For, choice: Choice| {
            files.set_keys(name, apps, choice).unwrap();
            files.reload();
        };
        let keys = |keys: &str| Choice::Keys(keys.into());
        let emacs = For::App("emacs".into());
        set(&mut files, "Copy", &For::Terminals, keys("Ctrl+Insert"));
        set(&mut files, "Copy", &emacs, keys("Alt+W"));
        set(
            &mut files,
            "Copy",
            &For::App("game".into()),
            Choice::Nothing,
        );
        let copy = find(&files, "Copy");
        assert_eq!(copy.get(&For::Terminals), Some("Ctrl+Insert"));
        assert_eq!(copy.get(&emacs), Some("Alt+W"));
        assert_eq!(copy.get(&For::App("Game".into())), Some(""));
        set(&mut files, "Copy", &For::Terminals, Choice::Same);
        assert_eq!(find(&files, "Copy").get(&For::Terminals), None);

        // It goes from the file once it is the default again.
        for apps in [&emacs, &For::App("game".into())] {
            set(&mut files, "Copy", apps, Choice::Same);
        }
        set(&mut files, "Copy", &For::Terminals, keys("Ctrl+Shift+C"));
        assert_eq!(find(&files, "Copy"), before);
        assert_eq!(fs::read_to_string(&path).unwrap(), text);

        set(&mut files, "Mine", &For::All, keys("F8"));
        let now = fs::read_to_string(&path).unwrap();
        assert_eq!(now, text.replace("'F9'", "\"F8\""));
        // The apps can be in a table.
        let more = format!("{text}[shortcut.apps]\na = 'F1'\n");
        fs::write(&path, more).unwrap();
        set(&mut files, "Mine", &emacs, keys("F2"));
        let mine = find(&files, "Mine");
        assert_eq!(
            mine.apps,
            [("a".into(), "F1".into()), ("emacs".into(), "F2".into())]
        );
        files.reset_shortcut("Mine").unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("F2"));
    }

    #[test]
    fn a_list_in_one_line_stays_tidy() {
        let (_dir, mut files, path) = files("startup = [\"swaybg -i x\", \"mako\", \"b\"]\n");
        files.remove_at(TAPWM, "startup", 0, "mako").unwrap();
        files
            .remove_from_list(TAPWM, "startup", |text| text.starts_with("swaybg"))
            .unwrap();
        let now = fs::read_to_string(&path).unwrap();
        assert_eq!(now, "startup = [\"mako\", \"b\"]\n");
        files.remove_at(TAPWM, "startup", 0, "mako").unwrap();
        files.add_to_list(TAPWM, "startup", "c").unwrap();
        let now = fs::read_to_string(&path).unwrap();
        assert_eq!(now, "startup = [\"b\", \"c\"]\n");
    }

    #[test]
    fn a_list_starts_with_its_default() {
        let (_dir, mut files, _) = files("");
        let layouts = |files: &Files| files.list(Which::Keyboard, "layouts");
        assert_eq!(layouts(&files), ["en"]);
        files.add_to_list(Which::Keyboard, "layouts", "de").unwrap();
        assert_eq!(layouts(&files), ["en", "de"]);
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
        assert_eq!(
            files.gestures(),
            [defaults, [(corner, run)].into()].concat()
        );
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

    const REGIONS: &str = "# about all\n\n[[region]]\nname = 'a' # mine\nx = 1 # left\ny = 2.5\n\
                           width = 30\nheight = 40\n\n# b\n[[region]]\nname = 'b'\nx = 0\n\
                           y = 0\nwidth = 9\nheight = 9\n\n[[gesture]]\nfingers = 2\n\
                           tap = true\nregion = 'a'\nrun = 'x' # y\n\n[touchpad]\n\
                           pointer-speed = 1\n";

    #[test]
    fn regions_change_and_keep_their_comments() {
        let (_dir, mut files, path) = files(REGIONS);
        let area = Area {
            x: 1.0,
            y: 2.5,
            width: 30.0,
            height: 40.0,
        };
        assert_eq!(files.regions()[0].area, area);
        files.set_region("a", Area { x: 7.0, ..area }).unwrap();
        files.rename_region("a", "c").unwrap();
        let now = fs::read_to_string(&path).unwrap();
        let wanted = REGIONS.replace("x = 1 ", "x = 7 ").replace("'a'", "\"c\"");
        assert_eq!(now, wanted);
        assert!(files.rename_region("c", "b").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), now);
    }

    #[test]
    fn a_region_goes_with_its_gestures_and_nothing_else() {
        let (_dir, mut files, path) = files(REGIONS);
        files.remove_region("a").unwrap();
        let text = "# about all\n\n# b\n[[region]]\nname = 'b'\nx = 0\ny = 0\nwidth = 9\n\
                    height = 9\n\n[touchpad]\npointer-speed = 1\n";
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        // What is added and removed again leaves nothing.
        files.add_region().unwrap();
        files.add_region().unwrap();
        let names: Vec<_> = files.regions().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["b", "Region 1", "Region 2"]);
        let slot = Slot {
            region: Some("Region 2".into()),
            ..Slot::anywhere(1, "tap", "")
        };
        files.set_gesture(&slot, &Doing::Run("x".into())).unwrap();
        files.set_gesture(&slot, &Doing::nothing()).unwrap();
        files.remove_region("Region 1").unwrap();
        files.remove_region("Region 2").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn regions_in_one_line_work_as_well() {
        let one = "region = [{ name = 'a', x = 0, y = 0, width = 9, height = 9 }]\nscale = 1\n";
        let (_dir, mut files, _) = files(one);
        files.add_region().unwrap();
        files.remove_region("a").unwrap();
        assert_eq!(files.regions().len(), 1);
        assert_eq!(files.get(TAPWM, "scale"), Some(Val::Number(1.0)));
    }

    #[test]
    fn key_bindings_can_be_changed_rebound_and_reset() {
        let header = "# Mine\nterminal = 'foot'\n";
        let (_dir, mut files, path) = files(header);
        let default_count = files.default_key_bindings().len();
        assert!(default_count > 10);

        // Disable a default binding with action = "none".
        let disabled = KeyBinding {
            keys: "Super+Q".into(),
            doing: Doing::nothing(),
            when_locked: None,
        };
        files.set_key_binding(&disabled).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# Mine\n") && text.contains("action = \"none\""));

        // Override an existing binding using alternate casing / spelling.
        let custom_enter = KeyBinding {
            keys: "super + return".into(),
            doing: Doing::Run("kitty".into()),
            when_locked: Some(true),
        };
        files.set_key_binding(&custom_enter).unwrap();
        let enter = files
            .key_bindings()
            .into_iter()
            .find(|b| bindings::same_keys(&b.keys, "Super+Enter"))
            .unwrap();
        assert_eq!(enter.doing, Doing::Run("kitty".into()));
        assert_eq!(enter.when_locked, Some(true));

        // Add and rebind a custom binding.
        let power = KeyBinding {
            keys: "Power".into(),
            doing: Doing::Action("lock".into()),
            when_locked: None,
        };
        files.set_key_binding(&power).unwrap();
        files.rebind_key("Power", "Super+X").unwrap();
        assert!(files
            .key_bindings()
            .iter()
            .all(|b| !bindings::same_keys(&b.keys, "Power")));
        assert!(files
            .key_bindings()
            .iter()
            .any(|b| bindings::same_keys(&b.keys, "Super+X")
                && b.doing == Doing::Action("lock".into())));

        // Rebinding a default disables the old key and creates the new one.
        files.rebind_key("Super+F", "Super+G").unwrap();
        assert!(files
            .key_bindings()
            .iter()
            .any(|b| bindings::same_keys(&b.keys, "Super+F") && b.doing == Doing::nothing()));
        assert!(files
            .key_bindings()
            .iter()
            .any(|b| bindings::same_keys(&b.keys, "Super+G")
                && b.doing == Doing::Action("float".into())));

        // Resetting restores defaults and preserves unrelated lines.
        files.reset_key_bindings().unwrap();
        assert_eq!(files.key_bindings().len(), default_count);
        assert_eq!(fs::read_to_string(&path).unwrap(), header);
    }
}
