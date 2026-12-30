//! Shared enums used between `tap-shell` and its `tapwm-bar-v1` backend.

/// Commands that the shell asks tapwm to run.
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

/// Special handling for a layer surface of the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceRole {
    EmptyPage,
    SelfAnimated,
}
