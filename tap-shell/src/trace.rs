//! Opt-in frame and icon timing logs controlled by `TAP_SHELL_TRACE_DRAW`.

use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use tapui::canvas::Damage;

const ENV: &str = "TAP_SHELL_TRACE_DRAW";

fn is_enabled_value(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && value != "0"
}

/// Whether draw timing logs are enabled for this process.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var(ENV).is_ok_and(|value| is_enabled_value(&value)))
}

/// Start a timer only when tracing is enabled.
pub fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

/// Elapsed duration since `started`, or `Duration::ZERO` when tracing is off.
pub fn elapsed(started: Option<Instant>) -> Duration {
    started.map_or(Duration::ZERO, |started| started.elapsed())
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Log one surface's draw timings and dirty pixel area.
pub fn frame(
    backend: &str,
    part: impl std::fmt::Debug,
    size: (u32, u32),
    describe: Duration,
    paint: Duration,
    upload: Duration,
    changed: &[Damage],
) {
    if !enabled() {
        return;
    }
    let dirty_px: u64 = changed
        .iter()
        .map(|rect| u64::from(rect.w) * u64::from(rect.h))
        .sum();
    let total_px = u64::from(size.0) * u64::from(size.1);
    let total = describe + paint + upload;
    eprintln!(
        "tap-shell trace: {part:?} [{backend}] {}x{} describe={:.2}ms paint={:.2}ms upload={:.2}ms total={:.2}ms rects={} px={dirty_px}/{total_px}",
        size.0,
        size.1,
        ms(describe),
        ms(paint),
        ms(upload),
        ms(total),
        changed.len(),
    );
}

/// Log a background icon decode duration.
pub fn icon(kind: &str, name: &str, size: u32, took: Duration) {
    if !enabled() {
        return;
    }
    eprintln!(
        "tap-shell trace: icon/{kind} {name} {size}px took={:.2}ms",
        ms(took),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_flag_ignores_empty_and_zero() {
        assert!(!is_enabled_value(""));
        assert!(!is_enabled_value("0"));
        assert!(!is_enabled_value(" 0 "));
        assert!(is_enabled_value("1"));
        assert!(is_enabled_value("true"));
    }
}
