//! SteelSeries GG status reader for the Apex Pro TKL Wireless.
use std::ffi::c_void;
use std::io::Read;
use std::path::PathBuf;
use std::ptr::null;

use serde_json::Value;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

use crate::device::{DeviceKind, DeviceStatus, PollContext};
use crate::util::wide;

const MAX_JSON: usize = 1024 * 1024;
const PROVIDER: &str = "SteelSeries GG";

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn new(handle: *mut c_void) -> Option<Self> {
        (!handle.is_null()).then(|| Self(handle))
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn local_port(value: &Value) -> Option<u16> {
    let raw = value.as_str()?.strip_prefix("127.0.0.1:")?;
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok().filter(|port| *port != 0)
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(
            |(index, byte)| {
                if matches!(index, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() }
            },
        )
}

fn get(session: &HttpHandle, port: u16, path: &str) -> Option<Value> {
    let path = wide(path);
    unsafe {
        let connection = HttpHandle::new(WinHttpConnect(session.0, w!("127.0.0.1"), port, 0))?;
        let request =
            HttpHandle::new(WinHttpOpenRequest(connection.0, w!("GET"), PCWSTR(path.as_ptr()), None, None, null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()))
            .ok()?;
        // The vendor's self-signed server is reached only by literal loopback, with redirects and proxies disabled.
        let certificate_flags = SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_CN_INVALID;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_SECURITY_FLAGS, Some(&certificate_flags.to_ne_bytes())).ok()?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let mut status = 0u32;
        let mut length = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&mut status as *mut u32).cast()),
            &mut length,
            std::ptr::null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }

        let mut bytes = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut count = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut count).ok()?;
            if count == 0 {
                return serde_json::from_slice(&bytes).ok();
            }
            if bytes.len() + count as usize > MAX_JSON {
                return None;
            }
            bytes.extend_from_slice(&chunk[..count as usize]);
        }
    }
}

fn read_status() -> Option<(i32, bool)> {
    let path = PathBuf::from(std::env::var_os("ProgramData")?).join("SteelSeries/GG/coreProps.json");
    let mut properties = Vec::new();
    std::fs::File::open(path).ok()?.take((MAX_JSON + 1) as u64).read_to_end(&mut properties).ok()?;
    if properties.len() > MAX_JSON {
        return None;
    }
    let config: Value = serde_json::from_slice(&properties).ok()?;
    let engine_port = local_port(&config["encryptedAddress"])?;
    let gg_port = local_port(&config["ggEncryptedAddress"])?;
    let session = unsafe {
        let session = HttpHandle::new(WinHttpOpen(w!("GearBar"), WINHTTP_ACCESS_TYPE_NO_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 2500, 2500, 2500, 2500).ok()?;
        session
    };
    let active = get(&session, gg_port, "/v1/loadouts/active")?;
    let id = active["activeLoadout"]["id"].as_str().filter(|id| valid_id(id))?;
    let state = get(&session, engine_port, &format!("/v2/device/config/loadout?device=apex_pro_tkl_wireless&loadoutId={id}"))?;
    parse_status(&state)
}

fn parse_status(state: &Value) -> Option<(i32, bool)> {
    let statuses = &state["loadoutConfiguration"]["statuses"];
    let connection = &statuses["wirelessConnection"];
    if !["twoFourGHZStatus", "wiredStatus", "btStatus"].iter().any(|key| connection[*key].as_str() == Some("connected")) {
        return None;
    }
    let battery = &statuses["batteryLevels"];
    if battery["statusKnown"].as_bool() != Some(true) {
        return None;
    }
    let percent = battery["percent"].as_f64().filter(|value| (0.0..=100.0).contains(value))?;
    Some((percent.round_ties_even() as i32, battery["charging"].as_bool() == Some(true)))
}

/// USB products of the Apex Pro TKL Wireless (as the 1.5.5 reader listed them). The reading claims
/// whichever is present, so no generic reader picks that product up as a second device.
const APEX_PRO_TKL_WIRELESS: [u16; 3] = [0x1632, 0x1630, 0x1633];

pub fn poll(ctx: &mut PollContext) {
    if let Some((percent, charging)) = read_status() {
        let pid = APEX_PRO_TKL_WIRELESS
            .into_iter()
            .find(|pid| ctx.colls.iter().any(|c| c.vid == 0x1038 && c.pid == *pid))
            .unwrap_or(APEX_PRO_TKL_WIRELESS[0]);
        ctx.add(
            DeviceStatus {
                key: "steelseries:apex-pro-tkl-wireless".into(),
                name: "SteelSeries Apex Pro TKL Wireless".into(),
                via: PROVIDER.into(),
                kind: DeviceKind::Keyboard,
                percent,
                charging,
                ..Default::default()
            },
            0x1038,
            pid,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scopes_gg_ports_and_loadout_ids() {
        assert_eq!(local_port(&json!("127.0.0.1:6327")), Some(6327));
        for invalid in ["127.0.0.2:1", "127.0.0.1:0", "127.0.0.1:1/path", "127.0.0.1:80@foo", "127.0.0.1:+4"] {
            assert_eq!(local_port(&json!(invalid)), None);
        }
        assert!(valid_id("00000000-0000-0000-0000-000000000000"));
        assert!(!valid_id("00000000-0000-0000-0000-00000000000/"));
    }

    #[test]
    fn reads_a_confirmed_battery_from_an_active_gg_device() {
        let mut sample = json!({"loadoutConfiguration":{"statuses":{
            "wirelessConnection":{"twoFourGHZStatus":"connected"},
            "batteryLevels":{"statusKnown":true,"percent":80,"charging":false}
        }}});
        assert_eq!(parse_status(&sample), Some((80, false)));
        sample["loadoutConfiguration"]["statuses"]["wirelessConnection"]["twoFourGHZStatus"] = json!("disconnected");
        assert_eq!(parse_status(&sample), None);
    }
}
