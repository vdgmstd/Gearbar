//! UI fonts: the system ones Windows 11 uses. Segoe UI Variable (static Segoe UI on Windows 10)
//! for text and Segoe Fluent Icons (Segoe MDL2 Assets on Windows 10, same codepoints) for icons.

use std::sync::OnceLock;

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, EnumFontFamiliesExW, FIXED, FONT_QUALITY, FW_BOLD, FW_NORMAL,
    FW_SEMIBOLD, GGO_METRICS, GLYPHMETRICS, GetDC, GetGlyphOutlineW, GetOutlineTextMetricsW, GetTextMetricsW, HDC, HFONT, LOGFONTW, MAT2,
    OUT_DEFAULT_PRECIS, OUTLINETEXTMETRICW, ReleaseDC, SelectObject, TEXTMETRICW,
};
use windows::core::{PCWSTR, w};

fn installed(face: &str) -> bool {
    unsafe extern "system" fn found(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, _: LPARAM) -> i32 {
        0 // stop at the first match: EnumFontFamiliesExW then returns 0
    }
    let mut font = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
    for (slot, unit) in font.lfFaceName.iter_mut().zip(face.encode_utf16().take(31)) {
        *slot = unit;
    }
    unsafe {
        let hdc = GetDC(None);
        let result = EnumFontFamiliesExW(hdc, &font, Some(found), LPARAM(0), 0);
        let _ = ReleaseDC(None, hdc);
        result == 0
    }
}

/// Segoe UI Variable ships with Windows 11; Windows 10 has the static Segoe UI.
fn segoe_variable() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| installed("Segoe UI Variable Text"))
}

fn fluent_icons() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| installed("Segoe Fluent Icons"))
}

/// Text face for a CreateFont height: Windows 11 uses the Display optical size for 20 px and up.
fn text_face(height: i32) -> PCWSTR {
    if !segoe_variable() {
        w!("Segoe UI")
    } else if height.abs() >= 20 {
        w!("Segoe UI Variable Display")
    } else {
        w!("Segoe UI Variable Text")
    }
}

fn icon_face() -> PCWSTR {
    if fluent_icons() { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") }
}

/// Distance from a TextOut y to the middle of the selected font's capitals.
pub fn cap_center_offset(hdc: HDC) -> i32 {
    let (ascent, cap) = ascent_and_cap(hdc);
    ascent - (cap + 1) / 2
}

/// Two lines of text (a name over its status, say) placed by their ink: the block from the top of
/// the first line's capitals to the second line's baseline is centred on `center`, with the
/// baselines `pitch` apart. Selects both fonts in turn. Returns the TextOut tops of the two lines
/// and the middle of the first line's capitals (to centre a badge beside it).
pub fn two_lines(hdc: HDC, first: HFONT, second: HFONT, center: i32, pitch: i32) -> (i32, i32, i32) {
    unsafe {
        let _ = SelectObject(hdc, first.into());
        let (first_ascent, first_cap) = ascent_and_cap(hdc);
        let _ = SelectObject(hdc, second.into());
        let (second_ascent, _) = ascent_and_cap(hdc);
        let baseline = center - (first_cap + pitch) / 2 + first_cap;
        (baseline - first_ascent, baseline + pitch - second_ascent, baseline - first_cap / 2)
    }
}

/// The selected font's ascent (TextOut top to baseline) and capital height, in pixels.
pub fn ascent_and_cap(hdc: HDC) -> (i32, i32) {
    unsafe {
        let mut metrics = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut metrics);
        let mut outline = OUTLINETEXTMETRICW::default();
        let size = size_of::<OUTLINETEXTMETRICW>() as u32;
        // The real capital: the ink of "H" above the baseline. Segoe UI Variable's cap-height metric
        // is about 2 px short at 150 %, which left text sitting high next to icons.
        let identity = MAT2 { eM11: FIXED { fract: 0, value: 1 }, eM22: FIXED { fract: 0, value: 1 }, ..Default::default() };
        let mut glyph = GLYPHMETRICS::default();
        let drawn = GetGlyphOutlineW(hdc, u32::from('H'), GGO_METRICS, &mut glyph, 0, None, &identity);
        let cap = if drawn != u32::MAX && glyph.gmptGlyphOrigin.y > 0 {
            glyph.gmptGlyphOrigin.y
        } else if GetOutlineTextMetricsW(hdc, size, Some(&mut outline)) > 0 && outline.otmsCapEmHeight > 0 {
            outline.otmsCapEmHeight as i32
        } else {
            metrics.tmAscent - metrics.tmInternalLeading
        };
        (metrics.tmAscent, cap)
    }
}

/// TextOut y that centres the selected font's capitals on `center`.
pub fn cap_centered_y(hdc: HDC, center: i32) -> i32 {
    center - cap_center_offset(hdc)
}

/// UI text in Segoe UI Variable. `height` is the negative lfHeight CreateFont convention (e.g. `-13`).
pub fn ui(height: i32, weight: i32) -> HFONT {
    ui_quality(height, weight, CLEARTYPE_QUALITY)
}

/// UI text with an explicit GDI quality flag (strip uses antialiased).
pub fn ui_quality(height: i32, weight: i32, quality: FONT_QUALITY) -> HFONT {
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            quality,
            0,
            text_face(height),
        )
    }
}

pub fn ui_regular(height: i32) -> HFONT {
    ui(height, FW_NORMAL.0 as i32)
}

pub fn ui_semibold(height: i32) -> HFONT {
    ui(height, FW_SEMIBOLD.0 as i32)
}

pub fn ui_bold(height: i32) -> HFONT {
    ui(height, FW_BOLD.0 as i32)
}

/// Segoe Fluent Icons (Segoe MDL2 Assets on Windows 10; the same codepoints).
pub fn icons(height: i32) -> HFONT {
    icons_quality(height, CLEARTYPE_QUALITY)
}

pub fn icons_quality(height: i32, quality: FONT_QUALITY) -> HFONT {
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            quality,
            0,
            icon_face(),
        )
    }
}

// Segoe MDL2 Assets codepoints (match the previous working draw path).
pub const WIFI: char = '\u{E701}';
pub const MOUSE: char = '\u{E962}';
pub const KEYBOARD: char = '\u{E765}';
pub const HEADSET: char = '\u{E7F6}';
pub const HEADPHONES: char = '\u{E7F6}';
pub const PENCIL: char = '\u{E70F}';
pub const PEN: char = '\u{E70F}';
pub const EYE: char = '\u{E7B3}';
pub const EYE_SLASH: char = '\u{ED1A}';
pub const PIN: char = '\u{E718}';
pub const PIN_FILL: char = '\u{E840}';
pub const XMARK: char = '\u{E8BB}';
pub const PLUS: char = '\u{E710}';
pub const GEAR: char = '\u{E713}';
pub const ROTATE: char = '\u{E72C}';
pub const CHECK: char = '\u{E73E}';
pub const GAMEPAD: char = '\u{E7FC}';
pub const MOBILE: char = '\u{E8EA}';
pub const MICROPHONE: char = '\u{E720}';
pub const VOLUME: char = '\u{E7F5}';
pub const CHEVRON_DOWN: char = '\u{E70D}';
pub const CHEVRON_UP: char = '\u{E70E}';
pub const CUBE: char = '\u{E83F}';
