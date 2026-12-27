//! What reports of progress do with the bars.

use super::State;
use crate::progress::{Reports, Tasks};

impl State {
    /// Listen to apps, if the settings say so.
    pub(super) fn start_progress(&mut self) {
        self.reports = None;
        self.tasks = Tasks::default();
        if self.config.progress {
            self.reports = Reports::start(self.sources.session_bus.as_deref())
                .inspect_err(|err| eprintln!("tap-shell: there are no reports of progress: {err}"))
                .ok();
        }
    }

    pub(super) fn update_progress(&mut self) {
        let updates = self.reports.as_ref().map(Reports::updates);
        let updates = updates.unwrap_or_default();
        if updates.is_empty() {
            return;
        }
        let windows: Vec<_> = self.views.iter().flat_map(|v| v.strip.in_use()).collect();
        for update in updates {
            self.tasks.take(update, &windows);
        }
        self.mark_windows();
    }
}
