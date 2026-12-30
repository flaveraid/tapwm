//! The `tapwm-bar-v1` backend for `tap-shell`.

use wayland_client::{
    delegate_noop,
    globals::{BindError, GlobalList},
    protocol::wl_surface::WlSurface,
    Connection, Dispatch, QueueHandle,
};

use super::{panel, State};
use crate::{
    backend::{BarBackend, Capabilities, Command, PairPin, ShowKeys, SurfaceRole},
    map::{Rect, Strip, Window},
    pills::Shortcut,
    protocol::{
        tapwm_bar_manager_v1::TapwmBarManagerV1,
        tapwm_bar_v1::{self, TapwmBarV1},
    },
};

const CAPABILITIES: Capabilities = Capabilities {
    strip_physics: true,
    live_previews: true,
    pair_pins: true,
    shortcuts: true,
    panel_pull: true,
    show_keys: true,
    wallpaper_handoff: true,
    lazy_x11: true,
    rotation_lock: true,
    session_actions: true,
    compositor_edge_gestures: true,
};

pub(super) struct TapwmBackend {
    manager: TapwmBarManagerV1,
    active_gesture: Option<(u32, GestureKind)>,
}

impl TapwmBackend {
    pub(super) fn capabilities() -> Capabilities {
        CAPABILITIES
    }

    pub(super) fn bind(list: &GlobalList, qh: &QueueHandle<State>) -> Result<Self, BindError> {
        let manager = list.bind(qh, 1..=1, ())?;
        Ok(Self {
            manager,
            active_gesture: None,
        })
    }

    pub(super) fn create_bar(
        &self,
        surface: &WlSurface,
        id: u32,
        qh: &QueueHandle<State>,
    ) -> Box<dyn BarBackend> {
        let bar = self.manager.get_bar(surface, qh, id);
        Box::new(TapwmBar { bar: Some(bar) })
    }

    pub(super) fn remove_output(&mut self, id: u32) {
        if self.active_gesture.is_some_and(|(view, _)| view == id) {
            self.active_gesture = None;
        }
    }

    pub(super) fn panel_dropped(&mut self) {
        self.active_gesture = self
            .active_gesture
            .filter(|(_, kind)| *kind != GestureKind::PanelPull);
    }
}

struct TapwmBar {
    bar: Option<TapwmBarV1>,
}

impl Drop for TapwmBar {
    fn drop(&mut self) {
        self.destroy();
    }
}

impl BarBackend for TapwmBar {
    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    fn destroy(&mut self) {
        if let Some(bar) = self.bar.take() {
            bar.destroy();
        }
    }

    fn set_surface_role(&self, surface: &WlSurface, role: SurfaceRole) {
        if let Some(bar) = &self.bar {
            bar.set_surface_role(surface, to_surface_role(role));
        }
    }

    fn go_to_window(&self, window: u32) {
        if let Some(bar) = &self.bar {
            bar.go_to_window(window);
        }
    }

    fn close_window(&self, window: u32) {
        if let Some(bar) = &self.bar {
            bar.close_window(window);
        }
    }

    fn go_to_page(&self, page: u32) {
        if let Some(bar) = &self.bar {
            bar.go_to_page(page);
        }
    }

    fn slide(&self, position: f64) {
        if let Some(bar) = &self.bar {
            bar.slide(position);
        }
    }

    fn grab(&self) {
        if let Some(bar) = &self.bar {
            bar.grab();
        }
    }

    fn drag(&self, distance: f64) {
        if let Some(bar) = &self.bar {
            bar.drag(distance);
        }
    }

    fn fling(&self, speed: f64) {
        if let Some(bar) = &self.bar {
            bar.fling(speed);
        }
    }

    fn set_room(&self, height: i32) {
        if let Some(bar) = &self.bar {
            bar.set_room(height);
        }
    }

    fn set_previews(&self, previews: &[(u32, Rect)]) {
        let Some(bar) = &self.bar else { return };
        for (window, Rect { x, y, w, h }) in previews {
            bar.add_preview(*window, *x, *y, *w, *h);
        }
        bar.show_previews();
    }

    fn pair(&self, first: u32, second: u32) {
        if let Some(bar) = &self.bar {
            bar.pair(first, second);
        }
    }

    fn run(&self, command: Command) {
        if let Some(bar) = &self.bar {
            bar.run(to_command(command));
        }
    }

    fn set_show_keys(&self, when: ShowKeys) {
        if let Some(bar) = &self.bar {
            bar.set_show_keys(to_show_keys(when));
        }
    }

    fn send_shortcut(&self, shortcut: String) {
        if let Some(bar) = &self.bar {
            bar.send_shortcut(shortcut);
        }
    }

    fn set_pair_pin(&self, first: u32, second: u32, pin: PairPin) {
        if let Some(bar) = &self.bar {
            bar.set_pair_pin(first, second, to_pair_pin(pin));
        }
    }
}

fn from_show_keys(when: tapwm_bar_v1::ShowKeys) -> Option<ShowKeys> {
    match when {
        tapwm_bar_v1::ShowKeys::Unavailable => None,
        tapwm_bar_v1::ShowKeys::Never => Some(ShowKeys::Never),
        tapwm_bar_v1::ShowKeys::Tap => Some(ShowKeys::Tap),
        tapwm_bar_v1::ShowKeys::Focus => Some(ShowKeys::Focus),
        tapwm_bar_v1::ShowKeys::Auto => Some(ShowKeys::Auto),
    }
}

fn to_show_keys(when: ShowKeys) -> tapwm_bar_v1::ShowKeys {
    match when {
        ShowKeys::Never => tapwm_bar_v1::ShowKeys::Never,
        ShowKeys::Tap => tapwm_bar_v1::ShowKeys::Tap,
        ShowKeys::Focus => tapwm_bar_v1::ShowKeys::Focus,
        ShowKeys::Auto => tapwm_bar_v1::ShowKeys::Auto,
    }
}

fn to_pair_pin(pin: PairPin) -> tapwm_bar_v1::PairPin {
    match pin {
        PairPin::Unavailable => tapwm_bar_v1::PairPin::Unavailable,
        PairPin::Unpinned => tapwm_bar_v1::PairPin::Unpinned,
        PairPin::Pinned => tapwm_bar_v1::PairPin::Pinned,
    }
}

fn to_surface_role(role: SurfaceRole) -> tapwm_bar_v1::SurfaceRole {
    match role {
        SurfaceRole::EmptyPage => tapwm_bar_v1::SurfaceRole::EmptyPage,
        SurfaceRole::SelfAnimated => tapwm_bar_v1::SurfaceRole::SelfAnimated,
    }
}

fn to_command(command: Command) -> tapwm_bar_v1::Command {
    match command {
        Command::Overview => tapwm_bar_v1::Command::Overview,
        Command::Launcher => tapwm_bar_v1::Command::Launcher,
        Command::OnScreenKeyboard => tapwm_bar_v1::Command::OnScreenKeyboard,
        Command::RotationLock => tapwm_bar_v1::Command::RotationLock,
        Command::Type => tapwm_bar_v1::Command::Type,
        Command::StopTyping => tapwm_bar_v1::Command::StopTyping,
        Command::Lock => tapwm_bar_v1::Command::Lock,
        Command::LogOut => tapwm_bar_v1::Command::LogOut,
    }
}

impl Dispatch<TapwmBarV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &TapwmBarV1,
        event: tapwm_bar_v1::Event,
        id: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let now = state.now();
        let config = state.config.clone();
        let Some(view) = state.view(*id) else { return };
        match event {
            tapwm_bar_v1::Event::Window {
                window,
                page,
                width,
                height,
                process,
                app_id,
                title,
            } => view.window_listed(Window {
                id: window,
                page: page as usize,
                width,
                height,
                process: Some(process).filter(|process| *process != 0),
                app_id,
                title,
                ..Window::default()
            }),
            tapwm_bar_v1::Event::Shortcut {
                name,
                keys,
                longest,
            } => view.shortcut_listed(Shortcut {
                name,
                keys,
                longest,
            }),
            tapwm_bar_v1::Event::Shortcuts => view.shortcuts_changed(),
            tapwm_bar_v1::Event::Strip {
                pages,
                focus,
                active,
                page_width,
                height,
                below,
                keyboard,
                rotation_locked,
                show_keys,
            } => {
                let before = view.strip.windows.clone();
                view.strip_changed(Strip {
                    pages: pages as usize,
                    focus: focus as usize,
                    active,
                    page_width: page_width.into(),
                    height: height.into(),
                    below: below.into(),
                    keyboard: keyboard != 0,
                    rotation_locked: rotation_locked != 0,
                    show_keys: show_keys.into_result().ok().and_then(from_show_keys),
                    ..Strip::default()
                });
                state.windows_changed(&before);
                state.tell_pair_pins();
                state.mark_windows();
                // A list of apps needs more than what is on the bar.
                if state.pages.is_empty() {
                    let strips = state.views.iter().map(|view| &view.strip);
                    state.labels.keep(strips);
                }
            }
            tapwm_bar_v1::Event::Position { position } => view.moved(position),
            tapwm_bar_v1::Event::TogglePanel => {
                state.toggle_panel(*id, panel::Opener::Command, now, qh)
            }
            tapwm_bar_v1::Event::X11 { display } => {
                // Each bar says the same.
                let display = Some(display).filter(|display| !display.is_empty());
                if state.x11 != display {
                    state.x11.clone_from(&display);
                    let text = state.active_colors().text;
                    if let Some(tray) = &mut state.tray {
                        tray.set_x11(display, text);
                    }
                }
            }
            tapwm_bar_v1::Event::Wallpaper { path } => {
                if let Some(view) = state.views.iter_mut().find(|view| view.id == *id) {
                    view.set_wallpaper(&path, &state.globals, qh);
                }
            }
            tapwm_bar_v1::Event::Overview { open } => {
                view.in_overview = open != 0;
                state.tell_pair_pins();
            }
            tapwm_bar_v1::Event::PinPair {
                first,
                second,
                pinned,
            } => state.set_pinned([first, second], pinned != 0),
            tapwm_bar_v1::Event::TogglePowerMenu => state.toggle_power_menu(*id, now, qh),
            tapwm_bar_v1::Event::ToggleSearch => state.toggle_search(*id, false, qh),
            tapwm_bar_v1::Event::GestureBegin { kind, x } => {
                let Ok(kind) = kind.into_result() else { return };
                cancel_active_gesture(state, now, &config);
                match kind {
                    tapwm_bar_v1::GestureKind::PanelPull => {
                        state.open_panel(*id, panel::Opener::Finger(x), now, qh);
                        if let Some(panel) = &mut state.panel {
                            panel.grab();
                            state.set_active_gesture(*id, GestureKind::PanelPull);
                        }
                    }
                    tapwm_bar_v1::GestureKind::Previews => {
                        state.drop_panel();
                        state.drop_search();
                        if let Some(view) = state.view(*id) {
                            view.hold(x, now, &config);
                            state.set_active_gesture(*id, GestureKind::Previews);
                        }
                    }
                }
            }
            tapwm_bar_v1::Event::GestureUpdate { distance } => match state.active_gesture() {
                Some((active_id, GestureKind::PanelPull)) if active_id == *id => {
                    if let Some(panel) = &mut state.panel {
                        panel.pull_to(distance);
                    }
                }
                Some((active_id, GestureKind::Previews)) if active_id == *id => {
                    if let Some(view) = state.view(*id) {
                        view.hold_to(distance, &config);
                    }
                }
                _ => {}
            },
            tapwm_bar_v1::Event::GestureEnd { speed } => {
                let Some((_, kind)) = state.take_active_gesture_if(|active_id| active_id == *id)
                else {
                    return;
                };
                match kind {
                    GestureKind::PanelPull => {
                        if let Some(panel) = &mut state.panel {
                            panel.let_go(speed);
                        }
                    }
                    GestureKind::Previews => {
                        if let Some(view) = state.view(*id) {
                            view.hold_end(now, &config);
                        }
                    }
                }
            }
            tapwm_bar_v1::Event::GestureCancel => {
                if state
                    .active_gesture()
                    .is_some_and(|(active_id, _)| active_id == *id)
                {
                    cancel_active_gesture(state, now, &config);
                }
            }
        }
    }
}

/// Active continuous gesture routed from `tapwm-bar-v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureKind {
    PanelPull,
    Previews,
}

impl State {
    fn active_gesture(&self) -> Option<(u32, GestureKind)> {
        match &self.bar_backend {
            super::Backend::Tapwm(tapwm) => tapwm.active_gesture,
            super::Backend::Standard(_) => None,
        }
    }

    fn set_active_gesture(&mut self, view_id: u32, kind: GestureKind) {
        if let super::Backend::Tapwm(tapwm) = &mut self.bar_backend {
            tapwm.active_gesture = Some((view_id, kind));
        }
    }

    fn take_active_gesture_if(
        &mut self,
        matches: impl FnOnce(u32) -> bool,
    ) -> Option<(u32, GestureKind)> {
        if let super::Backend::Tapwm(tapwm) = &mut self.bar_backend {
            return tapwm
                .active_gesture
                .take_if(|(view_id, _)| matches(*view_id));
        }
        None
    }
}

fn cancel_active_gesture(
    state: &mut State,
    now: std::time::Duration,
    config: &crate::config::Config,
) {
    let Some((view_id, kind)) = state.take_active_gesture_if(|_| true) else {
        return;
    };
    match kind {
        GestureKind::PanelPull => {
            if let Some(panel) = &mut state.panel {
                panel.cancel_pull();
            }
        }
        GestureKind::Previews => {
            if let Some(view) = state.view(view_id) {
                view.hold_cancel(now, config);
            }
        }
    }
}

delegate_noop!(State: TapwmBarManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_conversions_round_trip() {
        assert_eq!(from_show_keys(tapwm_bar_v1::ShowKeys::Unavailable), None);
        for when in [
            ShowKeys::Never,
            ShowKeys::Tap,
            ShowKeys::Focus,
            ShowKeys::Auto,
        ] {
            assert_eq!(from_show_keys(to_show_keys(when)), Some(when));
        }
        assert_eq!(
            to_pair_pin(PairPin::Unavailable),
            tapwm_bar_v1::PairPin::Unavailable
        );
        assert_eq!(
            to_pair_pin(PairPin::Unpinned),
            tapwm_bar_v1::PairPin::Unpinned
        );
        assert_eq!(to_pair_pin(PairPin::Pinned), tapwm_bar_v1::PairPin::Pinned);
        assert_eq!(
            to_surface_role(SurfaceRole::EmptyPage),
            tapwm_bar_v1::SurfaceRole::EmptyPage
        );
        assert_eq!(
            to_surface_role(SurfaceRole::SelfAnimated),
            tapwm_bar_v1::SurfaceRole::SelfAnimated
        );
        assert_eq!(
            to_command(Command::Overview),
            tapwm_bar_v1::Command::Overview
        );
        assert_eq!(
            to_command(Command::Launcher),
            tapwm_bar_v1::Command::Launcher
        );
        assert_eq!(
            to_command(Command::OnScreenKeyboard),
            tapwm_bar_v1::Command::OnScreenKeyboard
        );
        assert_eq!(
            to_command(Command::RotationLock),
            tapwm_bar_v1::Command::RotationLock
        );
        assert_eq!(to_command(Command::Type), tapwm_bar_v1::Command::Type);
        assert_eq!(
            to_command(Command::StopTyping),
            tapwm_bar_v1::Command::StopTyping
        );
        assert_eq!(to_command(Command::Lock), tapwm_bar_v1::Command::Lock);
        assert_eq!(to_command(Command::LogOut), tapwm_bar_v1::Command::LogOut);
    }
}
