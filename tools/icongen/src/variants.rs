//! Candidate app icons in the Windows 11 style, rendered side by side for choosing.
//! Run: cargo run --release -- --variants preview.png
use super::*;

#[derive(Clone)]
pub enum Shape {
    R(Rect),
    A(Arc),
    Rot(Rect, f32, f32, f32),
    Poly(Vec<(f32, f32)>),
    Turn(Box<Shape>, f32, f32, f32),
}

impl Shape {
    fn sdf(&self, x: f32, y: f32) -> f32 {
        match self {
            Shape::R(r) => r.sdf(x, y),
            Shape::A(a) => a.sdf(x, y),
            // A rectangle turned by `angle` around (cx, cy).
            Shape::Poly(points) => poly_sdf(points, x, y),
            Shape::Turn(shape, angle, cx, cy) => {
                let (sn, cs) = (-angle).sin_cos();
                let (dx, dy) = (x - cx, y - cy);
                shape.sdf(cx + dx * cs - dy * sn, cy + dx * sn + dy * cs)
            }
            Shape::Rot(r, angle, cx, cy) => {
                let (sn, cs) = (-angle).sin_cos();
                let (dx, dy) = (x - cx, y - cy);
                r.sdf(cx + dx * cs - dy * sn, cy + dx * sn + dy * cs)
            }
        }
    }
    fn scale(&self, k: f32) -> Shape {
        match self {
            Shape::R(r) => Shape::R(r.scale(k)),
            Shape::A(a) => Shape::A(a.scale(k)),
            Shape::Rot(r, a, cx, cy) => Shape::Rot(r.scale(k), *a, cx * k, cy * k),
            Shape::Poly(points) => Shape::Poly(points.iter().map(|(x, y)| (x * k, y * k)).collect()),
            Shape::Turn(shape, a, cx, cy) => Shape::Turn(Box::new(shape.scale(k)), *a, cx * k, cy * k),
        }
    }
    /// Scaled by `k` about (cx, cy).
    fn scale_about(&self, k: f32, cx: f32, cy: f32) -> Shape {
        let moved = |s: Shape, dx: f32, dy: f32| match s {
            Shape::R(r) => Shape::R(Rect { x0: r.x0 + dx, y0: r.y0 + dy, x1: r.x1 + dx, y1: r.y1 + dy, ..r }),
            Shape::Rot(r, a, x, y) => {
                Shape::Rot(Rect { x0: r.x0 + dx, y0: r.y0 + dy, x1: r.x1 + dx, y1: r.y1 + dy, ..r }, a, x + dx, y + dy)
            }
            other => other,
        };
        moved(self.scale(k), cx - cx * k, cy - cy * k)
    }

    fn bounds(&self) -> (f32, f32, f32, f32) {
        match self {
            Shape::R(r) => (r.x0, r.y0, r.x1, r.y1),
            Shape::A(a) => (a.cx - a.r - a.w, a.cy - a.r - a.w, a.cx + a.r + a.w, a.cy + a.r + a.w),
            Shape::Rot(r, _, cx, cy) => {
                let e = ((r.x1 - r.x0).powi(2) + (r.y1 - r.y0).powi(2)).sqrt() / 2.0;
                (cx - e, cy - e, cx + e, cy + e)
            }
            Shape::Turn(_, _, cx, cy) => (cx - 12.0, cy - 12.0, cx + 12.0, cy + 12.0),
            Shape::Poly(points) => {
                points.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, &(x, y)| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y)))
            }
        }
    }
}

fn poly_sdf(v: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let mut d = f32::MAX;
    let mut sign = 1.0;
    let n = v.len();
    for i in 0..n {
        let (ax, ay) = v[i];
        let (bx, by) = v[(i + n - 1) % n];
        let (ex, ey) = (bx - ax, by - ay);
        let (wx, wy) = (x - ax, y - ay);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        let (qx, qy) = (wx - ex * t, wy - ey * t);
        d = d.min(qx * qx + qy * qy);
        let c = (y >= ay, y < by, ex * wy > ey * wx);
        if (c.0 && c.1 && c.2) || (!c.0 && !c.1 && !c.2) {
            sign = -sign;
        }
    }
    sign * d.sqrt()
}

pub struct Layer {
    shapes: Vec<Shape>,
    fill: &'static [(f32, u32)],
    /// Drop shadow under the layer: (dy, blur, alpha), in 24-grid units.
    shadow: Option<(f32, f32, f32)>,
    alpha: f32,
    /// Cut out of the layer.
    holes: Vec<Shape>,
}

const WHITE: [(f32, u32); 2] = [(0.0, 0xFFFFFF), (1.0, 0xE3EEFF)];
const DEEP: [(f32, u32); 2] = [(0.0, 0x2F7BEA), (1.0, 0x0F3E9E)];
const TEAL: [(f32, u32); 2] = [(0.0, 0x35C2C1), (1.0, 0x0E7C8A)];
const GREEN: [(f32, u32); 2] = [(0.0, 0x6BE07A), (1.0, 0x22A045)];
const LOW: [(f32, u32); 2] = [(0.0, 0xFF7A6E), (1.0, 0xD13438)];
const INDIGO: [(f32, u32); 2] = [(0.0, 0x5B7CFA), (1.0, 0x2B3FC4)];
const DARK: [(f32, u32); 2] = [(0.0, 0x4A4F5A), (1.0, 0x23262D)];

fn r(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Shape {
    Shape::R(Rect { x0, y0, x1, y1, r })
}

fn up_arc(cx: f32, cy: f32, radius: f32, w: f32) -> Shape {
    Shape::A(Arc { cx, cy, r: radius, w, a0: -0.75 * PI, a1: -0.25 * PI })
}

fn bars(xs: &[(f32, f32)], base: f32, tops: &[f32], radius: f32) -> Vec<Shape> {
    xs.iter().zip(tops).map(|(&(x0, x1), &top)| r(x0, top, x1, base, radius)).collect()
}

fn layer(shapes: Vec<Shape>, fill: &'static [(f32, u32)], shadow: bool) -> Layer {
    Layer { shapes, fill, shadow: shadow.then_some((0.5, 0.8, 0.22)), alpha: 1.0, holes: Vec::new() }
}

fn faint(shapes: Vec<Shape>, fill: &'static [(f32, u32)], alpha: f32) -> Layer {
    Layer { shapes, fill, shadow: None, alpha, holes: Vec::new() }
}

/// An arc from `from` to `to` degrees, clockwise on screen (0 = right, 90 = down), split where it
/// crosses 180.
fn arc(cx: f32, cy: f32, radius: f32, w: f32, from: f32, to: f32) -> Vec<Shape> {
    let a = |d: f32| {
        let r = d.to_radians();
        if r > PI { r - 2.0 * PI } else { r }
    };
    let (a0, a1) = (a(from), a(to));
    if a0 <= a1 {
        vec![Shape::A(Arc { cx, cy, r: radius, w, a0, a1 })]
    } else {
        vec![Shape::A(Arc { cx, cy, r: radius, w, a0, a1: PI }), Shape::A(Arc { cx, cy, r: radius, w, a0: -PI, a1 })]
    }
}

fn tile(grid: f32) -> Layer {
    let (m, rad) = match grid as u32 {
        16 => (1.0, 3.0),
        20 => (1.0, 4.0),
        _ => (1.0, 5.0),
    };
    layer(vec![r(m, m, grid - m, grid - m, rad)], &BODY, grid >= 24.0)
}

/// Small device glyphs centred on (cx, cy), about 8 units wide.
fn mini_gamepad(cx: f32, cy: f32) -> Vec<Shape> {
    vec![
        r(cx - 4.5, cy - 2.5, cx + 4.5, cy + 1.5, 2.0),
        Shape::Rot(Rect { x0: cx - 4.6, y0: cy - 1.0, x1: cx - 1.6, y1: cy + 3.5, r: 1.5 }, 0.45, cx - 3.1, cy + 1.25),
        Shape::Rot(Rect { x0: cx + 1.6, y0: cy - 1.0, x1: cx + 4.6, y1: cy + 3.5, r: 1.5 }, -0.45, cx + 3.1, cy + 1.25),
    ]
}

fn mini_gamepad_holes(cx: f32, cy: f32) -> Vec<Shape> {
    vec![
        r(cx - 3.4, cy - 1.0, cx - 0.9, cy - 0.3, 0.2),
        r(cx - 2.5, cy - 1.9, cx - 1.8, cy + 0.6, 0.2),
        r(cx + 1.3, cy - 1.6, cx + 2.3, cy - 0.6, 0.5),
        r(cx + 2.5, cy - 0.6, cx + 3.5, cy + 0.4, 0.5),
    ]
}

fn mini_headset(cx: f32, cy: f32) -> Vec<Shape> {
    headset_at(cx, cy, 1.0)
}

/// A headset `k` times the mini size, its band's centre at (cx, cy + 0.5k).
fn headset_at(cx: f32, cy: f32, k: f32) -> Vec<Shape> {
    let mut v = arc(cx, cy + 0.5 * k, 3.6 * k, 1.3 * k, 180.0, 359.99);
    v.push(r(cx - 4.4 * k, cy, cx - 1.9 * k, cy + 4.0 * k, 1.0 * k));
    v.push(r(cx + 1.9 * k, cy, cx + 4.4 * k, cy + 4.0 * k, 1.0 * k));
    v
}

fn mini_mouse(cx: f32, cy: f32) -> Vec<Shape> {
    vec![r(cx - 2.6, cy - 3.8, cx + 2.6, cy + 3.8, 2.6)]
}

/// A stack of device cards; the front one shows `glyph` and its charge.
fn cards(glyph: Vec<Shape>, holes: Vec<Shape>) -> Vec<Layer> {
    vec![
        faint(vec![r(6.0, 2.0, 18.0, 8.0, 2.5)], &BODY, 0.55),
        layer(vec![r(3.5, 5.0, 20.5, 12.0, 3.0)], &BODY, true),
        Layer { shapes: vec![r(1.0, 8.5, 23.0, 22.0, 4.0)], fill: &WHITE, shadow: Some((0.6, 1.2, 0.3)), alpha: 1.0, holes: Vec::new() },
        Layer { shapes: glyph, fill: &DEEP, shadow: None, alpha: 1.0, holes },
        faint(vec![r(12.5, 12.0, 20.5, 14.0, 1.0)], &BODY, 0.25),
        layer(vec![r(12.5, 12.0, 18.0, 14.0, 1.0)], &GREEN, false),
        faint(vec![r(12.5, 16.5, 18.5, 18.0, 0.75)], &BODY, 0.3),
    ]
}

/// The variant's layers, in pixels of a `grid`-sized icon (hand-placed for 16, 20 and 24 px).
fn scene(variant: char, grid: u32) -> Vec<Layer> {
    match (variant, grid) {
        // A: a blue tile, a white battery on it with blue rising bars.
        ('A', 16) => vec![
            layer(vec![r(1.0, 1.0, 15.0, 15.0, 3.0)], &BODY, false),
            layer(vec![r(2.0, 5.0, 12.0, 11.0, 1.5), r(11.0, 7.0, 14.0, 9.0, 0.5)], &WHITE, false),
            layer(bars(&[(4.0, 5.0), (6.0, 7.0), (8.0, 9.0)], 10.0, &[9.0, 8.0, 7.0], 0.0), &BODY, false),
        ],
        ('A', 20) => vec![
            layer(vec![r(1.0, 1.0, 19.0, 19.0, 4.0)], &BODY, false),
            layer(vec![r(3.0, 6.0, 15.0, 14.0, 2.0), r(14.0, 8.0, 17.0, 12.0, 0.7)], &WHITE, false),
            layer(bars(&[(5.0, 7.0), (8.0, 10.0), (11.0, 13.0)], 12.0, &[10.0, 9.0, 8.0], 0.4), &BODY, false),
        ],
        ('A', _) => vec![
            layer(vec![r(1.0, 1.0, 23.0, 23.0, 5.0)], &BODY, true),
            layer(vec![r(4.0, 7.0, 18.0, 17.0, 2.5), r(17.0, 10.0, 20.0, 14.0, 0.8)], &WHITE, false),
            layer(bars(&[(6.0, 8.0), (10.0, 12.0), (14.0, 16.0)], 15.0, &[13.0, 11.0, 9.0], 0.5), &BODY, false),
        ],
        // B: an upright blue battery filling the height, white rising bars.
        ('B', 16) => vec![
            layer(vec![r(6.0, 1.0, 10.0, 4.0, 0.6), r(2.0, 3.0, 14.0, 15.0, 2.0)], &BODY, false),
            layer(bars(&[(4.0, 6.0), (7.0, 9.0), (10.0, 12.0)], 13.0, &[10.0, 8.0, 6.0], 0.4), &WHITE, false),
        ],
        ('B', 20) => vec![
            layer(vec![r(7.0, 1.0, 13.0, 4.0, 0.8), r(3.0, 3.0, 17.0, 19.0, 2.5)], &BODY, false),
            layer(bars(&[(5.0, 7.0), (9.0, 11.0), (13.0, 15.0)], 17.0, &[13.0, 10.0, 7.0], 0.5), &WHITE, false),
        ],
        ('B', _) => vec![
            layer(vec![r(9.0, 1.0, 15.0, 5.0, 1.0), r(4.0, 4.0, 20.0, 23.0, 3.0)], &BODY, true),
            layer(bars(&[(7.0, 9.0), (11.0, 13.0), (15.0, 17.0)], 20.0, &[16.0, 12.0, 8.0], 0.5), &WHITE, false),
        ],
        // C: a wide blue battery with wireless waves rising over it.
        ('C', 16) => vec![
            layer(vec![up_arc(7.0, 7.5, 2.0, 1.4), up_arc(7.0, 7.5, 5.0, 1.4)], &BODY, false),
            layer(vec![r(1.0, 8.0, 13.0, 15.0, 2.0), r(12.0, 10.0, 15.0, 13.0, 0.5)], &BODY, false),
            layer(bars(&[(3.0, 5.0), (6.0, 8.0), (9.0, 11.0)], 13.0, &[12.0, 11.0, 10.0], 0.3), &WHITE, false),
        ],
        ('C', 20) => vec![
            layer(vec![up_arc(9.0, 9.5, 2.5, 1.7), up_arc(9.0, 9.5, 6.0, 1.7)], &BODY, false),
            layer(vec![r(1.0, 10.0, 17.0, 19.0, 2.5), r(16.0, 12.5, 19.0, 16.5, 0.7)], &BODY, false),
            layer(bars(&[(4.0, 6.0), (8.0, 10.0), (12.0, 14.0)], 17.0, &[15.0, 13.5, 12.0], 0.4), &WHITE, false),
        ],
        ('C', _) => vec![
            layer(vec![up_arc(10.5, 11.0, 3.0, 2.0), up_arc(10.5, 11.0, 7.0, 2.0)], &BODY, true),
            layer(vec![r(1.0, 12.0, 20.0, 23.0, 3.0), r(19.0, 15.0, 23.0, 20.0, 1.0)], &BODY, true),
            layer(bars(&[(4.0, 7.0), (9.0, 12.0), (14.0, 17.0)], 20.5, &[18.0, 16.5, 14.5], 0.6), &WHITE, false),
        ],
        // G: a level gauge on the tile: a faint ring track, three quarters of it lit.
        ('G', g) => {
            let gf = g as f32;
            let (c, rad, w) = match g {
                16 => (8.0, 4.5, 1.6),
                20 => (10.0, 5.5, 2.0),
                _ => (12.0, 6.5, 2.4),
            };
            let dot = match g {
                16 => 1.2,
                20 => 1.5,
                _ => 1.8,
            };
            vec![
                tile(gf),
                faint(arc(c, c, rad, w, 135.0, 45.0), &WHITE, 0.35),
                layer(arc(c, c, rad, w, 135.0, 315.0), &WHITE, false),
                layer(vec![r(c - dot, c - dot, c + dot, c + dot, dot)], &WHITE, false),
            ]
        }
        // L: three rising level bars standing on a taskbar line.
        ('L', 16) => vec![
            tile(16.0),
            layer(bars(&[(4.0, 6.0), (7.0, 9.0), (10.0, 12.0)], 10.0, &[8.0, 6.0, 4.0], 0.4), &WHITE, false),
            layer(vec![r(3.0, 11.0, 13.0, 13.0, 1.0)], &WHITE, false),
        ],
        ('L', 20) => vec![
            tile(20.0),
            layer(bars(&[(5.0, 7.0), (9.0, 11.0), (13.0, 15.0)], 13.0, &[10.0, 7.0, 4.0], 0.5), &WHITE, false),
            layer(vec![r(4.0, 14.0, 16.0, 16.0, 1.0)], &WHITE, false),
        ],
        ('L', _) => vec![
            tile(24.0),
            layer(bars(&[(5.0, 8.0), (10.0, 13.0), (15.0, 18.0)], 15.0, &[12.0, 9.0, 5.0], 0.6), &WHITE, false),
            layer(vec![r(4.0, 17.0, 19.0, 19.0, 1.0)], &WHITE, false),
        ],
        // H: a headset whose cups hold the level, bars between them.
        ('H', g) => {
            let gf = g as f32;
            let k = gf / 24.0;
            let sn = |v: f32| (v * k).round();
            let w = match g {
                16 => 1.6,
                20 => 1.8,
                _ => 2.2,
            };
            let mut v = vec![tile(gf)];
            v.push(layer(arc(12.0 * k, sn(13.0), 7.0 * k, w, 180.0, 360.0 - 0.01), &WHITE, false));
            v.push(layer(
                vec![r(sn(4.0), sn(12.0), sn(8.0), sn(19.0), 1.5 * k), r(sn(16.0), sn(12.0), sn(20.0), sn(19.0), 1.5 * k)],
                &WHITE,
                false,
            ));
            v.push(layer(bars(&[(sn(9.5), sn(11.0)), (sn(13.0), sn(14.5))], sn(18.0), &[sn(15.0), sn(13.0)], 0.4 * k), &WHITE, false));
            v
        }
        // S: quick-settings sliders on a tile (a control centre for devices).
        ('S', _) => vec![
            layer(vec![r(1.0, 1.0, 23.0, 23.0, 5.0)], &INDIGO, true),
            faint(vec![r(5.0, 8.0, 19.0, 10.0, 1.0), r(5.0, 14.0, 19.0, 16.0, 1.0)], &WHITE, 0.35),
            layer(vec![r(5.0, 8.0, 14.0, 10.0, 1.0)], &WHITE, false),
            layer(vec![r(5.0, 14.0, 9.0, 16.0, 1.0)], &GREEN, false),
            Layer {
                shapes: vec![r(11.0, 6.0, 17.0, 12.0, 3.0), r(6.0, 12.0, 12.0, 18.0, 3.0)],
                fill: &WHITE,
                shadow: Some((0.6, 1.0, 0.35)),
                alpha: 1.0,
                holes: Vec::new(),
            },
        ],
        // Q: stacked device cards, the front one with its charge.
        ('Q', _) => vec![
            faint(vec![r(6.0, 2.0, 18.0, 8.0, 2.5)], &BODY, 0.55),
            layer(vec![r(3.5, 5.0, 20.5, 12.0, 3.0)], &BODY, true),
            Layer {
                shapes: vec![r(1.0, 8.5, 23.0, 22.0, 4.0)],
                fill: &WHITE,
                shadow: Some((0.6, 1.2, 0.3)),
                alpha: 1.0,
                holes: Vec::new(),
            },
            layer(vec![r(4.0, 12.0, 8.0, 16.0, 2.0)], &BODY, false),
            faint(vec![r(10.0, 13.0, 20.0, 15.0, 1.0)], &BODY, 0.25),
            layer(vec![r(10.0, 13.0, 17.0, 15.0, 1.0)], &GREEN, false),
            faint(vec![r(4.0, 18.0, 14.0, 19.5, 0.75)], &BODY, 0.35),
        ],
        ('1', _) => cards(mini_gamepad(7.0, 15.5), mini_gamepad_holes(7.0, 15.5)),
        ('2', _) => cards(mini_headset(7.0, 14.0), Vec::new()),
        ('3', _) => cards(mini_mouse(7.0, 15.25), vec![r(6.6, 12.0, 7.4, 14.0, 0.4)]),
        // A fan of three cards, one device on each with its charge under it, laid out the same:
        // a headset running low (red charge) and a keyboard charging (green) tilted behind, the
        // gamepad in front.
        // The taskbar sizes: the same fan drawn on the pixel grid, details cut down to what shows:
        // plain coloured cards behind, a bigger front card, a pixel gamepad and a 2 px charge.
        ('4', 16) | ('4', 20) | ('4', 24) => {
            struct Small {
                back: (f32, f32, f32, f32, f32),
                front: Rect,
                pad: Vec<Shape>,
                holes: Vec<Shape>,
                bar: (f32, f32, f32, f32, f32),
            }
            let d = match grid {
                24 => Small {
                    back: (10.0, 16.0, 7.5, 16.5, 12.5),
                    front: Rect { x0: 6.0, y0: 2.0, x1: 18.0, y1: 22.0, r: 3.0 },
                    pad: vec![r(7.0, 7.0, 17.0, 11.0, 2.0), r(7.0, 9.0, 10.0, 13.0, 1.5), r(14.0, 9.0, 17.0, 13.0, 1.5)],
                    holes: vec![
                        r(8.0, 9.0, 11.0, 10.0, 0.0),
                        r(9.0, 8.0, 10.0, 11.0, 0.0),
                        r(14.0, 8.0, 15.0, 9.0, 0.0),
                        r(15.0, 9.0, 16.0, 10.0, 0.0),
                    ],
                    bar: (8.0, 16.0, 16.0, 18.0, 14.0),
                },
                20 => Small {
                    back: (8.0, 13.0, 6.5, 13.5, 10.5),
                    front: Rect { x0: 5.0, y0: 2.0, x1: 15.0, y1: 18.0, r: 2.5 },
                    pad: vec![r(6.0, 5.0, 14.0, 9.0, 1.5), r(6.0, 7.0, 9.0, 11.0, 1.2), r(11.0, 7.0, 14.0, 11.0, 1.2)],
                    holes: vec![
                        r(7.0, 7.0, 10.0, 8.0, 0.0),
                        r(8.0, 6.0, 9.0, 9.0, 0.0),
                        r(11.0, 6.0, 12.0, 7.0, 0.0),
                        r(12.0, 7.0, 13.0, 8.0, 0.0),
                    ],
                    bar: (7.0, 13.0, 13.0, 15.0, 11.0),
                },
                _ => Small {
                    back: (6.5, 11.0, 5.0, 11.0, 8.5),
                    front: Rect { x0: 4.0, y0: 1.0, x1: 12.0, y1: 15.0, r: 2.0 },
                    pad: vec![r(5.0, 5.0, 11.0, 8.0, 1.0), r(5.0, 7.0, 7.0, 9.0, 0.8), r(9.0, 7.0, 11.0, 9.0, 0.8)],
                    holes: vec![r(6.0, 6.0, 7.0, 7.0, 0.0), r(9.0, 6.0, 10.0, 7.0, 0.0)],
                    bar: (5.0, 11.0, 11.0, 13.0, 9.0),
                },
            };
            let (w, h, lx, rx, cy) = d.back;
            let back = |cx: f32, angle: f32| {
                Shape::Rot(Rect { x0: cx - w / 2.0, y0: cy - h / 2.0, x1: cx + w / 2.0, y1: cy + h / 2.0, r: w / 4.0 }, angle, cx, cy)
            };
            let (bl, bt, br, bb, bf) = d.bar;
            vec![
                layer(vec![back(lx, -0.35)], &BODY, false),
                layer(vec![back(rx, 0.35)], &TEAL, false),
                Layer { shapes: vec![Shape::R(d.front)], fill: &WHITE, shadow: Some((0.5, 0.8, 0.3)), alpha: 1.0, holes: Vec::new() },
                Layer { shapes: d.pad, fill: &DEEP, shadow: None, alpha: 1.0, holes: d.holes },
                faint(vec![r(bl, bt, br, bb, 1.0)], &BODY, 0.3),
                layer(vec![r(bl, bt, bf, bb, 1.0)], &GREEN, false),
            ]
        }
        ('4', _) => {
            let card = |angle: f32, cx: f32| Shape::Rot(Rect { x0: cx - 6.0, y0: 3.0, x1: cx + 6.0, y1: 21.0, r: 3.0 }, angle, cx, 14.0);
            let turn = |shapes: Vec<Shape>, angle: f32, cx: f32| -> Vec<Shape> {
                shapes.into_iter().map(|s| Shape::Turn(Box::new(s), angle, cx, 14.0)).collect()
            };
            // The parts on a card tilted by `angle` around its centre `cx`.
            let back = |angle: f32,
                        cx: f32,
                        fill: &'static [(f32, u32)],
                        glyph: Vec<Shape>,
                        holes: Vec<Shape>,
                        charge: &'static [(f32, u32)],
                        part: f32| {
                let (bl, br) = (cx - 3.5, cx + 3.5);
                vec![
                    Layer { shapes: vec![card(angle, cx)], fill, shadow: Some((0.5, 1.0, 0.25)), alpha: 1.0, holes: Vec::new() },
                    Layer { shapes: turn(glyph, angle, cx), fill: &WHITE, shadow: None, alpha: 1.0, holes: turn(holes, angle, cx) },
                    faint(turn(vec![r(bl, 17.0, br, 19.0, 1.0)], angle, cx), &WHITE, 0.4),
                    layer(turn(vec![r(bl, 17.0, bl + (br - bl) * part, 19.0, 1.0)], angle, cx), charge, false),
                ]
            };
            let mut v = Vec::new();
            v.extend(back(-0.38, 8.0, &BODY, headset_at(8.0, 10.4, 1.0), Vec::new(), &LOW, 0.25));
            // A keyboard: wide like the headset, so its far side shows past the front card.
            let (kx, ky) = (16.0, 10.5);
            let mut keys: Vec<Shape> = (0..5)
                .flat_map(|i| {
                    let x = kx - 3.6 + i as f32 * 1.6;
                    [r(x, ky - 2.0, x + 1.1, ky - 0.9, 0.3), r(x, ky - 0.4, x + 1.1, ky + 0.7, 0.3)]
                })
                .collect();
            keys.push(r(kx - 2.0, ky + 1.2, kx + 2.0, ky + 2.1, 0.4));
            v.extend(back(0.38, 16.0, &TEAL, vec![r(kx - 4.6, ky - 3.0, kx + 4.6, ky + 3.0, 1.4)], keys, &GREEN, 0.85));
            v.extend([
                Layer {
                    shapes: vec![r(6.0, 3.0, 18.0, 22.5, 3.0)],
                    fill: &WHITE,
                    shadow: Some((0.6, 1.2, 0.35)),
                    alpha: 1.0,
                    holes: Vec::new(),
                },
                Layer { shapes: mini_gamepad(12.0, 10.5), fill: &DEEP, shadow: None, alpha: 1.0, holes: mini_gamepad_holes(12.0, 10.5) },
                faint(vec![r(8.5, 17.0, 15.5, 19.0, 1.0)], &BODY, 0.25),
                layer(vec![r(8.5, 17.0, 13.5, 19.0, 1.0)], &GREEN, false),
            ]);
            v
        }
        // The fan, large: the front card nearly the icon's height, the gamepad a third bigger, the
        // cards behind as big as it and tilted less, so the whole fan fills the square. The
        // taskbar sizes are drawn on the pixel grid (plain cards behind, a pixel gamepad).
        ('7', 16) | ('7', 20) | ('7', 24) => {
            struct Small {
                back: (f32, f32, f32, f32, f32, f32),
                front: Rect,
                pad: Vec<Shape>,
                holes: Vec<Shape>,
                bar: (f32, f32, f32, f32, f32),
            }
            let d = match grid {
                24 => Small {
                    back: (14.0, 22.0, 8.5, 15.5, 12.0, 3.5),
                    front: Rect { x0: 5.0, y0: 1.0, x1: 19.0, y1: 23.0, r: 3.5 },
                    pad: vec![r(6.0, 6.0, 18.0, 11.0, 2.5), r(6.0, 9.0, 10.0, 15.0, 2.0), r(14.0, 9.0, 18.0, 15.0, 2.0)],
                    holes: vec![
                        r(8.0, 8.0, 11.0, 9.0, 0.0),
                        r(9.0, 7.0, 10.0, 10.0, 0.0),
                        r(14.0, 7.0, 15.0, 8.0, 0.0),
                        r(15.0, 8.0, 16.0, 9.0, 0.0),
                    ],
                    bar: (7.0, 18.0, 17.0, 20.0, 14.0),
                },
                20 => Small {
                    back: (12.0, 18.0, 7.0, 13.0, 10.0, 3.0),
                    front: Rect { x0: 4.0, y0: 1.0, x1: 16.0, y1: 19.0, r: 3.0 },
                    pad: vec![r(5.0, 5.0, 15.0, 9.0, 2.0), r(5.0, 7.0, 8.0, 12.0, 1.5), r(12.0, 7.0, 15.0, 12.0, 1.5)],
                    holes: vec![
                        r(6.0, 6.0, 9.0, 7.0, 0.0),
                        r(7.0, 5.5, 8.0, 8.0, 0.0),
                        r(12.0, 6.0, 13.0, 7.0, 0.0),
                        r(13.0, 7.0, 14.0, 8.0, 0.0),
                    ],
                    bar: (6.0, 14.0, 14.0, 16.0, 12.0),
                },
                _ => Small {
                    back: (10.0, 14.0, 5.5, 10.5, 8.0, 2.5),
                    front: Rect { x0: 3.0, y0: 1.0, x1: 13.0, y1: 15.0, r: 2.5 },
                    pad: vec![r(4.0, 4.0, 12.0, 7.0, 1.5), r(4.0, 6.0, 6.0, 9.0, 1.0), r(10.0, 6.0, 12.0, 9.0, 1.0)],
                    holes: vec![r(5.0, 5.0, 7.0, 6.0, 0.0), r(10.0, 5.0, 11.0, 6.0, 0.0)],
                    bar: (5.0, 11.0, 11.0, 13.0, 9.0),
                },
            };
            let (w, h, lx, rx, cy, rad) = d.back;
            let back = |cx: f32, angle: f32| {
                Shape::Rot(Rect { x0: cx - w / 2.0, y0: cy - h / 2.0, x1: cx + w / 2.0, y1: cy + h / 2.0, r: rad }, angle, cx, cy)
            };
            let (bl, bt, br, bb, bf) = d.bar;
            vec![
                layer(vec![back(lx, -0.22)], &BODY, false),
                layer(vec![back(rx, 0.22)], &TEAL, false),
                Layer { shapes: vec![Shape::R(d.front)], fill: &WHITE, shadow: Some((0.5, 0.8, 0.3)), alpha: 1.0, holes: Vec::new() },
                Layer { shapes: d.pad, fill: &DEEP, shadow: None, alpha: 1.0, holes: d.holes },
                faint(vec![r(bl, bt, br, bb, 1.0)], &BODY, 0.3),
                layer(vec![r(bl, bt, bf, bb, 1.0)], &GREEN, false),
            ]
        }
        ('7', _) => {
            let (w, h, cy, rad, tilt) = (14.0, 22.0, 12.0, 3.5, 0.22);
            let card = |angle: f32, cx: f32| {
                Shape::Rot(Rect { x0: cx - w / 2.0, y0: cy - h / 2.0, x1: cx + w / 2.0, y1: cy + h / 2.0, r: rad }, angle, cx, cy)
            };
            let turn = |shapes: Vec<Shape>, angle: f32, cx: f32| -> Vec<Shape> {
                shapes.into_iter().map(|s| Shape::Turn(Box::new(s), angle, cx, cy)).collect()
            };
            // Every card has the same layout: the device at 9.5, its charge at 18.
            let back = |angle: f32,
                        cx: f32,
                        fill: &'static [(f32, u32)],
                        glyph: Vec<Shape>,
                        holes: Vec<Shape>,
                        charge: &'static [(f32, u32)],
                        part: f32| {
                let (bl, br) = (cx - 5.0, cx + 5.0);
                vec![
                    Layer { shapes: vec![card(angle, cx)], fill, shadow: Some((0.5, 1.0, 0.25)), alpha: 1.0, holes: Vec::new() },
                    Layer { shapes: turn(glyph, angle, cx), fill: &WHITE, shadow: None, alpha: 1.0, holes: turn(holes, angle, cx) },
                    faint(turn(vec![r(bl, 17.0, br, 19.5, 1.25)], angle, cx), &WHITE, 0.4),
                    layer(turn(vec![r(bl, 17.0, bl + (br - bl) * part, 19.5, 1.25)], angle, cx), charge, false),
                ]
            };
            let (kx, ky) = (15.5, 9.5);
            let mut keys: Vec<Shape> = (0..5)
                .flat_map(|i| {
                    let x = kx - 4.7 + i as f32 * 2.0;
                    [r(x, ky - 2.6, x + 1.4, ky - 1.2, 0.4), r(x, ky - 0.5, x + 1.4, ky + 0.9, 0.4)]
                })
                .collect();
            keys.push(r(kx - 2.6, ky + 1.6, kx + 2.6, ky + 2.8, 0.5));
            let mut v = Vec::new();
            v.extend(back(-tilt, 8.5, &BODY, headset_at(8.5, 9.3, 1.3), Vec::new(), &LOW, 0.25));
            v.extend(back(tilt, 15.5, &TEAL, vec![r(kx - 6.0, ky - 3.9, kx + 6.0, ky + 3.9, 1.8)], keys, &GREEN, 0.85));
            v.extend([
                Layer {
                    shapes: vec![r(5.0, 1.0, 19.0, 23.0, 3.5)],
                    fill: &WHITE,
                    shadow: Some((0.6, 1.2, 0.35)),
                    alpha: 1.0,
                    holes: Vec::new(),
                },
                Layer {
                    shapes: mini_gamepad(12.0, 10.0).into_iter().map(|s| s.scale_about(1.3, 12.0, 10.0)).collect(),
                    fill: &DEEP,
                    shadow: None,
                    alpha: 1.0,
                    holes: mini_gamepad_holes(12.0, 10.0).into_iter().map(|s| s.scale_about(1.3, 12.0, 10.0)).collect(),
                },
                faint(vec![r(7.0, 17.0, 17.0, 19.5, 1.25)], &BODY, 0.25),
                layer(vec![r(7.0, 17.0, 14.0, 19.5, 1.25)], &GREEN, false),
            ]);
            v
        }
        // R: a charge ring with a bolt.
        ('R', _) => vec![
            faint(arc(12.0, 12.0, 9.0, 3.2, 0.0, 359.99), &BODY, 0.25),
            layer(arc(12.0, 12.0, 9.0, 3.2, 270.0, 180.0), &GREEN, true),
            layer(vec![Shape::Poly(vec![(13.5, 5.0), (7.5, 13.0), (11.5, 13.0), (10.5, 19.0), (16.5, 11.0), (12.5, 11.0)])], &BODY, false),
        ],
        // X: a gamepad wearing its charge.
        ('X', _) => vec![
            layer(
                vec![
                    r(2.0, 6.0, 22.0, 16.0, 5.0),
                    Shape::Rot(Rect { x0: 2.5, y0: 10.0, x1: 9.0, y1: 21.0, r: 3.2 }, 0.45, 5.75, 15.5),
                    Shape::Rot(Rect { x0: 15.0, y0: 10.0, x1: 21.5, y1: 21.0, r: 3.2 }, -0.45, 18.25, 15.5),
                ],
                &DEEP,
                true,
            ),
            layer(vec![r(5.0, 10.0, 9.5, 11.5, 0.5), r(6.5, 8.5, 8.0, 13.0, 0.5)], &WHITE, false),
            layer(vec![r(15.0, 8.5, 17.0, 10.5, 1.0), r(17.0, 10.5, 19.0, 12.5, 1.0)], &WHITE, false),
            faint(vec![r(9.5, 14.0, 14.5, 15.5, 0.75)], &WHITE, 0.35),
            layer(vec![r(9.5, 14.0, 13.0, 15.5, 0.75)], &GREEN, false),
        ],
        // W: a device sending waves both ways.
        ('W', _) => vec![
            layer(
                arc(12.0, 12.0, 6.0, 2.2, 140.0, 220.0).into_iter().chain(arc(12.0, 12.0, 6.0, 2.2, 320.0, 40.0)).collect(),
                &BODY,
                false,
            ),
            faint(
                arc(12.0, 12.0, 10.0, 2.2, 145.0, 215.0).into_iter().chain(arc(12.0, 12.0, 10.0, 2.2, 325.0, 35.0)).collect(),
                &BODY,
                0.6,
            ),
            layer(vec![r(9.5, 6.0, 14.5, 18.0, 2.5)], &GREEN, true),
            faint(vec![r(10.5, 7.0, 13.5, 11.0, 1.5)], &WHITE, 0.45),
        ],
        // V: a tilted cell, charged part green.
        ('V', _) => {
            let t = -PI / 4.0;
            vec![
                layer(vec![Shape::Rot(Rect { x0: 10.0, y0: 1.0, x1: 14.0, y1: 4.0, r: 1.0 }, t, 12.0, 12.0)], &DARK, false),
                layer(vec![Shape::Rot(Rect { x0: 7.0, y0: 3.0, x1: 17.0, y1: 22.0, r: 3.0 }, t, 12.0, 12.0)], &BODY, true),
                layer(vec![Shape::Rot(Rect { x0: 7.0, y0: 11.0, x1: 17.0, y1: 22.0, r: 3.0 }, t, 12.0, 12.0)], &GREEN, false),
                faint(vec![Shape::Rot(Rect { x0: 8.5, y0: 4.5, x1: 10.0, y1: 20.5, r: 0.75 }, t, 12.0, 12.0)], &WHITE, 0.45),
            ]
        }
        // M: devices together: a headset behind, a mouse in front.
        ('M', _) => vec![
            layer(arc(10.0, 11.0, 7.0, 2.2, 180.0, 359.99), &DEEP, false),
            layer(vec![r(2.0, 10.0, 6.5, 18.0, 2.0), r(13.5, 10.0, 18.0, 18.0, 2.0)], &DEEP, true),
            Layer {
                shapes: vec![r(12.5, 8.0, 22.5, 23.0, 5.0)],
                fill: &WHITE,
                shadow: Some((0.6, 1.0, 0.35)),
                alpha: 1.0,
                holes: vec![r(17.0, 10.0, 18.0, 14.0, 0.5)],
            },
        ],
        // K: a gear with a level bar through it ("Gear" + "Bar").
        ('K', _) => {
            let mut teeth: Vec<Shape> = (0..8)
                .map(|i| Shape::Rot(Rect { x0: 10.0, y0: 1.5, x1: 14.0, y1: 6.0, r: 1.0 }, i as f32 * PI / 4.0 + PI / 8.0, 12.0, 12.0))
                .collect();
            teeth.push(r(4.0, 4.0, 20.0, 20.0, 8.0));
            vec![
                Layer { shapes: teeth, fill: &TEAL, shadow: Some((0.5, 0.8, 0.25)), alpha: 1.0, holes: vec![r(1.0, 9.0, 23.0, 15.0, 3.0)] },
                Layer {
                    shapes: vec![r(1.5, 9.5, 22.5, 14.5, 2.5)],
                    fill: &WHITE,
                    shadow: Some((0.5, 0.8, 0.25)),
                    alpha: 1.0,
                    holes: vec![r(4.0, 11.0, 20.0, 13.0, 1.0)],
                },
                layer(vec![r(4.0, 11.0, 15.0, 13.0, 1.0)], &GREEN, false),
            ]
        }
        // J: a G drawn as a level arc with its bar.
        ('J', _) => {
            vec![faint(arc(12.0, 12.0, 8.5, 4.0, 0.0, 315.0), &BODY, 1.0), layer(vec![r(12.0, 10.0, 22.5, 14.0, 1.5)], &GREEN, false)]
        }
        // P: the app in miniature: a taskbar strip with a device and its battery.
        ('P', _) => vec![
            layer(vec![r(1.0, 5.0, 23.0, 19.0, 4.0)], &DARK, true),
            Layer {
                shapes: vec![r(4.0, 8.0, 9.0, 16.0, 2.5)],
                fill: &WHITE,
                shadow: None,
                alpha: 1.0,
                holes: vec![r(6.25, 9.5, 6.75, 11.5, 0.25)],
            },
            Layer {
                shapes: vec![r(11.0, 9.5, 19.0, 14.5, 1.5), r(18.5, 11.0, 20.5, 13.0, 0.5)],
                fill: &WHITE,
                shadow: None,
                alpha: 1.0,
                holes: vec![r(12.0, 10.5, 18.0, 13.5, 0.8)],
            },
            layer(vec![r(12.5, 11.0, 16.5, 13.0, 0.5)], &GREEN, false),
        ],
        _ => unreachable!(),
    }
}

/// A layer with its bounding box (x0, y0, x1, y1) after scaling.
type PlacedLayer = (Layer, (f32, f32, f32, f32));

fn sample(layers: &[PlacedLayer], k: f32, x: f32, y: f32) -> Rgba {
    let mut px = Rgba(0.0, 0.0, 0.0, 0.0);
    for (layer, (x0, y0, _x1, y1)) in layers {
        let sdf = |x: f32, y: f32| {
            let body = layer.shapes.iter().map(|s| s.sdf(x, y)).fold(f32::MAX, f32::min);
            let hole = layer.holes.iter().map(|s| s.sdf(x, y)).fold(f32::MAX, f32::min);
            body.max(-hole)
        };
        if let Some((dy, blur, a)) = layer.shadow {
            px = soft(px, sdf(x, y - (dy * k).max(0.5)), (blur * k).max(0.8), a, [0.0, 0.05, 0.2]);
        }
        if sdf(x, y) <= 0.0 {
            let t = along(x, y, *x0, *y0, x0 + (y1 - y0) * 0.25, *y1);
            px = over(px, gradient(layer.fill, t), layer.alpha);
        }
    }
    px
}

pub fn render(variant: char, size: u32) -> Vec<u8> {
    // Hand-placed for the taskbar sizes; larger ones scale the 24 px drawing.
    let hand = "ABCGLH47".contains(variant);
    let snapped = false;
    // Larger sizes scale the full 24-unit drawing ('4' keeps its small cut for 16-24 px only).
    let (grid, k) = match size {
        16 | 20 | 24 if hand => (size, 1.0),
        _ => (if variant == '4' || variant == '7' { 0 } else { 24 }, size as f32 / 24.0),
    };
    let (grid, k) = if snapped { (size.clamp(16, 24), size as f32 / 24.0) } else { (grid, k) };
    let layers: Vec<PlacedLayer> = scene(variant, grid)
        .into_iter()
        .map(|mut l| {
            l.shapes = l.shapes.iter().map(|s| s.scale(k)).collect();
            l.holes = l.holes.iter().map(|s| s.scale(k)).collect();
            let b = l
                .shapes
                .iter()
                .map(|s| s.bounds())
                .fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
            (l, b)
        })
        .collect();
    let n = 8;
    // The fan ('4') is drawn larger than the frame; fit it inside with a margin: scale it about
    // its middle (12, 12.55: the solid part's centre) and centre that in the icon.
    let (fit, mid) = if variant == '4' && size > 24 {
        (0.86, 12.55)
    } else if variant == '7' && size > 24 {
        (0.94, 12.0)
    } else {
        (1.0, 12.0)
    };
    let fk = size as f32 / 24.0;
    let to_design = |x: f32, y: f32| ((x - 12.0 * fk) / fit + 12.0 * fk, (y - 12.0 * fk) / fit + mid * fk);
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..n {
                for sx in 0..n {
                    let (x, y) = to_design(px as f32 + (sx as f32 + 0.5) / n as f32, py as f32 + (sy as f32 + 0.5) / n as f32);
                    let c = sample(&layers, k, x, y);
                    acc[0] += c.0;
                    acc[1] += c.1;
                    acc[2] += c.2;
                    acc[3] += c.3;
                }
            }
            let kk = (n * n) as f32;
            let a = acc[3] / kk;
            let i = ((py * size + px) * 4) as usize;
            if a > 0.0 {
                for c in 0..3 {
                    out[i + c] = ((acc[c] / kk / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                out[i + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    out
}

/// The fan ('4') on a rounded plate: `plate` 'N' navy, 'C' graphite, 'W' light. The fan is the
/// pixel-drawn one where a size has it (the plate's inside at 24 px is the 20 px fan).
pub fn plated(plate: char, size: u32) -> Vec<u8> {
    let (top, bottom, edge, edge_alpha): (u32, u32, u32, f32) = match plate {
        'N' => (0x24418F, 0x101F52, 0x6A8BE0, 0.0),
        'C' => (0x3B3F47, 0x1E2026, 0x8A909C, 0.45),
        _ => (0xFFFFFF, 0xE6EBF2, 0x9AA4B2, 0.55),
    };
    let f = size as f32;
    let margin = if size <= 24 { 1.0 } else { f / 24.0 };
    let radius = f * 5.0 / 24.0;
    let plate_rect = Rect { x0: margin, y0: margin, x1: f - margin, y1: f - margin, r: radius };
    let n = 8;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let (mut fill, mut ring) = (0.0f32, 0.0f32);
            for sy in 0..n {
                for sx in 0..n {
                    let (x, y) = (px as f32 + (sx as f32 + 0.5) / n as f32, py as f32 + (sy as f32 + 0.5) / n as f32);
                    let d = plate_rect.sdf(x, y);
                    if d <= 0.0 {
                        fill += 1.0;
                        if d > -1.0 {
                            ring += 1.0;
                        }
                    }
                }
            }
            let k = (n * n) as f32;
            let (a, ring) = (fill / k, ring / k);
            if a > 0.0 {
                let t = py as f32 / f;
                let c = gradient(&[(0.0, top), (1.0, bottom)], t);
                let e = hex(edge);
                let w = if a > 0.0 { (ring / a) * edge_alpha } else { 0.0 };
                let i = ((py * size + px) * 4) as usize;
                for ch in 0..3 {
                    out[i + ch] = ((c[ch] * (1.0 - w) + e[ch] * w).clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                out[i + 3] = (a * 255.0).round() as u8;
            }
        }
    }
    // The fan inside, centred.
    let inner = match size {
        16 => 12,
        20 => 16,
        24 => 20,
        _ => (f * 0.8).round() as u32,
    };
    let fan = render('4', inner);
    let off = (size - inner) / 2;
    for y in 0..inner {
        for x in 0..inner {
            let si = ((y * inner + x) * 4) as usize;
            let a = fan[si + 3] as f32 / 255.0;
            if a == 0.0 {
                continue;
            }
            let di = (((y + off) * size + x + off) * 4) as usize;
            let da = out[di + 3] as f32 / 255.0;
            let oa = a + da * (1.0 - a);
            for ch in 0..3 {
                let c = (fan[si + ch] as f32 * a + out[di + ch] as f32 * da * (1.0 - a)) / oa.max(1e-6);
                out[di + ch] = c.round() as u8;
            }
            out[di + 3] = (oa * 255.0).round() as u8;
        }
    }
    out
}

/// One row per icon (now, A, B, C): on a dark and a light taskbar, 16/20/24/32/48 at 1x, then
/// 24 px zoomed 8x, then 256.
pub fn sheet(path: &str) {
    let rows: Vec<Box<dyn Fn(u32) -> Vec<u8>>> = vec![Box::new(|s| plated('N', s)), Box::new(|s| render('7', s))];
    let small = [16u32, 20, 24, 30, 36, 48];
    let pad = 16u32;
    let half = small.iter().map(|s| s + pad).sum::<u32>() + pad + 24 * 8 + pad;
    let width = half * 2 + 256 + pad;
    let row_h = 256 + pad;
    let height = row_h * rows.len() as u32;
    let mut img = vec![0u8; (width * height * 4) as usize];
    let put = |img: &mut Vec<u8>, px: &[u8], s: u32, z: u32, ox: u32, oy: u32| {
        for y in 0..s * z {
            for x in 0..s * z {
                let si = (((y / z) * s + x / z) * 4) as usize;
                let a = px[si + 3] as f32 / 255.0;
                let di = (((oy + y) * width + ox + x) * 4) as usize;
                for c in 0..3 {
                    img[di + c] = (px[si + c] as f32 * a + img[di + c] as f32 * (1.0 - a)).round() as u8;
                }
            }
        }
    };
    for y in 0..height {
        for x in 0..width {
            let bg: [u8; 3] = if x < half {
                [28, 28, 28]
            } else if x < half * 2 {
                [238, 238, 238]
            } else {
                [200, 200, 200]
            };
            let i = ((y * width + x) * 4) as usize;
            img[i..i + 4].copy_from_slice(&[bg[0], bg[1], bg[2], 255]);
        }
    }
    for (ri, f) in rows.iter().enumerate() {
        let oy = ri as u32 * row_h + pad / 2;
        for side in 0..2 {
            let mut x = side * half + pad;
            for &s in &small {
                put(&mut img, &f(s), s, 1, x, oy + 120 - s / 2);
                x += s + pad;
            }
            put(&mut img, &f(24), 24, 8, x, oy + 120 - 96);
        }
        put(&mut img, &f(256), 256, 1, half * 2, oy);
    }
    std::fs::write(path, png_rect(width, height, &img)).unwrap();
}
