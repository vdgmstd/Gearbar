//! Test helper: draw a window's contents into a bitmap, optionally saved to look at the layout.
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HDC, SelectObject,
};

/// Draws `draw` into a `width`×`height` 32-bit bitmap the way the popups paint. With
/// GEARBAR_RENDER_DIR set, the picture is written there as `<name>.bmp` to inspect the layout.
/// Writes top-down 32-bit `pixels` as `<name>.bmp` into GEARBAR_RENDER_DIR (when set).
pub fn save(name: &str, width: i32, height: i32, pixels: &[u8]) {
    let Some(dir) = std::env::var_os("GEARBAR_RENDER_DIR") else { return };
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut file = Vec::new();
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&54u32.to_le_bytes());
    file.extend_from_slice(unsafe { std::slice::from_raw_parts((&header as *const BITMAPINFOHEADER).cast::<u8>(), 40) });
    file.extend_from_slice(pixels);
    std::fs::write(std::path::Path::new(&dir).join(format!("{name}.bmp")), file).unwrap();
}

pub fn render_to(name: &str, width: i32, height: i32, draw: impl FnOnce(HDC, RECT)) {
    unsafe {
        let memory = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let previous = SelectObject(memory, bitmap.into());
        draw(memory, RECT { left: 0, top: 0, right: width, bottom: height });
        if let Some(dir) = std::env::var_os("GEARBAR_RENDER_DIR") {
            let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize);
            let mut file = Vec::new();
            file.extend_from_slice(b"BM");
            file.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
            file.extend_from_slice(&[0; 4]);
            file.extend_from_slice(&54u32.to_le_bytes());
            file.extend_from_slice(std::slice::from_raw_parts((&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(), 40));
            file.extend_from_slice(pixels);
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.bmp")), file).unwrap();
        }
        SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
    }
}
