//! What a bar asks for.

use smithay::{
    reexports::wayland_server::{Client, Resource},
    utils::Rectangle,
};

use super::{
    protocol::tapwm_bar_v1::{self, SurfaceRole},
    Preview,
};
use crate::{
    config::{ActionKind, Command},
    layers::{set_layer_role, LayerRole},
    monitors::{Monitor, MonitorId},
    state::App,
};

/// More previews than this are not from a bar that means well.
const MOST_PREVIEWS: usize = 512;

fn layer_role(role: SurfaceRole) -> LayerRole {
    match role {
        SurfaceRole::EmptyPage => LayerRole::EmptyPage,
        SurfaceRole::SelfAnimated => LayerRole::SelfAnimated,
    }
}

/// What a command does, if it is the same as one from the settings.
fn action(command: tapwm_bar_v1::Command) -> Option<ActionKind> {
    use tapwm_bar_v1::Command as Asked;
    match command {
        Asked::Overview => Some(ActionKind::Overview),
        Asked::Launcher => Some(ActionKind::Launcher),
        Asked::OnScreenKeyboard => Some(ActionKind::OnScreenKeyboard),
        Asked::RotationLock => Some(ActionKind::RotationLock),
        Asked::Lock => Some(ActionKind::Lock),
        Asked::LogOut => Some(ActionKind::Quit),
        _ => None,
    }
}

impl Monitor {
    /// Show a small picture of a window on the bar, together with the others that it asks for.
    fn add_preview(&mut self, window: u32, corner: (f64, f64), (w, h): (f64, f64)) {
        // A size cannot be negative, so look at it before there is one.
        if self.bar.added.len() < MOST_PREVIEWS && w > 0.0 && h > 0.0 {
            let place = Rectangle::new(corner.into(), (w, h).into());
            let window = self.numbered(window);
            let preview = window.map(|window| Preview { window, place });
            self.bar.added.extend(preview);
        }
    }
}

impl App {
    /// The bar of a screen asks for something.
    pub(super) fn bar_request(
        &mut self,
        id: MonitorId,
        client: &Client,
        request: tapwm_bar_v1::Request,
    ) {
        use tapwm_bar_v1::Request;
        let now = self.now();
        if self.lock.is_locked()
            && !matches!(
                request,
                Request::ShowPreviews | Request::SetRoom { .. } | Request::SetSurfaceRole { .. }
            )
        {
            return;
        }
        let Some(monitor) = self.monitors.get_mut(id) else {
            return;
        };
        match request {
            Request::SetSurfaceRole { surface, role } => {
                let role = role.into_result().ok().map(layer_role);
                let is_own = surface.client().as_ref() == Some(client);
                let Some(role) = role.filter(|_| is_own) else {
                    return;
                };
                set_layer_role(&surface, role);
            }
            Request::SetRoom { height } => {
                monitor.bar.room.spring.target = f64::from(height.max(0));
                // Time that passed while nothing moved does not count.
                monitor.bar.now = now;
                self.dismiss_popups();
            }
            Request::AddPreview {
                window,
                x,
                y,
                width,
                height,
            } => {
                monitor.add_preview(window, (x, y), (width, height));
            }
            Request::ShowPreviews => {
                monitor.bar.ready = Some(std::mem::take(&mut monitor.bar.added))
            }
            Request::SetShowKeys { when } => {
                if let Ok(when) = when.into_result() {
                    self.set_show_keys(when);
                }
            }
            Request::SendShortcut { shortcut } => {
                self.send_shortcut(&shortcut);
            }
            Request::Run { command } => {
                let command = match command.into_result() {
                    Ok(tapwm_bar_v1::Command::Type) => return self.show_keys_by_request(),
                    Ok(tapwm_bar_v1::Command::StopTyping) => {
                        return self.hide_on_screen_keyboard();
                    }
                    Ok(command) => action(command),
                    Err(_) => None,
                };
                let Some(command) = command else {
                    return;
                };
                self.run_command(&Command::Action(command));
            }
            request => {
                if self.strip_request(id, request).is_none() {
                    return;
                }
            }
        }
        self.monitors.redraw(id);
    }

    /// The same for what is about the strip and its windows. Returns `None` if it makes no sense.
    fn strip_request(&mut self, id: MonitorId, request: tapwm_bar_v1::Request) -> Option<()> {
        use tapwm_bar_v1::Request;
        let now = self.now();
        let separator_width = self.settings.config.separator_width;
        let monitor = self.monitors.get_mut(id)?;
        match request {
            Request::GoToWindow { window } => {
                let page = monitor.numbered(window).and_then(|window| {
                    monitor.strip.focus_on_page(&window);
                    monitor.strip.page_of(&window)
                });
                if let Some(page) = page {
                    self.bar_goes_to(id, page);
                }
            }
            Request::Pair { first, second } => {
                let windows = (monitor.numbered(first), monitor.numbered(second));
                if let (Some(first), Some(second)) = windows {
                    if let Some(page) = monitor.strip.pair(&first, &second, now) {
                        self.bar_goes_to(id, page);
                    }
                }
            }
            Request::CloseWindow { window } => {
                if let Some(window) = monitor.numbered(window) {
                    self.close_window(&window);
                }
            }
            Request::GoToPage { page } => self.bar_goes_to(id, page as usize),
            Request::Slide { position } if position.is_finite() => {
                if let Some(monitor) = self.bar_moves_strip(id) {
                    monitor.strip.slide_to(position, now);
                }
            }
            Request::Grab => {
                if let Some(monitor) = self.bar_moves_strip(id) {
                    monitor.strip.drag_begin();
                }
            }
            Request::Drag { distance } => {
                let scale = monitor.bar_scale(separator_width);
                monitor.strip.drag_to(finite_scaled(distance, scale)?);
            }
            Request::Fling { speed } => {
                let scale = monitor.bar_scale(separator_width);
                monitor.strip.fling(finite_scaled(speed, scale)?, now);
            }
            _ => {}
        }
        Some(())
    }
}

fn finite_scaled(value: f64, scale: f64) -> Option<f64> {
    let scaled = value.is_finite().then_some(value * scale)?;
    scaled.is_finite().then_some(scaled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_and_fling_values_must_be_finite() {
        assert_eq!(finite_scaled(12.5, 2.0), Some(25.0));
        assert_eq!(finite_scaled(-3.0, 1.5), Some(-4.5));
        assert_eq!(finite_scaled(f64::NAN, 1.0), None);
        assert_eq!(finite_scaled(f64::INFINITY, 1.0), None);
        assert_eq!(finite_scaled(f64::NEG_INFINITY, 1.0), None);
        assert_eq!(finite_scaled(f64::MAX, 2.0), None);
        assert_eq!(finite_scaled(f64::NAN, 0.0), None);
    }
}
