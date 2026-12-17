//! Ends a Classic Bluetooth device's connection to the PC. A game controller (DualSense,
//! DualShock 4) turns itself off when it loses the link; headphones and other devices stay paired
//! and connect again from the device or from Windows. Needs no administrator rights.
use windows::Win32::Devices::Bluetooth::{
    BLUETOOTH_ADDRESS, BLUETOOTH_ADDRESS_0, BLUETOOTH_FIND_RADIO_PARAMS, BluetoothFindFirstRadio, BluetoothFindNextRadio,
    BluetoothFindRadioClose, BluetoothRemoveDevice,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::IO::DeviceIoControl;

/// `IOCTL_BTH_DISCONNECT_DEVICE` (bthioctl.h): input is the device's 8-byte BTH_ADDR.
const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x0041_000C;

/// Asks each Bluetooth radio in turn to drop `address` (as in "BTHENUM\DEV_A0AB51123456":
/// 0xA0AB51123456). True when a radio did.
pub fn disconnect(address: u64) -> bool {
    let input = address.to_le_bytes();
    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio = HANDLE::default();
        let Ok(find) = BluetoothFindFirstRadio(&params, &mut radio) else { return false };
        let done = loop {
            let done =
                DeviceIoControl(radio, IOCTL_BTH_DISCONNECT_DEVICE, Some(input.as_ptr().cast()), input.len() as u32, None, 0, None, None)
                    .is_ok();
            let _ = CloseHandle(radio);
            if done || BluetoothFindNextRadio(find, &mut radio).is_err() {
                break done;
            }
        };
        let _ = BluetoothFindRadioClose(find);
        done
    }
}

/// Removes the device from Windows (unpairs it): to use it again it has to be paired anew. True
/// when Windows removed it.
pub fn remove(address: u64) -> bool {
    let address = BLUETOOTH_ADDRESS { Anonymous: BLUETOOTH_ADDRESS_0 { ullLong: address } };
    unsafe { BluetoothRemoveDevice(&address) == 0 }
}

/// A Bluetooth address from text holding its 12 hex digits, with or without separators
/// ("a0ab51123456", "A0:AB:51:12:34:56"), as Windows reports a Bluetooth HID device's serial number.
pub fn parse_address(text: &str) -> Option<u64> {
    let digits: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let separators_only = text.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '-');
    (digits.len() == 12 && separators_only).then(|| u64::from_str_radix(&digits, 16).ok()).flatten().filter(|&a| a != 0)
}

#[cfg(test)]
mod tests {
    use super::parse_address;

    #[test]
    fn addresses_from_serial_numbers() {
        assert_eq!(parse_address("a0ab51123456"), Some(0xA0AB_5112_3456));
        assert_eq!(parse_address("A0:AB:51:12:34:56"), Some(0xA0AB_5112_3456));
        assert_eq!(parse_address("a0-ab-51-12-34-56"), Some(0xA0AB_5112_3456));
        assert_eq!(parse_address(""), None);
        assert_eq!(parse_address("000000000000"), None);
        assert_eq!(parse_address("PS5-CONTROLLER"), None);
        assert_eq!(parse_address("a0ab5112345"), None);
    }
}
