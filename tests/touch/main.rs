//! Runs the whole compositor in memory with real Wayland clients and pretend
//! fingers, then checks what is on screen and what the clients were told.

use std::{
    net::Shutdown,
    os::{
        fd::AsFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, KeyState},
    input::{
        keyboard::{
            GrabStartData as KeyboardGrabStartData, KeyboardGrab, KeyboardInnerHandle, Keycode,
            ModifiersState,
        },
        pointer::{AxisFrame, RelativeMotionEvent},
        SeatHandler,
    },
    utils::{Serial, SERIAL_COUNTER},
    wayland::seat::WaylandFocus,
};
use tapwm::{
    backend,
    config::{ActionKind, Command, Config},
    input::TouchpadGesture,
    overview_buttons::Button,
    shortcuts::Outcome,
    App,
};
use wayland_client::{
    delegate_noop, event_created_child, protocol::wl_registry, Connection, Dispatch, QueueHandle,
};
use wayland_protocols::{
    ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Options as Recording,
    wp::{
        pointer_constraints::zv1::client::zwp_pointer_constraints_v1::Lifetime,
        security_context::v1::client::{
            wp_security_context_manager_v1::WpSecurityContextManagerV1,
            wp_security_context_v1::WpSecurityContextV1,
        },
    },
};
use wayland_protocols_wlr::{
    layer_shell::v1::client::{zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::Anchor},
    output_power_management::v1::client::zwlr_output_power_v1,
    screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

use client::{write_at, Client, ClientState, Dialog, Kind, EXPORTED};
use rig::{
    key, keys, lock, mix, open_dialog, open_overview, own_tapboard, place_of, runtime_dir,
    shows_tapboard, start_tapboard, start_tapboard_watching, swipe_from_the_left, tap_button,
    unlock, zoomed, Logind, Rig, MONITOR,
};

#[path = "../../tap-shell/tests/pretend/mod.rs"]
mod pretend;

mod client;
mod rig;

mod display;
mod keyboards;
mod pen;
mod security;
mod shell;
mod strip;
mod windows;

const WIDTH: i32 = 600;
const HEIGHT: i32 = 400;

const RED: u32 = 0x00ff_0000;
const GREEN: u32 = 0x0000_ff00;
const BLUE: u32 = 0x0000_00ff;
/// What tapwm shows where nothing else draws.
const BACKGROUND: u32 = 0x1e1e1e;

/// Not a test. The next one runs this as a program.
#[test]
#[ignore = "run by another test"]
fn tapboard_as_a_program() {
    let config = tapboard::config::Config {
        height: 200,
        ..Default::default()
    };
    let _ = tapboard::run(&Connection::connect_to_env().unwrap(), config, None);
}
