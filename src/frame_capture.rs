//! Test helper: records what the compositor actually puts on screen (Desktop Duplication), frame
//! by frame, for a rectangle of the screen, so the tests can see a window jump between frames.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIResource,
};
use windows::core::Interface;

/// One composed frame of the rectangle: grey levels, row by row, `width` wide.
pub struct Frame {
    pub at: Instant,
    pub width: usize,
    pub grey: Vec<u8>,
}

impl Frame {
    pub fn at(&self, x: usize, y: usize) -> u8 {
        self.grey[y * self.width + x]
    }
}

/// Records `area` (screen pixels) on its own thread until `stop` is set.
pub fn record(area: RECT, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<Result<Vec<Frame>, String>> {
    std::thread::spawn(move || unsafe { record_now(area, &stop) })
}

unsafe fn record_now(area: RECT, stop: &AtomicBool) -> Result<Vec<Frame>, String> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
        // The output (and its adapter) the rectangle is on.
        let mut found = None;
        let mut a = 0;
        'search: while let Ok(adapter) = factory.EnumAdapters1(a) {
            a += 1;
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                o += 1;
                let desc = output.GetDesc().map_err(|e| e.to_string())?;
                let r = desc.DesktopCoordinates;
                if area.left >= r.left && area.top >= r.top && area.right <= r.right && area.bottom <= r.bottom {
                    found = Some((adapter.cast::<IDXGIAdapter>().map_err(|e| e.to_string())?, output, r));
                    break 'search;
                }
            }
        }
        let (adapter, output, desktop) = found.ok_or("no output holds the area")?;
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|e| e.to_string())?;
        let (device, context) = (device.ok_or("no device")?, context.ok_or("no context")?);
        let duplication = output.cast::<IDXGIOutput1>().map_err(|e| e.to_string())?.DuplicateOutput(&device).map_err(|e| e.to_string())?;
        let (width, height) = ((area.right - area.left) as u32, (area.bottom - area.top) as u32);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&desc, None, Some(&mut staging)).map_err(|e| e.to_string())?;
        let staging = staging.ok_or("no staging texture")?;
        let source = D3D11_BOX {
            left: (area.left - desktop.left) as u32,
            top: (area.top - desktop.top) as u32,
            front: 0,
            right: (area.right - desktop.left) as u32,
            bottom: (area.bottom - desktop.top) as u32,
            back: 1,
        };
        let mut frames = Vec::new();
        while !stop.load(Ordering::Acquire) {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            if duplication.AcquireNextFrame(50, &mut info, &mut resource).is_err() {
                continue;
            }
            let at = Instant::now();
            if info.LastPresentTime != 0
                && let Some(texture) = resource.and_then(|r| r.cast::<ID3D11Texture2D>().ok())
            {
                context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&source));
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                if context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_ok() {
                    let mut grey = Vec::with_capacity((width * height) as usize);
                    for y in 0..height as usize {
                        let row =
                            std::slice::from_raw_parts((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), width as usize * 4);
                        grey.extend(row.as_chunks::<4>().0.iter().map(|p| ((p[0] as u32 + 5 * p[1] as u32 + 2 * p[2] as u32) / 8) as u8));
                    }
                    context.Unmap(&staging, 0);
                    frames.push(Frame { at, width: width as usize, grey });
                }
            }
            let _ = duplication.ReleaseFrame();
        }
        Ok(frames)
    }
}

/// Writes frames side by side as a greyscale BMP, to look at.
pub fn save_strip(path: &std::path::Path, frames: &[&Frame], height: usize) {
    let Some(first) = frames.first() else { return };
    let (w, h) = (first.width * frames.len() + 4 * frames.len(), height);
    let stride = (w * 3 + 3) & !3;
    let mut data = vec![0u8; 54 + stride * h];
    data[0..2].copy_from_slice(b"BM");
    let total = data.len() as u32;
    data[2..6].copy_from_slice(&total.to_le_bytes());
    data[10..14].copy_from_slice(&54u32.to_le_bytes());
    data[14..18].copy_from_slice(&40u32.to_le_bytes());
    data[18..22].copy_from_slice(&(w as i32).to_le_bytes());
    data[22..26].copy_from_slice(&(-(h as i32)).to_le_bytes());
    data[26..28].copy_from_slice(&1u16.to_le_bytes());
    data[28..30].copy_from_slice(&24u16.to_le_bytes());
    for (i, frame) in frames.iter().enumerate() {
        let left = i * (first.width + 4);
        for y in 0..h {
            for x in 0..frame.width {
                let v = frame.at(x, y);
                let at = 54 + y * stride + (left + x) * 3;
                data[at..at + 3].copy_from_slice(&[v, v, v]);
            }
            let at = 54 + y * stride + (left + frame.width) * 3;
            data[at..at + 12].copy_from_slice(&[0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255]);
        }
    }
    let _ = std::fs::write(path, data);
}

/// A colour screenshot of `area` (GDI, layered windows included) saved as a BMP.
pub fn snapshot(path: &std::path::Path, area: RECT) {
    use windows::Win32::Graphics::Gdi::*;
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
        let old = SelectObject(memory, bitmap.into());
        let _ = BitBlt(memory, 0, 0, w, h, Some(screen), area.left, area.top, SRCCOPY | CAPTUREBLT);
        let pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        let stride = ((w * 3 + 3) & !3) as usize;
        let mut data = vec![0u8; 54 + stride * h as usize];
        let total = data.len() as u32;
        data[0..2].copy_from_slice(b"BM");
        data[2..6].copy_from_slice(&total.to_le_bytes());
        data[10..14].copy_from_slice(&54u32.to_le_bytes());
        data[14..18].copy_from_slice(&40u32.to_le_bytes());
        data[18..22].copy_from_slice(&w.to_le_bytes());
        data[22..26].copy_from_slice(&(-h).to_le_bytes());
        data[26..28].copy_from_slice(&1u16.to_le_bytes());
        data[28..30].copy_from_slice(&24u16.to_le_bytes());
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = (y * w as usize + x) * 4;
                let at = 54 + y * stride + x * 3;
                data[at..at + 3].copy_from_slice(&pixels[p..p + 3]);
            }
        }
        let _ = std::fs::write(path, data);
        let _ = SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(None, screen);
    }
}
