//! Modal sheets, pickers, shortcut pads, and key-binding editors.

use super::*;

impl View {
    pub fn sheet_places(&self) -> SheetPlaces {
        let Some(sheet) = &self.sheet else {
            return SheetPlaces::default();
        };
        let w = SHEET.min(self.size.0 - 2.0 * 16.0);
        let top = match &sheet.body {
            Body::Keys(_) => SHEET_TITLE + CHOSEN,
            _ => SHEET_TITLE,
        };
        let most = self.size.1 - 2.0 * 16.0 - top - SHEET_END;
        let inside = match &sheet.body {
            Body::List { options, .. } => options.len() as f64 * SHEET_ROW,
            Body::Field { .. } => FIELD + NOTE_LINE + 12.0,
            Body::Keys(pad) => pad.places(w - 2.0 * (12.0 + PAD_SIDE)).1,
        };
        let inside = inside.min(most.max(SHEET_ROW));
        let h = top + inside + SHEET_END;
        let card = Rect {
            x: (self.size.0 - w) / 2.0,
            y: ((self.size.1 - h) / 2.0).max(0.0),
            w,
            h,
        };
        let list = Rect {
            x: card.x + 12.0,
            y: card.y + top,
            w: card.w - 24.0,
            h: inside,
        };
        let button = |right: f64| Rect {
            x: right - 110.0,
            y: card.y + card.h - SHEET_END + (SHEET_END - BUTTON) / 2.0,
            w: 110.0,
            h: BUTTON,
        };
        let right = card.right() - 16.0;
        let (cancel, save, field) = match &sheet.body {
            Body::List { .. } => (button(right), Rect::default(), Rect::default()),
            Body::Keys(_) => (button(right - 118.0), button(right), Rect::default()),
            Body::Field { .. } => {
                let field = Rect {
                    x: card.x + 20.0,
                    w: card.w - 40.0,
                    h: FIELD,
                    ..list
                };
                (button(right - 118.0), button(right), field)
            }
        };
        SheetPlaces {
            card,
            list,
            field,
            cancel,
            save,
        }
    }

    pub fn option_place(&self, index: usize) -> Rect {
        let list = self.sheet_places().list;
        let at = self.sheet.as_ref().map_or(0.0, |sheet| sheet.scroll.at);
        Rect {
            y: list.y + index as f64 * SHEET_ROW - at,
            h: SHEET_ROW - 4.0,
            ..list
        }
    }

    /// The buttons of a pad.
    pub fn key_places(&self) -> Vec<Rect> {
        let Some(Sheet {
            body: Body::Keys(pad),
            scroll,
            ..
        }) = &self.sheet
        else {
            return Vec::new();
        };
        let list = self.sheet_places().list;
        let (mut places, _) = pad.places(list.w - 2.0 * PAD_SIDE);
        for place in &mut places {
            place.x += list.x + PAD_SIDE;
            place.y += list.y - scroll.at;
        }
        places
    }

    pub(super) fn open_list(
        &mut self,
        title: String,
        options: Vec<(String, Pick)>,
        chosen: Option<usize>,
    ) {
        self.sheet = Some(Sheet {
            title,
            body: Body::List { options, chosen },
            scroll: Scroll::default(),
        });
        // The chosen one has to be in sight.
        let list = self.sheet_places().list;
        let rows = match &self.sheet {
            Some(Sheet {
                body: Body::List { options, .. },
                ..
            }) => options.len() as f64 * SHEET_ROW,
            _ => 0.0,
        };
        if let Some(sheet) = &mut self.sheet {
            sheet.scroll.set_most(rows - list.h);
            let row = chosen.unwrap_or_default() as f64 * SHEET_ROW;
            sheet.scroll.go(row - (list.h - SHEET_ROW) / 2.0);
        }
    }

    /// One of a list, which can need something that is not installed.
    pub(super) fn option(
        &self,
        title: &str,
        pick: Pick,
        part: Option<Part>,
        files: &Files,
    ) -> (String, Pick) {
        match part.filter(|part| self.missing.contains(part)) {
            Some(part) => {
                let title = match part.configured(files) {
                    Some(program) => format!("{title} (requires {program})"),
                    None => format!("{title} (no on-screen keyboard set)"),
                };
                (title, Pick::Missing(part))
            }
            None => (title.into(), pick),
        }
    }

    pub(super) fn choose_program(&mut self, setting: &'static Setting, files: &Files) {
        let Kind::Program(programs) = setting.kind else {
            return;
        };
        let now = setting.text(files);
        let there = programs
            .iter()
            .filter(|p| p.command == now || p.part.is_some() || is_installed(p.command));
        let mut options: Vec<(String, Pick)> = there
            .map(|p| {
                let set = Pick::Set(setting, p.command.into());
                self.option(p.title, set, p.part, files)
            })
            .collect();
        let is_now = |(_, pick): &(String, Pick)| matches!(pick, Pick::Set(_, c) if *c == now);
        let mut chosen = options.iter().position(is_now);
        if chosen.is_none() && !now.is_empty() {
            chosen = Some(options.len());
            options.push((now.clone(), Pick::Set(setting, now)));
        }
        let other = Pick::Write(Purpose::Program(setting));
        options.push(("Custom command…".into(), other));
        self.open_list(setting.title.into(), options, chosen);
    }

    pub(super) fn choose_action(&mut self, slot: Slot, files: &Files) {
        let used = files.gestures();
        let now = used.into_iter().find(|(known, _)| *known == slot);
        let now = now.map(|(_, doing)| doing);
        // In a region, there are only those that were added.
        let is_new = slot.region.is_some() && now.is_none();
        let now = now.unwrap_or_else(Doing::nothing);
        let send = ("Send shortcut…".to_string(), Pick::Send(slot.clone()));
        let actions = slot.actions().map(|(name, label)| {
            let doing = Doing::Action(name.into());
            let gesture = Pick::Gesture(slot.clone(), doing);
            self.option(label, gesture, Part::for_action(name, files), files)
        });
        let mut options: Vec<(String, Pick)> = std::iter::once(send).chain(actions).collect();
        let is_now = |(_, pick): &(String, Pick)| matches!(pick, Pick::Gesture(_, d) if *d == now);
        let mut chosen = options.iter().position(is_now);
        if chosen.is_none() && !is_new {
            chosen = Some(options.len());
            options.push((now.label(), Pick::Gesture(slot.clone(), now)));
        }
        let title = slot.whole_label();
        let other = Pick::Write(Purpose::Gesture(slot.clone()));
        options.push(("Custom command…".into(), other));
        if slot.region.is_some() && !is_new {
            let nothing = Pick::Gesture(slot, Doing::nothing());
            options.push(("Remove gesture".into(), nothing));
        }
        self.open_list(title, options, chosen);
    }

    /// What can be done with a shortcut on the bar.
    pub(super) fn open_shortcut(&mut self, on_bar: OnBar, files: &Files) {
        let OnBar {
            index,
            text,
            own,
            apps,
        } = on_bar;
        let mut options = Vec::new();
        if let Some(shortcut) = files.shortcut(&text) {
            let mut add = |label: String, apps: For| {
                let keys = shortcut.get(&apps);
                let keys = keys.map_or("Same as all apps".into(), shortcuts::label);
                let title = format!("{text}: {label}");
                let pick = Pick::Keys(KeysFor::Named(text.clone(), apps), title);
                options.push((format!("{label}: {keys}"), pick));
            };
            add("All apps".into(), For::All);
            add("Terminals".into(), For::Terminals);
            for (name, app_id) in own {
                add(name, For::App(app_id));
            }
            let add_app = Pick::KeysInApp(text.clone(), apps);
            options.push(("Add app…".into(), add_app));
            let default = files.default_shortcuts().into_iter();
            let mut default = default.filter(|default| default.name == text);
            if default.next().is_some_and(|default| default != shortcut) {
                let reset = Pick::ResetShortcut(text.clone());
                options.push(("Reset keys to defaults".into(), reset));
            }
        } else {
            let keys = KeysFor::Instead(index, text.clone());
            let change = Pick::Keys(keys, "Custom keys".into());
            options.push(("Change keys…".into(), change));
        }
        let title = shortcuts::tidy(&text);
        let remove = Pick::RemoveShortcut(index, text);
        options.push(("Remove from bar".into(), remove));
        self.open_list(title, options, None);
    }

    /// What a gesture can send.
    pub(super) fn choose_shortcut(&mut self, slot: Slot, files: &Files) {
        let known = files.shortcuts().into_iter();
        let mut options: Vec<_> = known
            .map(|shortcut| {
                let label = format!("{} ({})", shortcut.name, shortcuts::label(&shortcut.keys));
                let doing = Doing::Shortcut(shortcut.name);
                (label, Pick::Gesture(slot.clone(), doing))
            })
            .collect();
        let title = slot.whole_label();
        let keys = Pick::Keys(KeysFor::Gesture(slot), title.clone());
        options.push((CUSTOM_KEYS.into(), keys));
        self.open_list(title, options, None);
    }

    pub(super) fn open_key_binding(&mut self, binding: KeyBinding, files: &Files) {
        let title = bindings::label(&binding.keys);
        let rebind = Pick::Keys(KeysFor::Rebind(binding.keys.clone()), title.clone());
        let mut options = vec![("Change keys…".to_string(), rebind)];
        if binding.doing != Doing::nothing() {
            let locked = binding.works_when_locked();
            let next = !locked;
            let when_locked = (next
                != bindings::default_when_locked(&binding.keys, &binding.doing))
            .then_some(next);
            let toggled = KeyBinding {
                when_locked,
                ..binding.clone()
            };
            let label = format!(
                "Works on lock screen: {}",
                if locked { "On" } else { "Off" }
            );
            options.push((label, Pick::KeyBinding(toggled)));
        }
        options.push(("Send shortcut…".into(), Pick::SendKey(binding.keys.clone())));
        let actions = bindings::actions().map(|(name, label)| {
            let next = KeyBinding {
                keys: binding.keys.clone(),
                doing: Doing::Action(name.into()),
                when_locked: None,
            };
            let pick = Pick::KeyBinding(next);
            self.option(label, pick, Part::for_action(name, files), files)
        });
        options.extend(actions);
        let is_now = |(_, pick): &(String, Pick)| matches!(pick, Pick::KeyBinding(candidate) if candidate.doing == binding.doing);
        let mut chosen = options.iter().position(is_now);
        if chosen.is_none() {
            chosen = Some(options.len());
            options.push((
                bindings::action_label(&binding.doing),
                Pick::KeyBinding(binding.clone()),
            ));
        }
        let custom = Pick::Write(Purpose::KeyCommand(binding.clone()));
        options.push(("Custom command…".into(), custom));
        let defaults = files.default_key_bindings();
        let default = defaults
            .iter()
            .find(|known| bindings::same_keys(&known.keys, &binding.keys));
        match default {
            None => {
                options.push((
                    "Remove shortcut".into(),
                    Pick::ResetKeyBinding(binding.keys),
                ));
            }
            Some(default) if !binding.matches(default) => {
                options.push((
                    "Reset to default".into(),
                    Pick::ResetKeyBinding(binding.keys),
                ));
            }
            Some(_) => {}
        }
        self.open_list(title, options, chosen);
    }

    pub(super) fn choose_key_action(&mut self, keys: String, files: &Files) {
        if let Some(existing) = files
            .key_bindings()
            .into_iter()
            .find(|known| bindings::same_keys(&known.keys, &keys))
        {
            self.open_key_binding(existing, files);
            return;
        }
        let title = bindings::label(&keys);
        let mut options = vec![("Send shortcut…".to_string(), Pick::SendKey(keys.clone()))];
        let actions =
            bindings::actions()
                .filter(|(name, _)| *name != "none")
                .map(|(name, label)| {
                    let next = KeyBinding {
                        keys: keys.clone(),
                        doing: Doing::Action(name.into()),
                        when_locked: None,
                    };
                    let pick = Pick::KeyBinding(next);
                    self.option(label, pick, Part::for_action(name, files), files)
                });
        options.extend(actions);
        let empty = KeyBinding {
            keys,
            doing: Doing::nothing(),
            when_locked: None,
        };
        options.push((
            "Custom command…".into(),
            Pick::Write(Purpose::KeyCommand(empty)),
        ));
        self.open_list(title, options, None);
    }

    pub(super) fn choose_key_shortcut(&mut self, keys: String, files: &Files) {
        let known = files.shortcuts().into_iter();
        let options: Vec<_> = known
            .map(|shortcut| {
                let label = format!("{} ({})", shortcut.name, shortcuts::label(&shortcut.keys));
                let next = KeyBinding {
                    keys: keys.clone(),
                    doing: Doing::Shortcut(shortcut.name),
                    when_locked: None,
                };
                (label, Pick::KeyBinding(next))
            })
            .collect();
        self.open_list(bindings::label(&keys), options, None);
    }

    pub(super) fn choose_keys(&mut self, what: KeysFor, title: String, files: &Files) {
        let pad = match &what {
            KeysFor::Instead(_, now) => Pad::new(what.clone(), now),
            KeysFor::Rebind(now) => Pad::new(what.clone(), now),
            KeysFor::Named(name, apps) => {
                let Some(shortcut) = files.shortcut(name) else {
                    return;
                };
                let instead = match shortcut.get(apps) {
                    None => Some(Choice::Same),
                    Some("") => Some(Choice::Nothing),
                    Some(_) => None,
                };
                let now = shortcut.get(apps).filter(|keys| !keys.is_empty());
                let mut pad = Pad::new(what.clone(), now.unwrap_or(&shortcut.keys));
                if let Some(instead) = instead {
                    pad.press(&Button::Choice(instead));
                }
                pad
            }
            KeysFor::New | KeysFor::Gesture(_) | KeysFor::NewBinding => Pad::new(what.clone(), ""),
        };
        self.open_pad(pad, title);
    }

    pub(super) fn open_pad(&mut self, pad: Pad, title: String) {
        self.sheet = Some(Sheet {
            title,
            body: Body::Keys(pad),
            scroll: Scroll::default(),
        });
    }

    pub(super) fn press_key(&mut self, index: usize) {
        let Some(sheet) = &mut self.sheet else { return };
        let Body::Keys(pad) = &mut sheet.body else {
            return;
        };
        match pad.buttons.get(index).cloned() {
            Some(Button::Other) => {
                let purpose = Purpose::Key(pad.clone(), sheet.title.clone());
                self.write(purpose, "");
            }
            Some(button) => pad.press(&button),
            None => {}
        }
    }

    pub(super) fn write(&mut self, purpose: Purpose, text: &str) {
        let title = match &purpose {
            Purpose::Program(setting) => setting.title.into(),
            Purpose::Gesture(slot) => slot.whole_label(),
            Purpose::KeyCommand(binding) => bindings::label(&binding.keys),
            Purpose::Startup => "Add startup program".into(),
            Purpose::Add(_, what) => format!("Custom {what}"),
            Purpose::RegionName(_) => "Region name".into(),
            Purpose::Key(..) => "Key name".into(),
        };
        let text: Vec<char> = text.chars().collect();
        self.sheet = Some(Sheet {
            title,
            body: Body::Field {
                cursor: text.len(),
                text,
                purpose,
            },
            scroll: Scroll::default(),
        });
    }

    pub(super) fn pick(&mut self, index: usize, files: &Files) -> Option<Act> {
        let sheet = self.sheet.take()?;
        let Body::List { options, chosen } = sheet.body else {
            return None;
        };
        let now = chosen.and_then(|chosen| options.get(chosen)).cloned();
        let (_, pick) = options.into_iter().nth(index)?;
        Some(match pick {
            Pick::Missing(_) => return None,
            Pick::Reset(page) => Act::Reset(page),
            Pick::Gesture(slot, doing) => Act::Gesture(slot, doing),
            Pick::KeyBinding(binding) => Act::SetKeyBinding(binding),
            Pick::ResetKeyBinding(keys) => Act::ResetKeyBinding(keys),
            Pick::SendKey(keys) => {
                self.choose_key_shortcut(keys, files);
                return None;
            }
            Pick::Set(setting, command) => setting.set_program(command),
            Pick::Add(list, text) => Act::AddTo(list, text),
            Pick::RemoveRegion(name) => Act::RemoveRegion(name),
            Pick::AddShortcut(name) => Act::AddShortcut(name),
            Pick::RemoveShortcut(index, text) => Act::RemoveShortcut(index, text),
            Pick::ResetShortcut(name) => Act::ResetShortcut(name),
            Pick::Keys(what, title) => {
                self.choose_keys(what, title, files);
                return None;
            }
            Pick::KeysInApp(shortcut, apps) => {
                let options = apps.iter().map(|(name, app_id)| {
                    let what = KeysFor::Named(shortcut.clone(), For::App(app_id.clone()));
                    let title = format!("{shortcut}: {name}");
                    (name.clone(), Pick::Keys(what, title))
                });
                self.open_list(format!("{shortcut}: Add app"), options.collect(), None);
                return None;
            }
            Pick::Send(slot) => {
                self.choose_shortcut(slot, files);
                return None;
            }
            Pick::NewGesture(slot) => {
                self.choose_action(slot, files);
                return None;
            }
            Pick::Write(purpose) => {
                // Changing the old one is often quicker than starting over.
                let old = match now {
                    Some((_, Pick::Set(_, command))) if command != "bar" => command,
                    Some((_, Pick::Gesture(_, Doing::Run(command)))) => command,
                    Some((
                        _,
                        Pick::KeyBinding(KeyBinding {
                            doing: Doing::Run(command),
                            ..
                        }),
                    )) => command,
                    _ => String::new(),
                };
                self.write(purpose, &old);
                return None;
            }
        })
    }

    pub(super) fn save(&mut self, files: &Files) -> Option<Act> {
        let (text, purpose) = match self.sheet.take()?.body {
            Body::List { .. } => return None,
            Body::Keys(pad) => {
                if pad.what == KeysFor::NewBinding {
                    if let Some(Choice::Keys(keys)) = pad.choice() {
                        self.choose_key_action(keys, files);
                    }
                    return None;
                }
                return save_keys(pad);
            }
            Body::Field { text, purpose, .. } => (text, purpose),
        };
        let text: String = text.into_iter().collect();
        let text = text.trim().to_string();
        match purpose {
            Purpose::Program(setting) => Some(setting.set_program(text)),
            Purpose::Key(mut pad, title) => {
                if !text.is_empty() && !pad.use_key(&text) {
                    self.problem = Some(format!("Unknown key: {text}"));
                }
                self.open_pad(pad, title);
                None
            }
            _ if text.is_empty() => None,
            Purpose::Gesture(slot) => Some(Act::Gesture(slot, Doing::Run(text))),
            Purpose::KeyCommand(binding) => Some(Act::SetKeyBinding(KeyBinding {
                keys: binding.keys,
                doing: Doing::Run(text),
                when_locked: binding.when_locked,
            })),
            Purpose::Startup => Some(Act::AddStartup(text)),
            Purpose::Add(list, _) => Some(Act::AddTo(list, text)),
            Purpose::RegionName(old) => Some(Act::RenameRegion(old, text)),
        }
    }
}

fn save_keys(pad: Pad) -> Option<Act> {
    let choice = pad.choice()?;
    Some(match (pad.what, choice) {
        (KeysFor::Named(name, apps), choice) => Act::SetKeys(name, apps, choice),
        (KeysFor::New, Choice::Keys(keys)) => Act::AddShortcut(keys),
        (KeysFor::Instead(index, old), Choice::Keys(keys)) => {
            Act::ReplaceShortcut(index, old, keys)
        }
        (KeysFor::Gesture(slot), Choice::Keys(keys)) => Act::Gesture(slot, Doing::Shortcut(keys)),
        (KeysFor::Rebind(old), Choice::Keys(keys)) => Act::RebindKey(old, keys),
        _ => return None,
    })
}
