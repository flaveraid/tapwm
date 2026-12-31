//! Input devices: what they can do, and setting them up.

use smithay::{
    backend::{input::InputEvent, libinput::LibinputInputBackend},
    input::keyboard::LedState,
    reexports::input::{
        event::keyboard::{KeyState, KeyboardEventTrait},
        event::{
            switch::{Switch, SwitchState},
            DeviceEvent, EventTrait, SwitchEvent,
        },
        ClickMethod, Device as InputDevice, DeviceCapability, Event as LibinputEvent,
    },
};
use tracing::info;

use super::Tty;
use crate::{
    backend::Backend,
    config::{RightClick, Touchpad},
    power_button,
    state::App,
};

/// Only touchpads can be tapped to click.
fn is_touchpad(device: &InputDevice) -> bool {
    device.config_tap_finger_count() > 0
}

fn configure_touchpad(device: &mut InputDevice, settings: &Touchpad) {
    let click = match settings.right_click {
        RightClick::Corner => ClickMethod::ButtonAreas,
        RightClick::TwoFingers => ClickMethod::Clickfinger,
    };
    let results = [
        (
            "tap-to-click",
            device.config_tap_set_enabled(settings.tap_to_click),
        ),
        (
            "tap-and-drag",
            device.config_tap_set_drag_enabled(settings.tap_and_drag),
        ),
        (
            "natural-scrolling",
            device.config_scroll_set_natural_scroll_enabled(settings.natural_scrolling),
        ),
        (
            "disable-while-typing",
            device.config_dwt_set_enabled(settings.disable_while_typing),
        ),
        ("right-click", device.config_click_set_method(click)),
        (
            "pointer-speed",
            device.config_accel_set_speed(settings.pointer_speed),
        ),
    ];
    for (setting, result) in results {
        if result.is_err() {
            // Touchpads with separate buttons have no right-click areas, for
            // example, so this is not worth a warning.
            info!(touchpad = %device.name(), "touchpad does not support {setting}");
        }
    }
}

/// A device's name and what it can do.
fn describe(device: &InputDevice) -> String {
    let switch = [Switch::TabletMode, Switch::Lid]
        .into_iter()
        .filter(|switch| device.switch_has_switch(*switch).unwrap_or(false))
        .map(|switch| match switch {
            Switch::Lid => "lid switch",
            _ => "tablet mode switch",
        });
    let others = [
        (has_letters(device), "keyboard with letters"),
        (
            device.has_capability(DeviceCapability::Touch),
            "touchscreen",
        ),
        (device.has_capability(DeviceCapability::TabletTool), "pen"),
        (device.has_capability(DeviceCapability::Pointer), "pointer"),
    ];
    let kinds: Vec<_> = others
        .into_iter()
        .filter_map(|(yes, kind)| yes.then_some(kind))
        .chain(switch)
        .collect();
    format!("{} ({})", device.name(), kinds.join(", "))
}

/// Whether a key code is a letter, from linux/input-event-codes.h.
fn is_letter(code: u32) -> bool {
    matches!(code, 16..=25 | 30..=38 | 44..=50)
}

/// Whether this is a keyboard to type on, rather than volume buttons.
fn has_letters(device: &InputDevice) -> bool {
    // Codes from linux/input-event-codes.h: Q, A, Z and space.
    device.has_capability(DeviceCapability::Keyboard)
        && [16, 30, 44, 57]
            .iter()
            .all(|key| device.keyboard_has_key(*key) == Ok(true))
}

impl App {
    pub(super) fn device_event(&mut self, event: InputEvent<LibinputInputBackend>) {
        self.power.check_clocks();
        match event {
            InputEvent::DeviceAdded { device } => self.device_added(device),
            InputEvent::DeviceRemoved { device } => self.device_removed(&device),
            InputEvent::SwitchToggle { event } => {
                let on = event.switch_state() == SwitchState::On;
                match event.switch() {
                    Some(Switch::TabletMode) => self.keyboard_folded(on),
                    Some(Switch::Lid) => self.lid_moved(on),
                    _ => {}
                }
            }
            InputEvent::Keyboard { event } if event.key() == power_button::KEY => {
                self.power_button(event.key_state() == KeyState::Pressed);
            }
            event => {
                if let InputEvent::Keyboard { event } = &event {
                    // Not key_code(), which counts from 8 like X11 did.
                    if is_letter(event.key()) {
                        self.keyboard_used(event.device().sysname());
                    }
                }
                if let InputEvent::PointerMotion { event } = &event {
                    if is_touchpad(&event.device()) {
                        self.cover_in_use();
                    }
                }
                self.process_input(event);
            }
        }
    }

    fn device_added(&mut self, mut device: InputDevice) {
        if is_touchpad(&device) {
            configure_touchpad(&mut device, &self.settings.config.touchpad);
            if let Some(Backend::Tty(tty)) = &mut self.backend {
                tty.touchpads.push(device.clone());
            }
        }
        if device.has_capability(DeviceCapability::Keyboard) {
            device.led_update(self.input.keyboard.led_state().into());
            if let Some(Backend::Tty(tty)) = &mut self.backend {
                tty.keyboards.push(device.clone());
            }
        }
        if device.has_capability(DeviceCapability::TabletTool) {
            self.digitizer_added(&device);
        }
        self.report(&format!("Device connected: {}", describe(&device)));
        if has_letters(&device) {
            let name = device.name();
            if self
                .settings
                .config
                .ignore_keyboards
                .iter()
                .any(|n| *n == name)
            {
                return;
            }
            self.keyboard_added(device.sysname().to_string());
        }
    }

    fn device_removed(&mut self, device: &InputDevice) {
        self.report(&format!("Device removed: {}", describe(device)));
        if device.has_capability(DeviceCapability::Touch) {
            self.touch_cancelled();
        }
        if device.has_capability(DeviceCapability::TabletTool) {
            self.digitizer_removed(device);
        }
        if is_touchpad(device) {
            if let Some(Backend::Tty(tty)) = &mut self.backend {
                tty.touchpads.retain(|touchpad| touchpad != device);
            }
            self.touchpad_cancelled();
        }
        if let Some(Backend::Tty(tty)) = &mut self.backend {
            tty.keyboards.retain(|keyboard| keyboard != device);
        }
        self.keyboard_removed(device.sysname());
        if device.switch_has_switch(Switch::TabletMode) == Ok(true) {
            self.cover_removed();
        }
    }

    /// Handle devices that were found while opening the seat. libinput queues
    /// these without waking the event loop, so they would otherwise wait for the
    /// first touch or key press.
    pub(super) fn handle_waiting_devices(&mut self) {
        let Some(Backend::Tty(tty)) = &mut self.backend else {
            return;
        };
        let events: Vec<_> = tty.libinput.by_ref().collect();
        for event in events {
            match event {
                LibinputEvent::Device(DeviceEvent::Added(event)) => {
                    self.device_added(event.device());
                }
                LibinputEvent::Device(DeviceEvent::Removed(event)) => {
                    self.device_removed(&event.device());
                }
                LibinputEvent::Switch(SwitchEvent::Toggle(event))
                    if event.switch() == Some(Switch::TabletMode) =>
                {
                    self.keyboard_folded(event.switch_state() == SwitchState::On);
                }
                _ => {}
            }
        }
    }
}

impl Tty {
    /// Turn the lights on the keyboards on or off, such as the one for Caps Lock.
    pub fn show_locks(&mut self, lights: LedState) {
        for keyboard in &mut self.keyboards {
            keyboard.led_update(lights.into());
        }
    }

    /// Apply changed settings to touchpads that are already connected.
    pub fn configure_touchpads(&mut self, settings: &Touchpad) {
        for touchpad in &mut self.touchpads {
            configure_touchpad(touchpad, settings);
        }
    }
}
