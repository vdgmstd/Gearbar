//! Lighting window: on the left the lights with their switches, on the right what they show - on a
//! small desk that moves like the real one - and what can be chosen for the light picked on the
//! left. Opened and closed from the flyout; every change goes to the controller as a flyout
//! [`Action`], which hands the new state to both.
use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use gearbar::device::DeviceKind;
use gearbar::i18n::tr;
use gearbar::icons::{self, Icon};
use gearbar::lighting::{self, Clocks, Edit, Effect, Kind, Lamp, Light, Look, Looks, Note};
use gearbar::ui_fonts;

use crate::fluent::{blend, fill_round, outline_round};
use crate::flyout::{Action, fit_name};
use crate::frame::{self, CAPTION, SIDE, Solid, client_point, text_centered, text_out, text_width};
use crate::slider::{self, Slider};
use crate::{dpi, fluent};

const CLASS: PCWSTR = w!("GearBarLightingWindow");
/// Logical (96 DPI) layout.
const WIDTH: i32 = 900;
const MIN_W: i32 = 760;
const MIN_H: i32 = 420;
/// The list of lights on the left.
const LIST: i32 = 304;
const TITLE: i32 = 56;
const ITEM: i32 = 60;
const ITEM_GAP: i32 = 4;
const ITEM_ICON: i32 = 24;
const INNER: i32 = 16;
/// The picture of the desk, and the room between two parts of the page.
const DESK: i32 = 184;
const GAP: i32 = 12;
const BOTTOM: i32 = 20;
const LINE: i32 = 44;
const SWATCHES_LINE: i32 = 36;
const SWATCH: i32 = 20;
const HEADING: i32 = 40;
/// An effect's button: a strip of its colours over its name.
const TILE: i32 = 78;
const TILE_GAP: i32 = 8;
const TILE_PAD: i32 = 6;
const STRIP: i32 = 40;
const DESK_ROUND: i32 = 8;
const STRIP_ROUND: i32 = 4;
/// From one lamp of a strip to the next, and a lamp.
const DOT_STEP: i32 = 12;
const DOT: i32 = 9;

/// What the lamps lie on, light or dark theme: colours look like light on it.
const NIGHT: u32 = 0x0016_1312;
const BODY: u32 = 0x002E_2A28;

const MOVE_TIMER: usize = 1;
/// Between two pictures of the moving parts.
const MOVE_MS: u32 = 40;

/// The ready colours: white, then around the wheel.
const SWATCHES: [u32; 12] = [
    0x00FF_FFFF,
    0x0080_C0FF,
    0x0000_00FF,
    0x0000_60FF,
    0x0000_B0FF,
    0x0000_FFFF,
    0x0000_FF00,
    0x0090_FF00,
    0x00FF_FF00,
    0x00FF_0000,
    0x00FF_0080,
    0x00FF_00FF,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slide {
    Brightness,
    Colour,
    Speed,
}

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Close,
    Pick(String),
    Power(String),
    /// A slider with its track's ends.
    Slide(Slide, i32, i32),
    Swatch(u32),
    /// The scene's own colours.
    OwnColors,
    Effect(Effect),
}

/// A part of the page that moves by itself.
#[derive(Clone, Copy)]
enum Moving {
    Desk,
    /// The strip of an effect's button, which has this colour.
    Strip(Effect, u32),
}

impl Moving {
    /// Light on the dark must not take on the colours behind the window.
    fn solid(self, rect: RECT) -> Solid {
        Solid { rect, radius: s(if matches!(self, Moving::Desk) { DESK_ROUND } else { STRIP_ROUND }) }
    }
}

/// What a picture of the window holds.
#[derive(Default)]
struct Page {
    /// The first one under the pointer counts.
    hits: Vec<(RECT, Hit)>,
    tips: Vec<(RECT, String)>,
    moving: Vec<(RECT, Moving)>,
    /// Height of everything, with the caption, unscrolled.
    height: i32,
}

/// What the window shows.
#[derive(Clone, Default)]
struct View {
    lights: Vec<Light>,
    /// The light picked on the left.
    picked: String,
}

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static DPI: Cell<i32> = const { Cell::new(96) };
    static VIEW: RefCell<View> = RefCell::new(View::default());
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
    static SCROLL: Cell<i32> = const { Cell::new(0) };
    static HOVER: Cell<Option<RECT>> = const { Cell::new(None) };
    /// The slider being dragged, with its track's ends.
    static DRAG: Cell<Option<(Slide, i32, i32)>> = const { Cell::new(None) };
    /// Pictures of the moving parts so far.
    static TICKS: Cell<usize> = const { Cell::new(0) };
    static CLOCKS: RefCell<Clocks> = RefCell::new(Clocks::default());
}

fn s(value: i32) -> i32 {
    dpi::scaled(value, DPI.get())
}

pub fn effect_label(effect: Effect) -> String {
    match effect {
        Effect::Solid => tr("Solid"),
        Effect::Breathing => tr("Breathing"),
        Effect::Rainbow => tr("Rainbow"),
        Effect::Device => tr("Device default"),
        Effect::Wave => tr("Wave"),
        Effect::Aurora => tr("Aurora"),
        Effect::Campfire => tr("Campfire"),
        Effect::Ocean => tr("Ocean"),
        Effect::Storm => tr("Thunderstorm"),
        Effect::Fireflies => tr("Fireflies"),
        Effect::Comet => tr("Comet"),
        Effect::Heartbeat => tr("Heartbeat"),
        Effect::Keys => tr("Key presses"),
        Effect::Sky => tr("Sky"),
        Effect::Battery => tr("Charge level"),
    }
}

/// What an effect does, where its name does not say it.
fn effect_tip(effect: Effect) -> Option<String> {
    match effect {
        Effect::Comet => Some(tr("Flies from light to light")),
        Effect::Keys => Some(tr("Keys flare up when you press them. GearBar does not store what you type.")),
        Effect::Sky => Some(tr("Follows the time of day")),
        Effect::Battery => Some(tr("Shows the lowest battery")),
        _ => None,
    }
}

/// What a light does, in words.
pub fn light_status(light: &Light) -> String {
    let look = light.look;
    match (light.note, look.on, look.effect) {
        (Note::Asleep, ..) => tr("Asleep"),
        (Note::Overridden, true, _) => tr("Another program changed it"),
        (_, false, _) => tr("Off"),
        // The lights differ, or show their own lighting.
        (_, true, Effect::Device) if light.kind == Kind::All => format!("{}%", look.brightness),
        (_, true, Effect::Device) => effect_label(Effect::Device),
        (_, true, effect) => format!("{} · {}%", effect_label(effect), look.brightness),
    }
}

pub fn light_icon(light: &Light) -> Icon {
    match light.kind {
        Kind::All => Icon::Light,
        Kind::Device(kind) => kind.icon(),
        Kind::Case => Icon::Board,
    }
}

/// The rows of a list of lights: all at once, then each.
pub fn rows(lights: &[Light]) -> Vec<Light> {
    let all = lighting::all_row(lights).map(|row| Light { name: tr("All lights"), ..row });
    all.into_iter().chain(lights.iter().cloned()).collect()
}

pub fn is_open() -> bool {
    let window = WINDOW.get();
    !window.is_invalid() && unsafe { IsWindow(Some(window)).as_bool() }
}

pub fn open(lights: &[Light]) {
    if is_open() {
        set_lights(lights);
        frame::show_again(WINDOW.get());
        return;
    }
    VIEW.with(|view| {
        let picked = rows(lights).first().map_or(String::new(), |row| row.key.clone());
        *view.borrow_mut() = View { lights: lights.to_vec(), picked };
    });
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    DPI.set(dpi::effective_at_point(cursor));
    SCROLL.set(0);
    HOVER.set(None);
    DRAG.set(None);
    let area = frame::work_area(cursor);
    let width = s(WIDTH).min(area.right - area.left - s(24));
    let height = VIEW.with(|view| page_height(&view.borrow(), width)).min(area.bottom - area.top - s(48));
    let ready = |window| unsafe {
        WINDOW.set(window);
        let _ = SetTimer(Some(window), MOVE_TIMER, MOVE_MS, None);
    };
    frame::open(CLASS, Some(window_proc), &tr("Lighting"), (width, height), area, ready, DPI.get());
}

pub fn close() {
    finish_slide();
    crate::tooltip::hide();
    frame::close(WINDOW.replace(HWND(std::ptr::null_mut())), DPI.get());
    // Its button opens this window again now.
    crate::flyout::redraw();
}

/// Shows the lights as they are now.
pub fn set_lights(lights: &[Light]) {
    // What the user is choosing right now is newer.
    if DRAG.get().is_some() {
        return;
    }
    let changed = VIEW.with(|view| {
        let mut view = view.borrow_mut();
        if view.lights == lights {
            return false;
        }
        view.lights = lights.to_vec();
        true
    });
    if changed && is_open() {
        // The page can be shorter now.
        scroll_to(WINDOW.get(), SCROLL.get());
        frame::redraw(WINDOW.get());
    }
}

/// The theme, the transparency or the language is another one.
pub fn refresh_if_open() {
    if !is_open() {
        return;
    }
    let window = WINDOW.get();
    fluent::prepare_popup(window);
    let title = gearbar::util::wide(&frame::window_title(&tr("Lighting")));
    unsafe {
        let _ = SetWindowTextW(window, PCWSTR(title.as_ptr()));
    }
    scroll_to(window, SCROLL.get());
    frame::redraw(window);
}

impl View {
    /// The row picked; the first one when that light is gone.
    fn picked(&self) -> Option<Light> {
        let rows = rows(&self.lights);
        rows.iter().find(|row| row.key == self.picked).or(rows.first()).cloned()
    }

    /// Whether `light` stands for lights of different colours.
    fn is_mixed(&self, light: &Light) -> bool {
        // Those `lighting::all_row` speaks of: the lit ones, or all when none is.
        let mut colours = self.lights.iter().filter(|other| other.look.on == light.look.on).map(|other| other.look.color);
        let first = colours.next();
        light.kind == Kind::All && colours.any(|color| Some(color) != first)
    }
}

/// Changes the picked light, or `key`, and has the new looks shown; `settled` is false while a
/// slider is still dragged.
fn change(key: &str, edit: Edit, settled: bool) {
    let looks = VIEW.with(|view| {
        let lights = &mut view.borrow_mut().lights;
        let changed = lighting::edit(lights, key, edit);
        // The end of a drag counts even when its last step changed nothing.
        let slid = settled && matches!(edit, Edit::Brightness(_) | Edit::Color(_) | Edit::Speed(_));
        let ends = |light: &&Light| slid && (key == lighting::ALL || light.key == key);
        lights.iter().filter(ends).map(|light| (light.key.clone(), light.look)).chain(changed).collect::<Looks>()
    });
    if !looks.is_empty() {
        crate::taskbar::send_action(Action::SetLights { looks, settled });
        frame::redraw(WINDOW.get());
    }
}

fn picked_key() -> Option<String> {
    VIEW.with(|view| view.borrow().picked()).map(|row| row.key)
}

fn slide_to(x: i32, (slide, left, right): (Slide, i32, i32), settled: bool) {
    let Some(key) = picked_key() else { return };
    let at = |most: i32| slider::value_at(x, (left, right), most);
    let edit = match slide {
        Slide::Brightness => Edit::Brightness(at(100) as u8),
        Slide::Colour => Edit::Color(lighting::hue_color(at(359) as u16)),
        Slide::Speed => Edit::Speed(speed_at(at(SPEED_STEPS))),
    };
    change(&key, edit, settled);
}

/// Ends a drag without a release (the window closes, or lost the pointer): the last value stays.
fn finish_slide() {
    let Some((slide, ..)) = DRAG.take() else { return };
    let Some(row) = VIEW.with(|view| view.borrow().picked()) else { return };
    let edit = match slide {
        Slide::Brightness => Edit::Brightness(row.look.brightness),
        Slide::Colour => Edit::Color(row.look.color),
        Slide::Speed => Edit::Speed(row.look.speed),
    };
    change(&row.key, edit, true);
}

/// The speed slider has the usual speed in its middle and doubles it, or takes it down to a
/// quarter, towards its ends, in steps of five percent.
const SPEED_STEPS: i32 = 40;

fn speed_at(step: i32) -> u8 {
    let half = SPEED_STEPS / 2;
    let (slow, fast) = (i32::from(Look::SLOWEST), i32::from(Look::FASTEST));
    let speed = if step <= half { slow + (100 - slow) * step / half } else { 100 + (fast - 100) * (step - half) / half };
    ((speed + 2) / 5 * 5) as u8
}

fn speed_step(speed: u8) -> i32 {
    (0..=SPEED_STEPS).min_by_key(|&step| i32::from(speed).abs_diff(i32::from(speed_at(step)))).unwrap_or(SPEED_STEPS / 2)
}

// ---- layout ------------------------------------------------------------------------------------

/// The effects offered as they are, and the scenes.
fn effects_of(light: &Light) -> (Vec<Effect>, Vec<Effect>) {
    let (scenes, plain) = light.effects.iter().partition(|effect| effect.is_scene());
    (plain, scenes)
}

fn draws_scenes(light: &Light) -> bool {
    light.effects.iter().any(|effect| effect.is_drawn())
}

fn controls_height(light: &Light) -> i32 {
    2 * s(LINE) + s(SWATCHES_LINE) + if draws_scenes(light) { s(LINE) } else { 0 }
}

/// How many buttons lie side by side: all of a few, five of many, or three where the names are too
/// long for that.
fn columns(effects: &[Effect], width: i32) -> i32 {
    let count = (effects.len() as i32).clamp(1, 5);
    let button = (width - (count - 1) * s(TILE_GAP)) / count;
    let widest = with_font(13, |hdc| effects.iter().map(|&effect| text_width(hdc, &effect_label(effect))).max().unwrap_or(0));
    if widest <= button - 2 * s(TILE_PAD) { count } else { count.min(3) }
}

fn with_font<T>(size: i32, run: impl FnOnce(HDC) -> T) -> T {
    unsafe {
        let hdc = CreateCompatibleDC(None);
        let font = ui_fonts::ui_regular(-s(size));
        let previous = SelectObject(hdc, font.into());
        let result = run(hdc);
        let _ = SelectObject(hdc, previous);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(hdc);
        result
    }
}

fn tiles_height(count: usize, columns: i32) -> i32 {
    let lines = (count as i32 + columns - 1) / columns;
    (lines * (s(TILE) + s(TILE_GAP)) - s(TILE_GAP)).max(0)
}

/// Height of the page with the caption, in a window `width` wide.
fn page_height(view: &View, width: i32) -> i32 {
    let list = s(CAPTION) + s(TITLE) + rows(&view.lights).len() as i32 * (s(ITEM) + s(ITEM_GAP)) + s(BOTTOM);
    let Some(light) = view.picked() else { return list.max(s(MIN_H)) };
    let width = width - s(LIST) - s(SIDE);
    let mut height = s(CAPTION) + s(DESK) + s(GAP) + controls_height(&light);
    let (plain, scenes) = effects_of(&light);
    for effects in [plain, scenes] {
        if !effects.is_empty() {
            height += s(HEADING) + tiles_height(effects.len(), columns(&effects, width));
        }
    }
    list.max(height + s(BOTTOM))
}

fn max_scroll(client: RECT) -> i32 {
    (VIEW.with(|view| page_height(&view.borrow(), client.right)) - client.bottom).max(0)
}

// ---- drawing -----------------------------------------------------------------------------------

/// Draws the window into `memory` (a DC holding a `client`-sized bitmap).
fn render(memory: HDC, client: RECT, view: &View) -> Page {
    let palette = crate::theme::get();
    let mut page = Page { height: page_height(view, client.right), ..Default::default() };
    let hover = HOVER.get();
    let scroll = SCROLL.get();
    frame::fill(memory, client, palette.bg);
    unsafe {
        SetBkMode(memory, TRANSPARENT);
    }
    draw_list(memory, client, view, hover, &mut page);
    if let Some(light) = view.picked() {
        let (left, right) = (s(LIST), client.right - s(SIDE));
        let mut y = s(CAPTION) - scroll;
        let desk = RECT { left, top: y, right, bottom: y + s(DESK) };
        draw_desk(memory, desk, view);
        page.moving.push((desk, Moving::Desk));
        for (light, rect) in shapes(&view.lights, desk) {
            page.hits.push((rect, Hit::Pick(light.key.clone())));
            page.tips.push((rect, light.name.clone()));
        }
        y = desk.bottom + s(GAP);
        let card = RECT { left, top: y, right, bottom: y + controls_height(&light) };
        draw_controls(memory, card, &light, view.is_mixed(&light), hover, &mut page);
        y = card.bottom;
        let (plain, scenes) = effects_of(&light);
        for (effects, scenes) in [(plain, false), (scenes, true)] {
            if !effects.is_empty() {
                y = draw_effects(memory, (left, right), y, &light, &effects, scenes, hover, &mut page);
            }
        }
    }
    frame::draw_scrollbar(memory, client, page.height, scroll, DPI.get());

    // Nothing under the caption has a tip; `hit_at` leaves it out too.
    let caption = s(CAPTION);
    for (rect, _) in &mut page.tips {
        rect.top = rect.top.max(caption).min(rect.bottom.max(rect.top));
    }
    let close = frame::close_button(client, DPI.get());
    frame::draw_caption(memory, client, hover == Some(close), DPI.get());
    page.hits.push((close, Hit::Close));
    page
}

/// The lights on the left. The list stays while the right side scrolls, unless it is too long.
fn draw_list(memory: HDC, client: RECT, view: &View, hover: Option<RECT>, page: &mut Page) {
    let palette = crate::theme::get();
    let rows = rows(&view.lights);
    let picked = view.picked().map(|row| row.key);
    let height = s(CAPTION) + s(TITLE) + rows.len() as i32 * (s(ITEM) + s(ITEM_GAP)) + s(BOTTOM);
    let mut y = s(CAPTION) - SCROLL.get().min((height - client.bottom).max(0));
    let (title, name, body) = (ui_fonts::ui_semibold(-s(26)), ui_fonts::ui_regular(-s(14)), ui_fonts::ui_regular(-s(12)));
    unsafe {
        let previous = SelectObject(memory, title.into());
        SetTextColor(memory, COLORREF(palette.text));
        text_out(memory, s(SIDE), ui_fonts::cap_centered_y(memory, y + s(TITLE) / 2), &tr("Lighting"));
        y += s(TITLE);
        if rows.is_empty() {
            let _ = SelectObject(memory, name.into());
            SetTextColor(memory, COLORREF(palette.text_secondary));
            text_out(memory, s(SIDE), y + s(8), &tr("No lights found"));
        }
        for row in rows {
            let item = RECT { left: s(8), top: y, right: s(LIST) - s(12), bottom: y + s(ITEM) };
            let selected = picked.as_ref() == Some(&row.key);
            let mid = (item.top + item.bottom) / 2;
            let grow = s(4);
            let power = RECT {
                left: item.right - s(INNER) - s(40) - grow,
                top: mid - s(10) - grow,
                right: item.right - s(INNER) + grow,
                bottom: mid + s(10) + grow,
            };
            if selected {
                fill_round(memory, item, s(4), if hover == Some(item) { palette.selected } else { palette.hover });
                let mark = RECT { left: item.left, top: mid - s(8), right: item.left + s(3), bottom: mid + s(8) };
                fill_round(memory, mark, s(3) / 2, crate::theme::chrome_accent().0);
            } else if hover == Some(item) {
                fill_round(memory, item, s(4), palette.hover);
            }
            let on = row.look.on;
            let icon_x = item.left + s(12);
            let icon = COLORREF(if on { palette.icon } else { palette.icon_muted });
            icons::draw_device(memory, light_icon(&row), icon_x, mid - s(ITEM_ICON) / 2, s(ITEM_ICON), icon);
            let x = icon_x + s(ITEM_ICON) + s(12);
            let room = power.left - s(8) - x;
            let (name_y, status_y, _) = ui_fonts::two_lines(memory, name, body, mid, s(20));
            let _ = SelectObject(memory, name.into());
            SetTextColor(memory, COLORREF(if on { palette.text } else { palette.text_muted }));
            let shown = fit_name(memory, &row.name, room);
            text_out(memory, x, name_y, &shown);
            let _ = SelectObject(memory, body.into());
            SetTextColor(memory, COLORREF(if on { palette.text_secondary } else { palette.text_muted }));
            let status = light_status(&row);
            let status_shown = fit_name(memory, &status, room);
            text_out(memory, x, status_y, &status_shown);
            fluent::draw_toggle(memory, item.right - s(INNER), mid, on, hover == Some(power), s);
            if shown != row.name || status != status_shown {
                page.tips.push((RECT { right: power.left, ..item }, format!("{} · {status}", row.name)));
            }
            page.tips.push((power, if on { tr("Turn off") } else { tr("Turn on") }));
            page.hits.push((power, Hit::Power(row.key.clone())));
            page.hits.push((item, Hit::Pick(row.key)));
            y += s(ITEM) + s(ITEM_GAP);
        }
        let _ = SelectObject(memory, previous);
        for font in [title, name, body] {
            let _ = DeleteObject(font.into());
        }
    }
}

/// Brightness, colour and speed; `mixed`: its lights have several colours.
fn draw_controls(memory: HDC, card: RECT, light: &Light, mixed: bool, hover: Option<RECT>, page: &mut Page) {
    let palette = crate::theme::get();
    let look = light.look;
    outline_round(memory, card, s(6), palette.card, palette.border);
    let font = ui_fonts::ui_regular(-s(14));
    unsafe {
        let previous = SelectObject(memory, font.into());
        let labels = [tr("Brightness"), tr("Colour"), tr("Speed")];
        // The sliders start in one column, after the longest label.
        let start = card.left + s(INNER) + labels.iter().map(|label| text_width(memory, label)).max().unwrap_or(0) + s(INNER);
        let value_right = card.right - s(INNER);
        let (left, right) = slider::track(start, value_right - text_width(memory, "200%") - s(12), DPI.get());
        let dragged = DRAG.get().map(|(slide, ..)| slide);
        let slider = |slide: Slide, center: i32| Slider {
            left,
            right,
            center,
            surface: palette.card,
            hover,
            dragged: dragged == Some(slide),
            dpi: DPI.get(),
        };
        let text = |x: i32, center: i32, text: &str, on: bool| {
            SetTextColor(memory, COLORREF(if on { palette.text } else { palette.text_muted }));
            text_out(memory, x, ui_fonts::cap_centered_y(memory, center), text);
        };
        let value = |center: i32, value: u8, on: bool| {
            let shown = format!("{value}%");
            text(value_right - text_width(memory, &shown), center, &shown, on);
        };

        let center = card.top + s(LINE) / 2 + s(2);
        text(card.left + s(INNER), center, &labels[0], true);
        value(center, look.brightness, true);
        let bar = slider(Slide::Brightness, center);
        let area = bar.draw(memory, bar.x_of(i32::from(look.brightness), 100));
        page.hits.push((area, Hit::Slide(Slide::Brightness, left, right)));

        let center = center + s(LINE);
        text(card.left + s(INNER), center, &labels[1], true);
        // White has no place on the wheel: its thumb waits at the start.
        let hue = i32::from(lighting::color_hue(look.color).unwrap_or(0));
        let area = slider(Slide::Colour, center).draw_hue(memory, hue, look.color);
        page.hits.push((area, Hit::Slide(Slide::Colour, left, right)));
        // The colour itself where the other lines have their values.
        let seen = look.shows_color();
        let chip = RECT { left: value_right - s(24), top: center - s(8), right: value_right, bottom: center + s(8) };
        outline_round(memory, chip, s(4), if mixed { palette.card } else { look.color }, palette.divider);

        // The ready colours, under the colour slider's track.
        let center = center + s(LINE) / 2 + s(SWATCHES_LINE) / 2 - s(6);
        let cell = s(SWATCH);
        let last = SWATCHES.len() as i32 - 1;
        let shown = (seen && !mixed).then_some(look.color);
        for (i, &color) in (0..).zip(&SWATCHES) {
            let x = left - cell / 2 + i * (right - left) / last;
            let rect = RECT { left: x, top: center - cell / 2, right: x + cell, bottom: center - cell / 2 + cell };
            let selected = shown == Some(color);
            let ring = if selected || hover == Some(rect) { palette.text } else { palette.divider };
            outline_round(memory, rect, cell / 2, if selected { palette.card } else { color }, ring);
            if selected {
                let inset = s(3);
                let dot = RECT { left: rect.left + inset, top: rect.top + inset, right: rect.right - inset, bottom: rect.bottom - inset };
                fill_round(memory, dot, cell / 2 - inset, color);
            }
            page.hits.push((rect, Hit::Swatch(color)));
        }

        if look.effect.takes_tint() {
            let rect = RECT { left: value_right - cell, top: center - cell / 2, right: value_right, bottom: center - cell / 2 + cell };
            draw_wheel(memory, rect, !seen, hover == Some(rect));
            page.tips.push((rect, tr("The scene's own colours")));
            page.hits.push((rect, Hit::OwnColors));
        }

        if draws_scenes(light) {
            let center = card.bottom - s(LINE) / 2 - s(2);
            let usable = look.effect.is_drawn();
            text(card.left + s(INNER), center, &labels[2], usable);
            value(center, if usable { look.speed } else { 100 }, usable);
            let bar = slider(Slide::Speed, center);
            if usable {
                let area = bar.draw(memory, bar.x_of(speed_step(look.speed), SPEED_STEPS));
                page.hits.push((area, Hit::Slide(Slide::Speed, left, right)));
            } else {
                bar.draw_idle(memory, bar.x_of(1, 2));
                page.tips.push((bar.area(), tr("For the wave and the scenes")));
            }
        }
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(font.into());
    }
}

/// A round button in every colour, for a scene's own ones.
fn draw_wheel(hdc: HDC, rect: RECT, selected: bool, hovered: bool) {
    let palette = crate::theme::get();
    let size = rect.right - rect.left;
    let ring = if selected || hovered { palette.text } else { palette.divider };
    outline_round(hdc, rect, size / 2, palette.card, ring);
    let inset = if selected { s(3) } else { 1 };
    let dot = RECT { left: rect.left + inset, top: rect.top + inset, right: rect.right - inset, bottom: rect.bottom - inset };
    for x in dot.left..dot.right {
        unsafe {
            let saved = SaveDC(hdc);
            let _ = IntersectClipRect(hdc, x, dot.top, x + 1, dot.bottom);
            fill_round(hdc, dot, size / 2 - inset, lighting::hue_color((330 * (x - dot.left) / (dot.right - dot.left)) as u16));
            let _ = RestoreDC(hdc, saved);
        }
    }
}

/// The buttons of the plain effects or of the scenes under their heading. Returns where they end.
#[allow(clippy::too_many_arguments)]
fn draw_effects(
    memory: HDC,
    (left, right): (i32, i32),
    top: i32,
    light: &Light,
    effects: &[Effect],
    scenes: bool,
    hover: Option<RECT>,
    page: &mut Page,
) -> i32 {
    let palette = crate::theme::get();
    let accent = crate::theme::chrome_accent().0;
    let (heading, body, small) = (ui_fonts::ui_semibold(-s(14)), ui_fonts::ui_regular(-s(13)), ui_fonts::ui_regular(-s(12)));
    let columns = columns(effects, right - left);
    unsafe {
        let previous = SelectObject(memory, heading.into());
        SetTextColor(memory, COLORREF(palette.text));
        let title = if scenes { tr("Scenes") } else { tr("Effects") };
        let middle = top + s(HEADING) / 2 + s(4);
        text_out(memory, left, ui_fonts::cap_centered_y(memory, middle), &title);
        if scenes {
            let x = left + text_width(memory, &title) + s(12);
            let _ = SelectObject(memory, small.into());
            SetTextColor(memory, COLORREF(palette.text_secondary));
            let hint = tr("GearBar draws these while it is running");
            text_out(memory, x, ui_fonts::cap_centered_y(memory, middle), &fit_name(memory, &hint, right - x));
        }
        let _ = SelectObject(memory, body.into());
        let top = top + s(HEADING);
        for (i, &effect) in (0..).zip(effects) {
            // Whole pixels spread over the line, so that the last button ends at the margin.
            let edge = |column: i32| left + (right - left + s(TILE_GAP)) * column / columns;
            let y = top + i / columns * (s(TILE) + s(TILE_GAP));
            let tile = RECT { left: edge(i % columns), top: y, right: edge(i % columns + 1) - s(TILE_GAP), bottom: y + s(TILE) };
            let hovered = hover == Some(tile);
            // Lights that differ mark none.
            let selected = light.look.effect == effect && !(light.kind == Kind::All && effect == Effect::Device);
            let fill = match (selected, hovered) {
                (true, _) => blend(palette.card, accent, if hovered { 0.20 } else { 0.14 }),
                (false, true) => palette.card_hover,
                (false, false) => palette.card,
            };
            if selected {
                fill_round(memory, tile, s(6), accent);
                let inner = RECT { left: tile.left + s(2), top: tile.top + s(2), right: tile.right - s(2), bottom: tile.bottom - s(2) };
                fill_round(memory, inner, s(4), fill);
            } else {
                outline_round(memory, tile, s(6), fill, palette.border);
            }
            let pad = s(TILE_PAD);
            let strip = RECT { left: tile.left + pad, top: tile.top + pad, right: tile.right - pad, bottom: tile.top + pad + s(STRIP) };
            draw_strip(memory, strip, effect, light);
            page.moving.push((strip, Moving::Strip(effect, fill)));
            let name = effect_label(effect);
            let label = fit_name(memory, &name, tile.right - tile.left - 2 * pad);
            SetTextColor(memory, COLORREF(palette.text));
            text_centered(memory, (tile.left + tile.right) / 2, (strip.bottom + tile.bottom) / 2 - s(1), &label);
            if let Some(tip) = effect_tip(effect).or((label != name).then_some(name)) {
                page.tips.push((tile, tip));
            }
            page.hits.push((tile, Hit::Effect(effect)));
        }
        let _ = SelectObject(memory, previous);
        for font in [heading, body, small] {
            let _ = DeleteObject(font.into());
        }
        top + tiles_height(effects.len(), columns)
    }
}

/// What `lamps` show, `later` seconds from now.
fn preview(key: &str, look: &Look, lamps: &[Lamp], later: f64) -> Vec<u32> {
    let ahead = CLOCKS.with(|clocks| clocks.borrow_mut().ahead(key, look));
    lighting::preview(look, ahead + later, lamps)
}

/// A moment at which every effect shows something: where nothing moves (Windows' animations are
/// off), the strips stay near it.
const TELLING: f64 = 1.5;

/// An effect in short: three lines of lamps.
fn draw_strip(hdc: HDC, rect: RECT, effect: Effect, light: &Light) {
    fill_round(hdc, rect, s(STRIP_ROUND), NIGHT);
    let (step, dot) = (s(DOT_STEP), s(DOT));
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let columns = (width - s(6)) / step;
    let lines = 3;
    if columns <= 0 {
        return;
    }
    let color = light.look.color;
    let look = match light.look.effect == effect {
        true => Look { on: true, brightness: 100, ..light.look },
        false => Look { on: true, effect, color, ..Look::UNTOUCHED },
    };
    let part = |i: i32, count: i32| (f64::from(i) + 0.5) / f64::from(count);
    let lamps: Vec<Lamp> = (0..lines * columns).map(|i| Lamp::at(part(i % columns, columns), 0.5 * part(i / columns, lines))).collect();
    let (left, top) = (rect.left + (width - columns * step + step - dot) / 2, rect.top + (height - lines * step + step - dot) / 2);
    for (i, color) in (0..).zip(preview(&format!("strip:{effect:?}"), &look, &lamps, TELLING)) {
        let (x, y) = (left + i % columns * step, top + i / columns * step);
        fill_round(hdc, RECT { left: x, top: y, right: x + dot, bottom: y + dot }, s(2), blend(BODY, color, 0.9));
    }
}

/// The keys of those lines (`lighting::keys`).
const KEY_NUMBERS: [&[u8]; 6] = [
    &[0x29, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x4C],
    &[0x35, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E, 0x2A],
    &[0x2B, 0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x31],
    &[0x39, 0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34, 0x28],
    &[0xE1, 0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0xE5],
    &[0xE0, 0xE3, 0xE2, 0x2C, 0xE6, 0xE7, 0x65, 0xE4],
];

/// A keyboard's lines of keys, in quarters of a key: 15 keys each.
const KEYS: [&[i32]; 6] = [
    &[4; 15],
    &[4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 8],
    &[6, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 6],
    &[7, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 9],
    &[9, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 11],
    &[5, 5, 5, 25, 5, 5, 5, 5],
];

/// Where the lights are in the picture of the desk, as big as they fit.
fn shapes(lights: &[Light], desk: RECT) -> Vec<(&Light, RECT)> {
    const BETWEEN: i32 = 28;
    let size = |light: &Light| match light.kind {
        Kind::Device(DeviceKind::Keyboard) => (340, 140),
        Kind::Device(DeviceKind::Mouse) => (62, 100),
        Kind::Device(_) => (76, 76),
        Kind::All | Kind::Case => (74, 144),
    };
    let total = lights.iter().map(|light| size(light).0 + BETWEEN).sum::<i32>() - BETWEEN;
    let room = desk.right - desk.left - 2 * s(SIDE);
    let part = (f64::from(room) / f64::from(s(total.max(1)))).min(1.0);
    let scaled = |value: i32| (f64::from(s(value)) * part).round() as i32;
    let mut x = (desk.left + desk.right - scaled(total)) / 2;
    let middle = (desk.top + desk.bottom) / 2;
    let place = |light| {
        let (width, height) = size(light);
        let rect = RECT {
            left: x,
            top: middle - scaled(height) / 2,
            right: x + scaled(width),
            bottom: middle - scaled(height) / 2 + scaled(height),
        };
        x += scaled(width + BETWEEN);
        (light, rect)
    };
    lights.iter().map(place).collect()
}

/// The lights as they look now, on a dark desk; those not picked step back.
fn draw_desk(hdc: HDC, desk: RECT, view: &View) {
    fill_round(hdc, desk, s(DESK_ROUND), NIGHT);
    let picked = view.picked().map(|row| row.key);
    for (light, rect) in shapes(&view.lights, desk) {
        let near = picked.as_deref().is_none_or(|key| key == lighting::ALL || key == light.key);
        let step_back = |color: u32| if near { color } else { blend(color, NIGHT, 0.65) };
        let look = Look { on: light.look.on && light.note != Note::Asleep, ..light.look };
        let (left, width) = lighting::place(light.kind);
        let lamp = |x: f64, y: f64| Lamp::at(left + width * x, 0.5 * y);
        let lit = |lamps: &[Lamp]| preview(&light.key, &look, lamps, 0.0);
        let round = |rect: RECT, radius: i32, color: u32| fill_round(hdc, rect, radius, step_back(color));
        let inset =
            |rect: RECT, by: i32| RECT { left: rect.left + by, top: rect.top + by, right: rect.right - by, bottom: rect.bottom - by };
        // Unlit parts keep a little shine, or a light that is off would be a hole.
        let glow = |color: u32| lighter(BODY, color);
        match light.kind {
            Kind::Device(DeviceKind::Keyboard) => {
                round(rect, s(8), BODY);
                let inner = inset(rect, (rect.right - rect.left) / 42);
                let (w, h) = (inner.right - inner.left, inner.bottom - inner.top);
                let mut keys = Vec::new();
                for (line, (widths, numbers)) in (0..).zip(KEYS.iter().zip(KEY_NUMBERS)) {
                    let mut at = 0;
                    for (width, &number) in widths.iter().zip(numbers) {
                        let key = RECT {
                            left: inner.left + w * at / 60,
                            top: inner.top + h * line / 6,
                            right: inner.left + w * (at + width) / 60,
                            bottom: inner.top + h * (line + 1) / 6,
                        };
                        keys.push((inset(key, 1), Lamp { key: number, ..lamp(f64::from(2 * at + width) / 120.0, f64::from(line) / 5.0) }));
                        at += width;
                    }
                }
                let colours = lit(&keys.iter().map(|(_, lamp)| *lamp).collect::<Vec<_>>());
                for ((key, _), color) in keys.iter().zip(colours) {
                    round(*key, s(3), glow(color));
                    round(inset(*key, s(3)), s(2), blend(0x0020_1C1A, color, 0.35));
                }
            }
            Kind::Device(DeviceKind::Mouse) => {
                let colours = lit(&[lamp(0.2, 0.5), lamp(0.5, 0.5), lamp(0.8, 0.5)]);
                let half = (rect.right - rect.left) / 2;
                round(rect, half, glow(colours[1]));
                round(inset(rect, s(4)), half - s(4), BODY);
                let middle = (rect.left + rect.right) / 2;
                let third = (rect.bottom - rect.top) / 6;
                let wheel = RECT { left: middle - s(4), top: rect.top + third, right: middle + s(4), bottom: rect.top + 2 * third + s(2) };
                round(wheel, s(4), glow(colours[0]));
                let logo = RECT {
                    left: middle - s(8),
                    top: rect.bottom - 2 * third,
                    right: middle + s(8),
                    bottom: rect.bottom - 2 * third + s(16),
                };
                round(logo, s(8), glow(colours[2]));
            }
            Kind::Device(kind) => {
                let color = lit(&[lamp(0.5, 0.5)])[0];
                let half = (rect.right - rect.left) / 2;
                round(rect, half, glow(color));
                round(inset(rect, s(4)), half - s(4), BODY);
                let size = half;
                let (x, y) = ((rect.left + rect.right - size) / 2, (rect.top + rect.bottom - size) / 2);
                icons::draw_device(hdc, kind.icon(), x, y, size, COLORREF(step_back(glow(color))));
            }
            Kind::All | Kind::Case => {
                round(rect, s(6), BODY);
                let colours = lit(&[lamp(0.2, 0.1), lamp(0.5, 0.5), lamp(0.8, 0.9)]);
                let inner = inset(rect, s(6));
                let step = (inner.bottom - inner.top) / 3;
                let size = (step - s(3)).min(inner.right - inner.left);
                let x = (rect.left + rect.right - size) / 2;
                for (i, color) in (0..).zip(colours) {
                    let y = inner.top + i * step + (step - size) / 2;
                    let fan = RECT { left: x, top: y, right: x + size, bottom: y + size };
                    round(fan, size / 2, glow(color));
                    round(inset(fan, s(4)), size / 2 - s(4), blend(0x0020_1C1A, color, 0.25));
                    round(inset(fan, size / 2 - s(5)), s(5), glow(color));
                }
            }
        }
    }
}

/// The brighter of two colours, channel by channel.
fn lighter(a: u32, b: u32) -> u32 {
    [0, 8, 16].iter().fold(0, |out, shift| out | (a >> shift & 0xFF).max(b >> shift & 0xFF) << shift)
}

/// Draws the moving parts once more, and nothing else: the desk each time, the many small strips in
/// turn, a third of them each time.
fn animate(window: HWND) {
    if !crate::anim::enabled() || unsafe { IsIconic(window) }.as_bool() {
        return;
    }
    let view = VIEW.with(|view| view.borrow().clone());
    let Some(light) = view.picked() else { return };
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(window, &mut client);
        let hdc = GetDC(Some(window));
        // The caption lies over the page, the scroll indicator beside it.
        let _ = IntersectClipRect(hdc, 0, s(CAPTION), client.right, client.bottom);
        PAGE.with(|page| {
            let tick = TICKS.replace(TICKS.get().wrapping_add(1));
            for (i, &(rect, part)) in page.borrow().moving.iter().enumerate() {
                if matches!(part, Moving::Strip(..)) && !(i + tick).is_multiple_of(3) {
                    continue;
                }
                if rect.bottom <= s(CAPTION) || rect.top >= client.bottom {
                    continue;
                }
                frame::paint(window, hdc, rect, 0, |memory, area| {
                    match part {
                        Moving::Desk => {
                            frame::fill(memory, area, crate::theme::get().bg);
                            draw_desk(memory, area, &view);
                        }
                        Moving::Strip(effect, behind) => {
                            frame::fill(memory, area, behind);
                            draw_strip(memory, area, effect, &light);
                        }
                    }
                    vec![part.solid(area)]
                });
            }
        });
        let _ = ReleaseDC(Some(window), hdc);
    }
}

// ---- input -------------------------------------------------------------------------------------

fn hit_at(point: POINT) -> Option<(RECT, Hit)> {
    PAGE.with(|page| {
        page.borrow()
            .hits
            .iter()
            .find(|(rect, hit)| frame::contains(*rect, point) && (point.y >= s(CAPTION) || *hit == Hit::Close))
            .cloned()
    })
}

/// The text for the pointer at `point`, on the screen.
fn track_tip(window: HWND, point: POINT) {
    let found = PAGE.with(|page| page.borrow().tips.iter().rfind(|(rect, _)| frame::contains(*rect, point)).cloned());
    let target = found.map(|(rect, tip)| {
        let mut corners = [POINT { x: rect.left, y: rect.top }, POINT { x: rect.right, y: rect.bottom }];
        for corner in &mut corners {
            unsafe {
                let _ = ClientToScreen(window, corner);
            }
        }
        (RECT { left: corners[0].x, top: corners[0].y, right: corners[1].x, bottom: corners[1].y }, tip)
    });
    crate::tooltip::track(window, target);
}

fn click(hit: Hit) {
    match hit {
        Hit::Close => close(),
        Hit::Pick(key) => {
            VIEW.with(|view| view.borrow_mut().picked = key);
            let window = WINDOW.get();
            scroll_to(window, SCROLL.get());
            frame::redraw(window);
        }
        Hit::Power(key) => {
            let on = VIEW.with(|view| rows(&view.borrow().lights).iter().any(|row| row.key == key && row.look.on));
            change(&key, Edit::Power(!on), true);
        }
        Hit::Swatch(color) => {
            if let Some(key) = picked_key() {
                change(&key, Edit::Color(color), true);
            }
        }
        Hit::OwnColors => {
            if let Some(key) = picked_key() {
                change(&key, Edit::OwnColors, true);
            }
        }
        Hit::Effect(effect) => {
            if let Some(key) = picked_key() {
                change(&key, Edit::Effect(effect), true);
            }
        }
        // From the press on (WM_LBUTTONDOWN).
        Hit::Slide(..) => {}
    }
}

fn scroll_to(window: HWND, to: i32) {
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(window, &mut client);
    }
    let next = to.clamp(0, max_scroll(client));
    if SCROLL.replace(next) != next {
        crate::tooltip::hide();
        frame::redraw(window);
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                frame::paint_window(window, s(CAPTION), |memory, client| {
                    let view = VIEW.with(|view| view.borrow().clone());
                    let page = render(memory, client, &view);
                    let solid = page.moving.iter().map(|&(rect, part)| part.solid(rect)).collect();
                    PAGE.with(|slot| *slot.borrow_mut() = page);
                    solid
                });
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_TIMER if wparam.0 == MOVE_TIMER => {
                animate(window);
                LRESULT(0)
            }
            WM_NCACTIVATE => fluent::nc_activate(window, wparam, lparam),
            WM_NCHITTEST => frame::hit_test(window, lparam, DPI.get()).unwrap_or_else(|| DefWindowProcW(window, message, wparam, lparam)),
            WM_MOUSEMOVE => {
                let point = client_point(lparam);
                let mut track =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                if let Some(drag) = DRAG.get() {
                    slide_to(point.x, drag, false);
                    return LRESULT(0);
                }
                let next = hit_at(point).map(|(rect, _)| rect);
                if HOVER.replace(next) != next {
                    frame::redraw(window);
                }
                track_tip(window, point);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                crate::tooltip::hide();
                if HOVER.take().is_some() {
                    frame::redraw(window);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                crate::tooltip::hide();
                let point = client_point(lparam);
                if let Some((_, Hit::Slide(slide, left, right))) = hit_at(point) {
                    // The slider follows the pointer from the press on.
                    DRAG.set(Some((slide, left, right)));
                    let _ = SetCapture(window);
                    slide_to(point.x, (slide, left, right), false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let point = client_point(lparam);
                if let Some(drag) = DRAG.take() {
                    slide_to(point.x, drag, true);
                    let _ = ReleaseCapture();
                    frame::redraw(window);
                } else if let Some((_, hit)) = hit_at(point) {
                    click(hit);
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                finish_slide();
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: s(MIN_W), y: s(MIN_H) };
                LRESULT(0)
            }
            WM_SIZE => {
                scroll_to(window, SCROLL.get());
                frame::redraw(window);
                LRESULT(0)
            }
            WM_MOUSEWHEEL if DRAG.get().is_none() => {
                let delta = ((wparam.0 >> 16) & 0xffff) as i16 as i32;
                scroll_to(window, SCROLL.get() - delta * s(LINE) / 120);
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                close();
                LRESULT(0)
            }
            WM_CLOSE => {
                // Alt+F4 and the system menu: the same fade as the close button.
                if WINDOW.get() == window {
                    close();
                } else {
                    let _ = DestroyWindow(window);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(window), MOVE_TIMER);
                // A window still fading out must not forget a newer one.
                if WINDOW.get() == window {
                    WINDOW.set(HWND(std::ptr::null_mut()));
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_test::render_to;

    fn find(page: &Page, hit: &Hit) -> RECT {
        page.hits.iter().find(|(_, h)| h == hit).map(|(rect, _)| *rect).unwrap_or_else(|| panic!("{hit:?}"))
    }

    fn middle(rect: RECT) -> POINT {
        POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 }
    }

    fn look_of(key: &str) -> Look {
        VIEW.with(|view| view.borrow().lights.iter().find(|light| light.key == key).unwrap().look)
    }

    /// Renders the window (dark and light, 150 %; all lights, one, asleep, off, scrolled); see
    /// `render_test` to look at it.
    #[test]
    fn lighting_window_renders() {
        DPI.set(144);
        lighting::set_battery(Some((64, false)));
        let mut lights = lighting::sample();
        let (mouse, case) = (lights[1].key.clone(), lights[2].key.clone());
        let picture = |name: &str, view: &View, size: (i32, i32)| {
            VIEW.with(|v| *v.borrow_mut() = view.clone());
            render_to(&format!("lighting-{name}"), size.0, size.1, |memory, client| {
                let page = render(memory, client, view);
                // Every part takes clicks where it is, none under the caption or outside.
                for (rect, hit) in &page.hits {
                    assert!(rect.left >= 0 && rect.right <= client.right, "{name} {hit:?}");
                }
                PAGE.with(|slot| *slot.borrow_mut() = page);
                let hits = (0..client.right).step_by(5).map(|x| hit_at(POINT { x, y: s(CAPTION) - 1 }));
                assert!(hits.flatten().all(|(_, hit)| hit == Hit::Close), "{name}");
            });
        };
        let width = s(WIDTH);
        lights[0].look = Look { effect: Effect::Aurora, ..lights[0].look };
        let mut view = View { lights: lights.clone(), picked: lighting::ALL.into() };
        let height = page_height(&view, width);
        picture("all", &view, (width, height));
        PAGE.with(|page| {
            let page = page.borrow();
            assert_eq!(page.height, height);
            let effects = page.hits.iter().filter(|(_, hit)| matches!(hit, Hit::Effect(_))).count();
            assert_eq!(effects, view.picked().unwrap().effects.len());
            // The page ends right under the last button.
            let last = page.hits.iter().filter(|(_, hit)| matches!(hit, Hit::Effect(_))).map(|(rect, _)| rect.bottom).max();
            assert_eq!(last, Some(height - s(BOTTOM)));
        });

        lighting::edit(&mut view.lights, lighting::ALL, Edit::Effect(Effect::Comet));
        crate::theme::set_light(true);
        view.picked = mouse.clone();
        picture("light-mouse", &view, (width, page_height(&view, width)));
        // Clicks and slides change the picked light only.
        let page = PAGE.with(|page| std::mem::take(&mut *page.borrow_mut()));
        let (point, hit) = (middle(find(&page, &Hit::Effect(Effect::Ocean))), Hit::Effect(Effect::Ocean));
        PAGE.with(|slot| *slot.borrow_mut() = page);
        assert_eq!(hit_at(point).map(|(_, hit)| hit), Some(hit.clone()));
        click(hit);
        assert_eq!((look_of(&mouse).effect, look_of(&case).effect), (Effect::Ocean, Effect::Comet));
        for level in 1..=100 {
            slide_to(100 + 4 * level, (Slide::Brightness, 100, 500), false);
            assert_eq!(i32::from(look_of(&mouse).brightness), level);
        }
        slide_to(500, (Slide::Speed, 100, 500), true);
        assert_eq!((look_of(&mouse).speed, look_of(&case).speed), (Look::FASTEST, 100));
        click(Hit::Power(lighting::ALL.into()));
        assert!(!look_of(&mouse).on && !look_of(&case).on);

        crate::theme::set_light(false);
        view.picked = case;
        view.lights[1].note = Note::Asleep;
        view.lights[0].look.on = false;
        view.lights[2].look = Look { effect: Effect::Campfire, speed: 60, ..view.lights[2].look };
        SCROLL.set(s(200));
        picture("scrolled", &view, (s(MIN_W), s(520)));
        SCROLL.set(0);
        // One light without drawn effects.
        view.lights.truncate(1);
        view.lights[0].effects = vec![Effect::Solid, Effect::Breathing];
        view.lights[0].look = Look { effect: Effect::Solid, color: SWATCHES[2], ..Look::UNTOUCHED };
        assert_eq!(rows(&view.lights).len(), 1);
        picture("one", &view, (width, page_height(&view, width)));
        view.lights.clear();
        picture("none", &view, (width, page_height(&view, width)));
        assert!(PAGE.with(|page| page.borrow().hits.len()) == 1, "only the close button");
        VIEW.with(|v| *v.borrow_mut() = View::default());
        lighting::set_battery(None);
        DPI.set(96);
    }

    #[test]
    fn drawn_keyboards_are_whole() {
        assert!(KEYS.iter().all(|line| line.iter().sum::<i32>() == 60));
        assert!(KEYS.iter().zip(KEY_NUMBERS).all(|(line, numbers)| line.len() == numbers.len()));
    }

    #[test]
    fn the_speed_slider_maps_both_ways() {
        assert_eq!([0, SPEED_STEPS / 2, SPEED_STEPS].map(speed_at), [Look::SLOWEST, 100, Look::FASTEST]);
        assert!((0..SPEED_STEPS).all(|step| speed_at(step) <= speed_at(step + 1)));
        for step in 0..=SPEED_STEPS {
            assert_eq!(speed_at(speed_step(speed_at(step))), speed_at(step));
        }
    }

    /// Shapes keep to the desk, side by side, however many there are.
    #[test]
    fn many_lights_fit_the_desk() {
        let sample = lighting::sample();
        let lights: Vec<Light> = sample.iter().cycle().take(9).cloned().collect();
        let desk = RECT { left: 100, top: 40, right: 676, bottom: 224 };
        let shapes = shapes(&lights, desk);
        assert!(shapes[0].1.left >= desk.left && shapes[8].1.right <= desk.right + 9);
        assert!(shapes.windows(2).all(|pair| pair[0].1.right <= pair[1].1.left));
    }
}
