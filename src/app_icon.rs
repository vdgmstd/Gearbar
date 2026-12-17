//! Brand app icon from embedded `GearBar.ico` (resource id 1).
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DrawIconEx, HICON, ICON_BIG, ICON_SMALL, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadIconW, LoadImageW,
    SendMessageW, WM_SETICON,
};
use windows::core::PCWSTR;

/// Resource id of the brand icon (`1 ICON …` in `res/resources.rs`).
const BRAND_ICON: u16 = 1;

/// `MAKEINTRESOURCEW`: an integer resource id passed where Windows expects a name. This is not a
/// pointer to anything, so it must keep the exact value (`ptr::dangling` would turn 1 into 2).
fn resource_id(id: u16) -> PCWSTR {
    PCWSTR(usize::from(id) as *const u16)
}

/// Load the GearBar brand icon embedded via `res/resources.rs` (`1 ICON …`).
pub fn load() -> HICON {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(instance.into()), resource_id(BRAND_ICON), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED)
            .ok()
            .map(|handle| HICON(handle.0))
            .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
            .unwrap_or_default()
    }
}

/// Load brand icon at an exact pixel size (preferred for crisp DPI-scaled header marks).
pub fn load_sized(size: i32) -> HICON {
    if size <= 0 {
        return HICON::default();
    }
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(instance.into()), resource_id(BRAND_ICON), IMAGE_ICON, size, size, LR_SHARED)
            .ok()
            .map(|handle| HICON(handle.0))
            .unwrap_or_else(load)
    }
}

/// Draw the tray/app brand icon into `hdc` at `(x, y)` sized to `size`×`size` pixels.
pub fn draw(hdc: HDC, x: i32, y: i32, size: i32) {
    if size <= 0 {
        return;
    }
    let icon = load_sized(size);
    if icon.is_invalid() {
        return;
    }
    unsafe {
        let _ = DrawIconEx(hdc, x, y, icon, size, size, 0, None, DI_NORMAL);
    }
}

/// Apply brand icons to an HWND (taskbar / Alt+Tab / owned-window chrome).
pub fn apply_to_window(window: HWND) {
    let icon = load();
    if icon.is_invalid() {
        return;
    }
    unsafe {
        let _ = SendMessageW(window, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon.0 as isize)));
        let _ = SendMessageW(window, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(icon.0 as isize)));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn brand_icon_is_resource_one() {
        assert_eq!(super::resource_id(super::BRAND_ICON).0 as usize, 1);
    }
}
