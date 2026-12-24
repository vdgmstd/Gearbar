//! The WinUI slider, and one whose track is the colour wheel.
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;

use gearbar::lighting;

use crate::dpi;
use crate::fluent::{fill_round, on_surface, outline_round};

/// Logical (96 DPI) size of the thumb, and the room around it that still takes clicks.
const THUMB: i32 = 20;
const AROUND: i32 = 4;

/// Where a slider is and how it looks right now.
#[derive(Clone, Copy)]
pub struct Slider {
    /// The ends of its track (`track`) and its middle line.
    pub left: i32,
    pub right: i32,
    pub center: i32,
    /// The colour it lies on.
    pub surface: u32,
    pub hover: Option<RECT>,
    pub dragged: bool,
    pub dpi: i32,
}

/// The ends of a slider's track between `start` and `right` (its thumb stays inside them).
pub fn track(start: i32, right: i32, dpi: i32) -> (i32, i32) {
    let thumb = dpi::scaled(THUMB, dpi);
    (start + thumb / 2, right - thumb / 2)
}

/// The value (0-`most`) for the pointer at `x`.
pub fn value_at(x: i32, (left, right): (i32, i32), most: i32) -> i32 {
    ((x - left).clamp(0, right - left) * most + (right - left) / 2) / (right - left).max(1)
}

impl Slider {
    fn s(&self, value: i32) -> i32 {
        dpi::scaled(value, self.dpi)
    }

    /// Where `value` of `most` is on the track.
    pub fn x_of(&self, value: i32, most: i32) -> i32 {
        self.left + (self.right - self.left) * value / most
    }

    /// The area that takes the pointer.
    pub fn area(&self) -> RECT {
        let (half, around) = (self.s(THUMB) / 2, self.s(AROUND));
        RECT { left: self.left - half, top: self.center - half - around, right: self.right + half, bottom: self.center + half + around }
    }

    fn line(&self, left: i32, right: i32, height: i32) -> RECT {
        let top = self.center - height / 2;
        RECT { left: left - height / 2, top, right: right + height / 2, bottom: top + height }
    }

    /// A track with its part up to `x` in the accent colour and a thumb there. Returns its area.
    pub fn draw(&self, hdc: HDC, x: i32) -> RECT {
        let accent = crate::theme::chrome_accent().0;
        let height = self.s(4);
        let line = self.line(self.left, self.right, height);
        fill_round(hdc, line, height / 2, on_surface(crate::theme::get().divider, self.surface));
        fill_round(hdc, RECT { right: x, ..line }, height / 2, accent);
        self.draw_thumb(hdc, x, accent)
    }

    /// One that cannot be used now.
    pub fn draw_idle(&self, hdc: HDC, x: i32) {
        let height = self.s(4);
        let palette = crate::theme::get();
        fill_round(hdc, self.line(self.left, self.right, height), height / 2, on_surface(palette.divider, self.surface));
        let size = self.s(12);
        let top = self.center - size / 2;
        let dot = RECT { left: x - size / 2, top, right: x - size / 2 + size, bottom: top + size };
        fill_round(hdc, dot, size / 2, on_surface(palette.text_muted, self.surface));
    }

    /// The colour wheel as the track, with a thumb at `hue` in `color`. Between two of its six pure
    /// colours only one channel changes, so six gradients draw it exactly.
    pub fn draw_hue(&self, hdc: HDC, hue: i32, color: u32) -> RECT {
        // Red at both ends, rounded like the other sliders' tracks.
        let line = self.line(self.left, self.right, self.s(8) / 2 * 2);
        fill_round(hdc, line, (line.bottom - line.top) / 2, lighting::hue_color(0));
        let corner = |step: i32, y: i32| {
            let [r, g, b] = [0, 8, 16].map(|shift| ((lighting::hue_color(step as u16 * 60) >> shift & 0xFF) as u16) << 8);
            TRIVERTEX { x: self.left + (self.right - self.left) * step / 6, y, Red: r, Green: g, Blue: b, Alpha: 0 }
        };
        for step in 0..6 {
            let corners = [corner(step, line.top), corner(step + 1, line.bottom)];
            let mesh = GRADIENT_RECT { UpperLeft: 0, LowerRight: 1 };
            unsafe {
                let _ = GradientFill(hdc, &corners, &raw const mesh as *const _, 1, GRADIENT_FILL_RECT_H);
            }
        }
        self.draw_thumb(hdc, self.x_of(hue, 359), color)
    }

    /// A ring in the control colour around a dot in `color` that grows under the pointer and while
    /// dragged.
    fn draw_thumb(&self, hdc: HDC, x: i32, color: u32) -> RECT {
        let palette = crate::theme::get();
        let area = self.area();
        let around = |size: i32| {
            let (left, top) = (x - size / 2, self.center - size / 2);
            RECT { left, top, right: left + size, bottom: top + size }
        };
        let (card, ring) = (on_surface(palette.card_hover, self.surface), on_surface(palette.divider, self.surface));
        outline_round(hdc, around(self.s(THUMB)), self.s(THUMB) / 2, card, ring);
        let dot = self.s(if self.hover == Some(area) || self.dragged { 14 } else { 12 });
        fill_round(hdc, around(dot), dot / 2, color);
        area
    }
}
