//! Raze LED ring bridge for PhotonVision on unified Lemnos (`pixels/1`).
//!
//! PhotonVision drives its vision LED (pin 13) and status RGB LED (pins 101, 102, 103) through
//! custom GPIO commands in `hardwareConfig.json` that write pin states into `/run/photonvision-os`:
//!   - `led-13`: vision illumination (`0.0..1.0` or `true`/`false`)
//!   - `led-101`, `led-102`, `led-103`: status RGB (`true`/`false`, updated every 150 ms as 2-on/1-off)
//!
//! This daemon samples those files every 100 ms with zero allocations or subprocesses while steady,
//! decodes PhotonVision's status over a 1 s rolling window, and drives Lemnos's `ring` (`pixels/1`)
//! device via `lemnos-ctl call <ring> set <offset> <hex>` (chunked at `MAX_LOCAL_LEDS = 14`) and
//! `lemnos-ctl call <ring> show`.

use std::collections::VecDeque;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(100);
const WINDOW: usize = 10; // 1.0 s (> PhotonVision's 450 ms blink cycle)
const SETTLE: usize = 3; // 300 ms debounce on status transitions
const MAX_LOCAL_LEDS: usize = 14; // Lemnos pixels/1: (LOCAL_ARGS=64 - 2 - 4) / 4
const DEFAULT_PIXEL_COUNT: usize = 16;
const MAX_BACKOFF: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rgba(u8, u8, u8, u8);

impl Rgba {
    const OFF: Self = Self(0, 0, 0, 0);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Off,
    Targets,
    Searching,
    NoNtTargets,
    NoNt,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Vision(u8),
    Status(Status),
}

#[derive(Debug, Default)]
struct History {
    r: VecDeque<bool>,
    g: VecDeque<bool>,
    b: VecDeque<bool>,
}

impl History {
    fn push(&mut self, r: bool, g: bool, b: bool) {
        push_bit(&mut self.r, r);
        push_bit(&mut self.g, g);
        push_bit(&mut self.b, b);
    }

    fn is_full(&self) -> bool {
        self.b.len() >= WINDOW
    }

    fn decode(&self) -> Status {
        let r = self.r.iter().any(|&v| v);
        let g = self.g.iter().any(|&v| v);
        let b = self.b.iter().any(|&v| v);
        let b_blink = b && self.b.iter().any(|&v| !v);
        if r && g {
            Status::NoNt
        } else if r {
            Status::Error
        } else if g {
            Status::Searching
        } else if b && b_blink {
            Status::NoNtTargets
        } else if b {
            Status::Targets
        } else {
            Status::Off
        }
    }
}

fn push_bit(buf: &mut VecDeque<bool>, bit: bool) {
    buf.push_back(bit);
    while buf.len() > WINDOW {
        buf.pop_front();
    }
}

/// Parses a pin file's text as an optional brightness fraction in `(0.0, 1.0]`.
fn parse_fraction(raw: &str) -> Option<f32> {
    let s = raw.trim();
    match s {
        "" | "false" | "0" => None,
        "true" | "1" => Some(1.0),
        _ => {
            let v: f32 = s.parse().ok()?;
            if v.is_finite() && v > 0.0 {
                Some(v.clamp(0.0, 1.0))
            } else {
                None
            }
        }
    }
}

fn parse_lit(raw: &str) -> bool {
    parse_fraction(raw).is_some()
}

fn fraction_to_level(frac: f32) -> u8 {
    ((frac.clamp(0.0, 1.0) * 255.0).round() as u32).clamp(1, 255) as u8
}

/// Renders the current ring colour for `mode` at animation tick `phase` (100 ms steps).
fn render_color(mode: Mode, phase: u64) -> Rgba {
    match mode {
        Mode::Vision(level) => Rgba(level, level, level, 0),
        Mode::Status(Status::Off) => Rgba::OFF,
        Mode::Status(Status::Targets) => Rgba(0, 16, 48, 0),
        Mode::Status(Status::Searching) => {
            if phase % 10 < 6 {
                Rgba(0, 40, 0, 0)
            } else {
                Rgba(0, 4, 0, 0)
            }
        }
        Mode::Status(Status::NoNtTargets) => {
            if phase % 10 < 6 {
                Rgba(0, 12, 44, 0)
            } else {
                Rgba::OFF
            }
        }
        Mode::Status(Status::NoNt) => {
            if phase % 10 < 6 {
                Rgba(44, 28, 0, 0)
            } else {
                Rgba::OFF
            }
        }
        Mode::Status(Status::Error) => {
            if phase % 6 < 3 {
                Rgba(56, 0, 0, 0)
            } else {
                Rgba::OFF
            }
        }
    }
}

/// Splits `count` pixels of `color` into `pixels/1` `(offset, hex_payload)` chunks of at most
/// [`MAX_LOCAL_LEDS`] LEDs each (4 bytes per LED: r, g, b, w).
fn encode_chunks(count: usize, color: Rgba) -> Vec<(usize, String)> {
    let mut chunks = Vec::new();
    let mut offset = 0;
    while offset < count {
        let n = (count - offset).min(MAX_LOCAL_LEDS);
        let mut hex = String::with_capacity(n * 8);
        for _ in 0..n {
            let _ = write!(hex, "{:02x}{:02x}{:02x}{:02x}", color.0, color.1, color.2, color.3);
        }
        chunks.push((offset, hex));
        offset += n;
    }
    chunks
}

struct LemnosRing {
    ctl: PathBuf,
    ring: String,
    count: Option<usize>,
}

impl LemnosRing {
    fn new(ctl: PathBuf, ring: String) -> Self {
        Self { ctl, ring, count: None }
    }

    fn pixel_count(&mut self) -> usize {
        if let Some(c) = self.count {
            return c;
        }
        let queried = Command::new(&self.ctl)
            .args(["call", &self.ring, "pixel_count"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&n| (1..=256).contains(&n));
        if let Some(n) = queried {
            self.count = Some(n);
            n
        } else {
            DEFAULT_PIXEL_COUNT
        }
    }

    fn send(&mut self, color: Rgba) -> bool {
        let count = self.pixel_count();
        for (offset, hex) in encode_chunks(count, color) {
            let ok = Command::new(&self.ctl)
                .args(["call", &self.ring, "set", &offset.to_string(), &hex])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                self.count = None;
                return false;
            }
        }
        let ok = Command::new(&self.ctl)
            .args(["call", &self.ring, "show"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            self.count = None;
        }
        ok
    }
}

fn read_pin(state_dir: &Path, pin: u32) -> String {
    fs::read_to_string(state_dir.join(format!("led-{pin}"))).unwrap_or_default()
}

fn main() {
    let ctl = PathBuf::from(env::var("PV_LEDS_CTL").unwrap_or_else(|_| "/usr/bin/lemnos-ctl".into()));
    let ring_name = env::var("PV_LEDS_RING").unwrap_or_else(|_| "ring".into());
    let state_dir = PathBuf::from(env::var("PV_LEDS_STATE").unwrap_or_else(|_| "/run/photonvision-os".into()));

    let _ = fs::create_dir_all(&state_dir);

    let mut ring = LemnosRing::new(ctl, ring_name);
    let mut hist = History::default();
    let mut candidate: Option<Status> = None;
    let mut held: usize = 0;
    let mut settled_status = Status::Off;
    let mut mode = Mode::Status(Status::Off);
    let mut phase: u64 = 0;
    let mut last_sent: Option<Rgba> = None;
    let mut retry_after = Instant::now();
    let mut backoff = Duration::from_millis(500);

    loop {
        let tick_start = Instant::now();

        let vision_raw = read_pin(&state_dir, 13);
        let r = parse_lit(&read_pin(&state_dir, 101));
        let g = parse_lit(&read_pin(&state_dir, 102));
        let b = parse_lit(&read_pin(&state_dir, 103));
        hist.push(r, g, b);

        let next_mode = if let Some(frac) = parse_fraction(&vision_raw) {
            candidate = None;
            held = 0;
            Mode::Vision(fraction_to_level(frac))
        } else {
            if hist.is_full() {
                let want = hist.decode();
                if candidate == Some(want) {
                    if held < SETTLE {
                        held += 1;
                    }
                } else {
                    candidate = Some(want);
                    held = 1;
                }
                if held >= SETTLE {
                    settled_status = want;
                }
            }
            Mode::Status(settled_status)
        };

        if next_mode != mode {
            mode = next_mode;
            phase = 0;
        } else {
            phase = phase.wrapping_add(1);
        }

        let desired = render_color(mode, phase);
        if last_sent != Some(desired) && Instant::now() >= retry_after {
            if ring.send(desired) {
                last_sent = Some(desired);
                backoff = Duration::from_millis(500);
            } else {
                last_sent = None;
                retry_after = Instant::now() + backoff;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }

        let elapsed = tick_start.elapsed();
        if let Some(rem) = TICK.checked_sub(elapsed) {
            thread::sleep(rem);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_parsing_handles_bools_zeros_and_pwm() {
        assert_eq!(parse_fraction(""), None);
        assert_eq!(parse_fraction("false\n"), None);
        assert_eq!(parse_fraction("0"), None);
        assert_eq!(parse_fraction("0.00"), None);
        assert_eq!(parse_fraction("-0.5"), None);
        assert_eq!(parse_fraction("true\n"), Some(1.0));
        assert_eq!(parse_fraction("1"), Some(1.0));
        assert_eq!(parse_fraction("0.5"), Some(0.5));
        assert_eq!(parse_fraction("1.5"), Some(1.0));
        assert_eq!(fraction_to_level(0.5), 128);
        assert_eq!(fraction_to_level(1.0), 255);
        assert_eq!(fraction_to_level(0.001), 1);
    }

    #[test]
    fn history_decodes_all_photonvision_statuses() {
        // Solid blue -> Targets
        let mut h = History::default();
        for _ in 0..WINDOW {
            h.push(false, false, true);
        }
        assert_eq!(h.decode(), Status::Targets);

        // Blinking blue -> NoNtTargets
        h.push(false, false, false);
        assert_eq!(h.decode(), Status::NoNtTargets);

        // Blinking green -> Searching
        let mut h = History::default();
        for i in 0..WINDOW {
            h.push(false, i % 3 != 0, false);
        }
        assert_eq!(h.decode(), Status::Searching);

        // Blinking yellow (even half-written across ticks) -> NoNt
        let mut h = History::default();
        for i in 0..WINDOW {
            h.push(i == 2, i == 3, false);
        }
        assert_eq!(h.decode(), Status::NoNt);

        // Blinking red -> Error
        let mut h = History::default();
        for i in 0..WINDOW {
            h.push(i % 3 != 0, false, false);
        }
        assert_eq!(h.decode(), Status::Error);

        // All off -> Off
        let mut h = History::default();
        for _ in 0..WINDOW {
            h.push(false, false, false);
        }
        assert_eq!(h.decode(), Status::Off);
    }

    #[test]
    fn chunk_encoding_splits_16_leds_into_14_and_2() {
        let chunks = encode_chunks(16, Rgba(0x10, 0x20, 0x30, 0x00));
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].0, 0);
        assert_eq!(chunks[0].1.len(), 14 * 8);
        assert!(chunks[0].1.starts_with("1020300010203000"));
        assert_eq!(chunks[1].0, 14);
        assert_eq!(chunks[1].1, "1020300010203000");
    }

    #[test]
    fn render_vision_scales_and_status_blinks() {
        assert_eq!(render_color(Mode::Vision(200), 0), Rgba(200, 200, 200, 0));
        assert_eq!(render_color(Mode::Status(Status::Targets), 0), Rgba(0, 16, 48, 0));
        assert_eq!(render_color(Mode::Status(Status::Targets), 9), Rgba(0, 16, 48, 0));
        assert_ne!(
            render_color(Mode::Status(Status::NoNt), 0),
            render_color(Mode::Status(Status::NoNt), 7)
        );
        assert_eq!(render_color(Mode::Status(Status::Off), 0), Rgba::OFF);
    }
}
