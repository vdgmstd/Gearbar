//! Wake-up of a sleeping headset (or other non-mouse device) by event instead of polling: while it
//! is asleep behind its plugged-in receiver, listener threads hold the receiver's vendor and
//! consumer HID collections open for reading. Receivers push a report when their device comes back
//! (status, battery, media keys), and the first one means "read now". Input reports go to every
//! open handle, so listening takes nothing from Synapse, G HUB or the app's own drivers.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use gearbar::hid::{self, HidDev};

struct Listener {
    receivers: Vec<(u16, u16)>,
    stop: Arc<AtomicBool>,
    woke: Receiver<()>,
}

thread_local! {
    static LISTENER: std::cell::RefCell<Option<Listener>> = const { std::cell::RefCell::new(None) };
}

fn stop_current() {
    LISTENER.with(|slot| {
        if let Some(listener) = slot.borrow_mut().take() {
            listener.stop.store(true, Ordering::Relaxed);
        }
    });
}

/// Listen on these receivers (empty: stop listening). Restarts only when the set changes.
pub fn sync(receivers: &[(u16, u16)]) {
    let mut wanted = receivers.to_vec();
    wanted.sort_unstable();
    wanted.dedup();
    let same = LISTENER.with(|slot| slot.borrow().as_ref().is_some_and(|listener| listener.receivers == wanted));
    if same {
        return;
    }
    stop_current();
    if wanted.is_empty() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (sender, woke) = mpsc::channel();
    // Vendor-defined and consumer-control collections that send input reports. Mouse / keyboard
    // collections are held exclusively by Windows and are never opened here.
    let collections: Vec<_> = hid::enum_hid()
        .into_iter()
        .filter(|c| wanted.contains(&(c.vid, c.pid)) && c.in_len() > 0 && (c.page() >= 0xFF00 || c.page() == 0x0C))
        .collect();
    for collection in collections {
        let (stop, sender): (Arc<AtomicBool>, Sender<()>) = (stop.clone(), sender.clone());
        std::thread::spawn(move || {
            let Some(device) = HidDev::open_read_only(&collection) else { return };
            while !stop.load(Ordering::Relaxed) {
                let started = std::time::Instant::now();
                let report = device.read(250);
                if report.is_none() && started.elapsed() < std::time::Duration::from_millis(50) {
                    // The read failed outright (receiver going away): do not spin.
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    continue;
                }
                if report.is_some() {
                    if !stop.load(Ordering::Relaxed) {
                        let _ = sender.send(());
                    }
                    return;
                }
            }
        });
    }
    LISTENER.with(|slot| *slot.borrow_mut() = Some(Listener { receivers: wanted, stop, woke }));
}

/// True once a watched receiver sent something since listening started; listening stops then.
pub fn woke() -> bool {
    let woke = LISTENER.with(|slot| slot.borrow().as_ref().is_some_and(|listener| listener.woke.try_recv().is_ok()));
    if woke {
        stop_current();
    }
    woke
}
