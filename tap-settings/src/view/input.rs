//! Hit testing, pointer/touch gestures, scrolling, and keyboard input.

use super::*;

impl View {
    pub(super) fn thing_at(&self, at: (f64, f64)) -> Option<Thing> {
        if let Some(sheet) = &self.sheet {
            let places = self.sheet_places();
            if places.cancel.contains(at) {
                return Some(Thing::Cancel);
            }
            if places.save.contains(at) {
                return Some(Thing::Save);
            }
            if places.field.contains(at) {
                return Some(Thing::Field);
            }
            if let (Body::List { options, .. }, true) = (&sheet.body, places.list.contains(at)) {
                let mut all = 0..options.len();
                let index = all.find(|index| self.option_place(*index).contains(at))?;
                let is_there = !matches!(options[index].1, Pick::Missing(_));
                return is_there.then_some(Thing::Option(index));
            }
            if places.list.contains(at) {
                let keys = self.key_places();
                return keys.iter().position(|key| key.contains(at)).map(Thing::Key);
            }
            return (!places.card.contains(at)).then_some(Thing::Outside);
        }
        if self.back().is_some_and(|back| back.contains(at)) {
            return Some(Thing::Back);
        }
        if self.close().contains(at) {
            return Some(Thing::Close);
        }
        if at.1 < HEADER {
            return None;
        }
        if self.shows_list() && self.list_place().contains(at) {
            if self.clear().is_some_and(|clear| clear.contains(at)) {
                return Some(Thing::Clear);
            }
            if self.search_place().contains(at) {
                return Some(Thing::Search);
            }
            let mut lines = self.shown_lines().filter(|_| at.1 >= LIST_TOP);
            let (index, line, _) = lines.find(|(_, _, place)| place.contains(at))?;
            let leads = matches!(line.entry, Entry::Page(_) | Entry::Found(_));
            return leads.then_some(Thing::Entry(index));
        }
        let (index, cell, _) = self
            .shown()
            .filter(|_| self.shows_page())
            .find(|(_, _, place)| place.contains(at))?;
        if cell.off.is_some() {
            return None;
        }
        if self.revert(index).contains(at) {
            return Some(Thing::Revert(index));
        }
        if self.handle(index).contains(at) {
            return Some(Thing::Handle(index));
        }
        let control = self.control(index);
        match &cell.item {
            Item::Picture { .. } => Some(Thing::Item(index)),
            Item::Row { control: kind, .. } => match kind {
                Control::Choice { labels, .. } => {
                    let part = (at.0 - control.x) / control.w * labels.len() as f64;
                    let is_on = control.contains(at);
                    is_on.then(|| Thing::Choice(index, (part as usize).min(labels.len() - 1)))
                }
                Control::Slider { .. } => {
                    // A little beside it is fine.
                    let wide = Rect {
                        x: control.x - 10.0,
                        w: control.w + 20.0,
                        ..control
                    };
                    wide.contains(at).then_some(Thing::Slider(index))
                }
                Control::Area { .. } => {
                    let part = self.area_part(index, at);
                    part.map(|_| Thing::Area(index))
                }
                Control::Remove => control.contains(at).then_some(Thing::Item(index)),
                Control::Nothing => None,
                _ => Some(Thing::Item(index)),
            },
            Item::Missing(_) => control.contains(at).then_some(Thing::Item(index)),
            _ => None,
        }
    }

    pub(super) fn pane_at(&self, at: (f64, f64)) -> Pane {
        if self.sheet.is_some() {
            Pane::Sheet
        } else if self.shows_list() && self.list_place().contains(at) {
            Pane::List
        } else {
            Pane::Page
        }
    }

    pub(super) fn pane(&mut self, pane: Pane) -> Option<&mut Scroll> {
        match pane {
            Pane::List => Some(&mut self.list),
            Pane::Page => Some(&mut self.scroll),
            Pane::Sheet => self.sheet.as_mut().map(|sheet| &mut sheet.scroll),
        }
    }

    pub fn down(&mut self, id: i32, at: (f64, f64), now: Duration) {
        if self.finger.is_some() {
            return;
        }
        let mut thing = self.thing_at(at);
        let pane = self.pane_at(at);
        if pane == Pane::Page {
            self.marked = None;
        }
        if let Some(scroll) = self.pane(pane) {
            // This only stops it.
            if scroll.momentum.stop() != 0.0 {
                thing = None;
            }
        }
        let mut trail = VelocityTracker::new();
        trail.push(now, at.1);
        self.finger = Some(Finger {
            id,
            gate: DragGate::standard(at),
            thing,
            grab: Grab::Tap,
            trail,
        });
    }

    pub fn is_held(&self, id: i32) -> bool {
        self.finger.as_ref().is_some_and(|finger| finger.id == id)
    }

    pub fn motion(&mut self, id: i32, at: (f64, f64), now: Duration) {
        let Some(mut finger) = self.finger.take_if(|finger| finger.id == id) else {
            return;
        };
        let start = finger.gate.origin();
        let (dx, dy) = finger.gate.delta(at);
        finger.trail.push(now, at.1);
        if finger.grab == Grab::Tap {
            if let Some(axis) = finger.gate.update(at) {
                let pane = self.pane_at(start);
                finger.grab = match finger.thing {
                    Some(Thing::Slider(index)) if axis == Axis::Horizontal => Grab::Slide(index),
                    Some(Thing::Area(index)) => match self.area_part(index, start) {
                        Some(part) => Grab::Area(index, part, at),
                        None => Grab::Nothing,
                    },
                    Some(Thing::Handle(index)) => Grab::Move(index),
                    _ if axis == Axis::Vertical && dy.abs() > dx.abs() => {
                        let from = self.pane(pane).map_or(0.0, |scroll| scroll.at);
                        // It starts where the finger is now, and does not jump there.
                        Grab::Scroll(pane, from + dy)
                    }
                    _ => Grab::Nothing,
                };
            }
        }
        match finger.grab {
            Grab::Scroll(pane, from) => {
                if let Some(scroll) = self.pane(pane) {
                    scroll.go(from - dy);
                }
            }
            Grab::Slide(index) => self.slide_to(index, at.0),
            Grab::Area(index, part, from) => {
                self.drag_area(index, part, (at.0 - from.0, at.1 - from.1));
            }
            Grab::Move(index) => self.held_row = Some((index, dy)),
            _ => {}
        }
        self.finger = Some(finger);
    }

    pub(super) fn drag_area(&mut self, index: usize, part: regions::Part, (dx, dy): (f64, f64)) {
        let Some(cell) = self.cells.get(index) else {
            return;
        };
        if let Item::Row {
            control: Control::Area { area, .. },
            ..
        } = &cell.item
        {
            let screen = cell.control;
            let by = (100.0 * dx / screen.w, 100.0 * dy / screen.h);
            self.held_area = Some((index, area.dragged(part, by)));
        }
    }

    pub(super) fn slide_to(&mut self, index: usize, x: f64) {
        let Some(cell) = self.cells.get(index) else {
            return;
        };
        if let Item::Row {
            control: Control::Slider { from, to, step, .. },
            ..
        } = cell.item
        {
            let part = ((x - cell.control.x) / cell.control.w).clamp(0.0, 1.0);
            let steps = (part * (to - from) / step).round();
            // Without this, there would be numbers like 0.30000000000000004.
            let value = ((from + steps * step) * 100.0).round() / 100.0;
            // Nor is there a need for a minus in front of nothing.
            self.slide = Some((index, value + 0.0));
        }
    }

    pub fn up(&mut self, id: i32, now: Duration, files: &Files) -> Option<Act> {
        let finger = self.finger.take_if(|finger| finger.id == id)?;
        match finger.grab {
            Grab::Tap => {
                if let Some(Thing::Slider(index)) = finger.thing {
                    self.slide_to(index, finger.gate.origin().0);
                    return self.let_go();
                }
                self.tap(finger.thing?, files)
            }
            Grab::Slide(_) => self.let_go(),
            Grab::Area(..) => {
                let (index, area) = self.held_area.take()?;
                match &self.cells.get(index)?.item {
                    Item::Row {
                        target: Target::Region(name),
                        ..
                    } => Some(Act::MoveRegion(name.clone(), area)),
                    _ => None,
                }
            }
            Grab::Move(index) => {
                // It goes past those that made room for it.
                let rows = 0..self.cells.len();
                let passed = rows.filter(|row| *row != index && self.makes_room(*row).is_some());
                let passed = passed.count();
                let (_, by) = self.held_row.take()?;
                let target = match &self.cells.get(index)?.item {
                    Item::Row { target, .. } => target,
                    _ => return None,
                };
                let from = match target {
                    Target::Shortcut(on_bar) if passed > 0 => on_bar.index,
                    _ => return None,
                };
                let to = if by > 0.0 {
                    from + passed
                } else {
                    from - passed
                };
                Some(Act::MoveShortcut(from, to))
            }
            Grab::Scroll(pane, _) => {
                let speed = -finger.trail.velocity(now);
                if let Some(scroll) = self.pane(pane).filter(|_| speed != 0.0) {
                    scroll.momentum.speed = speed;
                }
                None
            }
            Grab::Nothing => None,
        }
    }

    pub fn cancel(&mut self) {
        self.finger = None;
        self.slide = None;
        self.held_area = None;
        self.held_row = None;
    }

    /// Set what the slider shows.
    pub(super) fn let_go(&mut self) -> Option<Act> {
        let (index, value) = self.slide.take()?;
        let cell = self.cells.get_mut(index)?;
        let Item::Row {
            control: Control::Slider { value: shown, .. },
            target: Target::Setting(setting),
            ..
        } = &mut cell.item
        else {
            return None;
        };
        *shown = value;
        Some(Act::Set(
            setting.which,
            setting.key,
            Some(Val::Number(value)),
        ))
    }

    pub fn wheel(&mut self, at: (f64, f64), by: f64) {
        let pane = self.pane_at(at);
        if let Some(scroll) = self.pane(pane) {
            scroll.momentum.stop();
            scroll.go(scroll.at + by);
        }
    }

    /// Move along with what was set in motion. Returns whether anything still moves.
    pub fn tick(&mut self, passed: Duration) -> bool {
        let sheet = self.sheet.as_mut().map(|sheet| &mut sheet.scroll);
        let mut any = false;
        for scroll in [&mut self.list, &mut self.scroll].into_iter().chain(sheet) {
            if scroll.momentum.is_moving() {
                scroll.tick(passed);
                any = true;
            }
        }
        any
    }

    pub fn go_to(&mut self, page: Page) {
        self.page = page;
        self.is_open = true;
        self.scroll = Scroll::default();
        self.sheet = None;
        self.problem = None;
        self.marked = None;
        self.is_sought = true;
    }

    /// Open what was found.
    pub(super) fn go_to_spot(&mut self, spot: Spot) {
        self.go_to(spot.page);
        self.query.is_open = false;
        self.picked = Some(spot.clone());
        self.wanted = Some(spot);
    }

    /// Search for something else, or for nothing.
    pub(super) fn ask(&mut self, change: impl FnOnce(&mut Query)) {
        change(&mut self.query);
        self.list = Scroll::default();
        self.picked = None;
        self.is_sought = true;
    }

    pub(super) fn tap(&mut self, thing: Thing, files: &Files) -> Option<Act> {
        self.problem = None;
        if self.sheet.is_none() {
            self.query.is_open = matches!(thing, Thing::Search | Thing::Clear);
        }
        match thing {
            Thing::Entry(index) => match self.lines.get(index)?.entry.clone() {
                Entry::Page(page) => self.go_to(page),
                Entry::Found(found) => self.go_to_spot(found.spot),
                _ => {}
            },
            Thing::Search => self.query.cursor = self.query.text.len(),
            Thing::Clear => self.ask(|query| {
                query.text.clear();
                query.cursor = 0;
            }),
            Thing::Back => self.is_open = false,
            Thing::Close => return Some(Act::Close),
            Thing::Revert(index) => match &self.cells.get(index)?.item {
                Item::Row {
                    back: Some(back), ..
                } => return Some((**back).clone()),
                _ => return None,
            },
            Thing::Outside | Thing::Cancel => self.sheet = None,
            Thing::Save => return self.save(files),
            Thing::Option(index) => return self.pick(index, files),
            Thing::Key(index) => self.press_key(index),
            Thing::Item(index) => return self.touch_item(index, files),
            Thing::Choice(index, choice) => {
                let Item::Row { target, .. } = &self.cells.get(index)?.item else {
                    return None;
                };
                return match target {
                    Target::Style => Some(Act::Light(choice == 1)),
                    Target::Profile(profiles) => profiles.get(choice).copied().map(Act::Profile),
                    Target::Setting(setting) => {
                        let Kind::Choice(choices) = setting.kind else {
                            return None;
                        };
                        let value = choices[choice].1.val();
                        Some(Act::Set(setting.which, setting.key, value))
                    }
                    _ => None,
                };
            }
            Thing::Slider(_) | Thing::Area(_) | Thing::Handle(_) | Thing::Field => {}
        }
        None
    }

    pub(super) fn touch_item(&mut self, index: usize, files: &Files) -> Option<Act> {
        let (title, target, control) = match &self.cells.get(index)?.item {
            Item::Picture { path, .. } => return Some(Act::Wallpaper(path.clone())),
            Item::Missing(_) => return Some(Act::OpenGuide),
            Item::Row {
                title,
                target,
                control,
                ..
            } => (title.clone(), target.clone(), control),
            _ => return None,
        };
        if let Control::Switch(on) = control {
            return Some(match target {
                Target::Setting(setting) => {
                    Act::Set(setting.which, setting.key, Some(Val::Bool(!on)))
                }
                _ => Act::Colors(!on),
            });
        }
        match target {
            Target::Setting(setting) => self.choose_program(setting, files),
            Target::Gesture(slot) => self.choose_action(slot, files),
            Target::KeyBinding(binding) => self.open_key_binding(binding, files),
            Target::AddKeyBinding => {
                self.choose_keys(KeysFor::NewBinding, "Add keyboard shortcut".into(), files);
            }
            Target::Startup(at) => return Some(Act::RemoveStartup(at, title)),
            Target::AddStartup => self.write(Purpose::Startup, ""),
            Target::Listed(list, text) => return Some(Act::RemoveFrom(list, text)),
            Target::AddTo(list, others) => {
                let others = others.into_iter();
                let pick = |(name, text)| (name, Pick::Add(list, text));
                let mut options: Vec<_> = others.map(pick).collect();
                if let Some(what) = list.other {
                    let write = Pick::Write(Purpose::Add(list, what));
                    options.push((format!("Custom {what}…"), write));
                }
                self.open_list(list.add.into(), options, None);
            }
            Target::Shortcut(on_bar) => self.open_shortcut(on_bar, files),
            Target::AddShortcut(names) => {
                let names = names.into_iter();
                let options = names.map(|name| (name.clone(), Pick::AddShortcut(name)));
                let mut options: Vec<_> = options.collect();
                let keys = Pick::Keys(KeysFor::New, "Custom keys".into());
                options.push((CUSTOM_KEYS.into(), keys));
                self.open_list("Add shortcut".into(), options, None);
            }
            Target::AddGesture(slots) => {
                let slots = slots.into_iter();
                let options = slots.map(|slot| (slot.moves_label(), Pick::NewGesture(slot)));
                self.open_list("Add gesture".into(), options.collect(), None);
            }
            Target::RegionName(name) => self.write(Purpose::RegionName(name.clone()), &name),
            Target::RemoveRegion(name) => {
                let title = format!("Remove \"{name}\"?");
                let remove = "Remove region and its gestures".into();
                self.open_list(title, vec![(remove, Pick::RemoveRegion(name))], None);
            }
            Target::AddRegion => return Some(Act::AddRegion),
            Target::WallpaperFolder => {
                return Some(Act::OpenFolder(pages::wallpaper_folder(files)));
            }
            Target::GoTo(page) => self.go_to(page),
            Target::Reset(page) => {
                self.open_list(
                    format!("Reset \"{}\"?", page.title()),
                    vec![("Reset page to defaults".into(), Pick::Reset(page))],
                    None,
                );
            }
            _ => {}
        }
        None
    }

    /// Returns `None` if this means nothing here.
    pub fn key(&mut self, key: &Key, files: &Files) -> Option<Act> {
        if let Some(sheet) = &mut self.sheet {
            match (&mut sheet.body, key) {
                (_, Key::Escape) => self.sheet = None,
                (Body::Field { .. } | Body::Keys(_), Key::Enter) => return self.save(files),
                (Body::Keys(pad), Key::Text(text)) => {
                    let name = if text == " " { "Space" } else { text };
                    pad.use_key(name);
                }
                (Body::Field { text, cursor, .. }, key) => edit(text, cursor, key),
                (Body::List { .. }, Key::Up) => sheet.scroll.go(sheet.scroll.at - SHEET_ROW),
                (Body::List { .. }, Key::Down) => sheet.scroll.go(sheet.scroll.at + SHEET_ROW),
                _ => {}
            }
            return None;
        }
        // Typing starts a search, or goes on with it.
        let is_search = self.query.is_open && self.shows_list();
        let asks = match key {
            Key::Text(text) => is_search || !text.trim().is_empty(),
            Key::Back | Key::BackWord => is_search || !self.query.text.is_empty(),
            Key::Left | Key::Right => is_search,
            _ => false,
        };
        if asks {
            if self.is_narrow() {
                self.is_open = false;
            }
            self.query.is_open = true;
            let before = self.query.text.clone();
            let mut query = std::mem::take(&mut self.query);
            edit(&mut query.text, &mut query.cursor, key);
            if query.text == before {
                self.query = query;
            } else {
                self.ask(|old| *old = query);
            }
            return None;
        }
        let here = Page::ALL.iter().position(|page| *page == self.page);
        match key {
            Key::Enter if is_search => {
                let mut entries = self.lines.iter().map(|line| &line.entry);
                let first = entries.find_map(|entry| match entry {
                    Entry::Found(found) => Some(found.spot.clone()),
                    _ => None,
                });
                if let Some(first) = first {
                    self.go_to_spot(first);
                }
            }
            Key::Escape if self.is_narrow() && self.is_open => self.is_open = false,
            Key::Escape => self.ask(|query| *query = Query::default()),
            Key::Up => self.scroll.go(self.scroll.at - ROW),
            Key::Down => self.scroll.go(self.scroll.at + ROW),
            // From page to page.
            Key::Right => {
                let next = here.unwrap_or_default() + 1;
                self.go_to(Page::ALL[next % Page::ALL.len()]);
            }
            Key::Left => {
                let before = here.unwrap_or_default() + Page::ALL.len() - 1;
                self.go_to(Page::ALL[before % Page::ALL.len()]);
            }
            _ => {}
        }
        None
    }
}

pub(super) fn edit(text: &mut Vec<char>, cursor: &mut usize, key: &Key) {
    match key {
        Key::Text(new) => {
            let new: Vec<char> = new.chars().filter(|c| !c.is_control()).collect();
            let count = new.len();
            text.splice(*cursor..*cursor, new);
            *cursor += count;
        }
        Key::Back if *cursor > 0 => {
            *cursor -= 1;
            text.remove(*cursor);
        }
        Key::BackWord => {
            let before = &text[..*cursor];
            let end = before.iter().rposition(|c| *c != ' ').unwrap_or(0);
            let start = before[..end].iter().rposition(|c| *c == ' ');
            let start = start.map_or(0, |at| at + 1);
            text.drain(start..*cursor);
            *cursor = start;
        }
        Key::Left => *cursor = cursor.saturating_sub(1),
        Key::Right => *cursor = (*cursor + 1).min(text.len()),
        Key::Up => *cursor = 0,
        Key::Down => *cursor = text.len(),
        _ => {}
    }
}
