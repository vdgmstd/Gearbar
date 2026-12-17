//! GearBar app icon (res/GearBar.ico): a fan of device cards (a gamepad in front with its charge, a
//! headset and a keyboard behind) filling the square, in the Windows 11 app-icon style. The design
//! is in src/variants.rs ('7').
//! Run: cargo run --release -- ../../res/GearBar.ico preview.png
use std::f32::consts::PI;

mod variants;

#[derive(Clone, Copy)]
struct Rect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: f32,
}

impl Rect {
    fn sdf(&self, x: f32, y: f32) -> f32 {
        let cx = (self.x0 + self.x1) / 2.0;
        let cy = (self.y0 + self.y1) / 2.0;
        let hx = (self.x1 - self.x0) / 2.0 - self.r;
        let hy = (self.y1 - self.y0) / 2.0 - self.r;
        let qx = (x - cx).abs() - hx;
        let qy = (y - cy).abs() - hy;
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - self.r
    }
    fn scale(&self, k: f32) -> Rect {
        Rect { x0: self.x0 * k, y0: self.y0 * k, x1: self.x1 * k, y1: self.y1 * k, r: self.r * k }
    }
}

#[derive(Clone, Copy)]
struct Arc {
    cx: f32,
    cy: f32,
    r: f32,
    w: f32,
    a0: f32,
    a1: f32,
}

impl Arc {
    fn sdf(&self, x: f32, y: f32) -> f32 {
        let dx = x - self.cx;
        let dy = y - self.cy;
        let a = dy.atan2(dx);
        if a >= self.a0 && a <= self.a1 {
            ((dx * dx + dy * dy).sqrt() - self.r).abs() - self.w / 2.0
        } else {
            let e = |t: f32| {
                let px = self.cx + self.r * t.cos();
                let py = self.cy + self.r * t.sin();
                ((x - px).powi(2) + (y - py).powi(2)).sqrt()
            };
            e(self.a0).min(e(self.a1)) - self.w / 2.0
        }
    }
    fn scale(&self, k: f32) -> Arc {
        Arc { cx: self.cx * k, cy: self.cy * k, r: self.r * k, w: self.w * k, ..*self }
    }
}

#[derive(Clone, Copy)]
struct Rgba(f32, f32, f32, f32);

fn hex(c: u32) -> [f32; 3] {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

fn gradient(stops: &[(f32, u32)], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let u = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
            let (a, b) = (hex(c0), hex(c1));
            return [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
        }
    }
    hex(stops.last().unwrap().1)
}

/// Projection of (x, y) on the line from (x0, y0) to (x1, y1), 0..1.
fn along(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    ((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)
}

fn over(dst: Rgba, rgb: [f32; 3], a: f32) -> Rgba {
    // premultiplied
    Rgba(rgb[0] * a + dst.0 * (1.0 - a), rgb[1] * a + dst.1 * (1.0 - a), rgb[2] * a + dst.2 * (1.0 - a), a + dst.3 * (1.0 - a))
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// Windows 11 app icons: flat planes, soft top-to-bottom gradients, elevation shadows between layers.
const BODY: [(f32, u32); 2] = [(0.0, 0x3D9BFF), (1.0, 0x1452CC)];

fn soft(px: Rgba, s: f32, blur: f32, alpha: f32, tint: [f32; 3]) -> Rgba {
    over(px, tint, alpha * (1.0 - smoothstep(-blur, blur, s)))
}

fn png(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Best);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(rgba).unwrap();
    }
    buf
}

fn png_rect(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().unwrap();
        wr.write_image_data(rgba).unwrap();
    }
    buf
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "--variants" {
        variants::sheet(&args[2]);
        return;
    }
    let ico_path = &args[1];
    let preview_path = &args[2];
    let sizes = [16u32, 20, 24, 30, 32, 36, 40, 48, 64, 128, 256];
    // GearBar: the large fan of device cards (src/variants.rs, design '7'), filling the square so
    // it reads at taskbar sizes.
    let images: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&s| (s, variants::render('7', s))).collect();

    // ICO with PNG entries.
    let pngs: Vec<Vec<u8>> = images.iter().map(|(s, px)| png(*s, px)).collect();
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (i, &s) in sizes.iter().enumerate() {
        let b = if s >= 256 { 0 } else { s as u8 };
        ico.extend_from_slice(&[b, b, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(pngs[i].len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += pngs[i].len() as u32;
    }
    for p in &pngs {
        ico.extend_from_slice(p);
    }
    std::fs::write(ico_path, &ico).unwrap();

    // Preview: each size at 1x and 4x (nearest) on light and dark backgrounds.
    let zoom = |s: u32| {
        if s <= 64 {
            4
        } else if s <= 128 {
            2
        } else {
            1
        }
    };
    let pad = 12u32;
    let width: u32 = sizes.iter().map(|&s| s * zoom(s) + s + pad * 2).sum::<u32>() + pad;
    let row = 256 + pad * 2;
    let height = row * 2;
    let mut sheet = vec![0u8; (width * height * 4) as usize];
    for (r, bg) in [(0u32, [243u8, 243, 243]), (1, [32, 32, 32])] {
        for y in r * row..(r + 1) * row {
            for x in 0..width {
                let i = ((y * width + x) * 4) as usize;
                sheet[i..i + 4].copy_from_slice(&[bg[0], bg[1], bg[2], 255]);
            }
        }
        let mut x0 = pad;
        for (s, px) in &images {
            let z = zoom(*s);
            for (scale, ox) in [(1, x0), (z, x0 + s + pad)] {
                for y in 0..s * scale {
                    for x in 0..s * scale {
                        let si = (((y / scale) * s + x / scale) * 4) as usize;
                        let a = px[si + 3] as f32 / 255.0;
                        let di = (((r * row + pad + y) * width + ox + x) * 4) as usize;
                        for c in 0..3 {
                            sheet[di + c] = (px[si + c] as f32 * a + sheet[di + c] as f32 * (1.0 - a)).round() as u8;
                        }
                    }
                }
            }
            x0 += s * z + s + pad * 2;
        }
    }
    std::fs::write(preview_path, png_rect(width, height, &sheet)).unwrap();
    println!("ico {} bytes", ico.len());
    // Where the icon's ink sits, so it can be kept centred (alpha over 1/4, and over 0).
    for (size, px) in &images {
        for limit in [64u8, 0] {
            let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
            for y in 0..*size {
                for x in 0..*size {
                    if px[((y * size + x) * 4 + 3) as usize] > limit {
                        x0 = x0.min(x);
                        y0 = y0.min(y);
                        x1 = x1.max(x);
                        y1 = y1.max(y);
                    }
                }
            }
            println!("{size}px alpha>{limit}: left {x0} right {} top {y0} bottom {}", size - 1 - x1, size - 1 - y1);
        }
    }
}
