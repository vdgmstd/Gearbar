//! Headphones and microphone of a listed device: Windows' own mute and "Allow / Don't allow" for the
//! device's audio endpoints, read back from Windows every time so changes made elsewhere (the volume
//! mixer, Sound settings) show up too.
//!
//! A device owns the endpoints whose container is its Bluetooth container (`bt:{…}` keys) or whose
//! parent device is its USB product (`hw` = vid / pid, e.g. a 2.4 GHz dongle). Mute is
//! `IAudioEndpointVolume`. "Don't allow" is `IPolicyConfig::SetEndpointVisibility`, what the Sound
//! control panel's "Disable" calls; it needs no elevation and survives reconnects and restarts. An
//! endpoint that is not allowed is hidden from every app: a Bluetooth headset whose hands-free
//! microphone is not allowed stays in its high-quality stereo mode.
use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_NOTPRESENT, DEVICE_STATE_UNPLUGGED, DEVICE_STATEMASK_ALL,
    EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, STGM_READ,
};
use windows::Win32::System::Variant::{VT_CLSID, VT_LPWSTR};
use windows::core::{GUID, HRESULT, IUnknown, Interface, PCWSTR};

/// Headphones / speakers (render) or microphone (capture).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flow {
    Output,
    Input,
}

/// What Windows says about one flow of a device, over all of its endpoints of that flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlowState {
    /// Every endpoint is "Don't allow" (disabled).
    pub disallowed: bool,
    /// At least one endpoint is active (plugged in, allowed): only then can it be muted.
    pub live: bool,
    /// Every active endpoint is muted. None while none is active.
    pub muted: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceAudio {
    pub output: Option<FlowState>,
    pub input: Option<FlowState>,
}

impl DeviceAudio {
    pub fn flow(&self, flow: Flow) -> Option<FlowState> {
        match flow {
            Flow::Output => self.output,
            Flow::Input => self.input,
        }
    }
}

/// The device a set of endpoints belongs to: its strip key and its USB product.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub key: String,
    pub hw: Option<(u16, u16)>,
}

/// One endpoint as read from Windows.
#[derive(Clone, Debug, Default)]
struct Endpoint {
    id: String,
    output: bool,
    state: u32,
    /// Container id without braces, upper case.
    container: String,
    /// Parent device instance id, e.g. `{1}.USB\VID_1532&PID_056C&MI_00\…`, upper case.
    parent: String,
    muted: Option<bool>,
}

/// True when the endpoint with this container / parent device belongs to `owner`.
fn owns(owner: &Owner, container: &str, parent: &str) -> bool {
    if let Some(cid) = owner.key.strip_prefix("bt:") {
        let cid = cid.trim_matches(|c| c == '{' || c == '}').to_ascii_uppercase();
        if !cid.is_empty() && cid == container {
            return true;
        }
    }
    if let Some((vid, pid)) = owner.hw {
        // `VID_1532&PID_056C` followed by `&`, `\` or the end, so 056C does not match 056C0.
        let tag = format!("VID_{vid:04X}&PID_{pid:04X}");
        if let Some(at) = parent.find(&tag) {
            return matches!(parent.as_bytes().get(at + tag.len()), None | Some(b'&') | Some(b'\\'));
        }
    }
    false
}

/// One flow's state over its endpoints: (state, muted when active). Endpoints Windows only
/// remembers (not present: a USB port the device once used, a gamepad now on Bluetooth, which
/// carries no audio) are no buttons; a flow with nothing else has none.
fn summarize(endpoints: &[(u32, Option<bool>)]) -> Option<FlowState> {
    let endpoints: Vec<(u32, Option<bool>)> = endpoints.iter().copied().filter(|(state, _)| *state != DEVICE_STATE_NOTPRESENT.0).collect();
    if endpoints.is_empty() {
        return None;
    }
    let disallowed = endpoints.iter().all(|(state, _)| *state == DEVICE_STATE_DISABLED.0);
    let active: Vec<Option<bool>> = endpoints.iter().filter(|(state, _)| *state == DEVICE_STATE_ACTIVE.0).map(|(_, m)| *m).collect();
    let known: Vec<bool> = active.iter().flatten().copied().collect();
    Some(FlowState { disallowed, live: !active.is_empty(), muted: if known.is_empty() { None } else { Some(known.iter().all(|m| *m)) } })
}

/// Endpoints of every owner, by owner key. Owners without audio endpoints are left out.
pub fn snapshot(owners: &[Owner]) -> HashMap<String, DeviceAudio> {
    let candidates: Vec<&Owner> = owners.iter().filter(|o| o.key.starts_with("bt:") || o.hw.is_some()).collect();
    if candidates.is_empty() {
        return HashMap::new();
    }
    let endpoints = with_com(|| unsafe { read_endpoints(true) }).unwrap_or_default();
    let mut out = HashMap::new();
    for owner in candidates {
        let mut flows: [Vec<(u32, Option<bool>)>; 2] = [Vec::new(), Vec::new()];
        for e in endpoints.iter().filter(|e| owns(owner, &e.container, &e.parent)) {
            flows[usize::from(!e.output)].push((e.state, e.muted));
        }
        let audio = DeviceAudio { output: summarize(&flows[0]), input: summarize(&flows[1]) };
        if audio.output.is_some() || audio.input.is_some() {
            out.insert(owner.key.clone(), audio);
        }
    }
    out
}

/// Whether each container's hands-free link is up, by container id (upper case, no braces). Windows
/// reads a classic Bluetooth device's battery level over that link (HFP) only; while it is down (the
/// device connected for stereo only) the level Windows keeps is an old one.
///
/// The link is up when the hands-free output or microphone is active, and down when one of them is
/// unplugged. An endpoint that is not allowed tells neither: "Fix Bluetooth sound quality" only
/// hides the microphone, the link stays up and the level keeps coming. Containers nothing is known
/// of are left out.
pub fn hands_free_up() -> HashMap<String, bool> {
    hands_free_from(&with_com(|| unsafe { read_endpoints(false) }).unwrap_or_default())
}

fn hands_free_from(endpoints: &[Endpoint]) -> HashMap<String, bool> {
    let mut out = HashMap::new();
    let hands_free = |e: &&Endpoint| !e.container.is_empty() && (!e.output || e.parent.contains("BTHHFENUM"));
    for e in endpoints.iter().filter(hands_free) {
        if e.state == DEVICE_STATE_ACTIVE.0 || e.state == DEVICE_STATE_UNPLUGGED.0 {
            *out.entry(e.container.clone()).or_insert(false) |= e.state == DEVICE_STATE_ACTIVE.0;
        }
    }
    out
}

/// Mutes or unmutes every active endpoint of `flow`. True when at least one changed.
pub fn set_muted(owner: &Owner, flow: Flow, mute: bool) -> bool {
    with_com(|| unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return false };
        let mut done = false;
        for e in read_endpoints(false).iter().filter(|e| e.output == (flow == Flow::Output) && e.state == DEVICE_STATE_ACTIVE.0) {
            if !owns(owner, &e.container, &e.parent) {
                continue;
            }
            let id = wide(&e.id);
            let Ok(dev) = en.GetDevice(PCWSTR(id.as_ptr())) else { continue };
            let Ok(volume) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { continue };
            done |= volume.SetMute(mute, std::ptr::null()).is_ok();
        }
        done
    })
    .unwrap_or(false)
}

/// Allows or disallows every endpoint of `flow` in Windows. True when at least one changed.
pub fn set_allowed(owner: &Owner, flow: Flow, allowed: bool) -> bool {
    with_com(|| unsafe {
        let Some(policy) = PolicyConfig::new() else { return false };
        let mut done = false;
        for e in read_endpoints(false).iter().filter(|e| e.output == (flow == Flow::Output)) {
            if !owns(owner, &e.container, &e.parent) || (e.state == DEVICE_STATE_DISABLED.0) != allowed {
                continue;
            }
            done |= policy.set_visibility(&e.id, allowed);
        }
        done
    })
    .unwrap_or(false)
}

/// Runs `f` with COM up on this thread; an apartment already there is reused.
fn with_com<T>(f: impl FnOnce() -> T) -> Option<T> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // RPC_E_CHANGED_MODE: the thread is already in the MTA, which works just as well.
        let ours = hr.is_ok();
        let out = f();
        if ours {
            CoUninitialize();
        }
        Some(out)
    }
}

unsafe fn read_endpoints(with_mute: bool) -> Vec<Endpoint> {
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return Vec::new() };
        let mut out = Vec::new();
        for (flow, output) in [(eRender, true), (eCapture, false)] {
            read_flow(&en, flow, output, with_mute, &mut out);
        }
        out
    }
}

unsafe fn read_flow(en: &IMMDeviceEnumerator, flow: EDataFlow, output: bool, with_mute: bool, out: &mut Vec<Endpoint>) {
    unsafe {
        let Ok(all) = en.EnumAudioEndpoints(flow, DEVICE_STATE(DEVICE_STATEMASK_ALL)) else { return };
        let Ok(count) = all.GetCount() else { return };
        for i in 0..count {
            let Ok(dev) = all.Item(i) else { continue };
            let Ok(state) = dev.GetState() else { continue };
            let Ok(raw) = dev.GetId() else { continue };
            let id = raw.to_string().unwrap_or_default();
            CoTaskMemFree(Some(raw.0 as *const c_void));
            let (container, parent) = owner_props(&dev);
            let muted = if with_mute && state == DEVICE_STATE_ACTIVE {
                dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).and_then(|v| v.GetMute()).ok().map(|m| m.as_bool())
            } else {
                None
            };
            out.push(Endpoint { id, output, state: state.0, container, parent, muted });
        }
    }
}

/// PKEY_Device_ContainerId.
const CONTAINER_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };
/// Instance id of the endpoint's parent device (the audio adapter it belongs to).
const PARENT_INSTANCE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc), pid: 2 };

unsafe fn owner_props(dev: &IMMDevice) -> (String, String) {
    unsafe {
        let Ok(store) = dev.OpenPropertyStore(STGM_READ) else { return Default::default() };
        let mut container = String::new();
        if let Ok(mut pv) = store.GetValue(&CONTAINER_ID) {
            if pv.Anonymous.Anonymous.vt == VT_CLSID && !pv.Anonymous.Anonymous.Anonymous.puuid.is_null() {
                container = format!("{:?}", *pv.Anonymous.Anonymous.Anonymous.puuid).to_ascii_uppercase();
            }
            let _ = PropVariantClear(&mut pv);
        }
        let mut parent = String::new();
        if let Ok(mut pv) = store.GetValue(&PARENT_INSTANCE) {
            if pv.Anonymous.Anonymous.vt == VT_LPWSTR {
                parent = PCWSTR::from_raw(pv.Anonymous.Anonymous.Anonymous.pwszVal.0).to_string().unwrap_or_default().to_ascii_uppercase();
            }
            let _ = PropVariantClear(&mut pv);
        }
        (container, parent)
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// `IPolicyConfig` (Windows 7 and later; undocumented, used by the Sound control panel). Only
/// SetEndpointVisibility is called, through the vtable: 3 IUnknown slots + 11 methods before it.
struct PolicyConfig(*mut c_void);

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
const SET_ENDPOINT_VISIBILITY: usize = 14;

impl PolicyConfig {
    unsafe fn new() -> Option<Self> {
        unsafe {
            let unknown: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).ok()?;
            let mut raw = std::ptr::null_mut();
            unknown.query(&IID_POLICY_CONFIG, &mut raw).ok().ok()?;
            if raw.is_null() {
                return None;
            }
            Some(Self(raw))
        }
    }

    unsafe fn set_visibility(&self, id: &str, visible: bool) -> bool {
        unsafe {
            let id = wide(id);
            let vtbl = *(self.0 as *const *const usize);
            let call: extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT = std::mem::transmute(*vtbl.add(SET_ENDPOINT_VISIBILITY));
            call(self.0, PCWSTR(id.as_ptr()), i32::from(visible)).is_ok()
        }
    }
}

impl Drop for PolicyConfig {
    fn drop(&mut self) {
        // Release the reference `query` added.
        unsafe {
            let _ = IUnknown::from_raw(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(key: &str, hw: Option<(u16, u16)>) -> Owner {
        Owner { key: key.into(), hw }
    }

    /// Read-only probe of this PC's endpoints (`GEARBAR_AUDIO_PROBE` = `key|vid|pid;...`).
    #[test]
    #[ignore]
    fn probe_endpoints() {
        let owners: Vec<Owner> = std::env::var("GEARBAR_AUDIO_PROBE")
            .unwrap_or_default()
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|item| {
                let parts: Vec<&str> = item.split('|').collect();
                let hw = match (parts.get(1).and_then(|v| v.parse().ok()), parts.get(2).and_then(|v| v.parse().ok())) {
                    (Some(vid), Some(pid)) => Some((vid, pid)),
                    _ => None,
                };
                owner(parts[0], hw)
            })
            .collect();
        let endpoints = with_com(|| unsafe { read_endpoints(true) }).unwrap_or_default();
        for e in &endpoints {
            let mine: Vec<&str> = owners.iter().filter(|o| owns(o, &e.container, &e.parent)).map(|o| o.key.as_str()).collect();
            println!(
                "{} state {} muted {:?} out {} container {} parent {} -> {:?}",
                e.id, e.state, e.muted, e.output, e.container, e.parent, mine
            );
        }
        for (key, audio) in snapshot(&owners) {
            println!("{key}: {audio:?}");
        }
    }

    #[test]
    fn bluetooth_devices_own_their_container() {
        let wf = owner("bt:{DE5A0D61-FAF6-57D0-A686-C919F633C37D}", None);
        assert!(owns(&wf, "DE5A0D61-FAF6-57D0-A686-C919F633C37D", "{1}.BTHHFENUM\\BTHHFPAUDIO\\B&1D42E826&1&97"));
        assert!(!owns(&wf, "DCF223DC-E412-5016-9F6D-F977CF00C37F", ""));
    }

    #[test]
    fn the_hands_free_link_shows_in_its_output_too() {
        let mic = |container: &str, state: DEVICE_STATE| Endpoint { container: container.into(), state: state.0, ..Default::default() };
        let stereo = |container: &str| Endpoint {
            output: true,
            parent: "{1}.BTHENUM\\{0000110B-0000-1000-8000-00805F9B34FB}_LOCALMFG&005D\\A".into(),
            ..mic(container, DEVICE_STATE_ACTIVE)
        };
        let output = |container: &str, state| Endpoint {
            output: true,
            parent: "{1}.BTHHFENUM\\BTHHFPAUDIO\\B&4032AB9&1&97".into(),
            ..mic(container, state)
        };
        let up = hands_free_from(&[
            // The real case: a speaker whose microphone GearBar does not allow, its level coming in.
            stereo("SPEAKER"),
            output("SPEAKER", DEVICE_STATE_ACTIVE),
            mic("SPEAKER", DEVICE_STATE_DISABLED),
            // Earbuds connected for stereo only.
            stereo("STEREO"),
            output("STEREO", DEVICE_STATE_UNPLUGGED),
            mic("STEREO", DEVICE_STATE_DISABLED),
            mic("MIC", DEVICE_STATE_ACTIVE),
            // Both not allowed, or only remembered: nothing known.
            stereo("HIDDEN"),
            output("HIDDEN", DEVICE_STATE_DISABLED),
            mic("HIDDEN", DEVICE_STATE_DISABLED),
            mic("GONE", DEVICE_STATE_NOTPRESENT),
            mic("", DEVICE_STATE_ACTIVE),
        ]);
        let expected = [("SPEAKER", true), ("STEREO", false), ("MIC", true)];
        assert_eq!(up, expected.map(|(container, up)| (container.to_string(), up)).into());
    }

    #[test]
    fn usb_devices_own_their_product_only() {
        let kraken = owner("razer:kraken-v4", Some((0x1532, 0x056C)));
        assert!(owns(&kraken, "X", "{1}.USB\\VID_1532&PID_056C&MI_00\\7&274CC5D9&0&0000"));
        assert!(owns(&kraken, "X", "{1}.USB\\VID_1532&PID_056C\\7&274CC5D9"));
        // The cable is another product, and a longer id is not a match.
        assert!(!owns(&kraken, "X", "{1}.USB\\VID_1532&PID_056B&MI_00\\9&27C33172&0&0000"));
        assert!(!owns(&kraken, "X", "{1}.USB\\VID_1532&PID_056C0\\9"));
        assert!(!owns(&owner("razer:x", None), "X", "{1}.USB\\VID_1532&PID_056C&MI_00\\7"));
    }

    #[test]
    fn a_flow_is_summed_up_over_its_endpoints() {
        const ON: u32 = 1;
        const OFF: u32 = 2;
        const GONE: u32 = 4;
        const UNPLUGGED: u32 = 8;
        assert_eq!(summarize(&[]), None);
        // Kraken: Game and Chat outputs, one muted elsewhere: not muted as a whole.
        assert_eq!(
            summarize(&[(ON, Some(true)), (ON, Some(false))]),
            Some(FlowState { disallowed: false, live: true, muted: Some(false) })
        );
        assert_eq!(summarize(&[(ON, Some(true)), (ON, Some(true))]).unwrap().muted, Some(true));
        // Bluetooth headphones switched off: nothing to mute, but still allowed or not.
        assert_eq!(summarize(&[(UNPLUGGED, None)]), Some(FlowState { disallowed: false, live: false, muted: None }));
        // Only remembered by Windows (a DualSense on Bluetooth, an old USB port): no buttons.
        assert_eq!(summarize(&[(GONE, None), (GONE, None)]), None);
        assert!(summarize(&[(GONE, None), (ON, Some(false))]).unwrap().live);
        // Not allowed only when every endpoint is.
        assert!(summarize(&[(OFF, None)]).unwrap().disallowed);
        assert!(!summarize(&[(OFF, None), (ON, Some(false))]).unwrap().disallowed);
    }
}
