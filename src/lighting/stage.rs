//! Shows the effects GearBar draws (`scenes`): one thread per light, which sends picture after
//! picture until it is told to stop.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::scenes::{self, Lamp, Moment};
use super::{Look, Shown, Target};

/// A light that takes a colour for each of its lamps.
pub(super) trait Painter {
    fn lamps(&self) -> &[Lamp];
    /// Between two pictures.
    fn pace(&self) -> Duration;
    /// Shows a picture, with the look's brightness.
    fn paint(&mut self, colours: &[[u8; 3]], look: &Look) -> Shown;
    /// Whether the user gave the light to somebody else meanwhile: nothing is drawn any more then.
    fn taken(&self) -> bool {
        false
    }
    /// Gives the light back to the device.
    fn leave(&mut self) {}
}

/// Makes the light ready for pictures; None when it cannot be reached.
pub(super) type Open = fn(&Target) -> Option<Box<dyn Painter>>;

/// An unchanged picture is sent again after this long: the light may have lost it.
const REPEAT: Duration = Duration::from_secs(2);
/// Until a light that sleeps or fails is tried again.
const RETRY: Duration = Duration::from_millis(1500);

pub(super) struct Stream {
    /// Path of the collection it writes to.
    path: String,
    /// The look, and what its scene's clock is ahead of the real one (`scenes::Clocks`).
    look: Arc<Mutex<(Look, f64)>>,
    /// It ended because the user gave the light to somebody else.
    taken: Arc<AtomicBool>,
    end: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Stream {
    pub fn start(target: &Target, open: Open, look: Look, ahead: f64) -> Stream {
        let shared = Arc::new(Mutex::new((look, ahead)));
        let taken = Arc::new(AtomicBool::new(false));
        let (end, ended) = mpsc::channel();
        let (target, look, given) = (target.clone(), shared.clone(), taken.clone());
        let path = target.coll.path.clone();
        let thread = std::thread::spawn(move || {
            // One that failed is kept until there is a new one: it can still give the light back.
            let (mut painter, mut failed): (Option<Box<dyn Painter>>, bool) = (None, false);
            let (mut last, mut sent) = (None, Instant::now());
            let mut wait = Duration::ZERO;
            loop {
                match ended.recv_timeout(wait) {
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(()) => {
                        if let Some(mut painter) = painter {
                            painter.leave();
                        }
                        return;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                let begun = Instant::now();
                if painter.as_ref().is_some_and(|painter| painter.taken()) {
                    given.store(true, Ordering::Release);
                    return;
                }
                if painter.is_none() || failed {
                    let Some(new) = open(&target) else {
                        wait = RETRY;
                        continue;
                    };
                    (painter, failed, last) = (Some(new), false, None);
                }
                let Some(light) = &mut painter else { continue };
                let (look, ahead) = *look.lock().unwrap_or_else(|e| e.into_inner());
                let picture = (picture(light.lamps(), &look, ahead), look);
                let pace = light.pace();
                wait = pace.saturating_sub(begun.elapsed()).max(Duration::from_millis(5));
                if last.as_ref() == Some(&picture) && sent.elapsed() < REPEAT {
                    continue;
                }
                let shown = light.paint(&picture.0, &look);
                sent = Instant::now();
                wait = pace.saturating_sub(begun.elapsed()).max(Duration::from_millis(5));
                last = Some(picture);
                if shown != Shown::Yes {
                    wait = RETRY;
                    last = None;
                }
                failed = shown == Shown::Failed;
            }
        });
        Stream { path, look: shared, taken, end, thread: Some(thread) }
    }

    /// Whether it still writes to where the light is now.
    pub fn serves(&self, target: &Target) -> bool {
        self.path == target.coll.path && self.thread.as_ref().is_some_and(|thread| !thread.is_finished())
    }

    pub fn change(&self, look: Look, ahead: f64) {
        *self.look.lock().unwrap_or_else(|e| e.into_inner()) = (look, ahead);
    }

    /// Whether it ended because the user gave the light to somebody else.
    pub fn taken(&self) -> bool {
        self.taken.load(Ordering::Acquire)
    }

    /// Tells it to end without waiting for it; `stop` waits.
    pub fn stop_soon(&self) {
        let _ = self.end.send(());
    }

    /// Ends it, and returns once the last picture is through: what comes next is shown after it.
    pub fn stop(mut self) {
        self.stop_soon();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn picture(lamps: &[Lamp], look: &Look, ahead: f64) -> Vec<[u8; 3]> {
    scenes::picture(look, lamps, &Moment::now(look, ahead))
}

#[cfg(test)]
mod tests {
    use super::super::{Effect, Kind};
    use super::*;
    use crate::hid::HidColl;

    static SHOWN: Mutex<Vec<(usize, u8)>> = Mutex::new(Vec::new());

    struct Paper([Lamp; 2], usize);

    impl Painter for Paper {
        fn lamps(&self) -> &[Lamp] {
            &self.0
        }
        fn pace(&self) -> Duration {
            Duration::from_millis(5)
        }
        fn paint(&mut self, colours: &[[u8; 3]], look: &Look) -> Shown {
            self.1 += 1;
            SHOWN.lock().unwrap().push((colours.len(), look.brightness));
            // The second picture fails once: it is opened anew.
            if self.1 == 2 && SHOWN.lock().unwrap().len() == 2 { Shown::Asleep } else { Shown::Yes }
        }
        fn leave(&mut self) {
            SHOWN.lock().unwrap().push((0, 0));
        }
    }

    fn target() -> Target {
        Target {
            key: "light:x".into(),
            name: "X".into(),
            kind: Kind::Case,
            effects: vec![],
            coll: HidColl { path: "a".into(), ..Default::default() },
            data: vec![],
            current: None,
            level: None,
        }
    }

    #[test]
    fn a_light_taken_back_ends_the_stream() {
        struct Given;
        impl Painter for Given {
            fn lamps(&self) -> &[Lamp] {
                &[]
            }
            fn pace(&self) -> Duration {
                Duration::from_millis(5)
            }
            fn paint(&mut self, _: &[[u8; 3]], _: &Look) -> Shown {
                Shown::Yes
            }
            fn taken(&self) -> bool {
                true
            }
        }
        let stream = Stream::start(&target(), |_| Some(Box::new(Given)), Look { effect: Effect::Wave, ..Look::UNTOUCHED }, 0.0);
        std::thread::sleep(Duration::from_millis(200));
        assert!(stream.taken() && !stream.serves(&target()));
        stream.stop();
    }

    #[test]
    fn a_stream_draws_changes_and_leaves() {
        let target = target();
        let look = Look { effect: Effect::Wave, brightness: 70, ..Look::UNTOUCHED };
        let open: Open = |_| Some(Box::new(Paper([Lamp::at(0.0, 0.0), Lamp::at(1.0, 0.0)], 0)));
        let stream = Stream::start(&target, open, look, 0.0);
        assert!(stream.serves(&target));
        std::thread::sleep(RETRY + Duration::from_millis(200));
        stream.change(Look { brightness: 30, ..look }, 0.0);
        std::thread::sleep(Duration::from_millis(100));
        stream.stop();
        let shown = SHOWN.lock().unwrap();
        assert!(shown.len() > 6, "{}", shown.len());
        assert_eq!((shown[0], shown[shown.len() - 2], shown[shown.len() - 1]), ((2, 70), (2, 30), (0, 0)));
    }
}
