//! What Smithay keeps for the protocols that it handles. It asks for some of it back, in
//! `handlers.rs`. tapwm's own code has no use for it.

use smithay::{
    input::SeatState,
    reexports::wayland_server::DisplayHandle,
    wayland::{
        alpha_modifier::AlphaModifierState,
        commit_timing::CommitTimingManagerState,
        compositor::CompositorState,
        content_type::ContentTypeState,
        cursor_shape::CursorShapeManagerState,
        dmabuf::DmabufState,
        drm_syncobj::DrmSyncobjState,
        fifo::FifoManagerState,
        fractional_scale::FractionalScaleManagerState,
        input_method::InputMethodManagerState,
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        security_context::SecurityContextState,
        selection::{
            data_device::DataDeviceState,
            ext_data_control::DataControlState as ExtDataControlState,
            primary_selection::PrimarySelectionState,
            wlr_data_control::DataControlState as WlrDataControlState,
        },
        shell::{
            wlr_layer::WlrLayerShellState,
            xdg::{decoration::XdgDecorationState, dialog::XdgDialogState, XdgShellState},
        },
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        tablet_manager::TabletManagerState,
        viewporter::ViewporterState,
        virtual_keyboard::VirtualKeyboardManagerState,
        xdg_toplevel_icon::XdgToplevelIconManager,
    },
};

use crate::{sandbox::is_trusted, state::App, window_icon};

pub struct Protocols {
    pub compositor: CompositorState,
    pub xdg_shell: XdgShellState,
    pub layer_shell: WlrLayerShellState,
    pub shm: ShmState,
    /// Offered by the backend, which knows the formats.
    pub dmabuf: DmabufState,
    /// Offered on real screens, if the graphics card can do it.
    pub explicit_sync: Option<DrmSyncobjState>,
    pub seats: SeatState<App>,
    pub shortcuts_inhibit: KeyboardShortcutsInhibitState,
    pub data_device: DataDeviceState,
    pub primary_selection: PrimarySelectionState,
    /// For clipboard managers. This is the older protocol for the same.
    pub wlr_data_control: WlrDataControlState,
    pub ext_data_control: ExtDataControlState,
    // Never read again, but dropping these would remove the globals' state.
    _fractional_scale: FractionalScaleManagerState,
    _cursor_shape: CursorShapeManagerState,
    _tablet_manager: TabletManagerState,
    _pointer_gestures: PointerGesturesState,
    _pointer_constraints: PointerConstraintsState,
    _relative_pointer: RelativePointerManagerState,
    _output_manager: OutputManagerState,
    _decoration: XdgDecorationState,
    _viewporter: ViewporterState,
    _single_pixel: SinglePixelBufferState,
    _alpha_modifier: AlphaModifierState,
    _content_type: ContentTypeState,
    _presentation: PresentationState,
    _fifo: FifoManagerState,
    _commit_timing: CommitTimingManagerState,
    _dialog: XdgDialogState,
    _window_icon: XdgToplevelIconManager,
    _input_method: InputMethodManagerState,
    _virtual_keyboard: VirtualKeyboardManagerState,
    _security_context: SecurityContextState,
}

impl Protocols {
    /// Offer them to programs. `seats` already has the one that tapwm uses.
    /// `clock` is the one that times of frames are from.
    pub fn new(dh: &DisplayHandle, seats: SeatState<App>, clock: u32) -> Self {
        let primary_selection = PrimarySelectionState::new::<App>(dh);
        let primary = Some(&primary_selection);
        Self {
            layer_shell: WlrLayerShellState::new_with_filter::<App, _>(dh, is_trusted),
            compositor: CompositorState::new::<App>(dh),
            xdg_shell: XdgShellState::new::<App>(dh),
            shm: ShmState::new::<App>(dh, Vec::new()),
            dmabuf: DmabufState::new(),
            explicit_sync: None,
            seats,
            shortcuts_inhibit: KeyboardShortcutsInhibitState::new::<App>(dh),
            wlr_data_control: WlrDataControlState::new::<App, _>(dh, primary, is_trusted),
            ext_data_control: ExtDataControlState::new::<App, _>(dh, primary, is_trusted),
            _dialog: XdgDialogState::new::<App>(dh),
            _window_icon: window_icon::create_global(dh),
            _fractional_scale: FractionalScaleManagerState::new::<App>(dh),
            _cursor_shape: CursorShapeManagerState::new::<App>(dh),
            _tablet_manager: TabletManagerState::new::<App>(dh),
            _pointer_gestures: PointerGesturesState::new::<App>(dh),
            _pointer_constraints: PointerConstraintsState::new::<App>(dh),
            _relative_pointer: RelativePointerManagerState::new::<App>(dh),
            data_device: DataDeviceState::new::<App>(dh),
            primary_selection,
            _output_manager: OutputManagerState::new_with_xdg_output::<App>(dh),
            _decoration: XdgDecorationState::new::<App>(dh),
            _viewporter: ViewporterState::new::<App>(dh),
            _single_pixel: SinglePixelBufferState::new::<App>(dh),
            _alpha_modifier: AlphaModifierState::new::<App>(dh),
            _content_type: ContentTypeState::new::<App>(dh),
            _presentation: PresentationState::new::<App>(dh, clock),
            _fifo: FifoManagerState::new::<App>(dh),
            // `pacing.rs` holds frames back itself, as it knows when the screen refreshes.
            _commit_timing: CommitTimingManagerState::unmanaged::<App>(dh),
            _input_method: InputMethodManagerState::new::<App, _>(dh, is_trusted),
            _virtual_keyboard: VirtualKeyboardManagerState::new::<App, _>(dh, is_trusted),
            _security_context: SecurityContextState::new::<App, _>(dh, is_trusted),
        }
    }
}
