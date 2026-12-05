//! Raze LED ring bridge for PhotonVision on unified Lemnos (`pixels/1`).
//!
//! PhotonVision drives its vision LED (pin 13), status RGB LED (pins 101, 102, 103), and master
//! LED ring brightness (`led-brightness`) into `/run/photonvision-os`:
//!   - `led-13`: vision illumination (`0.0..1.0` or `true`/`false`)
//!   - `led-101`, `led-102`, `led-103`: status RGB (`true`/`false`, updated every 150 ms as 2-on/1-off)
//!   - `led-brightness`: master ring brightness fraction (`0.0..1.0`, default `1.0` if absent)
//!
//! This daemon samples those files every 100 ms over a 1 s rolling window, renders the original
//! smooth `lemnos-light` PhotonVision ring animations at 40 FPS (`25 ms` frames) with smooth
//! ease-in-out cross-fades between modes, and pushes changed frames directly over a persistent
//! `lemnos-client` Unix-socket session to Lemnos's `ring` (`pixels/1`) device — zero subprocesses.
//!
//! Logical LED 0 is mapped to physical LED 5 by Lemnos's `ws2812` driver (`offset = 5` in
//! `lemnos-board.toml`), so frames here are rendered in logical ring order `0..count`.

use std::collections::VecDeque;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use lemnos_client::Client;
use lemnos_contract_pixels::{MAX_LOCAL_LEDS, Pixels};

const FRAME_TICK: Duration = Duration::from_millis(25); // 40 FPS smooth animation
const SAMPLE_INTERVAL: Duration = Duration::from_millis(100); // 10 Hz pin sampling
const WINDOW: usize = 10; // 1.0 s (> PhotonVision's 450 ms blink cycle)
const SETTLE: usize = 3; // 300 ms debounce on status transitions
const DEFAULT_PIXEL_COUNT: usize = 16;
const MAX_PIXELS: usize = 64;
const MAX_BACKOFF: Duration = Duration::from_secs(5);
const TRANSITION_MS: u32 = 200; // smooth ease-in-out cross-fade between looks

/// Fixed-point 1.0 (Q16), matching Lemnos `lemnos-light` (`8d559f2d^`).
const ONE: u32 = 1 << 16;

/// Full-ring fill/breathe brightness cap (0.7 of full, matching `lemnos-light::FULL_FILL`).
const FULL_FILL: u8 = 178;

/// Soft cyan under-glow brightness for `pv.no-nt-targets` (`64/255`).
const NO_NT_TARGETS_GLOW: u8 = 64;

/// `x^2.2` for `x = k/32` (Q16), verbatim from `lemnos-light` (`look.rs`).
const POW_2_2: [u32; 33] = [
    0, 32, 147, 359, 676, 1104, 1648, 2314, 3104, 4022, 5072, 6255, 7574, 9033, 10632, 12375,
    14263, 16298, 18482, 20817, 23303, 25944, 28740, 31692, 34803, 38073, 41504, 45097, 48854,
    52775, 56861, 61115, 65536,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rgbw {
    r: u8,
    g: u8,
    b: u8,
    w: u8,
}

impl Rgbw {
    const OFF: Self = Self::new(0, 0, 0, 0);

    const fn new(r: u8, g: u8, b: u8, w: u8) -> Self {
        Self { r, g, b, w }
    }

    const fn rgb(hex: u32) -> Self {
        Self::new(
            ((hex >> 16) & 0xff) as u8,
            ((hex >> 8) & 0xff) as u8,
            (hex & 0xff) as u8,
            0,
        )
    }
}

/// Exact PhotonVision palette from `lemnos-light::builtin`.
const COLOR_TARGETS: Rgbw = Rgbw::rgb(0x28c8ff); // Cyan
const COLOR_SEARCHING: Rgbw = Rgbw::rgb(0x965aff); // Purple
const COLOR_NO_NT: Rgbw = Rgbw::rgb(0xff5a00); // Deep orange
const COLOR_ERROR: Rgbw = Rgbw::rgb(0xff2828); // Red
const COLOR_VISION: Rgbw = Rgbw::rgb(0xffffff); // White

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
    /// `pv.vision`: solid white scaled by PV vision LED brightness (capped at `FULL_FILL = 178`).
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

/// Maps PV vision LED brightness fraction `(0.0, 1.0]` to `1..=FULL_FILL` (`178/255` max).
fn fraction_to_vision_level(frac: f32) -> u8 {
    ((frac.clamp(0.0, 1.0) * f32::from(FULL_FILL)).round() as u32).clamp(1, u32::from(FULL_FILL))
        as u8
}

/// Q16 multiply `(a * b) >> 16`.
fn mul_q16(a: u32, b: u32) -> u32 {
    ((u64::from(a) * u64::from(b)) >> 16) as u32
}

/// Thousandths as Q16 (rounded), verbatim from `lemnos-light::look::q16`.
const fn q16(thousandths: u16) -> u32 {
    ((thousandths as u32) << 16).saturating_add(500) / 1000
}

/// Layer brightness `0..=255` as Q16 (`255 == ONE`).
const fn brightness_level(brightness: u8) -> u32 {
    (brightness as u32 * ONE) / 255
}

/// Cubic smoothstep ease-in-out (`3t² - 2t³`), verbatim from `lemnos-light::easing`.
fn ease_in_out(t: u32) -> u32 {
    let t = t.min(ONE);
    let t2 = mul_q16(t, t);
    let t3 = mul_q16(t2, t);
    (3 * t2).saturating_sub(2 * t3).min(ONE)
}

/// Scales `color` by Q16 `level`, verbatim from `lemnos-light::look::scale`.
fn scale(color: Rgbw, level: u32) -> Rgbw {
    let s = |c: u8| ((u32::from(c) * level + (ONE / 2)) >> 16).min(255) as u8;
    Rgbw::new(s(color.r), s(color.g), s(color.b), s(color.w))
}

/// Alpha-over compositing (`top` over `below` by `top`'s largest channel), verbatim from
/// `lemnos-light::look::over` so comet heads keep pure orange with no cyan hue mixing.
fn over(below: Rgbw, top: Rgbw) -> Rgbw {
    let keep = 255 - u32::from(top.r.max(top.g).max(top.b).max(top.w));
    let mix = |b: u8, t: u8| (((u32::from(b) * keep + 127) / 255) + u32::from(t)).min(255) as u8;
    Rgbw::new(
        mix(below.r, top.r),
        mix(below.g, top.g),
        mix(below.b, top.b),
        mix(below.w, top.w),
    )
}

/// Linear channel blend between `from` and `to` at Q16 progress `t`.
fn blend(from: Rgbw, to: Rgbw, t: u32) -> Rgbw {
    let mix = |a: u8, b: u8| {
        let (a, b) = (i64::from(a), i64::from(b));
        (a + (((b - a) * i64::from(t)) >> 16)).clamp(0, 255) as u8
    };
    Rgbw::new(
        mix(from.r, to.r),
        mix(from.g, to.g),
        mix(from.b, to.b),
        mix(from.w, to.w),
    )
}

/// Breathe envelope level (`0..=ONE`), verbatim from `lemnos-light::animator::Effect::Breathe`:
/// triangle `1 -> 0 -> 1` over `period_ms`, eased via `ease_in_out`, dipped by `depth` thousandths.
fn breathe_level(elapsed_ms: u64, period_ms: u32, depth_thousandths: u16) -> u32 {
    let period = u64::from(period_ms.max(2));
    let phase = elapsed_ms % period;
    let half = period / 2;
    let t = if phase < half {
        ONE - ((phase << 16) / half.max(1)) as u32
    } else {
        (((phase - half) << 16) / (period - half).max(1)) as u32
    };
    let eased = ease_in_out(t);
    let depth = (u32::from(depth_thousandths.min(1000)) << 16) / 1000;
    ONE - ((u64::from(depth) * u64::from(ONE - eased)) >> 16) as u32
}

/// `x^2.2` (both Q16), linear interpolation over [`POW_2_2`].
fn tail_curve(x: u32) -> u32 {
    let scaled = x.min(ONE) * 32;
    let index = (scaled >> 16) as usize;
    if index >= 32 {
        return ONE;
    }
    let frac = u64::from(scaled & 0xffff);
    let (a, b) = (POW_2_2[index], POW_2_2[index + 1]);
    a + (((u64::from(b - a)) * frac) >> 16) as u32
}

/// Smooth comet brightness at LED `index` of `count` (Q16), verbatim from
/// `lemnos-light::look::comet_level`: `(1 - d/tail)^2.2` behind each head, anti-aliased leading
/// edge ahead of each head, floored at `base`.
#[allow(clippy::too_many_arguments)]
fn comet_level(
    index: usize,
    count: usize,
    elapsed_ms: u64,
    period_ms: u32,
    tail_thousandths: u16,
    heads: u8,
    base_thousandths: u16,
) -> u32 {
    let period = u64::from(period_ms.max(1));
    let phase = ((elapsed_ms % period) << 16) / period;
    let heads = u64::from(heads.clamp(1, 2));
    let span = (count.max(1) as u64) << 16;
    let at = (index as u64) << 16;
    let tail = u64::from(q16(tail_thousandths).max(1));
    let base = q16(base_thousandths);
    let mut best = 0u32;
    for h in 0..heads {
        let turn = (phase + h * u64::from(ONE) / heads) % u64::from(ONE);
        let head = turn * count.max(1) as u64;
        let behind = (head + span - at) % span.max(1);
        if behind < tail {
            let x = ONE - ((behind << 16) / tail) as u32;
            best = best.max(tail_curve(x));
        } else {
            let ahead = (span - behind) % span.max(1);
            if ahead > 0 && ahead < u64::from(ONE) {
                best = best.max(ONE - ahead as u32);
            }
        }
    }
    best.max(base)
}

/// Renders one frame for `mode` at `elapsed_ms` into `out[..count]`, matching the original
/// `lemnos-light::builtin` PhotonVision looks byte-for-byte.
fn render_frame(mode: Mode, elapsed_ms: u64, count: usize, out: &mut [Rgbw]) {
    let count = count.min(out.len());
    match mode {
        Mode::Status(Status::Off) => {
            for p in &mut out[..count] {
                *p = Rgbw::OFF;
            }
        }
        // pv.vision: solid white scaled by PV vision LED brightness (capped at FULL_FILL = 178/255).
        Mode::Vision(level) => {
            let c = scale(COLOR_VISION, brightness_level(level.min(FULL_FILL)));
            for p in &mut out[..count] {
                *p = c;
            }
        }
        // pv.targets: cyan #28c8ff smooth ease-in-out breathe (4000 ms, depth 0.20, brightness 178/255).
        Mode::Status(Status::Targets) => {
            let env = breathe_level(elapsed_ms, 4_000, 200);
            let level = (u64::from(env) * u64::from(FULL_FILL) / 255) as u32;
            let c = scale(COLOR_TARGETS, level);
            for p in &mut out[..count] {
                *p = c;
            }
        }
        // pv.searching: purple #965aff smooth single comet (1600 ms, 7-LED tail, 1 head, 18% base).
        Mode::Status(Status::Searching) => {
            for (i, p) in out[..count].iter_mut().enumerate() {
                let level = comet_level(i, count, elapsed_ms, 1_600, 7_000, 1, 180);
                *p = scale(COLOR_SEARCHING, level);
            }
        }
        // pv.no-nt: deep-orange #ff5a00 smooth twin comet (2400 ms, 6-LED tail, 2 opposite heads, 18% base).
        Mode::Status(Status::NoNt) => {
            for (i, p) in out[..count].iter_mut().enumerate() {
                let level = comet_level(i, count, elapsed_ms, 2_400, 6_000, 2, 180);
                *p = scale(COLOR_NO_NT, level);
            }
        }
        // pv.no-nt-targets: deep-orange #ff5a00 twin comet (2400 ms, 6-LED tail, 2 heads, Over mode)
        // over soft cyan #28c8ff glow (64/255).
        Mode::Status(Status::NoNtTargets) => {
            let glow = scale(COLOR_TARGETS, brightness_level(NO_NT_TARGETS_GLOW));
            for (i, p) in out[..count].iter_mut().enumerate() {
                let level = comet_level(i, count, elapsed_ms, 2_400, 6_000, 2, 0);
                let comet = scale(COLOR_NO_NT, level);
                *p = over(glow, comet);
            }
        }
        // pv.error: red #ff2828 smooth ease-in-out breathe (2000 ms, depth 0.85, brightness 178/255).
        Mode::Status(Status::Error) => {
            let env = breathe_level(elapsed_ms, 2_000, 850);
            let level = (u64::from(env) * u64::from(FULL_FILL) / 255) as u32;
            let c = scale(COLOR_ERROR, level);
            for p in &mut out[..count] {
                *p = c;
            }
        }
    }
}

/// Sends `pixels` to a `pixels/1` device in chunks of at most [`MAX_LOCAL_LEDS`] LEDs followed by
/// one `show` call.
fn write_frame(strip: &mut dyn Pixels, pixels: &[Rgbw]) -> bool {
    let mut offset = 0usize;
    let mut buf = [0u8; MAX_LOCAL_LEDS * 4];
    while offset < pixels.len() {
        let chunk_leds = (pixels.len() - offset).min(MAX_LOCAL_LEDS);
        for (k, p) in pixels[offset..offset + chunk_leds].iter().enumerate() {
            let base = k * 4;
            buf[base] = p.r;
            buf[base + 1] = p.g;
            buf[base + 2] = p.b;
            buf[base + 3] = p.w;
        }
        if strip.set(offset as u16, &buf[..chunk_leds * 4]).is_err() {
            return false;
        }
        offset += chunk_leds;
    }
    strip.show().is_ok()
}

struct LemnosRing {
    socket: PathBuf,
    ring_name: String,
    conn: Option<(Client, Box<dyn Pixels>, usize)>,
}

impl LemnosRing {
    fn new(socket: PathBuf, ring_name: String) -> Self {
        Self {
            socket,
            ring_name,
            conn: None,
        }
    }

    fn ensure_connected(&mut self) -> Option<(&mut (dyn Pixels + 'static), usize)> {
        if self.conn.is_none() {
            let client = Client::connect(&self.socket, "pv-leds-ring").ok()?;
            // Prefer the layered `lights` indicator (`pixels/1` application layer) so `indicator/1`
            // `locate` cleanly takes over the LED ring without fighting PhotonVision animations.
            let mut strip = client
                .open::<dyn Pixels>(&self.ring_name)
                .or_else(|_| client.open::<dyn Pixels>("ring"))
                .ok()?;
            let count = strip
                .pixel_count()
                .ok()
                .map(usize::from)
                .filter(|&n| (1..=MAX_PIXELS).contains(&n))
                .unwrap_or(DEFAULT_PIXEL_COUNT);
            self.conn = Some((client, Box::new(strip), count));
        }
        self.conn
            .as_mut()
            .map(|(_, strip, count)| (&mut **strip, *count))
    }

    fn pixel_count(&mut self) -> usize {
        self.conn
            .as_ref()
            .map(|(_, _, count)| *count)
            .unwrap_or(DEFAULT_PIXEL_COUNT)
    }

    fn send(&mut self, pixels: &[Rgbw]) -> bool {
        let Some((strip, count)) = self.ensure_connected() else {
            return false;
        };
        let n = pixels.len().min(count);
        if !write_frame(strip, &pixels[..n]) {
            self.conn = None;
            return false;
        }
        true
    }
}

/// Parses `led-brightness` text as an explicit master brightness fraction in `[0.0, 1.0]`.
/// Returns `None` when empty or unparseable so callers can fall back to `1.0` (full brightness).
fn parse_brightness(raw: &str) -> Option<f32> {
    let s = raw.trim();
    match s {
        "" => None,
        "false" => Some(0.0),
        "true" => Some(1.0),
        _ => {
            let v: f32 = s.parse().ok()?;
            if v.is_finite() {
                Some(v.clamp(0.0, 1.0))
            } else {
                None
            }
        }
    }
}

fn brightness_to_q16(frac: f32) -> u32 {
    (frac.clamp(0.0, 1.0) * (ONE as f32)).round() as u32
}

/// Smoothly slews Q16 brightness toward `target` (completing a full 0..100% sweep in ~150 ms at 40 FPS).
const BRIGHTNESS_SLEW_STEP: u32 = ONE.div_ceil(6);

fn slew_brightness(current: u32, target: u32) -> u32 {
    if current < target {
        current.saturating_add(BRIGHTNESS_SLEW_STEP).min(target)
    } else if current > target {
        current.saturating_sub(BRIGHTNESS_SLEW_STEP).max(target)
    } else {
        target
    }
}

/// Scales every pixel in `src` by Q16 `level` into `dst`.
fn scale_frame(src: &[Rgbw], dst: &mut [Rgbw], level: u32) {
    if level == 0 {
        for p in dst.iter_mut() {
            *p = Rgbw::OFF;
        }
    } else if level >= ONE {
        dst.copy_from_slice(src);
    } else {
        for (d, &s) in dst.iter_mut().zip(src.iter()) {
            *d = scale(s, level);
        }
    }
}

fn read_pin(state_dir: &Path, pin: u32) -> String {
    fs::read_to_string(state_dir.join(format!("led-{pin}"))).unwrap_or_default()
}

fn read_brightness(state_dir: &Path) -> Option<f32> {
    let raw = fs::read_to_string(state_dir.join("led-brightness")).ok()?;
    parse_brightness(&raw)
}

fn main() {
    let socket = PathBuf::from(
        env::var("PV_LEDS_SOCKET").unwrap_or_else(|_| "/run/lemnos/lemnosd.sock".into()),
    );
    let ring_name = env::var("PV_LEDS_RING").unwrap_or_else(|_| "lights".into());
    let state_dir =
        PathBuf::from(env::var("PV_LEDS_STATE").unwrap_or_else(|_| "/run/photonvision-os".into()));

    let _ = fs::create_dir_all(&state_dir);

    let mut ring = LemnosRing::new(socket, ring_name);
    let mut hist = History::default();
    let mut candidate: Option<Status> = None;
    let mut held: usize = 0;
    let mut settled_status = Status::Off;
    let mut mode = Mode::Status(Status::Off);
    let mut mode_since = Instant::now();
    let mut last_sample = Instant::now() - SAMPLE_INTERVAL;

    let mut from_frame = [Rgbw::OFF; MAX_PIXELS];
    let mut unscaled_frame = [Rgbw::OFF; MAX_PIXELS];
    let mut target_frame = [Rgbw::OFF; MAX_PIXELS];
    let mut out_frame = [Rgbw::OFF; MAX_PIXELS];
    let mut sent_frame = [Rgbw::OFF; MAX_PIXELS];
    let mut transition_since: Option<Instant> = None;
    let mut current_brightness = brightness_to_q16(read_brightness(&state_dir).unwrap_or(1.0));
    let mut has_sent = false;
    let mut retry_after = Instant::now();
    let mut backoff = Duration::from_millis(500);

    loop {
        let tick_start = Instant::now();

        let explicit_brightness = read_brightness(&state_dir);
        let target_brightness = brightness_to_q16(explicit_brightness.unwrap_or(1.0));
        current_brightness = slew_brightness(current_brightness, target_brightness);

        if tick_start.duration_since(last_sample) >= SAMPLE_INTERVAL {
            last_sample = tick_start;
            let vision_raw = read_pin(&state_dir, 13);
            let r = parse_lit(&read_pin(&state_dir, 101));
            let g = parse_lit(&read_pin(&state_dir, 102));
            let b = parse_lit(&read_pin(&state_dir, 103));
            hist.push(r, g, b);

            let next_mode = if let Some(frac) = parse_fraction(&vision_raw) {
                candidate = None;
                held = 0;
                // When PhotonVision writes `led-brightness`, master brightness already scales the
                // output linearly; avoid double-scaling `pv.vision` against `led-13`'s PWM fraction.
                let level = if explicit_brightness.is_some() {
                    FULL_FILL
                } else {
                    fraction_to_vision_level(frac)
                };
                Mode::Vision(level)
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
                from_frame = unscaled_frame;
                mode = next_mode;
                mode_since = tick_start;
                transition_since = Some(tick_start);
            }
        }

        let count = ring.pixel_count();
        let elapsed_ms = tick_start.duration_since(mode_since).as_millis() as u64;
        render_frame(mode, elapsed_ms, count, &mut target_frame[..count]);

        if let Some(t_start) = transition_since {
            let t_ms = tick_start.duration_since(t_start).as_millis() as u64;
            if t_ms < u64::from(TRANSITION_MS) {
                let raw_t = ((t_ms << 16) / u64::from(TRANSITION_MS)) as u32;
                let eased = ease_in_out(raw_t);
                for i in 0..count {
                    unscaled_frame[i] = blend(from_frame[i], target_frame[i], eased);
                }
            } else {
                transition_since = None;
                unscaled_frame[..count].copy_from_slice(&target_frame[..count]);
            }
        } else {
            unscaled_frame[..count].copy_from_slice(&target_frame[..count]);
        }

        scale_frame(
            &unscaled_frame[..count],
            &mut out_frame[..count],
            current_brightness,
        );

        let changed = !has_sent || out_frame[..count] != sent_frame[..count];
        if changed && tick_start >= retry_after {
            if ring.send(&out_frame[..count]) {
                sent_frame[..count].copy_from_slice(&out_frame[..count]);
                has_sent = true;
                backoff = Duration::from_millis(500);
            } else {
                has_sent = false;
                retry_after = Instant::now() + backoff;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }

        let elapsed = tick_start.elapsed();
        if let Some(rem) = FRAME_TICK.checked_sub(elapsed) {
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
        assert_eq!(fraction_to_vision_level(0.5), 89);
        assert_eq!(fraction_to_vision_level(1.0), FULL_FILL);
        assert_eq!(fraction_to_vision_level(0.001), 1);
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
    fn write_frame_splits_16_leds_into_14_and_2_then_shows() {
        struct MockPixels {
            sets: Vec<(u16, Vec<u8>)>,
            shows: usize,
        }
        impl Pixels for MockPixels {
            fn pixel_count(&mut self) -> lemnos_core::Result<u16> {
                Ok(16)
            }
            fn set(&mut self, offset: u16, pixels: &[u8]) -> lemnos_core::Result<()> {
                self.sets.push((offset, pixels.to_vec()));
                Ok(())
            }
            fn show(&mut self) -> lemnos_core::Result<()> {
                self.shows += 1;
                Ok(())
            }
        }
        let mut mock = MockPixels {
            sets: Vec::new(),
            shows: 0,
        };
        let frame = [Rgbw::new(0x10, 0x20, 0x30, 0x00); 16];
        assert!(write_frame(&mut mock, &frame));
        assert_eq!(mock.sets.len(), 2);
        assert_eq!(mock.sets[0].0, 0);
        assert_eq!(mock.sets[0].1.len(), 14 * 4);
        assert_eq!(&mock.sets[0].1[..4], &[0x10, 0x20, 0x30, 0x00]);
        assert_eq!(mock.sets[1].0, 14);
        assert_eq!(mock.sets[1].1.len(), 2 * 4);
        assert_eq!(mock.shows, 1);
    }

    #[test]
    fn pv_targets_breathes_cyan_4000ms_depth_20pct_at_178() {
        let mut peak = [Rgbw::OFF; 16];
        let mut mid = [Rgbw::OFF; 16];
        let mut trough = [Rgbw::OFF; 16];
        let mut wrap = [Rgbw::OFF; 16];
        render_frame(Mode::Status(Status::Targets), 0, 16, &mut peak);
        render_frame(Mode::Status(Status::Targets), 1_000, 16, &mut mid);
        render_frame(Mode::Status(Status::Targets), 2_000, 16, &mut trough);
        render_frame(Mode::Status(Status::Targets), 4_000, 16, &mut wrap);

        // Uniform across the whole ring, periodic at 4000 ms.
        assert!(peak.iter().all(|&p| p == peak[0]));
        assert_eq!(peak[0], wrap[0]);
        // At t=0: cyan #28c8ff scaled by 178/255 -> (28, 140, 178).
        assert_eq!(peak[0], Rgbw::new(28, 140, 178, 0));
        // At t=2000ms (depth 20% -> 80% of 178/255): b ~= 142.
        assert_eq!(trough[0].b, 142);
        assert!(peak[0].b > mid[0].b && mid[0].b > trough[0].b);
    }

    #[test]
    fn pv_searching_purple_single_comet_1600ms_tail_7_base_18pct() {
        let mut t0 = [Rgbw::OFF; 16];
        let mut t_quarter = [Rgbw::OFF; 16];
        let mut t_wrap = [Rgbw::OFF; 16];
        render_frame(Mode::Status(Status::Searching), 0, 16, &mut t0);
        render_frame(Mode::Status(Status::Searching), 400, 16, &mut t_quarter);
        render_frame(Mode::Status(Status::Searching), 1_600, 16, &mut t_wrap);

        assert_eq!(t0, t_wrap);
        // Single head at LED 0 at t=0, full purple #965aff.
        assert_eq!(t0[0], COLOR_SEARCHING);
        // Opposite side LED 8 is outside 7-LED tail -> floored at 18% base.
        let floor = scale(COLOR_SEARCHING, q16(180));
        assert_eq!(t0[8], floor);
        // Tail behind LED 0 (LEDs 15, 14, 13...) monotonically decays from head toward base.
        assert!(t0[0].b > t0[15].b && t0[15].b > t0[14].b && t0[14].b > t0[13].b);
        // Quarter-period (400 ms of 1600 ms): head moved 4 LEDs to LED 4.
        assert_eq!(t_quarter[4], COLOR_SEARCHING);
        assert_ne!(t_quarter[0], COLOR_SEARCHING);
    }

    #[test]
    fn pv_no_nt_orange_twin_comet_2400ms_tail_6_base_18pct() {
        let mut t0 = [Rgbw::OFF; 16];
        let mut t_half = [Rgbw::OFF; 16];
        render_frame(Mode::Status(Status::NoNt), 0, 16, &mut t0);
        render_frame(Mode::Status(Status::NoNt), 1_200, 16, &mut t_half);

        // Two opposite heads at LED 0 and LED 8, pure deep-orange #ff5a00.
        assert_eq!(t0[0], COLOR_NO_NT);
        assert_eq!(t0[8], COLOR_NO_NT);
        // Symmetric half-ring: LED i == LED (i+8)%16.
        for i in 0..8 {
            assert_eq!(t0[i], t0[i + 8]);
        }
        // Outside 6-LED tail (LED 1 and LED 9, 7 LEDs behind the other head) sits at 18% base.
        let floor = scale(COLOR_NO_NT, q16(180));
        assert_eq!(t0[1], floor);
        assert_eq!(t0[9], floor);
        // Half-period swaps the two identical opposite heads -> exact same frame.
        assert_eq!(t0, t_half);
    }

    #[test]
    fn pv_no_nt_targets_orange_twin_comet_over_cyan_glow() {
        let mut t0 = [Rgbw::OFF; 16];
        render_frame(Mode::Status(Status::NoNtTargets), 0, 16, &mut t0);

        let cyan_glow = scale(COLOR_TARGETS, brightness_level(NO_NT_TARGETS_GLOW));
        // At full orange heads (LED 0 and 8), alpha-over (`keep = 255 - 255 = 0`) leaves pure
        // orange with zero cyan bleed.
        assert_eq!(t0[0], COLOR_NO_NT);
        assert_eq!(t0[8], COLOR_NO_NT);
        // Where comet is zero (LED 1 and 9, 7 LEDs behind head with 6-LED tail and 0 base),
        // pure soft cyan glow (64/255) shows through.
        assert_eq!(t0[1], cyan_glow);
        assert_eq!(t0[9], cyan_glow);
        // Tail LEDs (e.g. LED 14) smoothly blend orange over cyan without clipping/hue-mixing.
        assert!(t0[14].r > cyan_glow.r && t0[14].b < cyan_glow.b && t0[14].b > 0);
    }

    #[test]
    fn pv_error_breathes_red_2000ms_depth_85pct_at_178() {
        let mut peak = [Rgbw::OFF; 16];
        let mut trough = [Rgbw::OFF; 16];
        let mut wrap = [Rgbw::OFF; 16];
        render_frame(Mode::Status(Status::Error), 0, 16, &mut peak);
        render_frame(Mode::Status(Status::Error), 1_000, 16, &mut trough);
        render_frame(Mode::Status(Status::Error), 2_000, 16, &mut wrap);

        assert!(peak.iter().all(|&p| p == peak[0]));
        assert_eq!(peak[0], wrap[0]);
        // At t=0: red #ff2828 scaled by 178/255 -> (178, 28, 28).
        assert_eq!(peak[0], Rgbw::new(178, 28, 28, 0));
        // At t=1000ms (depth 85% -> 15% of 178/255): r ~= 27.
        assert_eq!(trough[0].r, 27);
        assert!(peak[0].r > trough[0].r * 5);
    }

    #[test]
    fn pv_vision_and_off_render_solid_scaled_white_and_black() {
        let mut full = [Rgbw::OFF; 16];
        let mut half = [Rgbw::OFF; 16];
        let mut off = [Rgbw::OFF; 16];
        render_frame(Mode::Vision(FULL_FILL), 0, 16, &mut full);
        render_frame(Mode::Vision(89), 0, 16, &mut half);
        render_frame(Mode::Status(Status::Off), 0, 16, &mut off);

        assert!(full.iter().all(|&p| p == Rgbw::new(178, 178, 178, 0)));
        assert!(half.iter().all(|&p| p == Rgbw::new(89, 89, 89, 0)));
        assert!(off.iter().all(|&p| p == Rgbw::OFF));
    }

    #[test]
    fn master_brightness_parses_slews_and_scales_all_outputs() {
        assert_eq!(parse_brightness(""), None);
        assert_eq!(parse_brightness("not-a-number"), None);
        assert_eq!(parse_brightness("0\n"), Some(0.0));
        assert_eq!(parse_brightness("0.0000\n"), Some(0.0));
        assert_eq!(parse_brightness("false"), Some(0.0));
        assert_eq!(parse_brightness("true"), Some(1.0));
        assert_eq!(parse_brightness("0.5000\n"), Some(0.5));
        assert_eq!(parse_brightness("-0.2"), Some(0.0));
        assert_eq!(parse_brightness("1.7"), Some(1.0));

        // Slewing completes a full 0..100% sweep smoothly in 6 ticks (~150 ms at 40 FPS).
        let mut level = 0u32;
        for _ in 0..6 {
            level = slew_brightness(level, ONE);
        }
        assert_eq!(level, ONE);
        for _ in 0..6 {
            level = slew_brightness(level, 0);
        }
        assert_eq!(level, 0);

        let mut src = [Rgbw::OFF; 16];
        let mut dst = [Rgbw::OFF; 16];
        render_frame(Mode::Status(Status::Targets), 0, 16, &mut src);

        scale_frame(&src, &mut dst, 0);
        assert!(
            dst.iter().all(|&p| p == Rgbw::OFF),
            "0% turns ring completely off"
        );

        scale_frame(&src, &mut dst, brightness_to_q16(0.5));
        assert!(
            dst.iter().all(|&p| p == Rgbw::new(14, 70, 89, 0)),
            "50% halves cyan breathing"
        );

        scale_frame(&src, &mut dst, ONE);
        assert_eq!(dst, src, "100% leaves frame untouched");
    }
}
