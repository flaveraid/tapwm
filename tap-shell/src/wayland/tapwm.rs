//! The `tapwm-bar-v1` backend for `tap-shell`.

use std::{fs::File, io::Read, os::fd::OwnedFd};

use tapdraw::{
    tiny_skia::{IntSize, Pixmap},
    WindowIcon,
};
use wayland_client::{
    delegate_noop,
    globals::{BindError, GlobalList},
    protocol::wl_surface::WlSurface,
    Connection, Dispatch, QueueHandle,
};

use super::{panel, State};
use crate::{
    backend::{Command, ShowKeys, SurfaceRole},
    map::{Rect, Strip, Window},
    pills::Shortcut,
    protocol::{
        tapwm_bar_manager_v1::TapwmBarManagerV1,
        tapwm_bar_v1::{self, TapwmBarV1},
    },
};

pub(super) struct TapwmBackend {
    manager: TapwmBarManagerV1,
    active_gesture: Option<(u32, GestureKind)>,
}

impl TapwmBackend {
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
    ) -> TapwmBar {
        let bar = self.manager.get_bar(surface, qh, id);
        TapwmBar { bar: Some(bar) }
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

pub(crate) struct TapwmBar {
    bar: Option<TapwmBarV1>,
}

impl Drop for TapwmBar {
    fn drop(&mut self) {
        self.destroy();
    }
}

impl TapwmBar {
    pub(crate) fn destroy(&mut self) {
        if let Some(bar) = self.bar.take() {
            bar.destroy();
        }
    }

    pub(crate) fn set_surface_role(&self, surface: &WlSurface, role: SurfaceRole) {
        if let Some(bar) = &self.bar {
            bar.set_surface_role(surface, to_surface_role(role));
        }
    }

    pub(crate) fn go_to_window(&self, window: u32) {
        if let Some(bar) = &self.bar {
            bar.go_to_window(window);
        }
    }

    pub(crate) fn close_window(&self, window: u32) {
        if let Some(bar) = &self.bar {
            bar.close_window(window);
        }
    }

    pub(crate) fn go_to_page(&self, page: u32) {
        if let Some(bar) = &self.bar {
            bar.go_to_page(page);
        }
    }

    pub(crate) fn slide(&self, position: f64) {
        if let Some(bar) = &self.bar {
            bar.slide(position);
        }
    }

    pub(crate) fn grab(&self) {
        if let Some(bar) = &self.bar {
            bar.grab();
        }
    }

    pub(crate) fn drag(&self, distance: f64) {
        if let Some(bar) = &self.bar {
            bar.drag(distance);
        }
    }

    pub(crate) fn fling(&self, speed: f64) {
        if let Some(bar) = &self.bar {
            bar.fling(speed);
        }
    }

    pub(crate) fn set_room(&self, height: i32) {
        if let Some(bar) = &self.bar {
            bar.set_room(height);
        }
    }

    pub(crate) fn set_previews(&self, previews: &[(u32, Rect)]) {
        let Some(bar) = &self.bar else { return };
        for (window, Rect { x, y, w, h }) in previews {
            bar.add_preview(*window, *x, *y, *w, *h);
        }
        bar.show_previews();
    }

    pub(crate) fn run(&self, command: Command) {
        if let Some(bar) = &self.bar {
            bar.run(to_command(command));
        }
    }

    pub(crate) fn set_show_keys(&self, when: ShowKeys) {
        if let Some(bar) = &self.bar {
            bar.set_show_keys(to_show_keys(when));
        }
    }

    pub(crate) fn send_shortcut(&self, shortcut: String) {
        if let Some(bar) = &self.bar {
            bar.send_shortcut(shortcut);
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

fn to_surface_role(role: SurfaceRole) -> tapwm_bar_v1::SurfaceRole {
    match role {
        SurfaceRole::EmptyPage => tapwm_bar_v1::SurfaceRole::EmptyPage,
        SurfaceRole::SelfAnimated => tapwm_bar_v1::SurfaceRole::SelfAnimated,
    }
}

fn to_command(command: Command) -> tapwm_bar_v1::Command {
    match command {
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
            tapwm_bar_v1::Event::IconName { window, name } => view.icon_named(window, &name),
            tapwm_bar_v1::Event::IconPicture {
                window,
                pixels,
                side,
            } => match picture(pixels, side) {
                Some(picture) => view.icon_pictured(window, picture),
                None => eprintln!("tap-shell: could not read the icon of a window"),
            },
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
            tapwm_bar_v1::Event::Wallpaper { .. } | tapwm_bar_v1::Event::Overview { .. } => {}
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
                            state.bar_backend.active_gesture = Some((*id, GestureKind::PanelPull));
                        }
                    }
                    tapwm_bar_v1::GestureKind::Previews => {
                        state.drop_panel();
                        state.drop_search();
                        if let Some(view) = state.view(*id) {
                            view.hold(x, now, &config);
                            state.bar_backend.active_gesture = Some((*id, GestureKind::Previews));
                        }
                    }
                }
            }
            tapwm_bar_v1::Event::GestureUpdate { distance } => {
                match state.bar_backend.active_gesture {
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
                }
            }
            tapwm_bar_v1::Event::GestureEnd { speed } => {
                let Some((_, kind)) = state
                    .bar_backend
                    .active_gesture
                    .take_if(|(active_id, _)| *active_id == *id)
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
                    .bar_backend
                    .active_gesture
                    .is_some_and(|(active_id, _)| active_id == *id)
                {
                    cancel_active_gesture(state, now, &config);
                }
            }
        }
    }
}

/// What tapwm wrote into a file.
fn picture(file: OwnedFd, side: u32) -> Option<Pixmap> {
    let size = IntSize::from_wh(side, side).filter(|_| side <= WindowIcon::SIDE)?;
    let mut pixels = vec![0; (side * side * 4) as usize];
    File::from(file).read_exact(&mut pixels).ok()?;
    Pixmap::from_vec(pixels, size)
}

/// Active continuous gesture routed from `tapwm-bar-v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureKind {
    PanelPull,
    Previews,
}

fn cancel_active_gesture(
    state: &mut State,
    now: std::time::Duration,
    config: &crate::config::Config,
) {
    let Some((view_id, kind)) = state.bar_backend.active_gesture.take() else {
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
            to_surface_role(SurfaceRole::EmptyPage),
            tapwm_bar_v1::SurfaceRole::EmptyPage
        );
        assert_eq!(
            to_surface_role(SurfaceRole::SelfAnimated),
            tapwm_bar_v1::SurfaceRole::SelfAnimated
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
