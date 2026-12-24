//! The material behind GearBar's windows: the acrylic of Windows' own flyouts (quick settings,
//! calendar), made the way they make it. The blurred desktop keeps its colours at half strength,
//! but nearly all of its brightness is replaced by that of the tint, so a panel looks the same over
//! a white page and over a dark desktop. No DWM backdrop does that, so it is composed here, with
//! WinUI's published recipe (microsoft-ui-xaml, MIT, AcrylicBrush): blur, a "luminosity" blend, a
//! "colour" blend, a trace of noise. Compared with quick settings over ten backdrops in both
//! themes, it is within three of 255 levels.
//!
//! The content's window cannot hold it (its picture lies below composed visuals), so a second
//! window right behind carries it and follows the first: place, size, order, opacity, end.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::{COLORREF, E_BOUNDS, E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{CLSID_D2D1Blend, CLSID_D2D1Flood};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_USE_HOSTBACKDROPBRUSH, DwmGetWindowAttribute, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, GWL_EXSTYLE, GetClientRect,
    GetWindowLongPtrW, IsWindowVisible, LWA_ALPHA, OBJID_WINDOW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT, WM_NCDESTROY,
    WM_WINDOWPOSCHANGED, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, Result, h, implement, w};
use windows_numerics::Vector2;

/// The recipe of a theme (WinUI's DesktopAcrylicKind.Base).
struct Recipe {
    tint: [u8; 3],
    tint_opacity: f32,
    luminosity: f32,
}

const DARK: Recipe = Recipe { tint: [0x20; 3], tint_opacity: 0.5, luminosity: 0.96 };
const LIGHT: Recipe = Recipe { tint: [0xF3; 3], tint_opacity: 0.0, luminosity: 0.9 };
/// WinUI's noise texture, 2 % of a grain around mid grey, without the grain.
const NOISE: Color = Color { A: 5, R: 0x80, G: 0x80, B: 0x80 };
/// Corners of Windows 11 windows (96-dpi px).
const CORNER: i32 = 8;

/// A Direct2D effect as the compositor takes it: its id, properties by index and inputs.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id: GUID,
    properties: Vec<IPropertyValue>,
    sources: Vec<IGraphicsEffectSource>,
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    // Only asked for properties that are animated by name.
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.properties.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        self.properties.get(index as usize).cloned().ok_or_else(|| E_BOUNDS.into())
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources.get(index as usize).cloned().ok_or_else(|| E_BOUNDS.into())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}

fn flood([r, g, b]: [u8; 3], opacity: f32) -> Result<IGraphicsEffectSource> {
    let color = [r, g, b].map(|c| f32::from(c) / 255.0);
    let property = PropertyValue::CreateSingleArray(&[color[0], color[1], color[2], opacity])?.cast()?;
    Ok(Effect { id: CLSID_D2D1Flood, properties: vec![property], sources: vec![] }.into())
}

fn blend(mode: u32, back: IGraphicsEffectSource, front: IGraphicsEffectSource) -> Result<IGraphicsEffect> {
    let property = PropertyValue::CreateUInt32(mode)?.cast()?;
    Ok(Effect { id: CLSID_D2D1Blend, properties: vec![property], sources: vec![back, front] }.into())
}

fn brush(compositor: &Compositor, recipe: &Recipe) -> Result<CompositionBrush> {
    // The compositor's two modes do what the other one is named after (WinUI notes it too).
    const LUMINOSITY: u32 = 22;
    const COLOR: u32 = 23;
    let desktop = CompositionEffectSourceParameter::Create(h!("desktop"))?.cast()?;
    let even = blend(LUMINOSITY, desktop, flood(recipe.tint, recipe.luminosity)?)?;
    let tinted = blend(COLOR, even.cast()?, flood(recipe.tint, recipe.tint_opacity)?)?;
    let brush = compositor.CreateEffectFactory(&tinted)?.CreateBrush()?;
    // What is behind the window, blurred by the compositor.
    brush.SetSourceParameter(h!("desktop"), &compositor.CreateHostBackdropBrush()?)?;
    brush.cast()
}

struct Backing {
    window: HWND,
    root: ContainerVisual,
    material: SpriteVisual,
    shape: CompositionRoundedRectangleGeometry,
    light: bool,
    _target: DesktopWindowTarget,
}

thread_local! {
    /// The compositor and the queue it needs on its thread; None: not available here.
    static COMPOSITOR: RefCell<Option<Option<(Compositor, DispatcherQueueController)>>> = const { RefCell::new(None) };
    /// The backing windows by the window they belong to.
    static BACKINGS: RefCell<HashMap<isize, Backing>> = RefCell::new(HashMap::new());
    static WANTED: Cell<Option<bool>> = const { Cell::new(None) };
}

fn compositor() -> Option<Compositor> {
    COMPOSITOR.with(|slot| {
        let mut slot = slot.borrow_mut();
        let made = slot.get_or_insert_with(|| {
            let options = DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            };
            let queue = unsafe { CreateDispatcherQueueController(options) }.ok()?;
            Some((Compositor::new().ok()?, queue))
        });
        made.as_ref().map(|(compositor, _)| compositor.clone())
    })
}

/// Whether Windows shows its own panels translucent: "Transparency effects" is on and the battery
/// saver off. Looked up once until `forget_settings`.
pub fn wanted() -> bool {
    if let Some(wanted) = WANTED.get() {
        return wanted;
    }
    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    let mut power = SYSTEM_POWER_STATUS::default();
    let saver = unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.SystemStatusFlag == 1;
    let wanted = !saver && gearbar::util::reg_get_dword(PERSONALIZE, "EnableTransparency") != Some(0);
    WANTED.set(Some(wanted));
    wanted
}

pub fn forget_settings() {
    WANTED.set(None);
}

/// Puts the material behind `window`, in the theme of now. False: not available.
pub fn attach(window: HWND) -> bool {
    let light = crate::theme::is_light();
    let key = window.0 as isize;
    let known = BACKINGS.with(|backings| backings.borrow().get(&key).map(|backing| (backing.light, backing.material.clone())));
    let Some(compositor) = compositor() else { return false };
    if let Some((shown, material)) = known {
        if shown != light {
            let Ok(brush) = brush(&compositor, if light { &LIGHT } else { &DARK }) else { return false };
            let _ = material.SetBrush(&brush);
        }
        BACKINGS.with(|backings| {
            if let Some(backing) = backings.borrow_mut().get_mut(&key) {
                backing.light = light;
            }
        });
        follow(window);
        return true;
    }
    let Some(backing) = create(&compositor, window, light) else { return false };
    watch_cloaking();
    BACKINGS.with(|backings| backings.borrow_mut().insert(key, backing));
    unsafe {
        let _ = SetWindowSubclass(window, Some(content_proc), SUBCLASS, 0);
    }
    follow(window);
    true
}

const SUBCLASS: usize = 0xACB1;

/// Windows hides a window that is on another virtual desktop by cloaking it, without a message to
/// it. The material belongs to no desktop and would stay on all of them.
fn watch_cloaking() {
    thread_local! {
        static WATCHING: Cell<bool> = const { Cell::new(false) };
    }
    unsafe extern "system" fn changed(_: HWINEVENTHOOK, _: u32, window: HWND, object: i32, _: i32, _: u32, _: u32) {
        if object == OBJID_WINDOW.0 {
            follow(window);
        }
    }
    if !WATCHING.replace(true) {
        unsafe {
            let own = std::process::id();
            SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(changed), own, 0, WINEVENT_OUTOFCONTEXT);
        }
    }
}

fn is_cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let read = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32) };
    read.is_ok() && cloaked != 0
}

fn create(compositor: &Compositor, content: HWND, light: bool) -> Option<Backing> {
    unsafe extern "system" fn backing_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(backing_proc),
            hInstance: instance.into(),
            lpszClassName: w!("GearBarAcrylic"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let topmost = WINDOW_EX_STYLE(GetWindowLongPtrW(content, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST;
        // Layered and transparent: clicks go through to whatever is below, other programs too.
        let through = WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | through | topmost;
        let window =
            CreateWindowExW(style, w!("GearBarAcrylic"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance.into()), None).ok()?;
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
        let made = compose(compositor, window, light);
        if made.is_err() {
            let _ = DestroyWindow(window);
        }
        made.ok()
    }
}

fn compose(compositor: &Compositor, window: HWND, light: bool) -> Result<Backing> {
    let full = Vector2 { X: 1.0, Y: 1.0 };
    let on = BOOL(1);
    unsafe { DwmSetWindowAttribute(window, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of::<BOOL>() as u32)? };
    let target = unsafe { compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(window, false)? };
    let root = compositor.CreateContainerVisual()?;
    root.SetRelativeSizeAdjustment(full)?;
    let shape = compositor.CreateRoundedRectangleGeometry()?;
    root.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
    target.SetRoot(&root)?;
    let layer = |brush: &CompositionBrush| -> Result<SpriteVisual> {
        let sprite = compositor.CreateSpriteVisual()?;
        sprite.SetRelativeSizeAdjustment(full)?;
        sprite.SetBrush(brush)?;
        root.Children()?.InsertAtTop(&sprite)?;
        Ok(sprite)
    };
    let material = layer(&brush(compositor, if light { &LIGHT } else { &DARK })?)?;
    layer(&compositor.CreateColorBrushWithColor(NOISE)?.cast()?)?;
    Ok(Backing { window, root, material, shape, light, _target: target })
}

/// Brings the material to where its content window is, right behind it.
pub fn follow(content: HWND) {
    let Some((window, shape)) =
        BACKINGS.with(|backings| backings.borrow().get(&(content.0 as isize)).map(|backing| (backing.window, backing.shape.clone())))
    else {
        return;
    };
    unsafe {
        if !IsWindowVisible(content).as_bool() || is_cloaked(content) {
            let _ = ShowWindow(window, SW_HIDE);
            return;
        }
        let (mut client, mut at) = (RECT::default(), POINT::default());
        if GetClientRect(content, &mut client).is_err() || !ClientToScreen(content, &mut at).as_bool() {
            return;
        }
        // As DWM rounds the content's window: by the monitor's own DPI.
        let radius = CORNER as f32 * GetDpiForWindow(content) as f32 / 96.0;
        let _ = shape.SetSize(Vector2 { X: client.right as f32, Y: client.bottom as f32 });
        let _ = shape.SetCornerRadius(Vector2 { X: radius, Y: radius });
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
        let _ = SetWindowPos(window, Some(content), at.x, at.y, client.right, client.bottom, flags);
    }
}

/// The opacity `content` fades at.
pub fn set_opacity(content: HWND, alpha: u8) {
    BACKINGS.with(|backings| {
        if let Some(backing) = backings.borrow().get(&(content.0 as isize)) {
            let _ = backing.root.SetOpacity(f32::from(alpha) / 255.0);
        }
    });
}

pub fn detach(content: HWND) {
    let backing = BACKINGS.with(|backings| backings.borrow_mut().remove(&(content.0 as isize)));
    if let Some(backing) = backing {
        unsafe {
            let _ = RemoveWindowSubclass(content, Some(content_proc), SUBCLASS);
            let _ = DestroyWindow(backing.window);
        }
    }
}

/// Watches the content window: the material goes where it goes.
unsafe extern "system" fn content_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
    match message {
        WM_WINDOWPOSCHANGED => follow(window),
        WM_NCDESTROY => detach(window),
        _ => {}
    }
    result
}
