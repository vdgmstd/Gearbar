//! Shows the effects GearBar draws (`scenes`): one thread per light, which sends picture after
//! picture until it is told to stop.
use std::sync::atomic::{AtomicU8, Ordering};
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

enum End {
    /// The device gets its light back.
    Leave,
    /// Somebody else took the light over already.
    Abandon,
}

/// How far a stream is: it has not reached the light yet, draws on it, or found it taken.
const OPENING: u8 = 0;
const DRAWING: u8 = 1;
const TAKEN: u8 = 2;

pub(super) struct Stream {
    /// Path of the collection it writes to.
    path: String,
    /// The look, and what its scene's clock is ahead of the real one (`scenes::Clocks`).
    look: Arc<Mutex<(Look, f64)>>,
    state: Arc<AtomicU8>,
    end: Sender<End>,
    thread: Option<JoinHandle<()>>,
}

impl Stream {
    pub fn start(target: &Target, open: Open, look: Look, ahead: f64) -> Stream {
        let shared = Arc::new(Mutex::new((look, ahead)));
        let state = Arc::new(AtomicU8::new(OPENING));
        let (end, ended) = mpsc::channel();
        let (target, look, stage) = (target.clone(), shared.clone(), state.clone());
        let path = target.coll.path.clone();
        let thread = std::thread::spawn(move || {
            // One that failed is kept until there is a new one: it can still give the light back.
            let (mut painter, mut failed): (Option<Box<dyn Painter>>, bool) = (None, false);
            let (mut last, mut sent) = (None, Instant::now());
            let mut wait = Duration::ZERO;
            loop {
                match ended.recv_timeout(wait) {
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(End::Leave) => {
                        if let Some(mut painter) = painter {
                            painter.leave();
                        }
                        return;
                    }
                    Ok(End::Abandon) | Err(RecvTimeoutError::Disconnected) => return,
                }
                let begun = Instant::now();
                if painter.as_ref().is_some_and(|painter| painter.taken()) {
                    stage.store(TAKEN, Ordering::Release);
                    return;
                }
                if painter.is_none() || failed {
                    let Some(new) = open(&target) else {
                        wait = RETRY;
                        continue;
                    };
                    (painter, failed, last) = (Some(new), false, None);
                    stage.store(DRAWING, Ordering::Release);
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
        Stream { path, look: shared, state, end, thread: Some(thread) }
    }

    /// Whether it still writes to where the light is now.
    pub fn serves(&self, target: &Target) -> bool {
        self.path == target.coll.path && self.thread.as_ref().is_some_and(|thread| !thread.is_finished())
    }

    pub fn change(&self, look: Look, ahead: f64) {
        *self.look.lock().unwrap_or_else(|e| e.into_inner()) = (look, ahead);
    }

    /// Whether it has taken the light over: before that, the light still shows its old look.
    pub fn drawing(&self) -> bool {
        self.state.load(Ordering::Acquire) != OPENING
    }

    /// Whether it ended because the user gave the light to somebody else.
    pub fn taken(&self) -> bool {
        self.state.load(Ordering::Acquire) == TAKEN
    }

    /// Tells it to end without waiting for it; `stop` waits.
    pub fn stop_soon(&self) {
        let _ = self.end.send(End::Leave);
    }

    /// Ends it, and returns once the last picture is through: what comes next is shown after it.
    pub fn stop(self) {
        self.finish(End::Leave);
    }

    pub fn abandon(self) {
        self.finish(End::Abandon);
    }

    fn finish(mut self, end: End) {
        let _ = self.end.send(end);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn picture(lamps: &[Lamp], look: &Look, ahead: f64) -> Vec<[u8; 3]> {
    let now = Moment::now(look, ahead);
    lamps.iter().enumerate().map(|(i, lamp)| scenes::paint(look.effect, *lamp, (i, lamps.len()), look.rgb(), &now)).collect()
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

    #[test]
    fn a_stream_draws_changes_and_leaves() {
        let target = Target {
            key: "light:x".into(),
            name: "X".into(),
            kind: Kind::Case,
            effects: vec![],
            coll: HidColl { path: "a".into(), ..Default::default() },
            data: vec![],
            current: None,
            level: None,
        };
        let look = Look { effect: Effect::Wave, brightness: 70, ..Look::UNTOUCHED };
        let open: Open = |_| Some(Box::new(Paper([Lamp { x: 0.0, y: 0.0 }, Lamp { x: 1.0, y: 0.0 }], 0)));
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
