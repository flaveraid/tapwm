//! Wayland protocol handlers.

use std::{os::fd::OwnedFd, time::Duration};

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::utils::{on_commit_buffer_handler, with_renderer_surface_state},
    },
    delegate_compositor, delegate_data_device, delegate_dmabuf, delegate_output,
    delegate_primary_selection, delegate_seat, delegate_shm, delegate_viewporter,
    delegate_xdg_decoration,
    desktop::{
        find_popup_root_surface, space::SpaceElement, utils::bbox_from_surface_tree,
        PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab, Window,
    },
    input::{
        keyboard::LedState,
        pointer::{CursorImageStatus, Focus},
        Seat, SeatHandler, SeatState,
    },
    output::Output,
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::xdg_toplevel,
        },
        wayland_server::{
            protocol::{
                wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface,
            },
            Client, Resource,
        },
    },
    utils::{Logical, Point, Rectangle, Serial, Size},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            get_parent, is_sync_subsurface, CompositorClientState, CompositorHandler,
            CompositorState,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        input_method::{InputMethodHandler, PopupSurface as InputMethodPopup},
        output::OutputHandler,
        selection::{
            data_device::{
                set_data_device_focus, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState,
                ServerDndGrabHandler,
            },
            primary_selection::{
                set_primary_focus, PrimarySelectionHandler, PrimarySelectionState,
            },
            SelectionHandler,
        },
        shell::xdg::{
            decoration::XdgDecorationHandler, PopupSurface, PositionerState, ToplevelSurface,
            XdgShellHandler, XdgShellState,
        },
        shm::{ShmHandler, ShmState},
    },
};
use tracing::debug;

use smithay::{
    delegate_cursor_shape, delegate_data_control, delegate_ext_data_control,
    delegate_fractional_scale, delegate_xdg_activation, delegate_xdg_dialog,
    wayland::{
        compositor::with_states,
        fractional_scale::FractionalScaleHandler,
        seat::WaylandFocus,
        selection::{
            ext_data_control::{
                DataControlHandler as ExtDataControlHandler,
                DataControlState as ExtDataControlState,
            },
            wlr_data_control::{
                DataControlHandler as WlrDataControlHandler,
                DataControlState as WlrDataControlState,
            },
        },
        shell::xdg::dialog::XdgDialogHandler,
        tablet_manager::TabletSeatHandler,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};

use crate::{
    backend::Backend,
    layers::allow_retired_layers,
    lock_surface::allow_former_lock_surfaces,
    state::{App, ClientState},
};

/// How long a program may take to start and come to the front.
const ACTIVATION_TIME: Duration = Duration::from_secs(10);

impl CompositorHandler for App {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client
            .get_data::<ClientState>()
            .expect("every client is inserted with ClientState")
            .compositor_state
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        allow_retired_layers(surface);
        allow_former_lock_surfaces(surface);
    }

    fn destroyed(&mut self, _surface: &WlSurface) {
        self.redraw_all();
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.popups.commit(surface);
        match self.monitor_showing(surface) {
            Some(monitor) => {
                // The overview shows windows of all screens.
                self.on_each(|app| {
                    app.needs_redraw |= app.here == monitor || app.overview.is_open();
                });
            }
            None => self.redraw_all(),
        }
        if is_sync_subsurface(surface) {
            return;
        }

        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }

        let popup = self.popups.find_popup(&root);
        if let Some(PopupKind::InputMethod(popup)) = popup {
            // Their size depends on what they say.
            self.place_suggestions(&popup);
            return;
        }
        if let Some(PopupKind::Xdg(popup)) = popup {
            if !popup.is_initial_configure_sent() {
                if let Err(err) = popup.send_configure() {
                    debug!(%err, "could not configure popup");
                }
            }
            // Tells the popup which output it is on.
            if let Ok(parent) = find_popup_root_surface(&PopupKind::Xdg(popup)) {
                if let Some(window) = self.window_for(&parent) {
                    window.refresh();
                }
            }
            return;
        }

        if self.commit_pip(&root) {
            return;
        }
        let mut is_layer = false;
        self.on_each(|app| {
            is_layer |= app.commit_layer(&root);
            app.commit_bar(surface);
        });
        if is_layer {
            return;
        }

        let Some(window) = self.window_for(&root).cloned() else {
            return;
        };
        window.on_commit();
        if *surface != root {
            return;
        }
        let has_content =
            with_renderer_surface_state(&root, |state| state.buffer().is_some()).unwrap_or(false);
        let waiting = self.unmapped.contains(&window);
        match (waiting, has_content) {
            (true, true) => self.map_window(window),
            (true, false) => self.configure_new(&window),
            (false, false) => {
                // The app hid its window. It may show it again later.
                self.unmap_window(&window);
                self.unmapped.push(window);
            }
            (false, true) => {
                window.refresh();
                self.where_window_is(&window, |app| app.float_committed(&window));
                self.reconsider_float(&root);
            }
        }
    }
}

impl BufferHandler for App {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for App {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for App {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let imported = self
            .backend
            .as_mut()
            .is_some_and(|backend| backend.can_import(&dmabuf));
        if imported {
            // An error means the client is already gone.
            let _ = notifier.successful::<App>();
        } else {
            notifier.failed();
        }
    }
}

impl XdgShellHandler for App {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.unmapped.push(Window::new_wayland_window(surface));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for(surface.wl_surface()).cloned() {
            self.unmap_window(&window);
            self.unmapped.retain(|w| *w != window);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        self.place_popup(&surface, positioner);
        if let Err(err) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            debug!(%err, "popup appeared without a live parent");
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        self.place_popup(&surface, positioner);
        surface.send_repositioned(token);
    }

    fn grab(&mut self, surface: PopupSurface, _seat: WlSeat, serial: Serial) {
        if self.lock.is_locked() {
            surface.send_popup_done();
            return;
        }
        let popup = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&popup) else {
            return;
        };
        let seat = self.seat.clone();
        let Ok(grab) = self.popups.grab_popup(root, popup, &seat, serial) else {
            return;
        };
        let keyboard = self.keyboard.clone();
        keyboard.set_focus(self, grab.current_grab(), serial);
        keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        let pointer = self.pointer.clone();
        pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        self.popup_grab = Some(grab);
    }

    fn popup_destroyed(&mut self, _surface: PopupSurface) {
        self.redraw_all();
    }

    // Windows on the strip already fill the screen, so these only change what the app
    // believes. Apps hide their own toolbars when told they are fullscreen.
    fn fullscreen_request(&mut self, surface: ToplevelSurface, _output: Option<WlOutput>) {
        self.stop_floating(surface.wl_surface());
        set_state(&surface, xdg_toplevel::State::Fullscreen, true);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        set_state(&surface, xdg_toplevel::State::Fullscreen, false);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.stop_floating(surface.wl_surface());
        set_state(&surface, xdg_toplevel::State::Maximized, true);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        // The protocol wants an answer even though the size stays the same.
        let floats = self
            .window_for(surface.wl_surface())
            .cloned()
            .and_then(|window| self.where_window_is(&window, |app| app.floats.contains(&window)))
            == Some(true);
        set_state(&surface, xdg_toplevel::State::Maximized, !floats);
    }

    fn move_request(&mut self, surface: ToplevelSurface, _seat: WlSeat, serial: Serial) {
        self.move_requested(surface.wl_surface(), serial);
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        self.on_each(|app| app.needs_redraw |= app.overview.is_open());
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.on_each(|app| app.needs_redraw |= app.overview.is_open());
        self.reconsider_float(surface.wl_surface());
    }

    fn parent_changed(&mut self, surface: ToplevelSurface) {
        self.reconsider_float(surface.wl_surface());
    }
}

fn set_state(surface: &ToplevelSurface, state: xdg_toplevel::State, on: bool) {
    surface.with_pending_state(|pending| {
        if on {
            pending.states.set(state);
        } else {
            pending.states.unset(state);
        }
    });
    // Before the first commit the change goes out with the first configure.
    if surface.is_initial_configure_sent() {
        surface.send_configure();
    }
}

impl App {
    /// Position a popup, moving it as needed to keep it on screen.
    pub fn place_popup(&mut self, surface: &PopupSurface, positioner: PositionerState) {
        let popup = PopupKind::Xdg(surface.clone());
        let screen = self.where_popup_is(&popup, |app| app.screen_around(&popup));
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_unconstrained_geometry(screen);
            state.positioner = positioner;
        });
    }

    /// Do something on the screen that has the window or panel which a menu belongs to.
    fn where_popup_is<O>(&mut self, popup: &PopupKind, what: impl FnOnce(&mut Self) -> O) -> O {
        let root = find_popup_root_surface(popup).ok();
        let monitor = root.and_then(|root| self.monitor_showing(&root));
        let monitor = monitor.unwrap_or(self.here);
        self.on(monitor, what).expect("the screen was just found")
    }

    /// Put suggestions below the text cursor, or above it if there is no room.
    fn place_suggestions(&mut self, popup: &InputMethodPopup) {
        let Some(parent) = popup.get_parent() else {
            return;
        };
        let size = bbox_from_surface_tree(popup.wl_surface(), (0, 0)).size;
        let kind = PopupKind::InputMethod(popup.clone());
        let mut area = self.where_popup_is(&kind, |app| app.around_popup(&kind, app.usable));
        // The app counts from the corner of its surface.
        area.loc += parent.location.loc;
        popup.set_location(beside(popup.text_input_rectangle(), size, area));
        self.redraw_all();
    }
}

/// Where something of this size fits next to a text cursor.
fn beside(
    cursor: Rectangle<i32, Logical>,
    size: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let (left, top) = (area.loc.x, area.loc.y);
    let (right, bottom) = (left + area.size.w, top + area.size.h);
    let x = cursor.loc.x.min(right - size.w).max(left);
    let below = cursor.loc.y + cursor.size.h;
    let above = cursor.loc.y - size.h;
    let y = if below + size.h > bottom && above >= top {
        above
    } else {
        below
    };
    (x, y).into()
}

impl XdgDialogHandler for App {
    fn modal_changed(&mut self, toplevel: ToplevelSurface, _is_modal: bool) {
        self.reconsider_float(toplevel.wl_surface());
    }
}

impl XdgDecorationHandler for App {
    // Windows fill the screen, so title bars only waste space. "Server side"
    // tells the app not to draw one, and tapwm does not draw one either.
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, _mode: DecorationMode) {
        self.unset_mode(toplevel);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }
}

impl SeatHandler for App {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(|surface| self.display.get_client(surface.id()).ok());
        set_data_device_focus(&self.display, seat, client.clone());
        set_primary_focus(&self.display, seat, client);
        // Smithay tells it those of the physical keyboard.
        self.modifiers_from = None;
        self.text_focus_changed(focused);
    }

    fn led_state_changed(&mut self, _seat: &Seat<Self>, lights: LedState) {
        if let Some(Backend::Tty(tty)) = &mut self.backend {
            tty.show_locks(lights);
        }
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_status = image;
        self.on(self.pointer_on, |app| app.needs_redraw = true);
    }
}

impl SelectionHandler for App {
    type SelectionUserData = ();
}

impl DataDeviceHandler for App {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl ClientDndGrabHandler for App {}
impl ServerDndGrabHandler for App {
    fn send(&mut self, _mime_type: String, _fd: OwnedFd, _seat: Seat<Self>) {}
}

impl PrimarySelectionHandler for App {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

impl OutputHandler for App {
    fn output_bound(&mut self, _output: Output, wl_output: WlOutput) {
        if let Some(monitor) = self.monitor_for(&wl_output) {
            self.toplevels.output_bound(&wl_output, monitor);
            self.workspaces.output_bound(&wl_output, monitor);
        }
    }
}

// On-screen keyboards type through these. Most of them only appear when the app
// says that a text field has focus.
impl InputMethodHandler for App {
    // Suggestions next to the text cursor.
    fn new_popup(&mut self, surface: InputMethodPopup) {
        self.place_suggestions(&surface);
        if let Err(err) = self.popups.track_popup(PopupKind::InputMethod(surface)) {
            debug!(%err, "suggestions appeared without a text field");
        }
    }

    fn dismiss_popup(&mut self, surface: InputMethodPopup) {
        let Some(parent) = surface.get_parent().map(|parent| parent.surface.clone()) else {
            return;
        };
        // Fails only if the app is gone, and the suggestions with it.
        let _ = PopupManager::dismiss_popup(&parent, &PopupKind::InputMethod(surface));
        self.redraw_all();
    }

    fn popup_repositioned(&mut self, surface: InputMethodPopup) {
        self.place_suggestions(&surface);
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.window_for(parent)
            .map(|window| window.geometry())
            .unwrap_or_default()
    }
}

impl WlrDataControlHandler for App {
    fn data_control_state(&self) -> &WlrDataControlState {
        &self._data_control_states.0
    }
}

impl ExtDataControlHandler for App {
    fn data_control_state(&self) -> &ExtDataControlState {
        &self._data_control_states.1
    }
}

impl FractionalScaleHandler for App {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let monitor = self.monitor_showing(&surface).unwrap_or(self.in_use);
        self.on(monitor, |app| {
            with_states(&surface, |states| app.send_scale(states));
        });
    }
}

/// Drawing tablets are not supported yet, but pointer shapes need this.
impl TabletSeatHandler for App {}

impl XdgActivationHandler for App {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation_state
    }

    /// A program wants another one to come to the front, for example when you tap a
    /// notification.
    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        self.activation_state.remove_token(&token);
        // Without a serial, nobody touched anything to ask for this.
        if data.serial.is_none() || data.timestamp.elapsed() > ACTIVATION_TIME {
            return;
        }
        let window = self
            .windows()
            .find(|w| w.wl_surface().as_deref() == Some(&surface));
        if let Some(window) = window.cloned() {
            self.go_to(&window);
        }
    }
}

delegate_compositor!(App);
delegate_data_control!(App);
delegate_ext_data_control!(App);
delegate_fractional_scale!(App);
delegate_cursor_shape!(App);
delegate_xdg_activation!(App);
delegate_shm!(App);
delegate_dmabuf!(App);
delegate_xdg_decoration!(App);
delegate_xdg_dialog!(App);
delegate_seat!(App);
delegate_data_device!(App);
delegate_primary_selection!(App);
delegate_output!(App);
delegate_viewporter!(App);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_stay_next_to_the_cursor_and_on_the_screen() {
        let area = Rectangle::new((0, 40).into(), (600, 360).into());
        let place = |x, y| {
            let cursor = Rectangle::new((x, y).into(), (2, 20).into());
            let place = beside(cursor, (200, 100).into(), area);
            (place.x, place.y)
        };
        assert_eq!(place(50, 60), (50, 80));
        assert_eq!(place(500, 60), (400, 80));
        assert_eq!(place(50, 350), (50, 250));
        assert_eq!(place(-10, 60), (0, 80));
    }
}
