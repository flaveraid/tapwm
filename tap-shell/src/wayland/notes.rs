//! What notifications do with the bars and the panel.

use std::{error::Error, rc::Rc, time::Duration};

use wayland_client::QueueHandle;

use super::State;
use crate::{
    bubble::{self, Bubble},
    notices::{is_from, Note, Notices, Reason, Update, Urgency, DEFAULT},
    panel::Panel,
};

impl State {
    /// Take what apps send, and see to the bubble.
    pub(super) fn update_notes(
        &mut self,
        now: Duration,
        qh: &QueueHandle<Self>,
    ) -> Result<(), Box<dyn Error>> {
        let updates = self.notices.as_ref().map(Notices::updates);
        let mut is_new = false;
        for update in updates.unwrap_or_default() {
            match update {
                Update::New(note) => {
                    self.note_came(Rc::new(*note), now, qh);
                    is_new = true;
                }
                Update::Close(id) => {
                    is_new |= self.board.remove(id);
                    if let Some(bubble) = self.bubble.as_mut().filter(|b| b.note.id == id) {
                        bubble.close();
                    }
                }
                Update::Own(is_own) => self.board.is_own = is_own,
            }
        }
        for view in &self.views {
            let strip = &view.strip;
            let active = strip.windows.iter().find(|w| w.id == strip.active);
            is_new |= active.is_some_and(|window| self.board.visited(window));
        }
        if is_new {
            self.mark_windows();
        }
        if let Some(bubble) = &mut self.bubble {
            if let Some(view) = self.views.iter().find(|view| view.id == bubble.view) {
                bubble.scale = view.scale;
            }
            bubble.draw(now, &mut self.labels, &self.globals, qh)?;
            if bubble.is_gone() {
                self.drop_bubble();
            }
        }
        Ok(())
    }

    fn tell_closed(&self, id: u32, reason: Reason) {
        if let Some(notices) = &self.notices {
            notices.closed(id, reason);
        }
    }

    fn note_came(&mut self, note: Rc<Note>, now: Duration, qh: &QueueHandle<Self>) {
        let is_shown = if note.transient {
            !self.board.is_quiet || note.urgency == Urgency::Critical
        } else {
            let (is_shown, gone) = self.board.add(note.clone(), now);
            if let Some(gone) = gone {
                self.tell_closed(gone, Reason::Expired);
            }
            is_shown
        };
        if let Some(bubble) = self.bubble.as_mut().filter(|b| b.note.id == note.id) {
            return bubble.replace(note);
        }
        let is_busy = |bubble: &Bubble| {
            let matters = bubble.note.urgency == Urgency::Critical;
            matters && note.urgency != Urgency::Critical && !bubble.is_closing()
        };
        // What is in the panel can be seen already, and previews leave no space.
        let is_open = self.panel.as_ref().is_some_and(|panel| !panel.is_closing())
            || self.views.iter().any(|view| view.is_open());
        if !is_shown || is_open || self.bubble.as_ref().is_some_and(is_busy) {
            if note.transient {
                self.tell_closed(note.id, Reason::Expired);
            }
            return;
        }
        self.drop_bubble();
        let place = self.views.iter().find_map(|view| {
            let window = view.strip.windows.iter().find(|w| is_from(&note, w))?;
            Some((view, view.piece_of(window.id, &self.config)?))
        });
        let place = place.or_else(|| {
            let view = self.views.first()?;
            Some((view, view.elsewhere(&self.config)))
        });
        if let Some((view, from)) = place {
            let screen = (view.id, &view.output, view.scale);
            let place = (from, view.screen().0);
            let bubble = Bubble::new(screen, note, place, &self.globals, qh);
            view.mark_self_animated(&bubble.card.surface);
            self.bubble = Some(bubble);
        }
    }

    pub(super) fn drop_bubble(&mut self) {
        if let Some(bubble) = self.bubble.take() {
            bubble.destroy();
            if bubble.note.transient {
                self.tell_closed(bubble.note.id, Reason::Expired);
            }
        }
    }

    /// Someone used the bubble.
    pub(super) fn bubble_used(&mut self, act: Option<bubble::Act>) {
        let (Some(act), Some(bubble)) = (act, &mut self.bubble) else {
            return;
        };
        bubble.close();
        let note = bubble.note.clone();
        match act {
            bubble::Act::Open => self.open_note(&note),
            bubble::Act::Press(index) => {
                if let (Some(notices), Some(action)) = (&self.notices, note.actions.get(index)) {
                    notices.act(note.id, &action.key);
                }
                self.finish(&note);
            }
        }
    }

    /// Go to where it came from.
    pub(super) fn open_note(&mut self, note: &Note) {
        for view in &self.views {
            let from = |window: &&_| is_from(note, window);
            let windows = &view.strip.windows;
            let active = windows.iter().filter(|w| w.id == view.strip.active);
            if let Some(window) = active.chain(windows).find(from) {
                view.go_to_window(window.id);
                break;
            }
        }
        if let (Some(notices), true) = (&self.notices, note.has_default) {
            notices.act(note.id, DEFAULT);
        }
        self.finish(note);
    }

    /// It has been dealt with.
    fn finish(&mut self, note: &Note) {
        if !note.resident {
            self.dismiss(note.id);
        }
    }

    pub(super) fn dismiss(&mut self, id: u32) {
        if self.board.remove(id) {
            self.tell_closed(id, Reason::Dismissed);
            self.mark_windows();
        }
    }

    pub(super) fn dismiss_all(&mut self) {
        while let Some(entry) = self.board.entries.first() {
            self.dismiss(entry.note.id);
        }
    }

    /// Whether something about the panel shows notifications.
    pub(super) fn has_notes(&self) -> bool {
        self.board.is_own && self.notices.is_some()
    }

    /// The panel shows everything, so there is no need for a bubble.
    pub(super) fn hide_bubble(&mut self) {
        let is_open = self
            .panel
            .as_ref()
            .is_some_and(|panel: &Panel| !panel.is_closing());
        if let (true, Some(bubble)) = (is_open, &mut self.bubble) {
            bubble.close();
        }
    }
}
