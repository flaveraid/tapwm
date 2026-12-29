//! Weather widget data fetched from Open-Meteo using `curl` on a background thread.
//!
//! No extra crates or API keys are required. When `weather-location` is empty, coordinates are
//! resolved via IP lookup (`ipwho.is`).

use std::{
    os::fd::{AsFd, BorrowedFd},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use tapui::config::WeatherUnit;

use crate::bus::{self, Inbox};

/// How often to refresh weather data while a weather widget is shown.
pub const REFRESH: Duration = Duration::from_secs(30 * 60);
/// Wait before retrying after a failed fetch.
pub const RETRY: Duration = Duration::from_secs(2 * 60);

/// Regions that normally display Fahrenheit.
const FAHRENHEIT: [&str; 6] = ["US", "BS", "BZ", "KY", "LR", "PW"];

/// Visual icon category mapped from WMO weather codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sky {
    Clear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Weather {
    pub temp: f64,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub unit: char,
    pub code: u8,
    pub sky: Sky,
    pub condition: &'static str,
    pub place: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum WeatherState {
    #[default]
    Idle,
    Loading,
    Ready(Weather),
    Error(&'static str),
}

/// Active background fetch state polled by the main event loop.
pub struct Fetcher {
    pub state: WeatherState,
    inbox: Option<Inbox<Result<Weather, &'static str>>>,
    next_fetch: Duration,
    last_key: (String, WeatherUnit),
}

impl Default for Fetcher {
    fn default() -> Self {
        Self {
            state: WeatherState::Idle,
            inbox: None,
            next_fetch: Duration::ZERO,
            last_key: (String::new(), WeatherUnit::Auto),
        }
    }
}

impl Fetcher {
    /// Poll fd while a request is in flight.
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.inbox.as_ref().map(AsFd::as_fd)
    }

    /// Clear state when no weather widget is shown.
    pub fn stop(&mut self) {
        self.inbox = None;
    }

    /// Next time a refresh should run, if a weather widget is active.
    pub fn deadline(&self) -> Option<Duration> {
        self.inbox.is_none().then_some(self.next_fetch)
    }

    /// Force a fetch on the next update.
    pub fn refresh_now(&mut self) {
        self.next_fetch = Duration::ZERO;
    }

    /// Check for completed requests and start a new fetch when due.
    /// Returns whether `state` changed.
    pub fn update(
        &mut self,
        now: Duration,
        curl: Option<&Path>,
        location: &str,
        unit: WeatherUnit,
    ) -> bool {
        let mut changed = false;
        let key = (location.trim().to_string(), unit);
        if key != self.last_key {
            self.last_key = key.clone();
            self.next_fetch = Duration::ZERO;
        }

        if let Some(inbox) = &self.inbox {
            let updates = inbox.updates();
            if let Some(result) = updates.into_iter().last() {
                self.inbox = None;
                match result {
                    Ok(weather) => {
                        self.state = WeatherState::Ready(weather);
                        self.next_fetch = now + REFRESH;
                    }
                    Err(msg) => {
                        self.state = WeatherState::Error(msg);
                        self.next_fetch = now + RETRY;
                    }
                }
                changed = true;
            }
        }

        if self.inbox.is_none() && now >= self.next_fetch {
            let Some(curl) = curl else {
                if !matches!(self.state, WeatherState::Error(_)) {
                    self.state = WeatherState::Error("Offline");
                    changed = true;
                }
                self.next_fetch = now + REFRESH;
                return changed;
            };
            let Ok((outbox, inbox)) = bus::channel() else {
                return changed;
            };
            if !matches!(self.state, WeatherState::Ready(_)) {
                self.state = WeatherState::Loading;
                changed = true;
            }
            self.inbox = Some(inbox);
            self.next_fetch = now + REFRESH;
            let curl: PathBuf = curl.to_path_buf();
            let loc = key.0;
            thread::Builder::new()
                .name("weather".into())
                .spawn(move || {
                    outbox.send(fetch(&curl, &loc, unit));
                })
                .ok();
        }

        changed
    }
}

/// Resolve whether to request Celsius or Fahrenheit.
pub fn use_fahrenheit(unit: WeatherUnit) -> bool {
    match unit {
        WeatherUnit::Celsius => false,
        WeatherUnit::Fahrenheit => true,
        WeatherUnit::Auto => {
            let env = ["LC_ALL", "LC_MEASUREMENT", "LANG"]
                .into_iter()
                .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()));
            env.is_some_and(|locale| is_fahrenheit_locale(&locale))
        }
    }
}

fn is_fahrenheit_locale(locale: &str) -> bool {
    let region = locale.split(['.', '@']).next().unwrap_or_default();
    let region = region.split_once('_').map(|(_, region)| region);
    region.is_some_and(|region| FAHRENHEIT.contains(&region))
}

fn fetch(curl: &Path, location: &str, unit: WeatherUnit) -> Result<Weather, &'static str> {
    let (lat, lon, place) = resolve_location(curl, location)?;
    let fahrenheit = use_fahrenheit(unit);
    let temp_unit = if fahrenheit { "fahrenheit" } else { "celsius" };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,weather_code&daily=temperature_2m_max,temperature_2m_min\
         &timezone=auto&temperature_unit={temp_unit}&forecast_days=1"
    );
    let body = http_get(curl, &url)?;
    parse_forecast(&body, if fahrenheit { 'F' } else { 'C' }, place).ok_or("Bad weather data")
}

fn resolve_location(curl: &Path, location: &str) -> Result<(f64, f64, String), &'static str> {
    let trimmed = location.trim();
    if trimmed.is_empty() {
        let body = http_get(curl, "https://ipwho.is/")?;
        return parse_ip_location(&body).ok_or("No location");
    }
    if let Some((lat, lon)) = parse_coords(trimmed) {
        return Ok((lat, lon, String::new()));
    }
    let query = url_encode(trimmed);
    let url =
        format!("https://geocoding-api.open-meteo.com/v1/search?name={query}&count=1&format=json");
    let body = http_get(curl, &url)?;
    parse_geocode(&body).ok_or("Unknown city")
}

fn http_get(curl: &Path, url: &str) -> Result<String, &'static str> {
    let output = Command::new(curl)
        .args(["-fsSL", "--max-time", "8", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "No curl")?;
    if !output.status.success() {
        return Err("Offline");
    }
    String::from_utf8(output.stdout).map_err(|_| "Bad response")
}

pub fn parse_coords(text: &str) -> Option<(f64, f64)> {
    let (lat, lon) = text.split_once(',')?;
    let lat: f64 = lat.trim().parse().ok()?;
    let lon: f64 = lon.trim().parse().ok()?;
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

pub fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else if byte == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn describe_code(code: u8) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, "Clear"),
        1 => (Sky::PartlyCloudy, "Mostly clear"),
        2 => (Sky::PartlyCloudy, "Partly cloudy"),
        3 => (Sky::Cloudy, "Cloudy"),
        45 | 48 => (Sky::Fog, "Fog"),
        51 | 53 | 55 | 56 | 57 => (Sky::Rain, "Drizzle"),
        61 | 63 | 65 | 66 | 67 => (Sky::Rain, "Rain"),
        71 | 73 | 75 | 77 => (Sky::Snow, "Snow"),
        80..=82 => (Sky::Rain, "Showers"),
        85 | 86 => (Sky::Snow, "Snow showers"),
        95 | 96 | 99 => (Sky::Storm, "Storm"),
        _ => (Sky::Cloudy, "Unknown"),
    }
}

/// Extract a top-level or nested JSON object slice starting at its opening `{`.
fn json_object<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let start = json_value(text, key)?;
    let bytes = start.as_bytes();
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&start[..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Locate the substring immediately after `"key":` (skipping whitespace).
fn json_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let mut pos = 0;
    while let Some(found) = text[pos..].find(&needle) {
        let after = &text[pos + found + needle.len()..];
        let after = after.trim_start();
        if let Some(rest) = after.strip_prefix(':') {
            return Some(rest.trim_start());
        }
        pos += found + needle.len();
    }
    None
}

fn json_f64(text: &str, key: &str) -> Option<f64> {
    let val = json_value(text, key)?;
    let end = val
        .find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'))
        .unwrap_or(val.len());
    val[..end].parse().ok()
}

fn json_first_array_f64(text: &str, key: &str) -> Option<f64> {
    let val = json_value(text, key)?.strip_prefix('[')?.trim_start();
    let end = val
        .find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'))
        .unwrap_or(val.len());
    val[..end].parse().ok()
}

fn json_string(text: &str, key: &str) -> Option<String> {
    let val = json_value(text, key)?.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = val.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(decoded) = char::from_u32(code) {
                            out.push(decoded);
                        }
                    }
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

pub fn parse_ip_location(body: &str) -> Option<(f64, f64, String)> {
    if json_value(body, "success").is_some_and(|v| v.starts_with("false")) {
        return None;
    }
    let lat = json_f64(body, "latitude")?;
    let lon = json_f64(body, "longitude")?;
    let city = json_string(body, "city").unwrap_or_default();
    Some((lat, lon, city))
}

pub fn parse_geocode(body: &str) -> Option<(f64, f64, String)> {
    let results = json_value(body, "results")?.strip_prefix('[')?;
    let lat = json_f64(results, "latitude")?;
    let lon = json_f64(results, "longitude")?;
    let name = json_string(results, "name").unwrap_or_default();
    Some((lat, lon, name))
}

pub fn parse_forecast(body: &str, unit: char, place: String) -> Option<Weather> {
    let current = json_object(body, "current")?;
    let temp = json_f64(current, "temperature_2m")?;
    let code = json_f64(current, "weather_code").unwrap_or(0.0).round() as u8;
    let daily = json_object(body, "daily");
    let high = daily.and_then(|d| json_first_array_f64(d, "temperature_2m_max"));
    let low = daily.and_then(|d| json_first_array_f64(d, "temperature_2m_min"));
    let (sky, condition) = describe_code(code);
    Some(Weather {
        temp,
        high,
        low,
        unit,
        code,
        sky,
        condition,
        place,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_meteo_and_location_responses() {
        let ip = r#"{"success":true,"city":"Seattle","latitude":47.6062,"longitude":-122.3321}"#;
        assert_eq!(
            parse_ip_location(ip),
            Some((47.6062, -122.3321, "Seattle".into()))
        );
        assert_eq!(parse_ip_location(r#"{"success":false}"#), None);

        let geo = r#"{"results":[{"name":"Z\u00fcrich","latitude":47.3769,"longitude":8.5417}]}"#;
        assert_eq!(parse_geocode(geo), Some((47.3769, 8.5417, "Zürich".into())));

        let forecast = r#"{
            "current": {"time": "2026-12-29T12:00", "temperature_2m": 64.5, "weather_code": 2},
            "daily": {"temperature_2m_max": [70.2], "temperature_2m_min": [52.1]}
        }"#;
        let weather = parse_forecast(forecast, 'F', "Seattle".into()).unwrap();
        assert_eq!(weather.temp, 64.5);
        assert_eq!(weather.high, Some(70.2));
        assert_eq!(weather.low, Some(52.1));
        assert_eq!(weather.sky, Sky::PartlyCloudy);
        assert_eq!(weather.condition, "Partly cloudy");
        assert_eq!(weather.unit, 'F');
    }

    #[test]
    fn helpers_handle_coords_encoding_and_locales() {
        assert_eq!(parse_coords("47.6, -122.3"), Some((47.6, -122.3)));
        assert_eq!(parse_coords("99, 0"), None);
        assert_eq!(parse_coords("Seattle"), None);
        assert_eq!(url_encode("San Francisco"), "San%20Francisco");
        assert!(is_fahrenheit_locale("en_US.UTF-8"));
        assert!(!is_fahrenheit_locale("en_GB.UTF-8"));
        assert_eq!(describe_code(95), (Sky::Storm, "Storm"));
    }
}
