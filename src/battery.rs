//! The battery every view draws (taskbar, flyout, hover card), one design for all of them: a
//! body made big enough to hold its level, like Apple's. The charge fills the body; with the level
//! written inside, the glyphs on the charge are cut out of it and the rest drawn in the battery's
//! ink. The charge is graded so its edge never runs through a glyph. Every edge is snapped to
//! whole pixels so the battery stays sharp. While charging the charge turns green and a bolt
//! takes the place of the % (or, without the level, sits alone in the middle).
//!
//! Sizes in 96-dpi px: the body, its outline, the air between the outline and the charge,
//! corner radius and the terminal.

// 26×13: in proportion to the 16 px tray icons, still room for "100%" in the 5×7 digits.
const LEVEL_BODY_W: f32 = 26.0;
const LEVEL_BODY_H: f32 = 13.0;
const LEVEL_STROKE: f32 = 1.0;
const LEVEL_FILL_GAP: f32 = 1.0;
const LEVEL_RADIUS: f32 = 3.5;
const LEVEL_TERMINAL_GAP: f32 = 1.0;
const LEVEL_TERMINAL_W: f32 = 2.0;
const LEVEL_TERMINAL_H: f32 = 5.0;

/// The level's digits: a minimal 7-row pixel font ('#' is ink), drawn a whole number of pixels
/// per dot so it never blurs on low-resolution screens. A dash stands for an unknown level, '+'
/// for the charging bolt.
fn level_glyph(c: char) -> Option<&'static [&'static str]> {
    Some(match c {
        '0' => &[".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        '1' => &[".#", "##", ".#", ".#", ".#", ".#", ".#"],
        '2' => &[".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
        '3' => &[".###.", "#...#", "....#", "..##.", "....#", "#...#", ".###."],
        '4' => &["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."],
        '5' => &["#####", "#....", "####.", "....#", "....#", "#...#", ".###."],
        '6' => &["..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###."],
        '7' => &["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."],
        '8' => &[".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."],
        '9' => &[".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##.."],
        '-' => &["...", "...", "...", "###", "...", "...", "..."],
        '%' => &["##...", "##..#", "...#.", "..#..", ".#...", "#..##", "...##"],
        // Charging: a bolt in place of the % sign.
        '+' => &["...#.", "..##.", ".###.", "#####", ".###.", ".##..", ".#..."],
        // Charging without the level: a larger bolt alone in the middle.
        '*' => &[".....##.", "....##..", "...##...", "..######", "######..", "...##...", "..##....", ".##....."],
        _ => return None,
    })
}

/// Dots a glyph takes: digits all as wide as the widest (tabular, so the text keeps its place as
/// the level changes), others their own width. 100 % is one level, so its narrow 1 makes room
/// for the sign.
fn slot(c: char, glyph: &[&str], percent: i32) -> i32 {
    let width = glyph[0].len() as i32;
    if c.is_ascii_digit() && percent < 100 { width.max(5) } else { width }
}

/// The level battery's geometry in device pixels.
#[derive(Clone, Copy)]
struct LevelGeometry {
    body_w: i32,
    body_h: i32,
    stroke: i32,
    fill_gap: i32,
    radius: f32,
    terminal_gap: i32,
    terminal_w: i32,
    terminal_h: i32,
    /// Pixels per dot of the digit font.
    dot: i32,
}

fn level_geometry(dpi: i32) -> LevelGeometry {
    let k = dpi as f32 / 96.0;
    let px = |value: f32| ((value * k).round() as i32).max(1);
    let body_h = px(LEVEL_BODY_H);
    let mut terminal_h = px(LEVEL_TERMINAL_H);
    // Same parity as the body, so the terminal sits exactly on its middle.
    if (body_h - terminal_h) % 2 != 0 {
        terminal_h += 1;
    }
    let (stroke, fill_gap) = (px(LEVEL_STROKE), px(LEVEL_FILL_GAP));
    // Dots as large as the scale, while the 7 rows keep a dot of fill above and below.
    let fill_h = body_h - 2 * (stroke + fill_gap);
    let nearest = (k.round() as i32).max(1);
    let dot = if 9 * nearest <= fill_h { nearest } else { (k.floor() as i32).max(1) };
    LevelGeometry {
        body_w: px(LEVEL_BODY_W),
        body_h,
        stroke,
        fill_gap,
        radius: LEVEL_RADIUS * k,
        terminal_gap: px(LEVEL_TERMINAL_GAP),
        terminal_w: px(LEVEL_TERMINAL_W),
        terminal_h,
        dot,
    }
}

/// The battery's size (px): its body with the terminal.
pub fn size(dpi: i32) -> (i32, i32) {
    let g = level_geometry(dpi);
    (g.body_w + g.terminal_gap + g.terminal_w, g.body_h)
}

/// Coverage of a rounded rectangle at the pixel centre `(x, y)`.
fn rounded_coverage(x: f32, y: f32, (l, t, r, b): (f32, f32, f32, f32), radius: f32) -> f32 {
    let radius = radius.min((r - l) / 2.0).min((b - t) / 2.0).max(0.0);
    let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
    let qx = (x - cx).abs() - ((r - l) / 2.0 - radius);
    let qy = (y - cy).abs() - ((b - t) / 2.0 - radius);
    let distance = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
}

/// Coverage of the battery for `percent`, `size` large, one per ink: the battery (outline,
/// terminal and the glyphs past the charge) and the charge, which alone takes the level's colour
/// (green while charging). With `level` the level is written inside ("64%", a bolt for the % while
/// charging, a dash when unknown); without it a charging battery shows a larger bolt.
pub struct Masks {
    pub frame: Vec<u8>,
    pub charge: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

pub fn masks(percent: i32, charging: bool, level: bool, dpi: i32) -> Masks {
    let g = level_geometry(dpi);
    let (width, height) = size(dpi);
    let (bw, bh) = (g.body_w as f32, g.body_h as f32);
    let stroke = g.stroke as f32;
    let outer = (0.0, 0.0, bw, bh);
    let inner = (stroke, stroke, bw - stroke, bh - stroke);
    let inset = (g.stroke + g.fill_gap) as f32;
    let fill_box = (inset, inset, bw - inset, bh - inset);
    let fill_right = inset + (bw - 2.0 * inset) * percent.clamp(0, 100) as f32 / 100.0;
    let nub_left = (g.body_w + g.terminal_gap) as f32;
    let nub_top = ((g.body_h - g.terminal_h) / 2) as f32;
    let nub = (nub_left - g.radius, nub_top, nub_left + g.terminal_w as f32, nub_top + g.terminal_h as f32);

    // The digits, centred on the body, then the % sign (a bolt while charging) when it fits in
    // the fill with some air.
    type Glyph = &'static [&'static str];
    let glyphs_of = |text: &str| -> Vec<(char, Glyph)> { text.chars().filter_map(|c| level_glyph(c).map(|glyph| (c, glyph))).collect() };
    let dots =
        |glyphs: &[(char, Glyph)]| glyphs.iter().map(|&(c, glyph)| slot(c, glyph, percent)).sum::<i32>() + (glyphs.len() as i32 - 1).max(0);
    let digits_only = if percent >= 0 { percent.min(100).to_string() } else { "-".to_string() };
    let with_sign = glyphs_of(&format!("{digits_only}{}", if charging { '+' } else { '%' }));
    let room = g.body_w - 2 * (g.stroke + g.fill_gap) - g.dot;
    let glyphs = if !level {
        if charging { glyphs_of("*") } else { Vec::new() }
    } else if percent >= 0 && dots(&with_sign) * g.dot <= room {
        with_sign
    } else {
        glyphs_of(&digits_only)
    };
    let rows = glyphs.iter().map(|(_, glyph)| glyph.len() as i32).max().unwrap_or(7);
    // Where each glyph goes (px, right end exclusive), centred on the body.
    // Digits are tabular (each in a slot as wide as the widest), so the text keeps its place as
    // the level changes and the charge grows steadily; the charge is graded on the slots.
    let slots: Vec<i32> = glyphs.iter().map(|&(c, glyph)| slot(c, glyph, percent) * g.dot).collect();
    let text_w = slots.iter().sum::<i32>() + (slots.len() as i32 - 1).max(0) * g.dot;
    let text_x = (g.body_w - text_w) / 2;
    let text_y = (g.body_h - rows * g.dot) / 2;
    let mut spans = Vec::with_capacity(slots.len());
    let mut left = text_x;
    for w in &slots {
        spans.push((left, left + w));
        left += w + g.dot;
    }
    let (fill_end, split) = graded_fill(fill_right, &spans, percent > 0, g);
    // A split between two glyphs needs a pixel of fill after the first and one of air before the
    // second: one more than the font's 1 px spacing.
    let shift = if split > 0 && split < spans.len() && g.dot < 2 { 1 } else { 0 };
    let mut digits = vec![false; (width * height) as usize];
    for (index, ((_, glyph), (left, right))) in glyphs.iter().zip(&spans).enumerate() {
        // The glyph's ink in the middle of its slot, on whole dots.
        let ink = glyph[0].len() as i32 * g.dot;
        let left = left + (right - left - ink) / 2 / g.dot * g.dot + if index >= split { shift } else { 0 };
        for (row, line) in glyph.iter().enumerate() {
            for (col, cell) in line.bytes().enumerate() {
                if cell != b'#' {
                    continue;
                }
                for dy in 0..g.dot {
                    for dx in 0..g.dot {
                        let px = left + col as i32 * g.dot + dx;
                        let py = text_y + row as i32 * g.dot + dy;
                        if (0..width).contains(&px) && (0..height).contains(&py) {
                            digits[(py * width + px) as usize] = true;
                        }
                    }
                }
            }
        }
    }

    let mut frame = vec![0u8; (width * height) as usize];
    let mut charge = vec![0u8; (width * height) as usize];
    for py in 0..height {
        for px in 0..width {
            let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
            let outline = rounded_coverage(x, y, outer, g.radius) - rounded_coverage(x, y, inner, g.radius - stroke);
            // The terminal tucks under the body's right edge, so only its own rounded end shows.
            let terminal = if x > nub_left { rounded_coverage(x, y, nub, (g.terminal_w as f32 * 0.75).min(g.radius)) } else { 0.0 };
            let fill = if px < fill_end { rounded_coverage(x, y, fill_box, g.radius - inset) } else { 0.0 };
            let index = (py * width + px) as usize;
            // A glyph on the charge is cut out of it, one past it is drawn in the ink.
            let (drawn, charged) = if digits[index] { (1.0 - fill, 0.0) } else { (0.0, fill) };
            frame[index] = (outline.max(terminal).max(drawn) * 255.0).round() as u8;
            charge[index] = (charged * 255.0).round() as u8;
        }
    }
    Masks { frame, charge, width, height }
}

/// The charge's right end (px, exclusive) for the exact `raw` end, and how many glyphs lie on it.
/// Away from the text the charge is the level to the pixel. Where its edge would run through the
/// text, it moves to the nearest place between glyphs (or just before or after the text): every
/// glyph is then wholly cut out of the charge or wholly drawn past it, with a pixel of charge
/// after the last cut-out one and a pixel of air before the first drawn one.
fn graded_fill(raw: f32, spans: &[(i32, i32)], charged: bool, g: LevelGeometry) -> (i32, usize) {
    let inset = g.stroke + g.fill_gap;
    let clamp = |end: i32| end.clamp(inset + i32::from(charged), g.body_w - inset);
    let Some((&(first, _), &(_, last))) = spans.first().zip(spans.last()) else {
        return (clamp(raw.round() as i32), 0);
    };
    let n = spans.len();
    if raw <= (first - 1) as f32 {
        return (clamp(raw.round() as i32).min(first - 1).max(inset + i32::from(charged)), 0);
    }
    if raw >= (last + 1) as f32 {
        return (clamp(raw.round() as i32), n);
    }
    let mut candidates = vec![(first - 1, 0), (last + 1, n)];
    for split in 1..n {
        let end = spans[split - 1].1;
        candidates.push((if g.dot < 2 { end + 1 } else { end + g.dot / 2 }, split));
    }
    let (end, split) =
        candidates.into_iter().min_by(|a, b| (a.0 as f32 - raw).abs().total_cmp(&(b.0 as f32 - raw).abs())).unwrap_or((first - 1, 0));
    (clamp(end), split)
}

/// Draws the battery at `(x, middle)`: the battery in `frame`, the charge in `charge`.
pub fn draw(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    percent: i32,
    charging: bool,
    level: bool,
    x: i32,
    middle: i32,
    dpi: i32,
    frame: windows::Win32::Foundation::COLORREF,
    charge: windows::Win32::Foundation::COLORREF,
) {
    let masks = masks(percent, charging, level, dpi);
    let top = middle - masks.height / 2;
    crate::icons::draw_coverage(hdc, &masks.frame, masks.width, masks.height, x, top, frame);
    crate::icons::draw_coverage(hdc, &masks.charge, masks.width, masks.height, x, top, charge);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The charge's edge never runs through a glyph: every glyph is wholly cut out of the charge
    /// with a pixel of charge after it, or wholly past it with a pixel of air before it.
    #[test]
    fn charge_edge_stays_between_glyphs() {
        for dpi in [96, 120, 144, 192] {
            let g = level_geometry(dpi);
            for sign in ['%', '+'] {
                let inset = (g.stroke + g.fill_gap) as f32;
                let mut last_end = 0;
                for percent in 1..=100 {
                    // The level's own text, laid out as the mask does.
                    let glyphs: Vec<(char, &[&str])> =
                        format!("{percent}{sign}").chars().filter_map(|c| level_glyph(c).map(|glyph| (c, glyph))).collect();
                    let slots: Vec<i32> = glyphs.iter().map(|&(c, glyph)| slot(c, glyph, percent) * g.dot).collect();
                    let text_w = slots.iter().sum::<i32>() + (slots.len() as i32 - 1) * g.dot;
                    let mut left = (g.body_w - text_w) / 2;
                    let spans: Vec<(i32, i32)> = slots
                        .iter()
                        .map(|w| {
                            let span = (left, left + w);
                            left += w + g.dot;
                            span
                        })
                        .collect();
                    if (text_w as f32) > g.body_w as f32 - 2.0 * inset - g.dot as f32 {
                        continue; // shown without the sign
                    }
                    let raw = inset + (g.body_w as f32 - 2.0 * inset) * percent as f32 / 100.0;
                    let (end, split) = graded_fill(raw, &spans, true, g);
                    let shift = if split > 0 && split < spans.len() && g.dot < 2 { 1 } else { 0 };
                    for (index, &(l, r)) in spans.iter().enumerate() {
                        if index < split {
                            assert!(r < end, "{dpi} dpi {percent}%: glyph {index} needs charge after it");
                        } else {
                            assert!(l + shift > end, "{dpi} dpi {percent}%: glyph {index} needs air before it");
                        }
                    }
                    // Only where the number gains a digit may the text's new place move the edge.
                    if ![10, 100].contains(&percent) {
                        assert!(
                            end >= last_end,
                            "{dpi} dpi {sign} {percent}%: the charge never shrinks as the level grows ({last_end} -> {end})"
                        );
                    }
                    assert!((end as f32 - raw).abs() <= 4.0 * g.dot as f32, "{dpi} dpi {percent}%: {end} is close to {raw}");
                    last_end = end;
                }
            }
        }
    }
}
