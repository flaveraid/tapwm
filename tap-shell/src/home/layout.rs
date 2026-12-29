//! Home widget layout, uniqueness rules, All apps custom groups, and TOML persistence.

use std::{collections::HashSet, io::ErrorKind, path::PathBuf, rc::Rc};

use serde::{Deserialize, Serialize};

use super::Category;
use crate::launch;

/// Number of columns on the Home grid.
pub const GRID_COLS: usize = 12;
/// Target number of rows fitting on a normal-height screen without outer scroll.
pub const DEFAULT_ROWS: usize = 12;
/// Maximum row span allowed for a single widget.
pub const MAX_ROW_SPAN: usize = 12;

/// Which apps an apps container widget displays.
/// Each distinct variant may appear at most once on Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppsSource {
    Pinned,
    All,
    Categories,
    Category(Category),
    Recents,
}

impl AppsSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pinned => "Pinned",
            Self::All => "All apps",
            Self::Categories => "Categories",
            Self::Category(category) => category.name(),
            Self::Recents => "Recents",
        }
    }

    pub fn all() -> Vec<Self> {
        let mut sources = vec![Self::Pinned, Self::All, Self::Categories, Self::Recents];
        sources.extend(Category::ALL.into_iter().map(Self::Category));
        sources
    }
}

/// How an apps container renders its items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode {
    #[default]
    Icons,
    List,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Icons => "Icons",
            Self::List => "List",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Icons => Self::List,
            Self::List => Self::Icons,
        }
    }
}

/// Action performed by a button widget on Home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtonAction {
    Settings,
    ControlPanel,
    PowerMenu,
    Lock,
    Keyboard,
    RotationLock,
    Browser,
    Edit,
    Command { label: String, command: String },
}

impl ButtonAction {
    pub fn presets() -> [Self; 8] {
        [
            Self::Settings,
            Self::ControlPanel,
            Self::PowerMenu,
            Self::Lock,
            Self::Keyboard,
            Self::RotationLock,
            Self::Browser,
            Self::Edit,
        ]
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Settings => "Settings",
            Self::ControlPanel => "Controls",
            Self::PowerMenu => "Power",
            Self::Lock => "Lock",
            Self::Keyboard => "Keyboard",
            Self::RotationLock => "Rotate",
            Self::Browser => "Browser",
            Self::Edit => "Edit",
            Self::Command { label, command } => {
                if label.is_empty() {
                    command.as_str()
                } else {
                    label.as_str()
                }
            }
        }
    }
}

/// Widget type placed on the Home grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WidgetKind {
    Clock,
    Weather,
    Search,
    Fan,
    Apps { source: AppsSource, view: ViewMode },
    Button { action: ButtonAction },
}

impl WidgetKind {
    /// Default `(col_span, row_span)` when added to Home.
    pub fn default_span(&self) -> (usize, usize) {
        match self {
            Self::Clock => (5, 2),
            Self::Weather => (3, 2),
            Self::Search => (4, 1),
            Self::Fan => (12, 1),
            Self::Apps {
                source: AppsSource::Pinned,
                ..
            } => (9, 3),
            Self::Apps {
                source: AppsSource::Recents,
                ..
            } => (3, 9),
            Self::Apps {
                source: AppsSource::All | AppsSource::Categories,
                ..
            } => (9, 6),
            Self::Apps {
                source: AppsSource::Category(_),
                ..
            } => (6, 4),
            Self::Button { .. } => (2, 1),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Clock => "Clock".into(),
            Self::Weather => "Weather".into(),
            Self::Search => "Search".into(),
            Self::Fan => "Fan".into(),
            Self::Apps { source, .. } => source.label().into(),
            Self::Button { action } => action.label().into(),
        }
    }

    /// True when both widgets claim the same unique slot (same apps source or singleton widget).
    pub fn conflicts_with(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Clock, Self::Clock)
            | (Self::Weather, Self::Weather)
            | (Self::Search, Self::Search)
            | (Self::Fan, Self::Fan) => true,
            (Self::Apps { source: a, .. }, Self::Apps { source: b, .. }) => a == b,
            _ => false,
        }
    }

    pub fn is_header_info(&self) -> bool {
        matches!(self, Self::Clock | Self::Weather)
    }
}

/// A widget placed on the 12-column Home grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Widget {
    pub id: u32,
    pub kind: WidgetKind,
    pub col: usize,
    pub row: usize,
    pub col_span: usize,
    pub row_span: usize,
}

impl Widget {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.col < other.col + other.col_span
            && self.col + self.col_span > other.col
            && self.row < other.row + other.row_span
            && self.row + self.row_span > other.row
    }
}

/// A user-defined group (folder) inside the All apps container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppGroup {
    pub name: String,
    #[serde(default)]
    pub apps: Vec<String>,
}

/// The complete saved Home layout and All apps custom groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub widgets: Vec<Widget>,
    pub all_groups: Vec<AppGroup>,
}

impl Default for Layout {
    fn default() -> Self {
        let mut layout = Self {
            widgets: default_widgets(),
            all_groups: Vec::new(),
        };
        layout.sanitize();
        layout
    }
}

pub fn default_widgets() -> Vec<Widget> {
    let w = |id, kind, col, row, col_span, row_span| Widget {
        id,
        kind,
        col,
        row,
        col_span,
        row_span,
    };
    vec![
        w(1, WidgetKind::Clock, 0, 0, 5, 2),
        w(2, WidgetKind::Weather, 5, 0, 3, 2),
        w(3, WidgetKind::Search, 8, 0, 4, 1),
        w(
            4,
            WidgetKind::Button {
                action: ButtonAction::Settings,
            },
            8,
            1,
            2,
            1,
        ),
        w(
            5,
            WidgetKind::Button {
                action: ButtonAction::Edit,
            },
            10,
            1,
            2,
            1,
        ),
        w(
            6,
            WidgetKind::Apps {
                source: AppsSource::Pinned,
                view: ViewMode::Icons,
            },
            0,
            2,
            9,
            3,
        ),
        w(
            7,
            WidgetKind::Apps {
                source: AppsSource::All,
                view: ViewMode::Icons,
            },
            0,
            5,
            9,
            6,
        ),
        w(
            8,
            WidgetKind::Apps {
                source: AppsSource::Recents,
                view: ViewMode::List,
            },
            9,
            2,
            3,
            9,
        ),
        w(9, WidgetKind::Fan, 0, 11, 12, 1),
    ]
}

impl Layout {
    pub fn reset(&mut self) {
        self.widgets = default_widgets();
        self.sanitize();
    }

    pub fn widget(&self, id: u32) -> Option<&Widget> {
        self.widgets.iter().find(|w| w.id == id)
    }

    pub fn widget_mut(&mut self, id: u32) -> Option<&mut Widget> {
        self.widgets.iter_mut().find(|w| w.id == id)
    }

    pub fn has_clock(&self) -> bool {
        self.widgets
            .iter()
            .any(|w| matches!(w.kind, WidgetKind::Clock))
    }

    pub fn has_weather(&self) -> bool {
        self.widgets
            .iter()
            .any(|w| matches!(w.kind, WidgetKind::Weather))
    }

    pub fn row_count(&self) -> usize {
        self.widgets
            .iter()
            .map(|w| w.row + w.row_span)
            .max()
            .unwrap_or(1)
            .max(1)
    }

    pub fn next_id(&self) -> u32 {
        self.widgets.iter().map(|w| w.id).max().unwrap_or(0) + 1
    }

    /// Enforce bounds, unique ids, unique apps sources/singletons, and zero overlaps.
    pub fn sanitize(&mut self) {
        let mut used_ids = HashSet::new();
        let mut next_id = self.widgets.iter().map(|w| w.id).max().unwrap_or(0) + 1;
        let mut kept: Vec<Widget> = Vec::with_capacity(self.widgets.len());

        for mut widget in self.widgets.drain(..) {
            if kept
                .iter()
                .any(|other| other.kind.conflicts_with(&widget.kind))
            {
                continue;
            }
            if widget.id == 0 || !used_ids.insert(widget.id) {
                widget.id = next_id;
                next_id += 1;
                used_ids.insert(widget.id);
            }
            widget.col_span = widget.col_span.clamp(1, GRID_COLS);
            widget.row_span = widget.row_span.clamp(1, MAX_ROW_SPAN);
            widget.col = widget.col.min(GRID_COLS - widget.col_span);
            kept.push(widget);
        }

        self.widgets = kept;
        self.resolve_overlaps(None);

        // Ensure no app belongs to more than one custom All apps group.
        let mut seen_apps = HashSet::new();
        self.all_groups.retain_mut(|group| {
            let name = group.name.trim().to_string();
            group.name = if name.is_empty() {
                "Group".into()
            } else {
                name
            };
            group.apps.retain(|id| seen_apps.insert(id.clone()));
            !group.apps.is_empty()
        });
    }

    /// Push overlapping widgets down while keeping `anchor` (if any) fixed.
    fn resolve_overlaps(&mut self, anchor: Option<u32>) {
        // Order: anchor first, then top-to-bottom, left-to-right, id.
        let mut order: Vec<usize> = (0..self.widgets.len()).collect();
        order.sort_by_key(|&idx| {
            let w = &self.widgets[idx];
            (anchor != Some(w.id), w.row, w.col, w.id)
        });

        let mut placed: Vec<Widget> = Vec::with_capacity(self.widgets.len());
        for idx in order {
            let mut w = self.widgets[idx].clone();
            while let Some(blocker) = placed.iter().find(|other| other.overlaps(&w)) {
                w.row = blocker.row + blocker.row_span;
            }
            placed.push(w);
        }

        // Write updated positions back preserving widget slice order.
        for updated in placed {
            if let Some(target) = self.widgets.iter_mut().find(|w| w.id == updated.id) {
                target.row = updated.row;
                target.col = updated.col;
            }
        }
    }

    /// Move a widget to `(col, row)`. Swaps cleanly if dropping onto a single same-size widget;
    /// otherwise anchors the moved widget and pushes colliding widgets downward.
    pub fn move_widget(&mut self, id: u32, col: usize, row: usize) -> bool {
        let Some(index) = self.widgets.iter().position(|w| w.id == id) else {
            return false;
        };
        let old = self.widgets[index].clone();
        let target_col = col.min(GRID_COLS - old.col_span);
        if old.col == target_col && old.row == row {
            return false;
        }
        let candidate = Widget {
            col: target_col,
            row,
            ..old.clone()
        };
        let hits: Vec<usize> = self
            .widgets
            .iter()
            .enumerate()
            .filter(|(i, w)| *i != index && w.overlaps(&candidate))
            .map(|(i, _)| i)
            .collect();
        if hits.len() == 1 {
            let other_idx = hits[0];
            let other = &self.widgets[other_idx];
            if other.col_span == old.col_span
                && other.row_span == old.row_span
                && other.col == target_col
                && other.row == row
            {
                self.widgets[other_idx].col = old.col;
                self.widgets[other_idx].row = old.row;
                self.widgets[index].col = target_col;
                self.widgets[index].row = row;
                return true;
            }
        }
        self.widgets[index].col = target_col;
        self.widgets[index].row = row;
        self.resolve_overlaps(Some(id));
        true
    }

    pub fn resize_widget(&mut self, id: u32, col_span: usize, row_span: usize) -> bool {
        let Some(w) = self.widgets.iter_mut().find(|w| w.id == id) else {
            return false;
        };
        let new_col_span = col_span.clamp(1, GRID_COLS - w.col);
        let new_row_span = row_span.clamp(1, MAX_ROW_SPAN);
        if w.col_span == new_col_span && w.row_span == new_row_span {
            return false;
        }
        w.col_span = new_col_span;
        w.row_span = new_row_span;
        self.resolve_overlaps(Some(id));
        true
    }

    /// Add a widget at the first open grid slot fitting its default span.
    pub fn add_widget(&mut self, kind: WidgetKind) -> Option<u32> {
        if self.widgets.iter().any(|w| w.kind.conflicts_with(&kind)) {
            return None;
        }
        let (col_span, row_span) = kind.default_span();
        let id = self.next_id();
        let max_row = self.row_count();
        let mut placed = None;
        'search: for row in 0..=max_row {
            for col in 0..=(GRID_COLS - col_span) {
                let candidate = Widget {
                    id,
                    kind: kind.clone(),
                    col,
                    row,
                    col_span,
                    row_span,
                };
                if !self.widgets.iter().any(|w| w.overlaps(&candidate)) {
                    placed = Some(candidate);
                    break 'search;
                }
            }
        }
        let widget = placed.unwrap_or(Widget {
            id,
            kind,
            col: 0,
            row: max_row,
            col_span,
            row_span,
        });
        self.widgets.push(widget);
        Some(id)
    }

    pub fn remove_widget(&mut self, id: u32) -> bool {
        let before = self.widgets.len();
        self.widgets.retain(|w| w.id != id);
        self.widgets.len() != before
    }

    pub fn set_widget_view(&mut self, id: u32, view: ViewMode) -> bool {
        let Some(widget) = self.widget_mut(id) else {
            return false;
        };
        if let WidgetKind::Apps { view: current, .. } = &mut widget.kind {
            if *current != view {
                *current = view;
                return true;
            }
        }
        false
    }

    pub fn set_widget_source(&mut self, id: u32, source: AppsSource) -> bool {
        let candidate = WidgetKind::Apps {
            source,
            view: ViewMode::Icons,
        };
        if self
            .widgets
            .iter()
            .any(|w| w.id != id && w.kind.conflicts_with(&candidate))
        {
            return false;
        }
        let Some(widget) = self.widget_mut(id) else {
            return false;
        };
        if let WidgetKind::Apps {
            source: current, ..
        } = &mut widget.kind
        {
            if *current != source {
                *current = source;
                return true;
            }
        }
        false
    }

    pub fn set_button_action(&mut self, id: u32, action: ButtonAction) -> bool {
        let Some(widget) = self.widget_mut(id) else {
            return false;
        };
        if let WidgetKind::Button { action: current } = &mut widget.kind {
            if *current != action {
                *current = action;
                return true;
            }
        }
        false
    }

    pub fn unused_sources(&self) -> Vec<AppsSource> {
        AppsSource::all()
            .into_iter()
            .filter(|source| {
                let kind = WidgetKind::Apps {
                    source: *source,
                    view: ViewMode::Icons,
                };
                !self.widgets.iter().any(|w| w.kind.conflicts_with(&kind))
            })
            .collect()
    }

    /// Widget kinds currently available in the Add Widget menu.
    pub fn available_add_kinds(&self) -> Vec<WidgetKind> {
        let mut kinds = Vec::new();
        for singleton in [
            WidgetKind::Clock,
            WidgetKind::Weather,
            WidgetKind::Search,
            WidgetKind::Fan,
        ] {
            if !self
                .widgets
                .iter()
                .any(|w| w.kind.conflicts_with(&singleton))
            {
                kinds.push(singleton);
            }
        }
        for source in self.unused_sources() {
            let view = if source == AppsSource::Recents {
                ViewMode::List
            } else {
                ViewMode::Icons
            };
            kinds.push(WidgetKind::Apps { source, view });
        }
        for action in ButtonAction::presets() {
            kinds.push(WidgetKind::Button { action });
        }
        kinds
    }

    // ---- All apps custom grouping ----

    pub fn group_of_app(&self, app_id: &str) -> Option<usize> {
        self.all_groups
            .iter()
            .position(|group| group.apps.iter().any(|id| id == app_id))
    }

    pub fn create_all_group(&mut self, first: &str, second: &str, name: &str) -> bool {
        if first == second {
            return false;
        }
        self.remove_app_from_any_group(first);
        self.remove_app_from_any_group(second);
        let title = if name.trim().is_empty() {
            "Group"
        } else {
            name.trim()
        };
        self.all_groups.push(AppGroup {
            name: title.into(),
            apps: vec![first.into(), second.into()],
        });
        self.tidy_groups();
        true
    }

    pub fn add_to_all_group(&mut self, group: usize, app_id: &str) -> bool {
        if group >= self.all_groups.len() {
            return false;
        }
        if self.all_groups[group].apps.iter().any(|id| id == app_id) {
            return false;
        }
        let target_name = self.all_groups[group].name.clone();
        let previous = self.group_of_app(app_id);
        // Remove from previous group, then insert into the matching group by reference.
        if let Some(prev) = previous {
            if prev != group {
                self.all_groups[prev].apps.retain(|id| id != app_id);
            }
        }
        if let Some(target) = self.all_groups.get_mut(group) {
            target.apps.push(app_id.into());
        } else if let Some(target) = self.all_groups.iter_mut().find(|g| g.name == target_name) {
            target.apps.push(app_id.into());
        }
        self.tidy_groups();
        true
    }

    pub fn remove_from_all_group(&mut self, group: usize, app_id: &str) -> bool {
        let Some(entry) = self.all_groups.get_mut(group) else {
            return false;
        };
        let before = entry.apps.len();
        entry.apps.retain(|id| id != app_id);
        let changed = entry.apps.len() != before;
        self.tidy_groups();
        changed
    }

    pub fn ungroup_all_group(&mut self, group: usize) -> bool {
        if group >= self.all_groups.len() {
            return false;
        }
        self.all_groups.remove(group);
        true
    }

    pub fn rename_all_group(&mut self, group: usize, name: &str) -> bool {
        let trimmed = name.trim();
        let Some(entry) = self.all_groups.get_mut(group) else {
            return false;
        };
        if trimmed.is_empty() || entry.name == trimmed {
            return false;
        }
        entry.name = trimmed.into();
        true
    }

    fn remove_app_from_any_group(&mut self, app_id: &str) {
        for group in &mut self.all_groups {
            group.apps.retain(|id| id != app_id);
        }
    }

    fn tidy_groups(&mut self) {
        self.all_groups.retain(|group| group.apps.len() >= 2);
    }
}

// ---- TOML persistence ----

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct RawFile {
    #[serde(default)]
    widget: Vec<RawWidget>,
    #[serde(default)]
    all_group: Vec<AppGroup>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct RawWidget {
    kind: RawKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<RawSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    category: Option<Category>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<ViewMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    action: Option<RawAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    col: usize,
    row: usize,
    col_span: usize,
    row_span: usize,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RawKind {
    Clock,
    Weather,
    Search,
    Fan,
    Apps,
    Button,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RawSource {
    Pinned,
    All,
    Categories,
    Category,
    Recents,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RawAction {
    Settings,
    ControlPanel,
    PowerMenu,
    Lock,
    Keyboard,
    RotationLock,
    Browser,
    Edit,
    Command,
}

impl From<&Widget> for RawWidget {
    fn from(w: &Widget) -> Self {
        let mut raw = Self {
            kind: RawKind::Clock,
            source: None,
            category: None,
            view: None,
            action: None,
            label: None,
            command: None,
            col: w.col,
            row: w.row,
            col_span: w.col_span,
            row_span: w.row_span,
        };
        match &w.kind {
            WidgetKind::Clock => raw.kind = RawKind::Clock,
            WidgetKind::Weather => raw.kind = RawKind::Weather,
            WidgetKind::Search => raw.kind = RawKind::Search,
            WidgetKind::Fan => raw.kind = RawKind::Fan,
            WidgetKind::Apps { source, view } => {
                raw.kind = RawKind::Apps;
                raw.view = Some(*view);
                match source {
                    AppsSource::Pinned => raw.source = Some(RawSource::Pinned),
                    AppsSource::All => raw.source = Some(RawSource::All),
                    AppsSource::Categories => raw.source = Some(RawSource::Categories),
                    AppsSource::Recents => raw.source = Some(RawSource::Recents),
                    AppsSource::Category(cat) => {
                        raw.source = Some(RawSource::Category);
                        raw.category = Some(*cat);
                    }
                }
            }
            WidgetKind::Button { action } => {
                raw.kind = RawKind::Button;
                match action {
                    ButtonAction::Settings => raw.action = Some(RawAction::Settings),
                    ButtonAction::ControlPanel => raw.action = Some(RawAction::ControlPanel),
                    ButtonAction::PowerMenu => raw.action = Some(RawAction::PowerMenu),
                    ButtonAction::Lock => raw.action = Some(RawAction::Lock),
                    ButtonAction::Keyboard => raw.action = Some(RawAction::Keyboard),
                    ButtonAction::RotationLock => raw.action = Some(RawAction::RotationLock),
                    ButtonAction::Browser => raw.action = Some(RawAction::Browser),
                    ButtonAction::Edit => raw.action = Some(RawAction::Edit),
                    ButtonAction::Command { label, command } => {
                        raw.action = Some(RawAction::Command);
                        raw.label = Some(label.clone());
                        raw.command = Some(command.clone());
                    }
                }
            }
        }
        raw
    }
}

impl RawWidget {
    fn into_widget(self, id: u32) -> Option<Widget> {
        let kind = match self.kind {
            RawKind::Clock => WidgetKind::Clock,
            RawKind::Weather => WidgetKind::Weather,
            RawKind::Search => WidgetKind::Search,
            RawKind::Fan => WidgetKind::Fan,
            RawKind::Apps => {
                let source = match self.source? {
                    RawSource::Pinned => AppsSource::Pinned,
                    RawSource::All => AppsSource::All,
                    RawSource::Categories => AppsSource::Categories,
                    RawSource::Recents => AppsSource::Recents,
                    RawSource::Category => AppsSource::Category(self.category?),
                };
                WidgetKind::Apps {
                    source,
                    view: self.view.unwrap_or_default(),
                }
            }
            RawKind::Button => {
                let action = match self.action? {
                    RawAction::Settings => ButtonAction::Settings,
                    RawAction::ControlPanel => ButtonAction::ControlPanel,
                    RawAction::PowerMenu => ButtonAction::PowerMenu,
                    RawAction::Lock => ButtonAction::Lock,
                    RawAction::Keyboard => ButtonAction::Keyboard,
                    RawAction::RotationLock => ButtonAction::RotationLock,
                    RawAction::Browser => ButtonAction::Browser,
                    RawAction::Edit => ButtonAction::Edit,
                    RawAction::Command => {
                        let command = self.command.unwrap_or_default();
                        if command.trim().is_empty() {
                            return None;
                        }
                        ButtonAction::Command {
                            label: self.label.unwrap_or_default(),
                            command,
                        }
                    }
                };
                WidgetKind::Button { action }
            }
        };
        Some(Widget {
            id,
            kind,
            col: self.col,
            row: self.row,
            col_span: self.col_span,
            row_span: self.row_span,
        })
    }
}

/// Persisted Home layout and custom All apps groups (`home.toml`).
#[derive(Debug, Default)]
pub struct HomeStore {
    path: Option<PathBuf>,
    pub layout: Rc<Layout>,
}

impl HomeStore {
    pub fn load(path: Option<PathBuf>) -> Self {
        let Some(ref file_path) = path else {
            return Self {
                path,
                layout: Rc::new(Layout::default()),
            };
        };
        let text = match std::fs::read_to_string(file_path) {
            Ok(text) => text,
            Err(_) => {
                return Self {
                    path,
                    layout: Rc::new(Layout::default()),
                };
            }
        };
        let raw: RawFile = toml::from_str(&text).unwrap_or_else(|err| {
            eprintln!("tap-shell: cannot read Home layout: {err}");
            let _ = std::fs::rename(file_path, file_path.with_extension("toml.broken"));
            RawFile::default()
        });
        let widgets: Vec<Widget> = raw
            .widget
            .into_iter()
            .enumerate()
            .filter_map(|(idx, raw)| raw.into_widget(idx as u32 + 1))
            .collect();
        let mut layout = if widgets.is_empty() {
            Layout {
                widgets: default_widgets(),
                all_groups: raw.all_group,
            }
        } else {
            Layout {
                widgets,
                all_groups: raw.all_group,
            }
        };
        layout.sanitize();
        Self {
            path,
            layout: Rc::new(layout),
        }
    }

    pub fn set(&mut self, mut layout: Layout) {
        layout.sanitize();
        if *self.layout == layout {
            return;
        }
        self.layout = Rc::new(layout);
        if let Err(err) = self.save() {
            eprintln!("tap-shell: cannot save Home layout: {err}");
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let raw = RawFile {
            widget: self.layout.widgets.iter().map(RawWidget::from).collect(),
            all_group: self.layout.all_groups.clone(),
        };
        let text = toml::to_string(&raw)
            .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
        launch::write_whole(path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_has_no_overlaps_or_duplicates() {
        let layout = Layout::default();
        assert!(layout.has_clock());
        assert!(layout.has_weather());
        assert_eq!(layout.row_count(), DEFAULT_ROWS);
        for (i, a) in layout.widgets.iter().enumerate() {
            assert!(a.col + a.col_span <= GRID_COLS);
            for b in &layout.widgets[..i] {
                assert!(!a.overlaps(b), "{a:?} overlaps {b:?}");
                assert!(!a.kind.conflicts_with(&b.kind), "{a:?} conflicts {b:?}");
            }
        }
    }

    #[test]
    fn sanitize_enforces_uniqueness_bounds_and_overlaps() {
        let mut layout = Layout {
            widgets: vec![
                Widget {
                    id: 1,
                    kind: WidgetKind::Apps {
                        source: AppsSource::Pinned,
                        view: ViewMode::Icons,
                    },
                    col: 0,
                    row: 0,
                    col_span: 6,
                    row_span: 3,
                },
                Widget {
                    id: 2,
                    kind: WidgetKind::Apps {
                        source: AppsSource::Pinned,
                        view: ViewMode::List,
                    },
                    col: 6,
                    row: 0,
                    col_span: 6,
                    row_span: 3,
                },
                Widget {
                    id: 1, // duplicate id
                    kind: WidgetKind::Apps {
                        source: AppsSource::Category(Category::Games),
                        view: ViewMode::List,
                    },
                    col: 10, // overflows 12 -> clamped to 5, overlapping widget 1 (0..6)
                    row: 1,
                    col_span: 7,
                    row_span: 2,
                },
            ],
            all_groups: vec![
                AppGroup {
                    name: "One".into(),
                    apps: vec!["a".into(), "b".into()],
                },
                AppGroup {
                    name: " ".into(),
                    apps: vec!["b".into(), "c".into()],
                },
            ],
        };
        layout.sanitize();
        assert_eq!(layout.widgets.len(), 2);
        assert_ne!(layout.widgets[0].id, layout.widgets[1].id);
        assert_eq!(layout.widgets[1].col, 5);
        assert_eq!(layout.widgets[1].row, 3);
        assert_eq!(layout.all_groups[1].name, "Group");
        assert_eq!(layout.all_groups[1].apps, vec!["c"]);
    }

    #[test]
    fn move_resize_add_remove_and_all_groups_work() {
        let mut layout = Layout::default();
        assert!(layout
            .add_widget(WidgetKind::Apps {
                source: AppsSource::All,
                view: ViewMode::List,
            })
            .is_none());
        let games = layout
            .add_widget(WidgetKind::Apps {
                source: AppsSource::Category(Category::Games),
                view: ViewMode::List,
            })
            .unwrap();
        assert!(layout
            .add_widget(WidgetKind::Apps {
                source: AppsSource::Category(Category::Games),
                view: ViewMode::Icons,
            })
            .is_none());
        assert!(layout.set_widget_view(games, ViewMode::Icons));
        assert!(layout.move_widget(games, 2, 0));
        assert!(layout.resize_widget(games, 4, 2));
        for (i, a) in layout.widgets.iter().enumerate() {
            for b in &layout.widgets[..i] {
                assert!(!a.overlaps(b), "{a:?} overlaps {b:?}");
            }
        }
        assert!(layout.remove_widget(games));

        assert!(layout.create_all_group("a", "b", "Fun"));
        assert!(layout.add_to_all_group(0, "c"));
        assert!(layout.rename_all_group(0, "Play"));
        assert_eq!(layout.all_groups[0].name, "Play");
        assert!(layout.remove_from_all_group(0, "c"));
        assert!(layout.remove_from_all_group(0, "b"));
        assert!(layout.all_groups.is_empty());
    }

    #[test]
    fn home_store_round_trips_and_recovers_broken_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("home.toml");
        let mut store = HomeStore::load(Some(path.clone()));
        let mut layout = (*store.layout).clone();
        layout.add_widget(WidgetKind::Apps {
            source: AppsSource::Category(Category::Games),
            view: ViewMode::List,
        });
        layout.add_widget(WidgetKind::Button {
            action: ButtonAction::Command {
                label: "Files".into(),
                command: "nautilus".into(),
            },
        });
        layout.create_all_group("chess", "go", "Board");
        store.set(layout.clone());

        let reloaded = HomeStore::load(Some(path.clone()));
        assert_eq!(reloaded.layout.widgets.len(), layout.widgets.len());
        assert_eq!(reloaded.layout.all_groups, layout.all_groups);

        std::fs::write(&path, "[[widget]]\nkind = 'nope'").unwrap();
        let recovered = HomeStore::load(Some(path.clone()));
        assert_eq!(recovered.layout.widgets.len(), default_widgets().len());
        assert!(path.with_extension("toml.broken").exists());
    }
}
