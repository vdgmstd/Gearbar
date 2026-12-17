//! Device icons drawn from simple line shapes, so every one has the same stroke and sits in the
//! same keylines (Fluent's 16-unit grid: tall shapes 10×14, wide 14×10, round 14, square 12–13).
//! The stroke is one grid unit, the weight of the Segoe Fluent icons they stand next to.
//!
//! Coordinates are stroke centre lines on the 16×16 grid; lines meant to be crisp at 16 px sit on
//! half units.

use crate::device::DeviceKind;
use crate::i18n::n_;
use crate::icons::Icon;

#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// A stroke from one point to another (round ends).
    Line(f32, f32, f32, f32),
    /// The outline of a rounded rectangle: left, top, right, bottom, corner radius.
    Rect(f32, f32, f32, f32, f32),
    /// The outline of a circle: centre and radius.
    Circle(f32, f32, f32),
    /// Part of a circle: centre, radius, from and to angle in degrees, clockwise from 3 o'clock
    /// (y grows downwards, so 270 is the top).
    Arc(f32, f32, f32, f32, f32),
    /// A filled dot: centre and radius.
    Dot(f32, f32, f32),
    /// The outline of solids joined into one silhouette, their seams rounded over this many grid
    /// units (a controller: its body and two grips; a bud: its shell and ear tip).
    Outline(&'static [Solid], f32),
    /// A left-right symmetric outline: its left half from the top of the middle line to its bottom,
    /// as a start point and then cubic Bézier segments (two control points and an end point);
    /// the right half is its mirror image.
    Mirrored(&'static [f32]),
}

/// A filled shape that `Shape::Outline` joins with others.
#[derive(Clone, Copy, Debug)]
pub enum Solid {
    Disk(f32, f32, f32),
    /// Left, top, right, bottom, corner radius.
    Box(f32, f32, f32, f32, f32),
    /// A thick line: from, to, radius.
    Capsule(f32, f32, f32, f32, f32),
}

use Shape::{Arc, Circle, Dot, Line, Mirrored, Outline, Rect};
use Solid::{Box, Capsule, Disk};

/// The line drawing of a device icon, or `None` for icons the font has (Segoe Fluent's own device
/// glyphs are used wherever there is one; these fill the gaps in the same style).
pub fn shapes(icon: Icon) -> Option<&'static [Shape]> {
    Some(match icon {
        // Two buds without stems facing each other, the right one lower: each a single outline of
        // shell and ear tip (no lines crossing inside, so it stays clean at 16 px).
        Icon::EarbudsPlug => &[
            Outline(&[Box(1.5, 2.5, 6.5, 9.5, 2.5), Box(5.0, 3.5, 8.0, 7.0, 1.5)], 0.8),
            Outline(&[Box(9.5, 6.5, 14.5, 13.5, 2.5), Box(8.0, 9.0, 11.0, 12.5, 1.5)], 0.8),
        ],
        Icon::EarbudsCase => &[Outline(&[Box(1.5, 4.5, 14.5, 12.5, 4.0)], 0.0), Line(1.5, 7.5, 14.5, 7.5), Dot(8.0, 10.0, 0.6)],
        Icon::Gamepad => &[
            Outline(&[Box(2.5, 4.0, 13.5, 9.5, 2.5), Capsule(4.2, 8.0, 3.4, 12.0, 2.0), Capsule(11.8, 8.0, 12.6, 12.0, 2.0)], 2.0),
            Line(4.0, 7.0, 6.0, 7.0),
            Line(5.0, 6.0, 5.0, 8.0),
            Dot(10.6, 7.6, 0.65),
            Dot(11.8, 6.4, 0.65),
        ],
        // Xbox: a dip in the top edge, grips angled out; the left stick high with the A B X Y
        // diamond across from it, the D-pad and the right stick low.
        Icon::Xbox => &[
            Mirrored(&[
                8.0, 3.8, 6.9, 3.8, 6.1, 2.8, 4.5, 2.8, 2.7, 2.8, 1.8, 3.7, 1.4, 5.6, 1.0, 7.6, 0.7, 11.0, 1.2, 12.6, 1.6, 14.0, 3.3, 14.2,
                4.2, 13.1, 4.9, 12.2, 5.4, 11.4, 6.4, 11.3, 7.0, 11.2, 7.5, 11.2, 8.0, 11.2,
            ]),
            Circle(4.5, 6.4, 1.25),
            Line(5.3, 9.1, 6.9, 9.1),
            Line(6.1, 8.3, 6.1, 9.9),
            Circle(10.0, 9.1, 1.1),
            Dot(11.9, 5.3, 0.5),
            Dot(11.9, 7.5, 0.5),
            Dot(10.8, 6.4, 0.5),
            Dot(13.0, 6.4, 0.5),
        ],
        // DualSense: a flat top with the wide touchpad, full round grips; D-pad and the four
        // buttons on the shoulders, the sticks side by side below.
        Icon::PlayStation => &[
            Mirrored(&[
                8.0, 2.9, 6.8, 2.9, 5.6, 2.9, 4.5, 2.9, 3.0, 2.9, 2.0, 3.5, 1.6, 5.1, 1.0, 7.5, 0.6, 11.0, 1.1, 12.8, 1.5, 14.2, 3.4, 14.4,
                4.3, 13.1, 5.0, 12.1, 5.4, 11.5, 6.3, 11.4, 7.0, 11.3, 7.5, 11.3, 8.0, 11.3,
            ]),
            Line(5.4, 2.9, 5.4, 4.9),
            Arc(6.4, 4.9, 1.0, 90.0, 180.0),
            Line(6.4, 5.9, 9.6, 5.9),
            Arc(9.6, 4.9, 1.0, 0.0, 90.0),
            Line(10.6, 4.9, 10.6, 2.9),
            Line(2.8, 6.7, 4.4, 6.7),
            Line(3.6, 5.9, 3.6, 7.5),
            Dot(12.4, 5.8, 0.45),
            Dot(12.4, 7.6, 0.45),
            Dot(11.5, 6.7, 0.45),
            Dot(13.3, 6.7, 0.45),
            Circle(6.0, 8.9, 1.0),
            Circle(10.0, 8.9, 1.0),
        ],
        // DualShock 4: a squarer body, slimmer grips angled out, a smaller touchpad and the D-pad
        // as four separate arrows.
        Icon::DualShock => &[
            Mirrored(&[
                8.0, 3.1, 6.8, 3.1, 5.3, 3.1, 4.3, 3.1, 2.7, 3.1, 1.9, 3.7, 1.6, 5.1, 1.2, 7.1, 0.5, 10.8, 0.9, 12.6, 1.2, 13.9, 2.8, 14.1,
                3.5, 12.9, 4.2, 11.7, 4.8, 10.9, 6.0, 10.8, 6.8, 10.7, 7.4, 10.7, 8.0, 10.7,
            ]),
            Rect(6.2, 3.1, 9.8, 5.7, 0.6),
            Line(2.5, 6.9, 3.0, 6.9),
            Line(4.2, 6.9, 4.7, 6.9),
            Line(3.6, 5.8, 3.6, 6.3),
            Line(3.6, 7.5, 3.6, 8.0),
            Dot(12.4, 5.9, 0.45),
            Dot(12.4, 7.9, 0.45),
            Dot(11.4, 6.9, 0.45),
            Dot(13.4, 6.9, 0.45),
            Circle(6.1, 8.6, 0.95),
            Circle(9.9, 8.6, 0.95),
        ],
        _ => return None,
    })
}

/// Up to this size (px) a busy icon is drawn from its small version: at 16-20 px every grid unit
/// is about one pixel, so details closer than two units run together.
pub const SMALL_ICON: i32 = 20;

/// The drawing of `icon` at `size` px, or `None` for the font glyph. Small sizes get a plainer
/// drawing of the busy icons (their silhouette, with only what tells them apart inside, edges on
/// whole pixels), and the plain gamepad the font's own glyph, hinted for 16 px.
pub fn shapes_sized(icon: Icon, size: i32) -> Option<&'static [Shape]> {
    if size > SMALL_ICON {
        return shapes(icon);
    }
    Some(match icon {
        Icon::Gamepad => return None,
        // Xbox: the dip in the top edge; the sticks offset, left high and right low.
        Icon::Xbox => &[
            Mirrored(&[
                8.0, 4.5, 6.9, 4.5, 6.1, 3.5, 4.5, 3.5, 2.7, 3.5, 1.9, 4.2, 1.5, 6.0, 1.1, 8.0, 0.9, 11.0, 1.4, 12.5, 1.8, 13.9, 3.4, 14.0,
                4.3, 13.0, 5.0, 12.1, 5.5, 11.5, 6.5, 11.5, 7.0, 11.5, 7.5, 11.5, 8.0, 11.5,
            ]),
            Dot(4.6, 6.8, 1.05),
            Dot(10.0, 9.0, 1.05),
        ],
        // DualSense: flat top with the wide touchpad, round grips, the sticks side by side.
        Icon::PlayStation => &[
            Mirrored(&[
                8.0, 3.5, 6.8, 3.5, 5.6, 3.5, 4.5, 3.5, 3.0, 3.5, 2.0, 4.1, 1.6, 5.6, 1.0, 7.8, 0.6, 11.0, 1.1, 12.8, 1.5, 14.2, 3.4, 14.4,
                4.3, 13.1, 5.0, 12.1, 5.4, 11.5, 6.3, 11.5, 7.0, 11.5, 7.5, 11.5, 8.0, 11.5,
            ]),
            Line(5.5, 3.5, 5.5, 5.5),
            Line(5.5, 5.5, 10.5, 5.5),
            Line(10.5, 5.5, 10.5, 3.5),
            Dot(6.0, 8.6, 1.0),
            Dot(10.0, 8.6, 1.0),
        ],
        // DualShock 4: squarer, slimmer grips angled out, a narrower touchpad.
        Icon::DualShock => &[
            Mirrored(&[
                8.0, 3.5, 6.8, 3.5, 5.3, 3.5, 4.3, 3.5, 2.7, 3.5, 1.9, 4.0, 1.6, 5.4, 1.2, 7.3, 0.5, 10.8, 0.9, 12.6, 1.2, 13.9, 2.8, 14.1,
                3.5, 12.9, 4.2, 11.7, 4.8, 11.5, 6.0, 11.5, 6.8, 11.5, 7.4, 11.5, 8.0, 11.5,
            ]),
            Line(6.5, 3.5, 6.5, 5.5),
            Line(6.5, 5.5, 9.5, 5.5),
            Line(9.5, 5.5, 9.5, 3.5),
            Dot(5.6, 8.6, 1.0),
            Dot(10.4, 8.6, 1.0),
        ],
        _ => return shapes(icon),
    })
}

/// Points along a `Mirrored` outline (both halves), close enough for straight pieces.
fn mirrored_points(path: &[f32]) -> Vec<(f32, f32)> {
    let mut half = vec![(path[0], path[1])];
    for segment in path[2..].chunks(6) {
        let (x0, y0) = *half.last().unwrap();
        let [c1x, c1y, c2x, c2y, x1, y1] = [segment[0], segment[1], segment[2], segment[3], segment[4], segment[5]];
        for step in 1..=24 {
            let t = step as f32 / 24.0;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            half.push((a * x0 + b * c1x + c * c2x + d * x1, a * y0 + b * c1y + c * c2y + d * y1));
        }
    }
    let mirror: Vec<(f32, f32)> = half.iter().rev().map(|&(x, y)| (16.0 - x, y)).collect();
    half.extend(mirror);
    half
}

/// Coverage mask (`size`×`size`, 0..=255) of a line drawing, its ink centred like the font icons.
pub fn rasterize(shapes: &[Shape], size: i32) -> Vec<u8> {
    rasterize_stroke(shapes, size, size as f32 / 16.0)
}

/// `rasterize` with the stroke `stroke` px wide whatever the size: a drawing scaled up to fill
/// the height of the font icons it stands next to keeps their line weight.
pub fn rasterize_stroke(shapes: &[Shape], size: i32, stroke: f32) -> Vec<u8> {
    let scale = size as f32 / 16.0;
    let outlines: Vec<Vec<(f32, f32)>> =
        shapes.iter().map(|shape| if let Mirrored(path) = shape { mirrored_points(path) } else { Vec::new() }).collect();
    let half = stroke / scale / 2.0; // half the stroke, in grid units
    let mut mask = vec![0u8; (size * size) as usize];
    for py in 0..size {
        for px in 0..size {
            let (x, y) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let mut cover = 0.0f32;
            for (shape, points) in shapes.iter().zip(&outlines) {
                // Signed distance (grid units) from the shape's edge; negative is inside the ink.
                let edge = match *shape {
                    Line(x0, y0, x1, y1) => segment(x, y, x0, y0, x1, y1) - half,
                    Rect(l, t, r, b, radius) => rounded_box(x, y, l, t, r, b, radius).abs() - half,
                    Circle(cx, cy, r) => (hypot(x - cx, y - cy) - r).abs() - half,
                    Arc(cx, cy, r, from, to) => arc(x, y, cx, cy, r, from, to) - half,
                    Dot(cx, cy, r) => hypot(x - cx, y - cy) - r,
                    Outline(solids, smooth) => union(x, y, solids, smooth).abs() - half,
                    Mirrored(_) => {
                        points.windows(2).map(|pair| segment(x, y, pair[0].0, pair[0].1, pair[1].0, pair[1].1)).fold(f32::MAX, f32::min)
                            - half
                    }
                };
                cover = cover.max((0.5 - edge * scale).clamp(0.0, 1.0));
            }
            mask[(py * size + px) as usize] = (cover * 255.0).round() as u8;
        }
    }
    centre_ink(&mask, size)
}

/// Signed distance to the solids' union, rounded at the seams (polynomial smooth minimum).
fn union(x: f32, y: f32, solids: &[Solid], smooth: f32) -> f32 {
    let mut d = f32::MAX;
    for solid in solids {
        let e = match *solid {
            Disk(cx, cy, r) => hypot(x - cx, y - cy) - r,
            Box(l, t, r, b, radius) => rounded_box(x, y, l, t, r, b, radius),
            Capsule(x0, y0, x1, y1, r) => segment(x, y, x0, y0, x1, y1) - r,
        };
        d = if d == f32::MAX || smooth <= 0.0 {
            d.min(e)
        } else {
            let h = (smooth - (d - e).abs()).max(0.0) / smooth;
            d.min(e) - h * h * smooth / 4.0
        };
    }
    d
}

fn hypot(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn segment(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 { (((x - x0) * dx + (y - y0) * dy) / length).clamp(0.0, 1.0) } else { 0.0 };
    hypot(x - (x0 + t * dx), y - (y0 + t * dy))
}

fn rounded_box(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, radius: f32) -> f32 {
    let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
    let qx = (x - cx).abs() - ((r - l) / 2.0 - radius);
    let qy = (y - cy).abs() - ((b - t) / 2.0 - radius);
    hypot(qx.max(0.0), qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

fn arc(x: f32, y: f32, cx: f32, cy: f32, r: f32, from: f32, to: f32) -> f32 {
    let mut angle = (y - cy).atan2(x - cx).to_degrees();
    if angle < 0.0 {
        angle += 360.0;
    }
    let inside =
        if from <= to { angle >= from && angle <= to } else { angle >= from || angle <= to } || (to >= 360.0 && angle <= to - 360.0);
    if inside {
        return (hypot(x - cx, y - cy) - r).abs();
    }
    let end = |a: f32| {
        let a = a.to_radians();
        hypot(x - (cx + r * a.cos()), y - (cy + r * a.sin()))
    };
    end(from).min(end(to))
}

/// Moves the ink's bounding box to the middle of the square (whole pixels, like the font icons).
fn centre_ink(mask: &[u8], size: i32) -> Vec<u8> {
    let (mut left, mut top, mut right, mut bottom) = (size, size, -1, -1);
    for y in 0..size {
        for x in 0..size {
            if mask[(y * size + x) as usize] > 0 {
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    if right < 0 {
        return mask.to_vec();
    }
    let dx = (size - (right - left + 1)) / 2 - left;
    let dy = (size - (bottom - top + 1)) / 2 - top;
    let mut out = vec![0u8; mask.len()];
    for y in top..=bottom {
        for x in left..=right {
            let (tx, ty) = (x + dx, y + dy);
            if (0..size).contains(&tx) && (0..size).contains(&ty) {
                out[(ty * size + tx) as usize] = mask[(y * size + x) as usize];
            }
        }
    }
    out
}

/// One icon a device can be given in the flyout, with the section of the list it goes in.
pub struct Choice {
    pub id: &'static str,
    pub icon: Icon,
    /// English name (translated with `i18n::tr`), shown as the tooltip and searched.
    pub label: &'static str,
    /// More English words the search finds it by.
    pub keywords: &'static str,
    pub kind: DeviceKind,
}

const fn choice(id: &'static str, icon: Icon, label: &'static str, keywords: &'static str, kind: DeviceKind) -> Choice {
    Choice { id, icon, label, keywords, kind }
}

/// Every icon the flyout offers, grouped like the list: audio, input, games, everything else.
pub const CHOICES: &[Choice] = &[
    choice("headphones", Icon::Headset, n_("Headphones"), "over-ear on-ear wireless", DeviceKind::Headset),
    choice("headset", Icon::HeadsetMic, n_("Headset"), "gaming microphone boom chat", DeviceKind::Headset),
    choice("earbuds", Icon::Earbuds, n_("Earbuds"), "buds pods tws true wireless earphones stems airpods", DeviceKind::Earbuds),
    choice("earbuds-plug", Icon::EarbudsPlug, n_("In-ear earbuds"), "buds plugs tips galaxy buds sony wf jabra", DeviceKind::Earbuds),
    choice("earbuds-case", Icon::EarbudsCase, n_("Earbuds case"), "charging case buds", DeviceKind::Earbuds),
    choice("speaker", Icon::Speaker, n_("Speaker"), "loudspeaker soundbar portable bluetooth", DeviceKind::Speaker),
    choice("microphone", Icon::Microphone, n_("Microphone"), "mic podcast studio wireless lavalier", DeviceKind::Microphone),
    choice("mouse", Icon::Mouse, n_("Mouse"), "mice pointer trackball", DeviceKind::Mouse),
    choice("touchpad", Icon::Touchpad, n_("Touchpad"), "trackpad mouse", DeviceKind::Mouse),
    choice("keyboard", Icon::Keyboard, n_("Keyboard"), "keys typing", DeviceKind::Keyboard),
    choice("numpad", Icon::Numpad, n_("Numeric keypad"), "numpad keypad macro pad calculator", DeviceKind::Keyboard),
    choice("stylus", Icon::Stylus, n_("Pen"), "stylus pencil drawing tablet", DeviceKind::Other),
    choice("gamepad", Icon::Gamepad, n_("Controller"), "gamepad joypad", DeviceKind::Gamepad),
    choice("xbox", Icon::Xbox, n_("Xbox controller"), "gamepad xbox series one elite", DeviceKind::Gamepad),
    choice("dualsense", Icon::PlayStation, n_("DualSense"), "gamepad playstation ps5 sony controller", DeviceKind::Gamepad),
    choice("dualshock", Icon::DualShock, n_("DualShock 4"), "gamepad playstation ps4 sony controller wireless", DeviceKind::Gamepad),
    choice("vr", Icon::Vr, n_("VR headset"), "virtual reality quest goggles mixed", DeviceKind::Other),
    choice("phone", Icon::Phone, n_("Phone"), "smartphone mobile iphone android", DeviceKind::Phone),
    choice("tablet", Icon::Tablet, n_("Tablet"), "ipad", DeviceKind::Other),
    choice("laptop", Icon::Laptop, n_("Laptop"), "notebook computer pc", DeviceKind::Other),
    choice("display", Icon::Monitor, n_("Display"), "monitor screen", DeviceKind::Other),
    choice("camera", Icon::Camera, n_("Camera"), "photo action", DeviceKind::Other),
    choice("webcam", Icon::Webcam, n_("Webcam"), "camera video call", DeviceKind::Other),
    choice("band", Icon::Band, n_("Fitness band"), "tracker bracelet wearable watch heart", DeviceKind::Other),
    choice("glasses", Icon::Glasses, n_("Smart glasses"), "glasses spectacles", DeviceKind::Other),
    choice("device", Icon::Device, n_("Other device"), "generic gadget", DeviceKind::Other),
];

/// The icon for a device the user picked none for: its kind's, or for some well-known lines
/// (Xbox and PlayStation controllers, gaming headsets with a boom mic) their own.
pub fn auto_icon(kind: DeviceKind, name: &str) -> Icon {
    let name = name.to_lowercase();
    let has = |list: &[&str]| list.iter().any(|word| name.contains(word));
    match kind {
        DeviceKind::Gamepad if has(&["xbox"]) => Icon::Xbox,
        DeviceKind::Gamepad if has(&["dualsense", "ps5"]) => Icon::PlayStation,
        // A DualShock 4 calls itself just "Wireless Controller" over Bluetooth.
        DeviceKind::Gamepad if has(&["dualshock", "ps4", "wireless controller", "playstation"]) => Icon::DualShock,
        DeviceKind::Headset
            if has(&[
                "headset",
                "kraken",
                "arctis",
                "cloud",
                "blackshark",
                "barracuda",
                "nari",
                "virtuoso",
                "void",
                "hs80",
                "hs70",
                "hs65",
                "hs55",
                "g435",
                "g535",
                "g733",
                "g933",
                "g935",
                "astro",
                "stealth",
                "inzone",
                "evolve",
            ]) =>
        {
            Icon::HeadsetMic
        }
        _ => kind.icon(),
    }
}

pub fn choice_by_id(id: &str) -> Option<&'static Choice> {
    CHOICES.iter().find(|choice| choice.id == id)
}

/// Whether `query` (any case, any words) finds `choice` by its name in the current language, its
/// English name or its keywords.
pub fn matches(choice: &Choice, query: &str) -> bool {
    let haystack = format!("{} {} {}", crate::i18n::tr(choice.label), choice.label, choice.keywords).to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(&word.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_is_drawn_and_unique() {
        let mut ids = std::collections::BTreeSet::new();
        for choice in CHOICES {
            assert!(ids.insert(choice.id), "{}", choice.id);
            if let Some(shapes) = shapes(choice.icon) {
                assert!(rasterize(shapes, 16).iter().any(|&a| a > 200), "{}", choice.id);
            }
        }
    }

    #[test]
    fn well_known_lines_get_their_icon() {
        assert_eq!(auto_icon(DeviceKind::Gamepad, "DualSense Wireless Controller"), Icon::PlayStation);
        assert_eq!(auto_icon(DeviceKind::Gamepad, "Wireless Controller"), Icon::DualShock);
        assert_eq!(auto_icon(DeviceKind::Gamepad, "DUALSHOCK 4"), Icon::DualShock);
        assert_eq!(auto_icon(DeviceKind::Gamepad, "Xbox Wireless Controller"), Icon::Xbox);
        assert_eq!(auto_icon(DeviceKind::Gamepad, "8BitDo Ultimate"), Icon::Gamepad);
        assert_eq!(auto_icon(DeviceKind::Headset, "Razer Kraken V4"), Icon::HeadsetMic);
        assert_eq!(auto_icon(DeviceKind::Headset, "WH-1000XM5"), Icon::Headset);
        assert_eq!(auto_icon(DeviceKind::Earbuds, "WF-1000XM5"), Icon::Earbuds);
    }

    #[test]
    fn search_finds_by_name_and_keyword() {
        let find = |q: &str| CHOICES.iter().filter(|c| matches(c, q)).map(|c| c.id).collect::<Vec<_>>();
        assert!(find("buds").contains(&"earbuds"));
        assert!(find("DUAL sense").contains(&"dualsense"));
        assert!(find("ps4").contains(&"dualshock"));
        assert_eq!(find("zzz"), Vec::<&str>::new());
        assert_eq!(find("").len(), CHOICES.len());
    }
}
