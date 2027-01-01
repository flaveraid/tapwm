//! Lets apps send frames ahead of time. With `fifo` each one shows for at least one refresh, and
//! with `commit-timing` none shows before the time that its app asked for.
//!
//! Smithay holds the frames back. This decides when they may go on.

use std::{mem, time::Duration};

use smithay::{
    delegate_fifo,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        rustix::fs::Timespec,
        wayland_protocols::wp::commit_timing::v1::server::{
            wp_commit_timer_v1::{Error, Request, WpCommitTimerV1},
            wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
        },
        wayland_server::{
            delegate_dispatch, delegate_global_dispatch, protocol::wl_surface::WlSurface, Client,
            DataInit, Dispatch, DisplayHandle, Resource, Weak,
        },
    },
    utils::{Monotonic, Time},
    wayland::{
        commit_timing::{CommitTimerStateUserData, CommitTimingManagerState},
        compositor::{add_blocker, add_pre_commit_hook, with_states, Barrier, CompositorHandler},
        fifo::FifoBarrierCachedState,
    },
};
use tracing::warn;

use crate::{
    monitors::{Monitor, MonitorId},
    presentation::refresh_interval,
    state::App,
};

const SECOND: u32 = 1_000_000_000;

/// Beyond this, small errors in the refresh rate add up, so nothing is known about when the
/// screen will refresh.
const PREDICTABLE: Duration = Duration::from_secs(10);

/// Surfaces whose next frame waits until the one that they have was shown.
#[derive(Debug, Default)]
pub struct Pacing(Vec<WlSurface>);

impl Pacing {
    /// A surface has a new frame. Hidden ones need [`App::plan_hidden_frames`] as well.
    pub fn committed(&mut self, surface: &WlSurface) {
        let holds_next = with_states(surface, |states| {
            let cache = &states.cached_state;
            // Most surfaces do not use this, and asking for it would make room for it.
            cache.has::<FifoBarrierCachedState>()
                && cache
                    .get::<FifoBarrierCachedState>()
                    .current()
                    .barrier
                    .is_some()
        });
        if holds_next && !self.0.contains(surface) {
            self.0.push(surface.clone());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl App {
    /// A screen was drawn, so let what it shows go on to the next frame. Returns whether anything
    /// waited for that.
    pub fn release_drawn(&mut self, id: MonitorId) -> bool {
        let Some(monitor) = self.monitors.get(id).filter(|_| !self.pacing.is_empty()) else {
            return false;
        };
        let (drawn, others) = self
            .pacing
            .0
            .iter()
            .cloned()
            .partition(|surface| self.draws(monitor, surface));
        self.pacing.0 = others;
        self.release(drawn)
    }

    /// Let all that no screen will draw go on, so that no app hangs.
    pub fn release_unseen(&mut self) {
        let (kept, unseen) = self.pacing.0.iter().cloned().partition(|surface| {
            !self.is_dark() && self.monitors.iter().any(|m| self.draws(m, surface))
        });
        self.pacing.0 = kept;
        self.release(unseen);
    }

    /// Whether the next frame of this screen has the surface.
    fn draws(&self, monitor: &Monitor, surface: &WlSurface) -> bool {
        if !monitor.enabled {
            return false;
        }
        let Some((on, window)) = self.showing(surface) else {
            // A pointer, a lock screen, or a window that is about to open. Any screen will do.
            return true;
        };
        let is_covered = self.lock.is_covered();
        on.id == monitor.id
            && match window {
                Some(window) => !is_covered && monitor.visible_windows().any(|w| *w == window),
                None => !is_covered || self.is_allowed_over_lock(surface),
            }
    }

    fn release(&mut self, surfaces: Vec<WlSurface>) -> bool {
        let mut clients: Vec<Client> = Vec::new();
        for surface in surfaces {
            let Some(client) = surface.client().filter(|_| surface.is_alive()) else {
                continue;
            };
            let barrier = with_states(&surface, |states| {
                let mut state = states.cached_state.get::<FifoBarrierCachedState>();
                mem::take(&mut state.current().barrier)
            });
            if let Some(barrier) = barrier {
                barrier.signal();
                if !clients.contains(&client) {
                    clients.push(client);
                }
            }
        }
        let display = self.display.clone();
        for client in &clients {
            self.client_compositor_state(client)
                .blocker_cleared(self, &display);
        }
        !clients.is_empty()
    }

    /// How long to hold a frame back that should show at `time`.
    fn hold_for(&self, surface: &WlSurface, time: Duration) -> Duration {
        let monitor = self
            .showing(surface)
            .map_or(self.monitors.in_use(), |(monitor, _)| monitor);
        let interval = monitor.output.as_ref().and_then(refresh_interval);
        hold_until(time, self.now(), monitor.refreshed.zip(interval))
    }
}

/// How long to hold a frame back that should show at `time`. `refresh` is when the screen last
/// refreshed, and how long it takes to do so again.
fn hold_until(time: Duration, now: Duration, refresh: Option<(Duration, Duration)>) -> Duration {
    let unpredictable = time.saturating_sub(now);
    let Some((last, interval)) = refresh.filter(|(_, interval)| !interval.is_zero()) else {
        return unpredictable;
    };
    let ahead = time.saturating_sub(last);
    if ahead > PREDICTABLE {
        return unpredictable;
    }
    // The first refresh that is not too early shows it, so it has to miss the one before.
    let refreshes = ahead.as_nanos().div_ceil(interval.as_nanos());
    let Some(to_miss) = refreshes.checked_sub(1).filter(|count| *count > 0) else {
        return Duration::ZERO;
    };
    // The display may be a little later than expected.
    let margin = interval / 8;
    let missed = last + interval * u32::try_from(to_miss).unwrap_or(u32::MAX) + margin;
    missed.saturating_sub(now)
}

/// Hold back each frame that has a time until it is due.
pub fn wait_for_time(surface: &WlSurface) {
    add_pre_commit_hook::<App, _>(surface, |app, _, surface| {
        let time = with_states(surface, |states| {
            let state = states.data_map.get::<CommitTimerStateUserData>()?;
            state.borrow_mut().timestamp.take()
        });
        let (Some(time), Some(client)) = (time, surface.client()) else {
            return;
        };
        let time: Timespec = Time::<Monotonic>::from(time).into();
        // Apps send both as unsigned, and the nanoseconds were checked.
        let time = Duration::new(time.tv_sec as u64, time.tv_nsec as u32);
        let wait = app.hold_for(surface, time);
        if wait.is_zero() {
            return;
        }
        let barrier = Barrier::new(false);
        let due = barrier.clone();
        let timer = Timer::from_duration(wait);
        let timer = app.loop_handle.insert_source(timer, move |_, _, app| {
            due.signal();
            let display = app.display.clone();
            app.client_compositor_state(&client)
                .blocker_cleared(app, &display);
            TimeoutAction::Drop
        });
        match timer {
            Ok(_) => add_blocker(surface, barrier),
            Err(err) => warn!(%err, "cannot hold a frame back"),
        }
    });
}

impl Dispatch<WpCommitTimerV1, Weak<WlSurface>> for App {
    fn request(
        app: &mut Self,
        client: &Client,
        timer: &WpCommitTimerV1,
        request: Request,
        surface: &Weak<WlSurface>,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        // Smithay does not check this.
        if matches!(request, Request::SetTimestamp { tv_nsec, .. } if tv_nsec >= SECOND) {
            timer.post_error(Error::InvalidTimestamp, "a second has fewer nanoseconds");
            return;
        }
        <CommitTimingManagerState as Dispatch<WpCommitTimerV1, Weak<WlSurface>, App>>::request(
            app, client, timer, request, surface, display, data_init,
        );
    }
}

delegate_fifo!(App);
delegate_global_dispatch!(App: [WpCommitTimingManagerV1: bool] => CommitTimingManagerState);
delegate_dispatch!(App: [WpCommitTimingManagerV1: bool] => CommitTimingManagerState);

#[cfg(test)]
mod tests {
    use super::*;

    const LAST: Duration = Duration::from_secs(100);

    fn micros(micros: u64) -> Duration {
        Duration::from_micros(micros)
    }

    #[test]
    fn frames_miss_the_refresh_before_their_time() {
        for interval in [micros(16_000), micros(8_000)] {
            let now = LAST + micros(1_000);
            let hold = |time| hold_until(time, now, Some((LAST, interval)));
            let after = |refreshes| interval * refreshes + interval / 8 - micros(1_000);
            // The next refresh is right, or already late.
            assert_eq!(hold(Duration::ZERO), Duration::ZERO);
            assert_eq!(hold(LAST + micros(500)), Duration::ZERO);
            assert_eq!(hold(LAST + interval), Duration::ZERO);
            // A moment later it would be too early.
            assert_eq!(hold(LAST + interval + micros(1)), after(1));
            assert_eq!(hold(LAST + interval * 2), after(1));
            assert_eq!(hold(LAST + interval * 5), after(4));
        }
    }

    #[test]
    fn frames_wait_for_their_time_if_refreshes_are_unknown() {
        let now = LAST + micros(1_000);
        let soon = now + micros(20_000);
        assert_eq!(hold_until(soon, now, None), micros(20_000));
        assert_eq!(hold_until(LAST, now, None), Duration::ZERO);
        let still = Some((LAST, Duration::ZERO));
        assert_eq!(hold_until(soon, now, still), micros(20_000));

        let refresh = Some((LAST, micros(16_000)));
        let far = now + PREDICTABLE;
        assert_eq!(hold_until(far, now, refresh), PREDICTABLE);
        assert_eq!(hold_until(Duration::MAX, now, refresh), Duration::MAX - now);
    }
}
