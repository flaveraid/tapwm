//! Compositor-neutral interface and types behind which `tap-shell` talks to a window backend.

use wayland_client::protocol::wl_surface::WlSurface;

use crate::map::Rect;

/// Commands that the shell asks the compositor backend to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Overview,
    Launcher,
    OnScreenKeyboard,
    RotationLock,
    Type,
    StopTyping,
    Lock,
    LogOut,
}

/// When the on-screen keyboard comes up by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowKeys {
    Never,
    Tap,
    Focus,
    Auto,
}

/// Whether two windows that share a page are pinned to Home as a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairPin {
    Unavailable,
    Unpinned,
    Pinned,
}

/// Special handling for a layer surface of the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceRole {
    EmptyPage,
    SelfAnimated,
}

/// Features offered by the active compositor backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Moving, dragging, flinging, and reserving room on the strip, plus pairing pages.
    pub strip_physics: bool,
    /// Live window previews in the expanded bar and on hover.
    pub live_previews: bool,
    /// Pinning a pair of windows to Home and reporting pin state to the overview.
    pub pair_pins: bool,
    /// Named shortcuts and sending shortcuts to the active window.
    pub shortcuts: bool,
    /// Pulling the control panel down from the top edge.
    pub panel_pull: bool,
    /// Controlling when the on-screen keyboard appears automatically.
    pub show_keys: bool,
    /// Receiving wallpaper file paths from the compositor.
    pub wallpaper_handoff: bool,
    /// Receiving the X11 display lazily when the first X11 app starts.
    pub lazy_x11: bool,
    /// Toggling rotation lock through the compositor.
    pub rotation_lock: bool,
    /// Locking the screen and logging out through the compositor.
    pub session_actions: bool,
    /// Compositor handles bottom-edge and region swipes over the bar.
    pub compositor_edge_gestures: bool,
}

/// Per-screen connection to the compositor backend.
pub trait BarBackend {
    fn capabilities(&self) -> Capabilities;

    /// Release backend resources for this screen. Must be safe to call more than once.
    fn destroy(&mut self) {}

    fn set_surface_role(&self, _surface: &WlSurface, _role: SurfaceRole) {}

    fn go_to_window(&self, window: u32);

    fn close_window(&self, window: u32);

    fn go_to_page(&self, _page: u32) {}

    fn slide(&self, _position: f64) {}

    fn grab(&self) {}

    fn drag(&self, _distance: f64) {}

    fn fling(&self, _speed: f64) {}

    fn set_room(&self, _height: i32) {}

    fn set_previews(&self, _previews: &[(u32, Rect)]) {}

    fn pair(&self, _first: u32, _second: u32) {}

    fn run(&self, _command: Command) {}

    fn set_show_keys(&self, _when: ShowKeys) {}

    fn send_shortcut(&self, _shortcut: String) {}

    fn set_pair_pin(&self, _first: u32, _second: u32, _pin: PairPin) {}
}
