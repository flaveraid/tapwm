//! How the lock screen tells tapwm when it needs a keyboard, generated from the description of
//! the protocol.

#![allow(missing_docs, non_camel_case_types, non_upper_case_globals)]
#![allow(unused, clippy::all)]

use wayland_client::{self, protocol::*};

pub mod __interfaces {
    use wayland_client::protocol::__interfaces::*;
    wayland_scanner::generate_interfaces!("../protocols/tapwm-lock-v1.xml");
}
use self::__interfaces::*;

wayland_scanner::generate_client_code!("../protocols/tapwm-lock-v1.xml");
