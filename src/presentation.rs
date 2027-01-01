//! Tells programs when a frame they drew was shown, for those that ask through `wp_presentation`.
//! Video players keep sound and picture together with it.

use std::{mem, time::Duration};

use smithay::{
    backend::{
        drm::{DrmEventMetadata, DrmEventTime},
        renderer::element::{RenderElementPresentationState, RenderElementStates},
    },
    delegate_presentation,
    desktop::utils::{with_surfaces_surface_tree, SurfacePresentationFeedback},
    output::Output,
    reexports::{
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    wayland::{compositor::SurfaceData, presentation::Refresh},
};

use crate::{
    layers::{ABOVE, BELOW},
    monitors::{Monitor, MonitorId},
    state::App,
};

/// Questions about a frame that is on its way to a screen. Dropping them answers that nobody saw it.
#[derive(Debug, Default)]
pub struct Waiting(Vec<SurfacePresentationFeedback>);

impl Waiting {
    /// Take the questions of a surface that may be in the frame. If it is not, they are answered.
    pub fn take(&mut self, surface: &WlSurface, data: &SurfaceData, drawn: &RenderElementStates) {
        let state = drawn.element_render_state(surface);
        let flags = match state.map(|state| state.presentation_state) {
            None | Some(RenderElementPresentationState::Skipped) => return discard(data),
            Some(RenderElementPresentationState::ZeroCopy) => Kind::ZeroCopy,
            Some(RenderElementPresentationState::Rendering { .. }) => Kind::empty(),
        };
        self.0
            .extend(SurfacePresentationFeedback::from_states(data, flags));
    }

    /// The same for a mouse pointer. Smithay says that all on the cursor plane is there without a
    /// copy, but most of the time it has copied it into a buffer that the plane can use.
    pub fn take_cursor(&mut self, data: &SurfaceData) {
        self.0.extend(SurfacePresentationFeedback::from_states(
            data,
            Kind::empty(),
        ));
    }

    fn answer(self, output: &Output, clock: u32, shown: Shown) {
        let refresh = refresh_of(output);
        for mut feedback in self.0 {
            feedback.presented(
                output,
                clock,
                shown.time,
                refresh,
                shown.sequence,
                shown.flags,
            );
        }
    }
}

/// When a frame was shown, and how well that is known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    time: Duration,
    /// Counts the refreshes of the screen, or 0 if nothing does.
    sequence: u64,
    flags: Kind,
}

impl Shown {
    /// The display does not tell, so this is when it was drawn.
    pub fn unannounced(now: Duration) -> Self {
        Self {
            time: now,
            sequence: 0,
            flags: Kind::empty(),
        }
    }

    /// The display has just switched to the frame.
    pub fn by_display(event: Option<&DrmEventMetadata>, now: Duration) -> Self {
        let sequence = event.map_or(0, |event| event.sequence.into());
        let flags = Kind::Vsync | Kind::HwCompletion;
        match event.map(|event| &event.time) {
            // Some drivers leave it at zero.
            Some(DrmEventTime::Monotonic(time)) if !time.is_zero() => Self {
                time: *time,
                sequence,
                flags: flags | Kind::HwClock,
            },
            // The clock that programs were told about is the monotonic one.
            _ => Self {
                time: now,
                sequence,
                flags,
            },
        }
    }
}

fn refresh_of(output: &Output) -> Refresh {
    let millihertz = output.current_mode().map_or(0, |mode| mode.refresh);
    if millihertz <= 0 {
        return Refresh::Unknown;
    }
    Refresh::fixed(Duration::from_secs_f64(1_000.0 / f64::from(millihertz)))
}

/// Answer that what this surface shows was never seen.
fn discard(data: &SurfaceData) {
    drop(SurfacePresentationFeedback::from_states(
        data,
        Kind::empty(),
    ));
}

impl App {
    /// The frame that was on its way to a screen is there.
    pub fn frame_shown(&mut self, id: MonitorId, shown: Shown) {
        let clock = self.clock.id() as u32;
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        let waiting = mem::take(&mut monitor.waiting);
        if let Some(output) = &monitor.output {
            waiting.answer(output, clock, shown);
        }
    }

    /// Answer those who ask about what does not show on a screen, as no frame will.
    pub fn discard_unseen(&self, monitor: &Monitor) {
        let is_dark = self.screen.is_off() || self.backend.as_ref().is_some_and(|b| b.is_paused());
        let is_covered = self.lock.is_covered();
        for window in monitor.windows_here() {
            let mut visible = monitor.visible_windows();
            if is_dark || is_covered || !visible.any(|seen| seen == window) {
                window.with_surfaces(|_, data| discard(data));
            }
        }
        if !is_dark && !is_covered {
            return;
        }
        for (layer, _) in monitor.layers(&ABOVE).iter().chain(&monitor.layers(&BELOW)) {
            if is_dark || !self.is_allowed_over_lock(layer.wl_surface()) {
                layer.with_surfaces(|_, data| discard(data));
            }
        }
        if let Some(surface) = monitor.lock_screen.surface().filter(|_| is_dark) {
            with_surfaces_surface_tree(surface, |_, data| discard(data));
        }
    }
}

delegate_presentation!(App);

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn only_times_of_the_right_clock_count_as_exact() {
        let now = Duration::from_secs(9);
        let shown = |time| Shown::by_display(Some(&DrmEventMetadata { time, sequence: 7 }), now);
        let exact = shown(DrmEventTime::Monotonic(Duration::from_secs(8)));
        assert_eq!((exact.time.as_secs(), exact.sequence), (8, 7));
        assert!(exact.flags.contains(Kind::HwClock | Kind::Vsync));

        let missing = shown(DrmEventTime::Monotonic(Duration::ZERO));
        let other_clock = shown(DrmEventTime::Realtime(SystemTime::now()));
        for guess in [missing, other_clock, Shown::by_display(None, now)] {
            assert_eq!(guess.time, now);
            assert!(!guess.flags.contains(Kind::HwClock));
        }
    }
}
