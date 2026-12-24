//! Which key is where on a keyboard, and which were pressed a moment ago: for the effect that
//! lights up what is typed.
//!
//! Keys go by their number in the HID usage tables (page 07), that is by their place, not by what
//! they type. Of a press only its time is kept, over that of the key's last one, and only while
//! such an effect is on: the program does not listen otherwise.
use std::sync::atomic::{AtomicU64, Ordering};

use super::scenes::seconds;

/// Lamps of keyboards that have one for each key, at least.
pub(super) const LAMPS: u16 = 40;

/// The keys of a full keyboard, by lines and columns as Razer and others number them; 0: none.
/// The key at the left of Enter on European keyboards goes by the number of the one above Enter:
/// Windows does not tell them apart.
#[rustfmt::skip]
const PLACES: [[u8; 21]; 6] = [
    [0x29, 0, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0, 0, 0, 0],
    [0x35, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E, 0x2A, 0x49, 0x4A, 0x4B, 0x53, 0x54, 0x55, 0x56],
    [0x2B, 0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x31, 0x4C, 0x4D, 0x4E, 0x5F, 0x60, 0x61, 0x57],
    [0x39, 0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34, 0x31, 0x28, 0, 0, 0, 0x5C, 0x5D, 0x5E, 0],
    [0xE1, 0x64, 0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0, 0xE5, 0, 0x52, 0, 0x59, 0x5A, 0x5B, 0x58],
    [0xE0, 0xE3, 0xE2, 0, 0, 0, 0x2C, 0, 0, 0, 0xE6, 0xE7, 0x65, 0xE4, 0x50, 0x51, 0x4F, 0, 0x62, 0x63, 0],
];

/// The key in `row` and `column` of a keyboard whose first column of `PLACES` is its `first`.
pub(super) fn at(row: u8, column: u8, first: u8) -> u8 {
    let line = PLACES.get(usize::from(row));
    column.checked_sub(first).and_then(|column| line?.get(usize::from(column)).copied()).unwrap_or(0)
}

/// The key a device names, by the numbers used here.
pub(super) fn named(usage: u8) -> u8 {
    if usage == 0x32 { 0x31 } else { usage }
}

/// Pause: it has a sequence of its own instead of a scan code.
pub const PAUSE: u8 = 0x48;

/// The key of a scan code (set 1, as Windows reports it; `extended`: with the prefix E0).
pub fn of_scan_code(code: u16, extended: bool) -> Option<u8> {
    #[rustfmt::skip]
    const PLAIN: [u8; 0x59] = [
        0, 0x29, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E, 0x2A, 0x2B,
        0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x28, 0xE0, 0x04, 0x16,
        0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34, 0x35, 0xE1, 0x31, 0x1D, 0x1B, 0x06, 0x19,
        0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0xE5, 0x55, 0xE2, 0x2C, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E,
        0x3F, 0x40, 0x41, 0x42, 0x43, 0x53, 0x47, 0x5F, 0x60, 0x61, 0x56, 0x5C, 0x5D, 0x5E, 0x57, 0x59,
        0x5A, 0x5B, 0x62, 0x63, 0x46, 0, 0x64, 0x44, 0x45,
    ];
    const EXTENDED: [(u16, u8); 19] = [
        (0x1C, 0x58),
        (0x1D, 0xE4),
        (0x35, 0x54),
        (0x37, 0x46),
        (0x38, 0xE6),
        (0x46, 0x48),
        (0x47, 0x4A),
        (0x48, 0x52),
        (0x49, 0x4B),
        (0x4B, 0x50),
        (0x4D, 0x4F),
        (0x4F, 0x4D),
        (0x50, 0x51),
        (0x51, 0x4E),
        (0x52, 0x49),
        (0x53, 0x4C),
        (0x5B, 0xE3),
        (0x5C, 0xE7),
        (0x5D, 0x65),
    ];
    let key = if extended {
        EXTENDED.iter().find(|(scan, _)| *scan == code).map(|(_, key)| *key)
    } else {
        match code {
            0x64..=0x6E => Some(0x68 + (code - 0x64) as u8), // F13-F23
            0x76 => Some(0x73),
            // Japanese and Brazilian keyboards.
            0x70 => Some(0x88),
            0x73 => Some(0x87),
            0x79 => Some(0x8A),
            0x7B => Some(0x8B),
            0x7D => Some(0x89),
            0x7E => Some(0x85),
            _ => PLAIN.get(usize::from(code)).copied(),
        }
    };
    key.filter(|&key| key != 0)
}

/// By key: when it went down in milliseconds, times two, plus one while it is held; then when it
/// came up. 0: not lately.
static DOWN: [AtomicU64; 256] = [const { AtomicU64::new(0) }; 256];
static UP: [AtomicU64; 256] = [const { AtomicU64::new(0) }; 256];

/// A key nobody reported released (a window of an administrator took the keyboard, say) counts as
/// held no longer than this.
const LONGEST: f64 = 20.0;

fn now() -> u64 {
    (seconds() * 1000.0) as u64 + 1
}

/// A key went down or came up. Repeats of a held key tell that it still is.
pub fn pressed(key: u8, down: bool) {
    let (slot, up) = (&DOWN[usize::from(key)], &UP[usize::from(key)]);
    let held = slot.load(Ordering::Relaxed) & 1 != 0;
    if down {
        slot.store(now() << 1 | 1, Ordering::Relaxed);
    } else if held {
        up.store(now(), Ordering::Relaxed);
        slot.fetch_and(!1, Ordering::Relaxed);
    }
}

/// Forgets every press.
pub fn forget() {
    for slot in DOWN.iter().chain(&UP) {
        slot.store(0, Ordering::Relaxed);
    }
}

/// Seconds since the key was let go, 0 while it is held; None when that is long ago.
pub(super) fn since(key: u8) -> Option<f64> {
    let down = DOWN[usize::from(key)].load(Ordering::Relaxed);
    if key == 0 || down == 0 {
        return None;
    }
    let ago = |then: u64| now().saturating_sub(then) as f64 / 1000.0;
    if down & 1 != 0 {
        return (ago(down >> 1) < LONGEST).then_some(0.0);
    }
    Some(ago(UP[usize::from(key)].load(Ordering::Relaxed))).filter(|&ago| ago < 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_their_places() {
        // A BlackWidow V4 Pro starts with two columns of its own (its dial, its macro keys).
        assert_eq!([at(0, 2, 2), at(3, 3, 2), at(5, 8, 2), at(1, 1, 2), at(6, 4, 2)], [0x29, 0x04, 0x2C, 0, 0]);
        assert_eq!([at(1, 0, 0), at(5, 20, 0), at(1, 21, 0)], [0x35, 0, 0]);
        // Every key once, but the one that stands for two.
        let mut all: Vec<u8> = PLACES.iter().flatten().copied().filter(|&key| key != 0).collect();
        all.sort_unstable();
        let twice: Vec<u8> = all.windows(2).filter(|pair| pair[0] == pair[1]).map(|pair| pair[0]).collect();
        assert_eq!((twice, all.len()), (vec![0x31], 106));
        // Windows reports each of them.
        let known: Vec<u8> = (0..0x60).flat_map(|code| [false, true].map(|e| of_scan_code(code, e))).flatten().collect();
        assert!(all.iter().all(|key| known.contains(key)), "{:02X?}", all.iter().filter(|key| !known.contains(key)).collect::<Vec<_>>());
    }

    #[test]
    fn scan_codes_are_the_usual() {
        let plain = [(0x1E, 0x04), (0x2C, 0x1D), (0x39, 0x2C), (0x44, 0x43), (0x57, 0x44), (0x52, 0x62)];
        assert!(plain.iter().all(|&(code, key)| of_scan_code(code, false) == Some(key)));
        assert_eq!([0x73, 0x7D, 0x64, 0x54].map(|code| of_scan_code(code, false)), [0x87, 0x89, 0x68, 0x46].map(Some));
        assert_eq!((of_scan_code(0x4B, true), of_scan_code(0x2A, true), of_scan_code(0x200, false)), (Some(0x50), None, None));
    }

    /// Uses keys no keyboard of the other tests has.
    #[test]
    fn presses_fade() {
        assert_eq!(since(0xA5), None);
        pressed(0xA5, false);
        assert_eq!(since(0xA5), None, "never went down");
        pressed(0xA5, true);
        pressed(0xA5, true);
        assert_eq!(since(0xA5), Some(0.0));
        pressed(0xA5, false);
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(since(0xA5).is_some_and(|ago| (0.02..1.0).contains(&ago)));
    }
}
