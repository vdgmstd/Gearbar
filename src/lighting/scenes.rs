//! Effects drawn by GearBar itself, picture by picture, for lights that take single colours: a
//! wave and scenes no maker's program has.
//!
//! All lights are parts of one picture. Every lamp has a place on an imagined desk - the keyboard
//! from 0 to 1, the mouse to its right, then the case - so that a comet leaves the keyboard, passes
//! the mouse and ends in the case, and a storm flashes everywhere at once.
//!
//! A colour depends only on the lamp, the time and a few facts (hour, battery), nothing is kept
//! between two pictures: each light can be drawn on a thread of its own, at its own pace.
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use windows::Win32::System::SystemInformation::GetLocalTime;

use super::{Effect, Kind, Look, keys};
use crate::device::DeviceKind;

/// A lamp's place on the desk: `x` from left to right (`DESK`), `y` from the back (0) to the
/// front (0.5, a keyboard's depth).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub x: f64,
    pub y: f64,
    /// The key it lights (`keys`); 0: none.
    pub key: u8,
}

impl Lamp {
    pub fn at(x: f64, y: f64) -> Lamp {
        Lamp { x, y, key: 0 }
    }
}

/// The desk's width, in keyboards.
const DESK: f64 = 1.7;
/// Half way between back and front.
pub const MIDDLE: f64 = 0.25;

/// Where lights of this kind lie: left edge and width.
pub fn place(kind: Kind) -> (f64, f64) {
    match kind {
        Kind::Device(DeviceKind::Keyboard) => (0.0, 1.0),
        Kind::Device(DeviceKind::Mouse) => (1.15, 0.15),
        Kind::Device(_) => (1.35, 0.1),
        Kind::All | Kind::Case => (1.5, 0.2),
    }
}

/// What the scenes show besides themselves.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moment {
    /// Seconds, the same for all lights.
    pub time: f64,
    /// 0-24.
    pub hour: f64,
    /// Of the device that needs charging first: percent, and whether it is charging.
    pub battery: Option<(u8, bool)>,
}

/// `set_battery`: bit 15 known, bit 8 charging, then the percent.
static BATTERY: AtomicU32 = AtomicU32::new(0);
const KNOWN: u32 = 1 << 15;
const CHARGING: u32 = 1 << 8;

/// The battery for `Effect::Battery`: percent, and whether it is charging.
pub fn set_battery(battery: Option<(u8, bool)>) {
    let value = battery.map_or(0, |(percent, charging)| KNOWN | u32::from(percent.min(100)) | if charging { CHARGING } else { 0 });
    BATTERY.store(value, Ordering::Relaxed);
}

/// Seconds since the first call.
pub(super) fn seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// How fast a look's scene runs, 1 being the usual. The heart beats twice a turn: it is not driven
/// as far as the others, or it would flash (`scenes_do_not_flash`).
fn rate(look: &Look) -> f64 {
    let percent = match look.effect {
        Effect::Heartbeat => look.speed.min(150),
        effect if effect.is_drawn() => look.speed,
        _ => 100,
    };
    f64::from(percent) / 100.0
}

/// The clocks of the scenes, by light. A scene goes on from where it is when its speed changes, and
/// lights of one speed share a clock, or a comet would not fly from one to the next.
#[derive(Debug, Default)]
pub struct Clocks(BTreeMap<String, (f64, f64)>);

impl Clocks {
    /// How far the clock of `key`, which shows `look` from now on, is ahead of the real time run at
    /// its speed.
    pub fn ahead(&mut self, key: &str, look: &Look) -> f64 {
        self.at(key, rate(look), seconds())
    }

    fn at(&mut self, key: &str, rate: f64, now: f64) -> f64 {
        let own = self.0.get(key).copied();
        if let Some((_, ahead)) = own.filter(|(r, _)| *r == rate) {
            return ahead;
        }
        let shared = self.0.values().find(|(r, _)| *r == rate).map(|(_, ahead)| *ahead);
        let ahead = shared.or(own.map(|(r, ahead)| ahead + now * (r - rate))).unwrap_or(0.0);
        self.0.insert(key.into(), (rate, ahead));
        ahead
    }

    /// Forgets the lights not in `keys`, whose speeds nobody shares any more.
    pub fn keep(&mut self, keys: impl Fn(&str) -> bool) {
        self.0.retain(|key, _| keys(key));
    }
}

impl Moment {
    /// Now, for a look whose clock is `ahead` (`Clocks`).
    pub fn now(look: &Look, ahead: f64) -> Moment {
        let clock = unsafe { GetLocalTime() };
        let battery = BATTERY.load(Ordering::Relaxed);
        Moment {
            time: seconds() * rate(look) + ahead,
            hour: f64::from(clock.wHour) + f64::from(clock.wMinute) / 60.0 + f64::from(clock.wSecond) / 3600.0,
            battery: (battery & KNOWN != 0).then_some(((battery & 0x7F) as u8, battery & CHARGING != 0)),
        }
    }
}

/// Red, green, blue, 0-1.
type Rgb = [f64; 3];

fn mix(a: Rgb, b: Rgb, part: f64) -> Rgb {
    let part = part.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
}

fn scaled(a: Rgb, by: f64) -> Rgb {
    a.map(|c| c * by)
}

fn sum(a: Rgb, b: Rgb) -> Rgb {
    std::array::from_fn(|i| a[i] + b[i])
}

fn smooth(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A bell around 0, `width` wide.
fn bell(x: f64, width: f64) -> f64 {
    (-(x / width).powi(2)).exp()
}

/// A fixed "random" number (0-1) for three whole ones.
fn chance(a: i64, b: i64, c: i64) -> f64 {
    let mut z = (a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    z = (z ^ (c as u64).wrapping_mul(0x1656_67B1_9E37_79F9)).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// Soft noise (0-1) that changes gradually along every axis.
fn noise(x: f64, y: f64, z: f64) -> f64 {
    let (fx, fy, fz) = (x.floor(), y.floor(), z.floor());
    let (tx, ty, tz) = (smooth(0.0, 1.0, x - fx), smooth(0.0, 1.0, y - fy), smooth(0.0, 1.0, z - fz));
    let (ix, iy, iz) = (fx as i64, fy as i64, fz as i64);
    let line = |y: i64, z: i64| {
        let (a, b) = (chance(ix, y, z), chance(ix + 1, y, z));
        a + (b - a) * tx
    };
    let plane = |z: i64| {
        let (a, b) = (line(iy, z), line(iy + 1, z));
        a + (b - a) * ty
    };
    let (a, b) = (plane(iz), plane(iz + 1));
    a + (b - a) * tz
}

/// The pure colour at `turn` (whole turns count as none).
fn hue(turn: f64) -> Rgb {
    let h = turn.rem_euclid(1.0) * 6.0;
    [(h - 3.0).abs() - 1.0, 2.0 - (h - 2.0).abs(), 2.0 - (h - 4.0).abs()].map(|c| c.clamp(0.0, 1.0))
}

/// A colour between the stops (place, colour), which are in order.
fn along(stops: &[(f64, Rgb)], at: f64) -> Rgb {
    let after = stops.iter().position(|(place, _)| *place > at).unwrap_or(stops.len());
    match (after.checked_sub(1).map(|i| stops[i]), stops.get(after)) {
        (Some((from, a)), Some(&(to, b))) => mix(a, b, (at - from) / (to - from)),
        (Some((_, a)), None) => a,
        (None, Some(&(_, b))) => b,
        (None, None) => [0.0; 3],
    }
}

fn wave(lamp: Lamp, time: f64) -> Rgb {
    hue(lamp.x / DESK + lamp.y * 0.15 - time * 0.16)
}

/// A light with so few lamps is never left dark for long.
const FEW: usize = 3;

/// Curtains of green, turquoise and violet over a night sky.
fn aurora(lamp: Lamp, count: usize, time: f64) -> Rgb {
    let sway = 0.35 * (lamp.y * 5.0 + time * 0.31).sin();
    let curtain = noise(lamp.x * 3.1 + sway, lamp.y * 1.3 + 7.0, time * 0.22);
    let colour = noise(lamp.x * 1.4 + 31.0, lamp.y * 0.8, time * 0.09);
    // Between two curtains a light of one lamp would look switched off.
    let night = if count <= FEW { 0.3 } else { 0.06 };
    let tint = along(&[(0.25, [0.0, 1.0, 0.35]), (0.5, [0.0, 0.75, 0.75]), (0.75, [0.55, 0.05, 1.0])], colour);
    sum([0.0, 0.015, 0.05], scaled(tint, night + (1.0 - night) * smooth(0.34, 0.72, curtain)))
}

/// Embers at the front, tongues of flame towards the back.
fn campfire(lamp: Lamp, time: f64) -> Rgb {
    let slow = noise(lamp.x * 6.0, lamp.y * 5.0 + time * 1.5, time * 0.7);
    let quick = noise(lamp.x * 15.0 + 50.0, lamp.y * 11.0 + time * 3.4, time * 1.9);
    let heat = (0.62 * slow + 0.38 * quick) * (0.65 + 0.9 * lamp.y);
    along(&[(0.12, [0.05, 0.002, 0.0]), (0.32, [0.55, 0.04, 0.0]), (0.52, [1.0, 0.22, 0.0]), (0.8, [1.0, 0.55, 0.08])], heat)
}

/// A swell over the deep, with foam on its crests.
fn ocean(lamp: Lamp, time: f64) -> Rgb {
    let drift = 2.4 * noise(lamp.x * 1.6, lamp.y * 2.0, time * 0.17);
    let swell = 0.5 + 0.5 * (lamp.x * 6.0 - time * 0.8 + drift).sin();
    let water = along(&[(0.0, [0.0, 0.03, 0.28]), (0.6, [0.0, 0.28, 0.62]), (1.0, [0.0, 0.7, 0.65])], swell);
    let spray = noise(lamp.x * 17.0, lamp.y * 13.0, time * 0.9);
    mix(water, [0.8, 1.0, 1.0], 0.75 * smooth(0.9, 1.0, swell) * smooth(0.45, 0.75, spray))
}

/// Seconds that hold one stroke of lightning, and the part of them it can start in: strokes are at
/// least 2 seconds apart, and each lights up twice. Far from the three flashes a second that can
/// harm people with photosensitive epilepsy.
const STORM: (f64, f64) = (7.0, 5.0);

/// How bright lightning is at `time` and `x` (0-1).
fn lightning(x: f64, time: f64) -> f64 {
    let slot = (time / STORM.0).floor();
    let since = time - slot * STORM.0 - chance(slot as i64, 1, 0) * STORM.1;
    if since < 0.0 {
        return 0.0;
    }
    let flash = |since: f64| if since < 0.0 { 0.0 } else { (since / 0.04).min(1.0) * (-since * 5.0).exp() };
    let near = 0.35 + 0.65 * bell(x - chance(slot as i64, 2, 0) * DESK, 0.5);
    (flash(since) + 0.6 * flash(since - 0.4)).min(1.0) * near
}

/// Slow dark clouds, and now and then lightning behind them.
fn storm(lamp: Lamp, time: f64) -> Rgb {
    let cloud = noise(lamp.x * 2.6 - time * 0.12, lamp.y * 3.0, time * 0.13);
    let clouds = mix([0.01, 0.01, 0.06], [0.10, 0.09, 0.34], smooth(0.25, 0.8, cloud));
    mix(clouds, [0.72, 0.8, 1.0], lightning(lamp.x, time))
}

/// Single lamps glow up and fade, each in its own time. A light with few lamps has more at once.
fn fireflies(lamp: Lamp, index: usize, count: usize, time: f64) -> Rgb {
    let share = if count <= FEW {
        1.0
    } else if count <= 40 {
        0.5
    } else {
        0.16
    };
    let index = index as i64 + (lamp.x * 1000.0) as i64 * 1000;
    let period = 3.0 + 4.0 * chance(index, 3, 0);
    let turn = time / period + chance(index, 4, 0);
    let round = turn.floor();
    let night = [0.0, 0.012, 0.01];
    if chance(index, 5, round as i64) > share {
        return night;
    }
    let glow = ((turn - round) * std::f64::consts::PI).sin().powi(3);
    let tint = mix([0.62, 1.0, 0.06], [1.0, 0.72, 0.05], chance(index, 6, round as i64));
    sum(night, scaled(tint, glow))
}

/// A bright head crosses the whole desk and draws a tail behind it.
fn comet(lamp: Lamp, colour: Rgb, time: f64) -> Rgb {
    const ROUND: f64 = 4.0;
    let round = (time / ROUND).floor();
    let head = (time / ROUND - round) * (DESK + 1.1) - 0.1;
    let behind = head - lamp.x;
    let path = 0.12 + 0.26 * chance(round as i64, 7, 0);
    // Only a keyboard is deep enough for it to pass at some height.
    let off = if lamp.x <= 1.0 { lamp.y - path } else { 0.0 };
    let night = scaled(colour, 0.015);
    let (tail, core) = if behind < 0.0 {
        (0.0, bell(behind, 0.035) * bell(off, 0.09))
    } else {
        let sparks = 0.65 + 0.35 * noise(lamp.x * 30.0, lamp.y * 20.0, time * 6.0);
        ((-behind * 3.4).exp() * bell(off, 0.10 + behind * 0.25) * sparks, bell(behind, 0.05) * bell(off, 0.09))
    };
    mix(sum(night, scaled(colour, tail)), mix(colour, [1.0; 3], 0.8), core)
}

/// Two soft beats a turn that spread from the middle of the keyboard.
fn heartbeat(lamp: Lamp, colour: Rgb, time: f64) -> Rgb {
    const TURN: f64 = 1.25;
    let away = ((lamp.x - 0.5).powi(2) + (lamp.y - MIDDLE).powi(2)).sqrt();
    let since = (time - away * 0.22).rem_euclid(TURN);
    let beat = bell(since - 0.2, 0.09) + 0.6 * bell(since - 0.48, 0.12);
    scaled(colour, 0.07 + 0.93 * beat.min(1.0))
}

/// The sky at this hour: night with stars, dawn, a blue day with clouds, sunset.
fn sky(lamp: Lamp, (index, count): (usize, usize), now: &Moment) -> Rgb {
    const NIGHT: (Rgb, Rgb) = ([0.004, 0.006, 0.06], [0.01, 0.02, 0.12]);
    // Hour, the sky above, the horizon.
    const DAY: [(f64, Rgb, Rgb); 10] = [
        (0.0, NIGHT.0, NIGHT.1),
        (5.0, NIGHT.0, NIGHT.1),
        (6.5, [0.18, 0.12, 0.5], [1.0, 0.36, 0.16]),
        (8.0, [0.08, 0.38, 1.0], [0.75, 0.75, 0.75]),
        (12.0, [0.05, 0.4, 1.0], [0.35, 0.75, 1.0]),
        (17.0, [0.06, 0.34, 0.95], [0.75, 0.7, 0.6]),
        (19.5, [0.25, 0.1, 0.5], [1.0, 0.26, 0.05]),
        (21.0, [0.05, 0.03, 0.25], [0.35, 0.06, 0.3]),
        (22.5, NIGHT.0, NIGHT.1),
        (24.0, NIGHT.0, NIGHT.1),
    ];
    let above = along(&DAY.map(|(hour, above, _)| (hour, above)), now.hour);
    let horizon = along(&DAY.map(|(hour, _, horizon)| (hour, horizon)), now.hour);
    let air = mix(above, horizon, smooth(0.05, 0.5, lamp.y));
    let day = smooth(6.5, 8.5, now.hour) * (1.0 - smooth(17.0, 19.0, now.hour));
    let cloud = smooth(0.55, 0.85, noise(lamp.x * 2.2 - now.time * 0.05, lamp.y * 3.0, now.time * 0.03));
    let air = mix(air, [0.9, 0.95, 1.0], 0.55 * day * cloud);
    let night = 1.0 - smooth(4.5, 6.0, now.hour) * (1.0 - smooth(20.5, 22.0, now.hour));
    if count <= FEW {
        // No room for stars: moonlight.
        return sum(air, scaled([0.03, 0.06, 0.22], night));
    }
    let index = index as i64;
    if chance(index, 8, 0) > 0.14 {
        return air;
    }
    let twinkle = 0.35 + 0.65 * noise(index as f64 * 3.7, 0.5, now.time * 0.8);
    mix(air, [0.85, 0.9, 1.0], 0.7 * night * twinkle)
}

/// The lowest battery as a bar over the keyboard; other lights show its colour.
fn battery(lamp: Lamp, now: &Moment) -> Rgb {
    let Some((percent, charging)) = now.battery else {
        return scaled([0.5, 0.6, 0.8], 0.12 + 0.06 * (now.time * 0.8).sin());
    };
    let level = f64::from(percent) / 100.0;
    let tint = along(&[(0.1, [1.0, 0.02, 0.0]), (0.3, [1.0, 0.38, 0.0]), (0.6, [0.2, 1.0, 0.05]), (1.0, [0.0, 1.0, 0.3])], level);
    // A keyboard's first column is lit even when nothing is left.
    let filled = if lamp.x <= 1.0 { 1.0 - smooth(level.max(0.04), level.max(0.04) + 0.04, lamp.x) } else { 1.0 };
    let glow = if charging {
        // Light runs up the bar.
        0.55 + 0.45 * bell((lamp.x - now.time * 0.5).rem_euclid(1.0) - 0.5, 0.18)
    } else if level <= 0.15 {
        0.55 + 0.45 * (now.time * 2.5).sin()
    } else {
        0.9 + 0.1 * (now.time * 0.9 - lamp.x * 4.0).sin()
    };
    sum(scaled(tint, filled * glow), scaled(tint, 0.02))
}

/// Where keys were pressed, and how brightly each still glows (0-1).
type Presses = Vec<(f64, f64, f64)>;

/// A press glows this many seconds after the key came up.
const GLOW: f64 = 0.45;

/// The keys of `lamps` pressed a moment ago; for a picture without keys somebody types.
fn presses(lamps: &[Lamp], rate: f64) -> Presses {
    let glow = |ago: f64| (-ago * rate / GLOW).exp();
    if lamps.iter().any(|lamp| lamp.key != 0) {
        let pressed = |lamp: &Lamp| keys::since(lamp.key).map(|ago| (lamp.x, lamp.y, glow(ago)));
        return lamps.iter().filter_map(pressed).filter(|(.., glow)| *glow > 0.01).collect();
    }
    const EVERY: f64 = 0.35;
    let (time, last) = (seconds(), (seconds() / EVERY).floor() as i64);
    let typed = |i: i64| {
        let lamp = lamps[(chance(i, 10, 0) * lamps.len() as f64) as usize % lamps.len()];
        (lamp.x, lamp.y, glow(time - i as f64 * EVERY))
    };
    if lamps.is_empty() { Vec::new() } else { (last - 5..=last).map(typed).collect() }
}

/// Keys rest in a dim light, and flare up where they are pressed; those beside catch some of it.
fn typing(lamp: Lamp, colour: Rgb, presses: &Presses) -> Rgb {
    let near = |&(x, y, glow): &(f64, f64, f64)| {
        let away = ((lamp.x - x).powi(2) + (lamp.y - y).powi(2)).sqrt();
        if away < 0.001 { glow } else { 0.4 * glow * bell(away, 0.06) }
    };
    let light = presses.iter().map(near).fold(0.0, f64::max);
    mix(scaled(colour, 0.2 + 0.8 * light), [1.0; 3], 0.35 * light.powi(3))
}

/// Hue (turns), saturation and value.
fn hsv(rgb: Rgb) -> Rgb {
    let (most, least) = (rgb[0].max(rgb[1]).max(rgb[2]), rgb[0].min(rgb[1]).min(rgb[2]));
    let span = most - least;
    if span <= 0.0 {
        return [0.0, 0.0, most];
    }
    let turn = if most == rgb[0] {
        (rgb[1] - rgb[2]) / span
    } else if most == rgb[1] {
        2.0 + (rgb[2] - rgb[0]) / span
    } else {
        4.0 + (rgb[0] - rgb[1]) / span
    };
    [(turn / 6.0).rem_euclid(1.0), span / most, most]
}

/// A scene's colour `rgb` in the colour the user picked: what differs from the scene's `own` colour
/// differs a little from the picked one too, and white stays white.
fn tinted(rgb: Rgb, own: Rgb, colour: Rgb) -> Rgb {
    let ([turn, strength, value], [own, ..], [picked, picked_strength, picked_value]) = (hsv(rgb), hsv(own), hsv(colour));
    let away = ((turn - own) * std::f64::consts::TAU).sin();
    let pure = mix([1.0; 3], hue(picked + 0.08 * away), strength * picked_strength);
    scaled(pure, value * picked_value.max(0.2))
}

/// The wave in one colour: it swells instead of going round the wheel.
fn swell(lamp: Lamp, colour: Rgb, time: f64) -> Rgb {
    let turn = (lamp.x / DESK + lamp.y * 0.15 - time * 0.16) * 2.0 * std::f64::consts::TAU;
    let shade = tinted(hue(turn.sin() * 0.25), hue(0.0), colour);
    scaled(shade, 0.12 + 0.88 * (0.5 + 0.5 * turn.cos()).powi(2))
}

/// What the lamps of a light show at `now`, without the look's brightness.
pub(super) fn picture(look: &Look, lamps: &[Lamp], now: &Moment) -> Vec<[u8; 3]> {
    let presses = if look.effect == Effect::Keys { presses(lamps, rate(look)) } else { Vec::new() };
    let picked = look.rgb().map(|c| f64::from(c) / 255.0);
    let own = Look { color: look.effect.still(0x00FF_FFFF), ..*look }.rgb().map(|c| f64::from(c) / 255.0);
    let shown = |(i, &lamp): (usize, &Lamp)| {
        let rgb = match look.effect {
            Effect::Keys => typing(lamp, picked, &presses),
            Effect::Wave if look.is_tinted() => swell(lamp, picked, now.time),
            effect => {
                let rgb = paint(effect, lamp, (i, lamps.len()), look.rgb(), now);
                if !look.is_tinted() {
                    return rgb;
                }
                tinted(rgb.map(|c| f64::from(c) / 255.0), own, picked)
            }
        };
        bytes(rgb)
    };
    lamps.iter().enumerate().map(shown).collect()
}

fn bytes(rgb: Rgb) -> [u8; 3] {
    rgb.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The colour of lamp `index` of `count` at `now`; `colour` is the one the user picked.
fn paint(effect: Effect, lamp: Lamp, (index, count): (usize, usize), colour: [u8; 3], now: &Moment) -> [u8; 3] {
    let colour = colour.map(|c| f64::from(c) / 255.0);
    let rgb = match effect {
        Effect::Wave => wave(lamp, now.time),
        Effect::Aurora => aurora(lamp, count, now.time),
        Effect::Campfire => campfire(lamp, now.time),
        Effect::Ocean => ocean(lamp, now.time),
        Effect::Storm => storm(lamp, now.time),
        Effect::Fireflies => fireflies(lamp, index, count, now.time),
        Effect::Comet => comet(lamp, colour, now.time),
        Effect::Heartbeat => heartbeat(lamp, colour, now.time),
        Effect::Sky => sky(lamp, (index, count), now),
        Effect::Battery => battery(lamp, now),
        Effect::Solid | Effect::Breathing | Effect::Rainbow | Effect::Device | Effect::Keys => colour,
    };
    bytes(rgb)
}

/// What `lamps` of a light show now, for a picture of it on the screen (0x00BBGGRR). Effects the
/// device draws itself are imitated.
pub fn preview(look: &Look, ahead: f64, lamps: &[Lamp]) -> Vec<u32> {
    let now = Moment::now(look, ahead);
    // A lamp at a tenth of its power still looks bright, a colour on the screen does not.
    let level = if look.on { 0.3 + 0.7 * f64::from(look.brightness) / 100.0 } else { 0.0 };
    let part = match look.effect {
        Effect::Breathing => level * (0.52 - 0.48 * (now.time * 1.6).cos()),
        _ => level,
    };
    let colours = match look.effect {
        Effect::Rainbow => vec![bytes(hue(now.time / 8.0)); lamps.len()],
        // Nobody knows what its own lighting looks like.
        Effect::Device => vec![[0x58; 3]; lamps.len()],
        _ => picture(look, lamps, &now),
    };
    let shown = |rgb: [u8; 3]| {
        let [r, g, b] = rgb.map(|c| (f64::from(c) * part).round() as u32);
        r | g << 8 | b << 16
    };
    colours.into_iter().map(shown).collect()
}

impl Effect {
    /// A scene with colours of its own, which can be shown in another one.
    pub fn takes_tint(self) -> bool {
        self.is_drawn() && !self.has_color()
    }

    /// Drawn by GearBar, so only while it runs.
    pub fn is_drawn(self) -> bool {
        self == Effect::Wave || self.is_scene()
    }

    pub fn is_scene(self) -> bool {
        self.colour().is_some()
    }

    /// The colour a scene is known by, 0x00BBGGRR.
    fn colour(self) -> Option<u32> {
        Some(match self {
            Effect::Keys => 0x00FF_8000,
            Effect::Aurora => 0x00BF_BF00,
            Effect::Campfire => 0x0000_48FF,
            Effect::Ocean => 0x00B0_6000,
            Effect::Storm => 0x00FF_D8C8,
            Effect::Fireflies => 0x0010_FFA0,
            Effect::Comet => 0x00FF_9020,
            Effect::Heartbeat => 0x0040_20FF,
            Effect::Sky => 0x0028_60FF,
            Effect::Battery => 0x0000_A0FF,
            _ => return None,
        })
    }

    /// The one colour that stands for a drawn effect while GearBar does not run.
    pub(super) fn still(self, colour: u32) -> u32 {
        match self {
            Effect::Wave => 0x00FF_8000,
            _ if self.has_color() => colour,
            _ => self.colour().unwrap_or(colour),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWN: [Effect; 10] = [
        Effect::Wave,
        Effect::Aurora,
        Effect::Campfire,
        Effect::Ocean,
        Effect::Storm,
        Effect::Fireflies,
        Effect::Comet,
        Effect::Heartbeat,
        Effect::Sky,
        Effect::Battery,
    ];
    /// A keyboard of 6 by 22, a mouse of 13 and one lamp in the case.
    fn desk() -> Vec<Vec<Lamp>> {
        let keyboard = (0..132).map(|i| Lamp::at((f64::from(i % 22) + 0.5) / 22.0, f64::from(i / 22) * 0.1)).collect();
        let mouse = (0..13).map(|i| Lamp::at(1.15 + 0.15 * f64::from(i) / 12.0, MIDDLE)).collect();
        vec![keyboard, mouse, vec![Lamp::at(1.6, MIDDLE)]]
    }

    fn at(time: f64) -> Moment {
        Moment { time, hour: (time / 10.0) % 24.0, battery: Some((60, false)) }
    }

    fn picture(effect: Effect, lamps: &[Lamp], now: &Moment) -> Vec<[u8; 3]> {
        lamps.iter().enumerate().map(|(i, lamp)| paint(effect, *lamp, (i, lamps.len()), [255, 40, 60], now)).collect()
    }

    fn light(rgb: [u8; 3]) -> f64 {
        rgb.iter().map(|&c| f64::from(c)).sum::<f64>() / 765.0
    }

    /// Every scene moves, uses its range, and leaves no light dark for long.
    #[test]
    fn scenes_live() {
        for effect in DRAWN {
            for lamps in desk() {
                let pictures: Vec<Vec<[u8; 3]>> = (0..1200).map(|i| picture(effect, &lamps, &at(f64::from(i) * 0.05))).collect();
                let brightest = pictures.iter().flatten().map(|&c| light(c)).fold(0.0, f64::max);
                assert!(brightest > 0.25, "{effect:?} with {} lamps: {brightest}", lamps.len());
                assert!(pictures.windows(20).any(|w| w[0] != w[19]), "{effect:?} stands still");
                // The night between two comets and strokes of lightning is part of them.
                let dark = |picture: &Vec<[u8; 3]>| picture.iter().all(|&c| light(c) < 0.05);
                let longest = pictures.split(|picture| !dark(picture)).map(<[_]>::len).max().unwrap_or(0);
                assert!(longest < 160 || effect == Effect::Storm, "{effect:?} with {} lamps: {longest}", lamps.len());
            }
        }
    }

    /// No scene flashes, however fast: nowhere more than three times in a second (WCAG 2.3.1).
    #[test]
    fn scenes_do_not_flash() {
        for effect in DRAWN {
            let fast = rate(&Look { effect, speed: Look::FASTEST, ..Look::UNTOUCHED });
            for (lamps, rate) in desk().into_iter().flat_map(|lamps| [(lamps.clone(), 1.0), (lamps, fast)]) {
                let levels: Vec<f64> = (0..60_000)
                    .map(|i| {
                        let picture = picture(effect, &lamps[..lamps.len().min(24)], &at(f64::from(i) * 0.02 * rate));
                        picture.iter().map(|&c| light(c)).sum::<f64>() / picture.len() as f64
                    })
                    .collect();
                for second in levels.chunks(50) {
                    // Rises by a tenth of full brightness or more, each after a fall as large.
                    let (mut rises, mut low, mut high, mut up) = (0, second[0], second[0], false);
                    for &level in second {
                        (low, high) = (low.min(level), high.max(level));
                        if !up && level - low >= 0.1 {
                            (rises, up, high) = (rises + 1, true, level);
                        } else if up && high - level >= 0.1 {
                            (up, low) = (false, level);
                        }
                    }
                    assert!(rises <= 3, "{effect:?}: {rises} flashes in a second");
                }
            }
        }
    }

    #[test]
    fn lightning_leaves_pauses() {
        let strokes: Vec<f64> = (0..200).map(|slot| f64::from(slot) * STORM.0 + chance(i64::from(slot), 1, 0) * STORM.1).collect();
        assert!(strokes.windows(2).all(|pair| pair[1] - pair[0] >= STORM.0 - STORM.1));
    }

    #[test]
    fn a_comet_passes_every_light_in_turn() {
        let peak = |lamp: Lamp| {
            let level = |i: i32| light(paint(Effect::Comet, lamp, (0, 1), [0, 0, 255], &at(f64::from(i) * 0.02)));
            (0..200).max_by(|&a, &b| level(a).total_cmp(&level(b))).unwrap()
        };
        let path = 0.12 + 0.26 * chance(0, 7, 0);
        let peaks = [0.1, 0.9, 1.2, 1.6].map(|x| peak(Lamp::at(x, path)));
        assert!(peaks.is_sorted() && peaks[0] < peaks[3], "{peaks:?}");
    }

    #[test]
    fn the_sky_follows_the_clock() {
        let lamp = Lamp::at(0.5, 0.1);
        // A lamp that is no star.
        let index = (0..).find(|&i| chance(i, 8, 0) > 0.14).unwrap() as usize;
        let at = |hour: f64| paint(Effect::Sky, lamp, (index, 100), [0; 3], &Moment { time: 0.0, hour, battery: None });
        let (night, noon, sunset) = (at(1.0), at(12.0), at(19.5));
        assert!(light(night) < 0.1 && light(noon) > 0.4 && noon[2] > noon[0], "{night:?} {noon:?}");
        assert!(sunset[0] > noon[0], "{sunset:?}");
        assert_eq!(at(0.0), at(24.0));
    }

    #[test]
    fn a_battery_fills_the_keyboard() {
        let lit = |percent: u8| {
            let now = Moment { time: 3.0, hour: 0.0, battery: Some((percent, false)) };
            let keys = (0..100).map(|i| Lamp::at((f64::from(i) + 0.5) / 100.0, MIDDLE));
            keys.filter(|&lamp| light(paint(Effect::Battery, lamp, (0, 100), [0; 3], &now)) > 0.1).count()
        };
        assert!((48..=54).contains(&lit(50)), "{}", lit(50));
        assert!(lit(0) >= 3 && lit(100) == 100);
        set_battery(Some((42, true)));
        assert_eq!(Moment::now(&Look::UNTOUCHED, 0.0).battery, Some((42, true)));
        set_battery(None);
        assert_eq!(Moment::now(&Look::UNTOUCHED, 0.0).battery, None);
    }

    /// Every scene takes a colour: red fire turns to blue fire, white stays white, and it lives on.
    #[test]
    fn scenes_take_a_colour() {
        let blue = Look { color: 0x00FF_2000, tinted: true, ..Look::UNTOUCHED };
        for effect in DRAWN.into_iter().filter(|effect| effect.takes_tint()) {
            let look = Look { effect, ..blue };
            let lamps = &desk()[0];
            let pictures: Vec<_> = (0..400).map(|i| scenes_picture(&look, lamps, f64::from(i) * 0.1)).collect();
            let total = |channel: usize| pictures.iter().flatten().map(|rgb| u64::from(rgb[channel])).sum::<u64>();
            assert!(total(2) > 2 * total(0), "{effect:?}: {} red, {} blue", total(0), total(2));
            assert!(pictures.windows(10).any(|w| w[0] != w[9]) && total(2) > 0, "{effect:?}");
            // In its own colours it is not the same.
            let green = Look { color: 0x0000_FF00, ..look };
            assert_ne!(scenes_picture(&Look { tinted: false, ..green }, lamps, 7.0), scenes_picture(&green, lamps, 7.0), "{effect:?}");
        }
        assert_eq!(bytes(tinted([1.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0])), [255; 3]);
        assert_eq!(bytes(tinted([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0])), [0, 0, 255]);
        assert_eq!(bytes(tinted([0.5, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0; 3])), [128; 3]);
    }

    fn scenes_picture(look: &Look, lamps: &[Lamp], time: f64) -> Vec<[u8; 3]> {
        super::picture(look, lamps, &Moment { hour: (19.0 + time / 10.0) % 24.0, ..at(time) })
    }

    /// The key pressed flares up, its neighbours a little, the others not.
    #[test]
    fn pressed_keys_flare_up() {
        // Numbers no other test presses.
        let lamps: Vec<Lamp> = (0..20).map(|i| Lamp { key: 0xA8 + i, ..Lamp::at(f64::from(i) * 0.05, 0.2) }).collect();
        let look = Look { effect: Effect::Keys, color: 0x0000_00FF, ..Look::UNTOUCHED };
        let red = |lamps: &[Lamp]| -> Vec<u8> { scenes_picture(&look, lamps, 0.0).iter().map(|rgb| rgb[0]).collect() };
        let rest = red(&lamps);
        assert!(rest.iter().all(|&level| level == rest[0] && (20..60).contains(&level)), "{rest:?}");
        keys::pressed(0xA8 + 5, true);
        let lit = red(&lamps);
        assert!(lit[5] == 255 && lit[4] > rest[4] + 20 && lit[4] < 160 && lit[15] == rest[15], "{lit:?}");
        keys::pressed(0xA8 + 5, false);
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!((100..250).contains(&red(&lamps)[5]));
        // A picture without keys shows somebody typing.
        let shown = red(&(0..42).map(|i| Lamp::at(f64::from(i) / 42.0, 0.2)).collect::<Vec<_>>());
        assert!(shown.iter().any(|&level| level > 60));
    }

    /// Another speed never makes a scene jump, and lights of one speed run together.
    #[test]
    fn clocks_go_on_and_are_shared() {
        let mut clocks = Clocks::default();
        assert_eq!((clocks.at("keyboard", 1.0, 50.0), clocks.at("mouse", 1.0, 60.0)), (0.0, 0.0));
        let mut before = 100.0;
        for (step, rate) in [1.1, 1.3, 2.0, 0.25].into_iter().enumerate() {
            let now = 100.0 + step as f64;
            let ahead = clocks.at("keyboard", rate, now);
            assert!((now * rate + ahead - before).abs() < 1e-9, "goes on");
            before = (now + 1.0) * rate + ahead;
        }
        // Back at the speed of the mouse, the keyboard joins it.
        assert_eq!(clocks.at("keyboard", 1.0, 150.0), 0.0);
        assert_eq!(clocks.at("case", 1.0, 200.0), clocks.at("mouse", 1.0, 200.0));
        let both = [clocks.at("keyboard", 1.5, 300.0), clocks.at("mouse", 1.5, 300.0)];
        assert_eq!(both[0], both[1]);
        clocks.keep(|key| key == "mouse");
        assert_eq!(clocks.0.len(), 1);
    }

    #[test]
    fn a_preview_shows_the_look() {
        let lamps = [Lamp::at(0.1, 0.1), Lamp::at(0.9, 0.1)];
        let red = Look { effect: Effect::Solid, color: 0x0000_00FF, brightness: 100, ..Look::UNTOUCHED };
        assert_eq!(preview(&red, 0.0, &lamps), [0xFF, 0xFF]);
        assert_eq!(preview(&Look { on: false, ..red }, 0.0, &lamps), [0, 0]);
        assert!((1..0xFF).contains(&preview(&Look { brightness: 1, ..red }, 0.0, &lamps)[0]));
        let wave = preview(&Look { effect: Effect::Wave, ..red }, 0.0, &lamps);
        assert_ne!(wave[0], wave[1]);
    }

    #[test]
    fn noise_is_soft_and_stays_in_range() {
        for i in 0..5000 {
            let x = f64::from(i) * 0.01;
            let (a, b) = (noise(x, x * 0.7, 9.3), noise(x + 0.01, x * 0.7, 9.3));
            assert!((0.0..=1.0).contains(&a) && (a - b).abs() < 0.03);
        }
    }
}
