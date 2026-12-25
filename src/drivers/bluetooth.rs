//! Bluetooth fallback: Windows keeps the level it reads over HFP (classic) or the GATT Battery
//! Service (LE) in a device property, the same value Settings > Bluetooth & devices shows. A
//! classic device's level is only refreshed while its hands-free link is up: with a device
//! connected for stereo only the property keeps an old level, which is not shown (the level reads
//! "?").
//! When that property is missing, mice/keyboards/headsets are also probed over the standard BLE
//! Battery Service (GATT 0x2A19). Fast Pair earbuds get their left / right / case split from BLE
//! broadcasts.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_DEVNODE_STATUS_FLAGS, CM_Get_DevNode_Status, CM_PROB, CR_SUCCESS, DN_HAS_PROBLEM,
};
use windows::Win32::Devices::Properties::{DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_FriendlyName, DEVPKEY_DeviceContainer_Category};

use super::sdi::{BT_BATTERY, BT_BATTERY_TIME, CLASS_OF_DEVICE, DevSet, IS_CONNECTED, NODE_STARTED, container_of_interface};
use crate::audio_endpoints;
use crate::ble;
use crate::device::{DeviceKind, DeviceStatus, NoLevel, PollContext};
use crate::drivers::sony_headphones;
use crate::hid;
use crate::util::{guess_kind, sleep_ms};

/// Bluetooth address from a main device node id ("BTHENUM\DEV_6CFBED129847\...").
fn bt_address(inst: &str) -> Option<u64> {
    let p = inst.find("\\DEV_")? + 5;
    let hex = inst.get(p..p + 12)?;
    u64::from_str_radix(hex, 16).ok()
}

fn kind_from_class_of_device(cod: u32) -> DeviceKind {
    let (major, minor) = ((cod >> 8) & 0x1F, (cod >> 2) & 0x3F);
    match major {
        0x02 => DeviceKind::Phone,
        0x04 => DeviceKind::Headset,
        0x05 if minor & 0x0F == 0x01 || minor & 0x0F == 0x02 => DeviceKind::Gamepad,
        0x05 if minor >> 4 == 1 => DeviceKind::Keyboard,
        0x05 if minor >> 4 == 2 => DeviceKind::Mouse,
        _ => DeviceKind::Other,
    }
}

fn kind_from_category(c: &str) -> DeviceKind {
    if c == "Communication.Phone" || c.starts_with("Communication.Phone.") {
        DeviceKind::Phone
    } else if c == "Input.Keyboard" {
        DeviceKind::Keyboard
    } else if c == "Input.Mouse" {
        DeviceKind::Mouse
    } else if c == "Input.Gaming" {
        DeviceKind::Gamepad
    } else if c.starts_with("Communication.Headset") || c == "Audio.Headphones" {
        DeviceKind::Headset
    } else {
        DeviceKind::Other
    }
}

/// Bluetooth's class of device only says "audio": earbuds (Sony WF-…, Galaxy Buds, AirPods …)
/// and portable speakers (JBL Flip, UE Boom …) are told apart from headsets by their name.
fn refine_audio(kind: DeviceKind, name: &str) -> DeviceKind {
    match (kind, guess_kind(name)) {
        (DeviceKind::Headset, by_name @ (DeviceKind::Earbuds | DeviceKind::Speaker)) => by_name,
        _ => kind,
    }
}

fn strip_service_suffix(n: String) -> String {
    for suf in [" Hands-Free AG", " Hands-Free", " Avrcp Transport", " Stereo", " Audio Gateway"] {
        if n.len() > suf.len() && n.ends_with(suf) {
            return n[..n.len() - suf.len()].to_string();
        }
    }
    n
}

/// Portable speakers (e.g. the JBL Go 3, which only speaks A2DP/AVRCP) do not give Windows a
/// battery level. Show them anyway, as a speaker with an unknown ("?") level, instead of dropping
/// them just because there is no level property.
fn is_portable_speaker(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("jbl go 3") || n.contains("jbl go3") || n.contains("speaker") || n.contains("głośnik")
}

/// Vendor drivers (AirPods, ...) also say "Bluetooth"; dedupe them by name, our own entries by key.
fn is_duplicate(candidate: &DeviceStatus, existing: &[DeviceStatus]) -> bool {
    existing.iter().any(|o| o.key == candidate.key || (!o.key.starts_with("bt:") && o.name == candidate.name))
}

fn apply_fast_pair(s: &mut DeviceStatus, b: &ble::FastPairBattery) {
    let (mut dis, mut chg) = (-1, -1);
    for (p, c) in [(b.left, b.left_chg), (b.right, b.right_chg)] {
        if p < 0 {
            continue;
        }
        let dst = if c { &mut chg } else { &mut dis };
        if *dst < 0 || p < *dst {
            *dst = p;
        }
    }
    if dis >= 0 || chg >= 0 {
        s.percent = if dis >= 0 { dis } else { chg };
        s.charging = dis < 0;
        s.level_text.clear();
        s.no_level = None;
    }
    let mut parts = Vec::new();
    for (label, p, c) in [("L", b.left, b.left_chg), ("R", b.right, b.right_chg), ("case", b.case, b.case_chg)] {
        if p >= 0 {
            parts.push(format!("{label} {p}%{}", if c { " ⚡" } else { "" }));
        }
    }
    s.detail = parts.join(", ");
    // A left and a right level: whatever Bluetooth's class said, these are earbuds.
    if (b.left >= 0 || b.right >= 0) && matches!(s.kind, DeviceKind::Headset | DeviceKind::Other) {
        s.kind = DeviceKind::Earbuds;
    }
}

/// The Sony protocol service a node stands for ("BTHENUM\{956C7B26-…}_VID&…").
fn sony_service(inst: &str) -> Option<windows::core::GUID> {
    let id = inst.strip_prefix("BTHENUM\\{")?.get(..36)?.to_ascii_uppercase();
    [sony_headphones::SERVICE_V2, sony_headphones::SERVICE_V1].into_iter().find(|g| format!("{g:?}").to_ascii_uppercase() == id)
}

/// What Sony headphones or earbuds reported over their own service: each bud and the case, or the
/// one battery of headphones. Live, so it wins over Windows' level.
fn apply_sony(s: &mut DeviceStatus, l: &sony_headphones::Levels) {
    if l.left.is_some() || l.right.is_some() || (l.case.is_some() && l.single.is_none()) {
        let (left, left_charging) = l.left.unwrap_or((-1, false));
        let (right, right_charging) = l.right.unwrap_or((-1, false));
        let buds = crate::device::Buds { left, right, left_charging, right_charging, case: l.case };
        (s.percent, s.charging) = buds.weaker().or(l.case).unwrap_or((-1, false));
        s.kind = DeviceKind::Earbuds;
        s.buds = Some(buds);
    } else if let Some((percent, charging)) = l.single {
        (s.percent, s.charging) = (percent, charging);
    } else {
        return;
    }
    s.level_text.clear();
    s.no_level = None;
}

struct Found {
    pct: u8,
    name: String,
    connected: bool,
    /// Read from a classic (BTHENUM) node: refreshed over the hands-free link only.
    classic: bool,
    /// When Windows wrote the level (FILETIME).
    updated: Option<u64>,
    /// When the hands-free service the level came over was started, with the computer (FILETIME).
    started: Option<u64>,
    /// Set when the level is an old one.
    no_level: Option<NoLevel>,
}

/// 100 ns ticks in a second: the unit of Windows' FILETIME.
const TICKS_PER_SEC: u64 = 10_000_000;

/// After the hands-free link comes up, a level written before it was last seen down is held back
/// this long for the device's own report (it usually comes within a second or two of connecting).
const FRESH_WAIT: u64 = 60 * TICKS_PER_SEC;

/// A level written this recently counts whatever the hands-free link looks like: Windows has just
/// heard from the device.
const RECENT: u64 = 30 * 60 * TICKS_PER_SEC;

/// The device nodes of the hands-free service, where Windows keeps the level read over it.
const HANDS_FREE_NODE: &str = "BTHENUM\\{0000111E-";

fn now_filetime() -> u64 {
    const UNIX_EPOCH_AS_FILETIME: u64 = 116_444_736_000_000_000;
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| UNIX_EPOCH_AS_FILETIME + (d.as_nanos() / 100) as u64).unwrap_or(0)
}

/// What GearBar has seen of one device's hands-free link (FILETIMEs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LinkSeen {
    /// The last poll that found the link down.
    down_at: Option<u64>,
    /// The first poll that found it up again since then.
    up_since: Option<u64>,
}

impl LinkSeen {
    fn saw(&mut self, up: bool, now: u64) {
        if up {
            self.up_since.get_or_insert(now);
        } else {
            self.down_at = Some(now);
            self.up_since = None;
        }
    }
}

/// Hands-free links seen so far, by container.
static LINKS: Mutex<BTreeMap<String, LinkSeen>> = Mutex::new(BTreeMap::new());

/// Whether the level Windows keeps for a classic device is its level now (None) or an old one.
/// `link_up`: whether its hands-free link is up (None: nothing tells). `updated`: when Windows
/// wrote the level; `started`: when its hands-free service came up. `seen` already holds this poll.
fn classic_level(link_up: Option<bool>, updated: Option<u64>, started: Option<u64>, seen: LinkSeen, now: u64) -> Option<NoLevel> {
    // Written before the computer (or its Bluetooth adapter) last started, so in an earlier
    // connection.
    if updated.zip(started).is_some_and(|(updated, started)| updated < started) {
        return Some(if link_up == Some(true) { NoLevel::Waiting } else { NoLevel::NoLink });
    }
    match link_up {
        None => None,
        Some(false) if updated.is_some_and(|updated| now.saturating_sub(updated) < RECENT) => None,
        Some(false) => Some(NoLevel::NoLink),
        Some(true) => match (updated, seen.down_at) {
            // Written before the link was last seen down: from an earlier connection. The device
            // reports again right after connecting; a device that does not keeps its old level.
            (Some(updated), Some(down)) if updated < down && now.saturating_sub(seen.up_since.unwrap_or(now)) < FRESH_WAIT => {
                Some(NoLevel::Waiting)
            }
            _ => None,
        },
    }
}

/// Phones' last level read over GATT, by container (level, FILETIME). A phone that answered once
/// is never shown with Windows' hands-free level, which can be hours old; a read that fails (it is
/// only tried again after a pause) keeps the GATT level for a while instead.
static PHONE_GATT: Mutex<BTreeMap<String, (u8, u64)>> = Mutex::new(BTreeMap::new());

/// How long a phone's last GATT level stands in for a read that failed.
const PHONE_GATT_KEEP: u64 = 10 * 60 * TICKS_PER_SEC;

/// A phone's level after a GATT read: `read`, or else its last GATT level while recent (an
/// unknown one after that). None: it never answered over GATT, so Windows' level stays.
fn phone_level(read: Option<u8>, last: Option<(u8, u64)>, now: u64) -> Option<(u8, Option<NoLevel>)> {
    match (read, last) {
        (Some(pct), _) => Some((pct, None)),
        (None, Some((pct, at))) => Some((pct, (now.saturating_sub(at) >= PHONE_GATT_KEEP).then_some(NoLevel::Waiting))),
        (None, None) => None,
    }
}

/// The level to show for one container out of its nodes': a current one before an old one, a
/// connected node's before another's, the later node on a tie.
fn pick_level(candidates: Vec<Found>) -> Option<Found> {
    candidates.into_iter().max_by_key(|f| (f.no_level.is_none(), f.connected))
}

/// A hash of which Bluetooth devices are connected right now. Connecting or disconnecting a
/// Bluetooth device (e.g. AirPods) does not add or remove device nodes, so Windows sends no
/// device-change message; comparing this signature every few seconds catches it instead.
pub fn connection_signature() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for e in ["BTHENUM", "BTHLE"] {
        let Some(set) = DevSet::present(Some(e)) else { continue };
        for n in set.nodes() {
            if n.instance_id.starts_with("BTHENUM\\DEV_") || n.instance_id.starts_with("BTHLE\\DEV_") {
                n.instance_id.hash(&mut h);
                n.boolean(&IS_CONNECTED).hash(&mut h);
            }
        }
    }
    h.finish()
}

pub fn poll(ctx: &mut PollContext) {
    // Only the Bluetooth enumerators: listing every device node on the system (all classes) was the
    // most expensive part of a periodic read.
    let sets = ["BTHENUM", "BTHLE", "BTHLEDEVICE"].map(|e| DevSet::present(Some(e)));
    if sets.iter().all(Option::is_none) {
        return;
    }
    let mut container_name: BTreeMap<String, String> = BTreeMap::new();
    let mut container_cod: BTreeMap<String, u32> = BTreeMap::new();
    let mut container_cat: BTreeMap<String, String> = BTreeMap::new();
    let mut container_conn: BTreeMap<String, bool> = BTreeMap::new();
    let mut container_addr: BTreeMap<String, u64> = BTreeMap::new();
    // Classic (BR/EDR) addresses: the ones a device can be disconnected by.
    let mut container_classic: BTreeMap<String, u64> = BTreeMap::new();
    // LE addresses first: a phone's Battery Service is read over LE.
    let mut container_le: BTreeMap<String, u64> = BTreeMap::new();
    let mut levels: BTreeMap<String, Vec<Found>> = BTreeMap::new();
    let mut speakers: BTreeSet<String> = BTreeSet::new();
    // Sony headphones with their own protocol's service, by container.
    let mut sony: BTreeMap<String, windows::core::GUID> = BTreeMap::new();

    // Only the classic and LE root nodes supply connection state and phone addresses.
    let [classic, le, services] = &sets;
    let mut complete = classic.is_some() && le.is_some();
    let roots = classic.iter().chain(le).flat_map(|set| {
        let (nodes, ok) = set.nodes_with_status();
        complete &= ok;
        nodes
    });
    for n in roots.chain(services.iter().flat_map(DevSet::nodes)) {
        let inst = &n.instance_id;
        if !(inst.starts_with("BTHENUM\\") || inst.starts_with("BTHLE\\") || inst.starts_with("BTHLEDEVICE\\")) {
            continue;
        }
        let cid = n.container().unwrap_or_else(|| inst.clone());
        let name = n.string(&DEVPKEY_Device_FriendlyName).or_else(|| n.string(&DEVPKEY_Device_DeviceDesc)).unwrap_or_default();
        if let Some(service) = sony_service(inst) {
            sony.insert(cid.clone(), service);
        }
        if inst.starts_with("BTHENUM\\DEV_") || inst.starts_with("BTHLE\\DEV_") {
            if is_portable_speaker(&name) {
                speakers.insert(cid.clone());
            }
            container_name.insert(cid.clone(), name.clone());
            if let Some(a) = bt_address(inst) {
                container_addr.insert(cid.clone(), a);
                if inst.starts_with("BTHLE\\") {
                    container_le.insert(cid.clone(), a);
                } else {
                    container_classic.insert(cid.clone(), a);
                }
            }
            if let Some(cod) = n.u32(&CLASS_OF_DEVICE) {
                container_cod.insert(cid.clone(), cod);
            }
            if let Some(cat) = n.string(&DEVPKEY_DeviceContainer_Category) {
                container_cat.insert(cid.clone(), cat);
            }
            if let Some(conn) = n.boolean(&IS_CONNECTED) {
                // Classic and LE nodes can share one container: connected if either is.
                *container_conn.entry(cid.clone()).or_insert(false) |= conn;
            }
        }
        let Some(pct) = n.byte(&BT_BATTERY) else { continue };
        let conn = n.boolean(&IS_CONNECTED).unwrap_or(true);
        let (mut st, mut prob) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
        if unsafe { CM_Get_DevNode_Status(&mut st, &mut prob, n.data.DevInst, 0) } == CR_SUCCESS && st.0 & DN_HAS_PROBLEM.0 != 0 {
            continue;
        }
        if pct > 100 {
            continue;
        }
        let found = Found {
            pct,
            name: strip_service_suffix(name),
            connected: conn,
            classic: inst.starts_with("BTHENUM\\"),
            updated: n.filetime(&BT_BATTERY_TIME),
            started: if inst.starts_with(HANDS_FREE_NODE) { n.filetime(&NODE_STARTED) } else { None },
            no_level: None,
        };
        levels.entry(cid).or_default().push(found);
    }
    drop(sets);

    // A classic device's level is current only while its hands-free link is up.
    let now = now_filetime();
    let hands_free = levels.values().flatten().any(|f| f.classic).then(audio_endpoints::hands_free_up).unwrap_or_default();
    let mut links = LINKS.lock().unwrap_or_else(|e| e.into_inner());
    if complete {
        links.retain(|cid, _| levels.contains_key(cid));
    }
    let mut battery: BTreeMap<String, Found> = BTreeMap::new();
    for (cid, mut found) in levels {
        if found.iter().any(|f| f.classic) {
            let audio_id = cid.trim_matches(|c| c == '{' || c == '}').to_ascii_uppercase();
            let link_up = if container_conn.get(&cid) == Some(&false) { Some(false) } else { hands_free.get(&audio_id).copied() };
            let seen = links.entry(cid.clone()).or_default();
            if let Some(up) = link_up {
                seen.saw(up, now);
            }
            for f in found.iter_mut().filter(|f| f.classic) {
                f.no_level = classic_level(link_up, f.updated, f.started, *seen, now);
            }
        }
        if let Some(best) = pick_level(found) {
            battery.insert(cid, best);
        }
    }
    drop(links);
    if complete {
        // Missing connection properties are inconclusive. Keep such devices eligible.
        let active =
            container_addr.iter().chain(&container_le).filter(|(cid, _)| container_conn.get(*cid) != Some(&false)).map(|(_, &addr)| addr);
        ble::retain_gatt_links(active);
    }

    // Physical devices a driver above already reported over a HID interface on the BT link itself.
    let mut reported = BTreeSet::new();
    let mut hid_ids: BTreeMap<String, (u16, u16)> = BTreeMap::new();
    for c in &ctx.colls {
        let Some(cont) = container_of_interface(&c.path) else { continue };
        if ctx.is_claimed(c.vid, c.pid) {
            reported.insert(cont.clone());
        }
        hid_ids.insert(cont, (c.vid, c.pid));
    }

    // Standard BLE Battery Service (GATT 0x180F / 0x2A19):
    //   * Phones: prefer GATT even when Windows already has a level — HFP can stay stale for a long
    //     time (e.g. 15 % while the phone charges at 30 %). Once a phone has answered, a failed
    //     read keeps its GATT level for a while, never Windows' (`PHONE_GATT`).
    //   * Mice / keyboards / headsets / gamepads: try GATT only when Windows has no battery property
    //     (common for OEM BT mice such as Claw's that expose the Battery Service but not the
    //     classic Windows BT battery property).
    for (cid, name) in &container_name {
        if reported.contains(cid) || !container_conn.get(cid).copied().unwrap_or(false) {
            continue;
        }
        let mut kind = container_cod.get(cid).map(|&c| kind_from_class_of_device(c)).unwrap_or_default();
        if kind == DeviceKind::Other
            && let Some(cat) = container_cat.get(cid)
        {
            kind = kind_from_category(cat);
        }
        if kind == DeviceKind::Other {
            kind = guess_kind(name);
        }
        kind = refine_audio(kind, name);
        let has_win = battery.get(cid).is_some_and(|f| f.no_level.is_none());
        // An old hands-free level: GATT is tried in its place over LE only (a classic-only device
        // would just make every read wait for the attempt to time out).
        if battery.contains_key(cid) && !has_win && kind != DeviceKind::Phone && !container_le.contains_key(cid) {
            continue;
        }
        let want_gatt = match kind {
            DeviceKind::Phone => true,
            DeviceKind::Mouse | DeviceKind::Keyboard | DeviceKind::Headset | DeviceKind::Earbuds | DeviceKind::Gamepad if !has_win => true,
            _ if !has_win && {
                let n = name.to_lowercase();
                n.contains("claws") || n.contains("claw's")
            } =>
            {
                true
            }
            _ => false,
        };
        if !want_gatt {
            continue;
        }
        let Some(&addr) = container_le.get(cid).or_else(|| container_addr.get(cid)) else { continue };
        let read = ble::read_gatt_battery(addr);
        let level = if kind == DeviceKind::Phone {
            let mut phones = PHONE_GATT.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pct) = read {
                phones.insert(cid.clone(), (pct, now));
            }
            phone_level(read, phones.get(cid).copied(), now)
        } else {
            read.map(|pct| (pct, None))
        };
        if let Some((pct, no_level)) = level {
            let found = Found {
                pct,
                name: strip_service_suffix(name.clone()),
                connected: true,
                classic: false,
                updated: None,
                started: None,
                no_level,
            };
            battery.insert(cid.clone(), found);
        }
    }

    // Sony headphones that went away: what they reported is from before (e.g. before charging).
    for cid in sony.keys().filter(|cid| container_conn.get(*cid) == Some(&false)) {
        if let Some(&addr) = container_classic.get(cid) {
            sony_headphones::forget(addr);
        }
    }

    let (mut watching, mut waited) = (false, false);
    // A speaker without a battery property still gets an entry (with an unknown level), and Sony
    // headphones are read over their own service.
    let cids: BTreeSet<&String> = battery.keys().chain(speakers.iter()).chain(sony.keys()).collect();
    for cid in cids {
        if reported.contains(cid) {
            continue;
        }
        let found = battery.get(cid);
        let connected = container_conn.get(cid).copied().unwrap_or_else(|| found.map(|f| f.connected).unwrap_or(speakers.contains(cid)));
        if !connected {
            continue;
        }
        let mut s = DeviceStatus { key: format!("bt:{cid}"), ..Default::default() };
        s.name =
            container_name.get(cid).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| found.map(|f| f.name.clone()).unwrap_or_default());
        if s.name.is_empty() {
            s.name = "Bluetooth device".into();
        }
        if is_duplicate(&s, &ctx.out) {
            continue;
        }
        s.via = "Bluetooth".into();
        s.bt_address = container_classic.get(cid).copied();
        match found {
            Some(f) if f.no_level.is_some() => {
                s.no_level = f.no_level;
                s.level_text = "?".into();
            }
            Some(f) => s.percent = f.pct as i32,
            None => {}
        }
        s.kind = container_cod.get(cid).map(|&c| kind_from_class_of_device(c)).unwrap_or_default();
        if s.kind == DeviceKind::Other
            && let Some(cat) = container_cat.get(cid)
        {
            s.kind = kind_from_category(cat);
        }
        if let Some(&(vid, pid)) = hid_ids.get(cid) {
            s.vid = vid;
            if s.kind == DeviceKind::Other {
                s.kind = hid::kind_from_collections(&ctx.colls, vid, pid);
            }
        }
        if s.kind == DeviceKind::Other {
            s.kind = guess_kind(&s.name);
        }
        s.kind = refine_audio(s.kind, &s.name);
        let sony_levels = || {
            let (&service, &addr) = sony.get(cid).zip(container_classic.get(cid))?;
            sony_headphones::levels(addr, service, &s.name, s.kind == DeviceKind::Earbuds)
        };
        if speakers.contains(cid) {
            s.kind = DeviceKind::Speaker; // a portable box is not a headset, even with CoD audio
        } else if let Some(levels) = sony_levels() {
            apply_sony(&mut s, &levels);
        } else if matches!(s.kind, DeviceKind::Headset | DeviceKind::Earbuds)
            && let Some(&addr) = container_addr.get(cid)
        {
            let mut just_started = false;
            if !watching {
                watching = true;
                just_started = ble::ensure_watcher();
            }
            let mut got = ble::fast_pair_lookup(addr);
            if got.is_none() && just_started && !waited {
                for _ in 0..15 {
                    sleep_ms(200);
                    got = ble::fast_pair_lookup(addr);
                    if got.is_some() {
                        break;
                    }
                }
            }
            waited |= just_started;
            if let Some(b) = got {
                apply_fast_pair(&mut s, &b);
            }
        }
        ctx.out.push(s);
        ctx.bt_containers.insert(cid.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = TICKS_PER_SEC;

    /// Read-only look at this PC's Bluetooth levels (run with --ignored): what each connected
    /// device shows and why, with Windows' hands-free links.
    #[test]
    #[ignore]
    fn probe_bluetooth() {
        unsafe { std::env::set_var("BH_DEBUG", "1") };
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let links = audio_endpoints::hands_free_up();
            println!("hands-free links ({:?}): {links:?}", start.elapsed());
        }
        let mut ctx = PollContext::default();
        let start = std::time::Instant::now();
        poll(&mut ctx);
        println!("poll {:?}", start.elapsed());
        for s in &ctx.out {
            println!("{} | {:?} | {}% {:?} | level_text {:?} | {:?}", s.name, s.kind, s.percent, s.no_level, s.level_text, s.key);
        }
        println!("links seen: {:?}", LINKS.lock().unwrap());
    }

    #[test]
    fn sony_services_are_found_by_their_node() {
        // The WF-1000XM5's node on this PC.
        let xm5 = "BTHENUM\\{956C7B26-D49A-4BA8-B03F-B17D393CB6E2}_VID&0002054C_PID&0E63\\A&1F1713E5&0&AC800A515A88_C00000000";
        assert_eq!(sony_service(xm5), Some(sony_headphones::SERVICE_V2));
        assert_eq!(
            sony_service("BTHENUM\\{96cc203e-5068-46ad-b32d-e316f5e069ba}_VID&0002054C_PID&0CD3\\X"),
            Some(sony_headphones::SERVICE_V1)
        );
        assert_eq!(sony_service("BTHENUM\\{0000111E-0000-1000-8000-00805F9B34FB}_VID&0002054C_PID&0E63\\X"), None);
        assert_eq!(sony_service("BTHENUM\\DEV_AC800A515A88\\X"), None);
    }

    #[test]
    fn sony_levels_replace_the_old_one() {
        let old = DeviceStatus { kind: DeviceKind::Earbuds, level_text: "?".into(), no_level: Some(NoLevel::NoLink), ..Default::default() };
        let mut s = old.clone();
        let buds =
            sony_headphones::Levels { left: Some((80, false)), right: Some((75, false)), case: Some((40, true)), ..Default::default() };
        apply_sony(&mut s, &buds);
        assert_eq!((s.percent, s.charging, s.level_text.as_str(), s.no_level), (75, false, "", None));
        assert_eq!(s.buds.map(|b| (b.left, b.right, b.case)), Some((80, 75, Some((40, true)))));
        // Both buds in the case: the case's level.
        let mut s = old.clone();
        apply_sony(&mut s, &sony_headphones::Levels { case: Some((55, false)), ..Default::default() });
        assert_eq!(s.percent, 55);
        // Headphones: their one battery.
        let mut s = DeviceStatus { kind: DeviceKind::Headset, ..old.clone() };
        apply_sony(&mut s, &sony_headphones::Levels { single: Some((60, true)), ..Default::default() });
        assert_eq!((s.percent, s.charging, s.kind, s.buds), (60, true, DeviceKind::Headset, None));
        // Nothing read: as it was.
        let mut s = old.clone();
        apply_sony(&mut s, &sony_headphones::Levels::default());
        assert_eq!((s.percent, s.no_level), (-1, Some(NoLevel::NoLink)));
    }

    fn found(pct: u8, connected: bool, no_level: Option<NoLevel>) -> Found {
        Found { pct, name: String::new(), connected, classic: true, updated: None, started: None, no_level }
    }

    /// The real case: earbuds connected for stereo only, Windows still holding the 2 % it read two
    /// days earlier.
    #[test]
    fn an_old_hands_free_level_is_not_shown() {
        let now = 1_000_000 * S;
        let two_days_ago = now - 2 * 86_400 * S;
        let mut seen = LinkSeen::default();
        seen.saw(false, now);
        assert_eq!(classic_level(Some(false), Some(two_days_ago), None, seen, now), Some(NoLevel::NoLink));
        // Nothing tells (no hands-free endpoint Windows knows of): Windows' level, as before.
        assert_eq!(classic_level(None, Some(two_days_ago), None, LinkSeen::default(), now), None);
        // Up since GearBar started: the level is current ...
        let mut up = LinkSeen::default();
        up.saw(true, now);
        assert_eq!(classic_level(Some(true), Some(two_days_ago), None, up, now), None);
        // ... unless the computer was started since it was written.
        let booted = Some(now - 3600 * S);
        assert_eq!(classic_level(Some(true), Some(two_days_ago), booted, up, now), Some(NoLevel::Waiting));
        assert_eq!(classic_level(None, Some(two_days_ago), booted, seen, now), Some(NoLevel::NoLink));
    }

    /// The real case: a speaker that reported its 90 % on connecting showed "?".
    #[test]
    fn a_level_windows_has_just_read_is_shown() {
        let now = 1_000_000 * S;
        let (booted, connected) = (Some(now - 3600 * S), Some(now - 480 * S));
        let mut seen = LinkSeen::default();
        seen.saw(false, now);
        for link_up in [None, Some(false), Some(true)] {
            let seen = if link_up == Some(false) { seen } else { LinkSeen::default() };
            assert_eq!(classic_level(link_up, connected, booted, seen, now), None, "{link_up:?}");
        }
        assert_eq!(classic_level(Some(false), Some(now - RECENT), booted, seen, now), Some(NoLevel::NoLink));
    }

    #[test]
    fn after_reconnecting_the_device_s_own_report_is_awaited() {
        let mut seen = LinkSeen::default();
        seen.saw(false, 100 * S);
        seen.saw(true, 120 * S);
        seen.saw(true, 130 * S);
        assert_eq!(seen, LinkSeen { down_at: Some(100 * S), up_since: Some(120 * S) });
        // Written before the link was last seen down: the previous connection's level.
        assert_eq!(classic_level(Some(true), Some(90 * S), None, seen, 130 * S), Some(NoLevel::Waiting));
        // The device reported after connecting.
        assert_eq!(classic_level(Some(true), Some(101 * S), None, seen, 130 * S), None);
        // A device that never reports again keeps its old level after a minute.
        assert_eq!(classic_level(Some(true), Some(90 * S), None, seen, 120 * S + FRESH_WAIT), None);
        // No time written: as before.
        assert_eq!(classic_level(Some(true), None, None, seen, 130 * S), None);
        // Down again: the wait starts over at the next connection.
        seen.saw(false, 200 * S);
        assert_eq!(seen, LinkSeen { down_at: Some(200 * S), up_since: None });
    }

    #[test]
    fn a_current_level_wins_over_an_old_one() {
        let pick = |v: Vec<Found>| pick_level(v).map(|f| f.pct);
        assert_eq!(pick(vec![found(2, true, Some(NoLevel::NoLink)), found(80, false, None)]), Some(80));
        assert_eq!(pick(vec![found(80, false, None), found(2, true, Some(NoLevel::NoLink))]), Some(80));
        // Both current: the connected node's, then the later one.
        assert_eq!(pick(vec![found(70, true, None), found(60, false, None)]), Some(70));
        assert_eq!(pick(vec![found(70, true, None), found(60, true, None)]), Some(60));
        // Only an old one: kept, marked (the device is listed with "?").
        assert_eq!(pick_level(vec![found(2, true, Some(NoLevel::NoLink))]).and_then(|f| f.no_level), Some(NoLevel::NoLink));
        assert!(pick_level(Vec::new()).is_none());
    }

    #[test]
    fn a_phone_that_answered_over_gatt_keeps_that_level() {
        let now = 10_000 * S;
        assert_eq!(phone_level(Some(30), Some((25, now - 600 * S)), now), Some((30, None)));
        // A failed read: the last GATT level while recent, then an unknown one.
        assert_eq!(phone_level(None, Some((30, now - 60 * S)), now), Some((30, None)));
        assert_eq!(phone_level(None, Some((30, now - PHONE_GATT_KEEP)), now), Some((30, Some(NoLevel::Waiting))));
        // Never answered: Windows' level stays.
        assert_eq!(phone_level(None, None, now), None);
    }

    #[test]
    fn filetime_clock_is_in_windows_units() {
        // 2026-01-01 00:00 UTC as a FILETIME, give or take years of drift in the test clock.
        let jan_2026 = 134_115_840_000_000_000u64;
        let now = now_filetime();
        assert!(now > jan_2026 - 365 * 86_400 * S && now < jan_2026 + 50 * 365 * 86_400 * S, "{now}");
    }

    #[test]
    fn earbuds_are_not_headsets() {
        assert_eq!(refine_audio(DeviceKind::Headset, "WF-1000XM5"), DeviceKind::Earbuds);
        assert_eq!(refine_audio(DeviceKind::Headset, "Galaxy Buds2 Pro"), DeviceKind::Earbuds);
        assert_eq!(refine_audio(DeviceKind::Headset, "WH-1000XM5"), DeviceKind::Headset);
        assert_eq!(refine_audio(DeviceKind::Headset, "AirPods Max"), DeviceKind::Headset);
        assert_eq!(refine_audio(DeviceKind::Mouse, "Buds mouse"), DeviceKind::Mouse);
    }

    #[test]
    fn portable_speakers_are_detected() {
        assert!(is_portable_speaker("JBL Go 3"));
        assert!(is_portable_speaker("JBL Go 3 Stereo"));
        assert!(is_portable_speaker("JBL GO3"));
        assert!(is_portable_speaker("My Bluetooth speaker"));
        assert!(is_portable_speaker("Głośnik JBL"));
        assert!(!is_portable_speaker("JBL Quantum 800"));
        assert!(!is_portable_speaker("JBL Flip 5"));
    }

    #[test]
    fn audio_class_is_a_speaker_only_for_boxes() {
        assert_eq!(kind_from_class_of_device(0x00240414), DeviceKind::Headset); // CoD audio
        assert_eq!(guess_kind("JBL Go 3"), DeviceKind::Speaker);
        assert_eq!(refine_audio(DeviceKind::Headset, "JBL Flip 6"), DeviceKind::Speaker);
        assert_eq!(refine_audio(DeviceKind::Headset, "WH-1000XM5"), DeviceKind::Headset);
        assert_eq!(DeviceKind::Speaker.glyph(), crate::ui_fonts::VOLUME);
        assert_eq!(DeviceKind::Speaker.label_en(), crate::i18n::n_("Speaker"));
    }
}
