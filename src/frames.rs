//! When screens are drawn, and when windows are told to draw their next frame.

use std::time::Duration;

use smithay::{
    backend::renderer::element::RenderElementStates,
    desktop::{
        utils::{send_frames_surface_tree, with_surfaces_surface_tree},
        Window,
    },
    input::pointer::CursorImageStatus,
    reexports::calloop::timer::{TimeoutAction, Timer},
};
use tracing::{debug, warn};

use crate::{
    backend::Drawn,
    layers::{ABOVE, BELOW},
    monitors::{Monitor, MonitorId},
    presentation::{refresh_interval, Shown, Waiting},
    scene::pointer_on,
    state::{has_caught_up, App},
};

/// Windows that are off screen are told to draw this long after they last did, so that apps
/// which wait for a frame before doing anything else do not hang.
const HIDDEN_FRAME_INTERVAL: Duration = Duration::from_secs(1);

/// Some displays give a refresh rate that is far too low.
const LONGEST_FRAME: Duration = Duration::from_secs(1);

impl App {
    /// Whether the next frame of a screen will differ even if nothing else happens.
    pub fn is_moving(&self, monitor: &Monitor) -> bool {
        monitor.is_moving(&self.settings.config.animations)
            || (monitor.id == self.monitors.tablet().id
                && (self.input.touches.is_fading() || self.shortcut_label.is_fading()))
    }

    pub fn draw_if_needed(&mut self, id: MonitorId) {
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        if !monitor.enabled
            || monitor.frame_pending
            || !(monitor.needs_redraw || self.is_moving(monitor))
        {
            return;
        }
        let now = self.now();
        self.update_panels(id, now);
        let is_tablet = id == self.monitors.tablet().id;
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        if monitor.strip.waiting_for().all(has_caught_up) {
            monitor.strip.stop_waiting(now);
        }
        monitor.strip.tick(now);
        monitor.tick_bar(&self.settings.config.animations, now);
        monitor.tick_floats(now);
        if is_tablet {
            self.input.touches.tick(now);
            self.shortcut_label.tick(now);
        }
        monitor.needs_redraw = false;
        self.arrange_overview(id, now);
        self.update_labels(id);
        self.update_problems(id);
        let started = self.now();
        let Some(monitor) = self.monitors.get(id) else {
            return;
        };
        // For the log, to tell what makes a frame late.
        let since_refresh = monitor.refreshed.map(|last| started.saturating_sub(last));
        let next_refresh = monitor.next_refresh(now);
        let Some((backend, scene)) = self.scene(id, now) else {
            return;
        };
        let (drawn, is_queued, has_changed) = match backend.draw(&scene) {
            Ok(Drawn::Not) => return,
            Ok(Drawn::Queued(drawn)) => (drawn, true, true),
            Ok(Drawn::Unannounced(drawn)) => (drawn, false, true),
            Ok(Drawn::Unchanged(drawn)) => (drawn, false, false),
            Err(err) => {
                warn!(%err, "could not draw a frame");
                self.monitors.redraw(id);
                self.wait_one_frame(id);
                return;
            }
        };
        let took = self.now().saturating_sub(started);
        debug!(monitor = ?id, ?since_refresh, ?took, is_queued, "drew a frame");
        let waiting = self.send_visible_frames(id, &drawn);
        let is_awaited = waiting.is_awaited;
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.lock_screen.drawn = self.lock.is_covered();
            monitor.waiting = waiting;
            monitor.drawn_for = next_refresh;
        }
        self.capture.drawn(id);
        if !is_queued {
            self.frame_shown(id, Shown::unannounced(self.now()));
        }
        let is_awaited = self.release_drawn(id) || is_awaited;
        if is_queued {
            self.monitors.set_frame_pending(id, true);
        } else if has_changed || is_awaited || self.will_change(id) {
            self.wait_one_frame(id);
        }
        // Otherwise the next frame need not wait. Vulkan apps send an empty one after each of
        // theirs, and waiting for that would make the next real one late.
    }

    fn will_change(&self, id: MonitorId) -> bool {
        let monitor = self.monitors.get(id);
        monitor.is_some_and(|monitor| monitor.needs_redraw || self.is_moving(monitor))
    }

    /// Hold off drawing for one refresh, for when the display will not tell us.
    fn wait_one_frame(&mut self, id: MonitorId) {
        let frame = self
            .monitors
            .output_of(id)
            .and_then(refresh_interval)
            .map_or(Duration::from_secs(1) / 60, |it| it.min(LONGEST_FRAME));
        let timer =
            self.loop_handle
                .insert_source(Timer::from_duration(frame), move |_, _, app| {
                    app.monitors.set_frame_pending(id, false);
                    TimeoutAction::Drop
                });
        self.monitors.set_frame_pending(id, timer.is_ok());
    }

    /// Tell windows on a screen that it is time to draw their next frame, and find out who wants to
    /// know when this one shows.
    fn send_visible_frames(&self, id: MonitorId, drawn: &RenderElementStates) -> Waiting {
        let mut waiting = Waiting::default();
        let Some(monitor) = self.monitors.get(id) else {
            return waiting;
        };
        let Some(output) = &monitor.output else {
            return waiting;
        };
        let now = self.now();
        if self.lock.is_covered() {
            return self.send_lock_frames(monitor, output, now, drawn);
        }
        for window in monitor.visible_windows() {
            window.with_surfaces(|surface, data| waiting.take(surface, data, drawn));
            window.send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        let above = monitor.layers(&ABOVE).into_iter();
        for (layer, _) in above.chain(monitor.layers(&BELOW)) {
            layer.with_surfaces(|surface, data| waiting.take(surface, data, drawn));
            layer.send_frame(output, now, None, |_, _| Some(output.clone()));
        }
        let pointer = pointer_on(monitor, &self.monitors, &self.input, &self.cursor);
        if let (Some(_), CursorImageStatus::Surface(surface)) = pointer {
            with_surfaces_surface_tree(surface, |_, data| waiting.take_cursor(data));
            send_frames_surface_tree(surface, output, now, None, |_, _| Some(output.clone()));
        }
        waiting
    }

    /// Whether a screen, or a recording, changes when a window of that screen draws.
    pub fn shows_window(&self, monitor: &Monitor, window: &Window) -> bool {
        self.capture.records(window)
            || (!self.lock.is_covered()
                && (monitor.floats.contains(window) || monitor.shows_on_strip(window)))
    }

    /// Something has drawn. If it cannot be seen, let it do so again after a while.
    pub fn plan_hidden_frames(&mut self) {
        if self.hidden_frames_planned {
            return;
        }
        let timer = Timer::from_duration(HIDDEN_FRAME_INTERVAL);
        let timer = self.loop_handle.insert_source(timer, |_, _, app| {
            app.hidden_frames_planned = false;
            let now = app.now();
            for monitor in app.monitors.iter() {
                app.discard_unseen(monitor);
                monitor.send_hidden_frames(now);
            }
            app.release_unseen();
            if !app.pacing.is_empty() {
                // What is left shows, but may be hidden before it is drawn.
                app.plan_hidden_frames();
            }
            TimeoutAction::Drop
        });
        self.hidden_frames_planned = timer.is_ok();
    }
}
