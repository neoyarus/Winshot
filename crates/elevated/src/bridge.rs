//! Process-local routing. A worker owns the pipe. UI, capture, and recording
//! threads only exchange bounded semantic requests with that worker.
use crate::{pipe::Stop, wire::*};
use crossbeam_channel::{Sender, bounded};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::Duration,
};

static NEXT: AtomicU64 = AtomicU64::new(1);
pub(crate) fn next() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}
static HUB: Mutex<Hub> = Mutex::new(Hub {
    link: None,
    keys: None,
    capture: None,
    scroll: None,
    reply: None,
});

struct Link {
    id: u64,
    stop: Stop,
    out: Sender<Request>,
}
impl Link {
    fn send(&self, msg: Request) -> bool {
        if !self.stop.cancelled() && msg.check().is_ok() && self.out.try_send(msg).is_ok() {
            true
        } else {
            // A partial replacement could leave the helper swallowing a
            // shortcut for which the tray has already removed the handler.
            self.stop.cancel();
            false
        }
    }
}
struct Bindings {
    token: u64,
    ids: Vec<u16>,
    action: Arc<dyn Fn(u16) + Send + Sync>,
}
struct Recorder {
    scope: Capture,
    callback: Arc<dyn Fn(RecordingEvent) + Send + Sync>,
}
struct Scroll {
    token: u64,
    area: Area,
    cancel: Arc<AtomicBool>,
    motion: Arc<AtomicU8>,
}
struct Hub {
    link: Option<Link>,
    keys: Option<Bindings>,
    capture: Option<Recorder>,
    scroll: Option<Scroll>,
    reply: Option<(u64, Sender<bool>)>,
}
impl Hub {
    fn session(&self) -> u64 {
        self.link
            .as_ref()
            .filter(|l| !l.stop.cancelled())
            .map_or(0, |l| l.id)
    }
    fn send(&self, msg: Request) -> bool {
        self.link.as_ref().is_some_and(|l| l.send(msg))
    }
    fn disconnect(&mut self, id: u64) {
        if self.link.as_ref().is_some_and(|link| link.id == id) {
            self.link = None;
            self.keys = None;
            self.reply = None;
        }
    }
    fn connect(&mut self, link: Link) -> bool {
        if link.stop.cancelled() {
            return false;
        }
        if let Some(old) = self.link.take() {
            old.stop.cancel();
        }
        self.keys = None;
        self.reply = None;
        self.link = Some(link);
        // The capture guards are owned by the actual operation, so they
        // can survive a brief disconnect without extending its lifetime.
        if let Some(r) = &self.capture {
            self.send(Request::Recording {
                capture: Some(r.scope),
            });
        }
        if let Some(s) = &self.scroll {
            self.send(Request::BeginScroll {
                token: s.token,
                area: s.area,
            });
        }
        self.session() != 0
    }
    fn bind(
        &mut self,
        session: u64,
        keys: Vec<Hotkey>,
        action: Arc<dyn Fn(u16) + Send + Sync>,
    ) -> bool {
        if session == 0 || session != self.session() {
            return false;
        }
        let token = next();
        let ids = keys.iter().map(|k| k.id).collect();
        self.keys = None;
        if !self.send(Request::Hotkeys { token, keys }) {
            return false;
        }
        self.keys = Some(Bindings { token, ids, action });
        true
    }
    fn route(&mut self, id: u64, event: Event) -> Option<Box<dyn FnOnce()>> {
        if id == 0 || self.session() != id {
            return None;
        }
        match event {
            Event::Hotkey { token, id } => {
                let binding = self
                    .keys
                    .as_ref()
                    .filter(|keys| keys.token == token && keys.ids.contains(&id))?;
                let action = binding.action.clone();
                return Some(Box::new(move || action(id)));
            }
            Event::Escape { token } => {
                if let Some(s) = &self.scroll
                    && s.token == token
                {
                    s.cancel.store(true, Ordering::Release);
                }
            }
            Event::ManualWheel { token, horizontal } => {
                if let Some(s) = &self.scroll
                    && s.token == token
                {
                    s.motion
                        .store(if horizontal { 2 } else { 1 }, Ordering::Release);
                }
            }
            Event::Recording { token, event } => {
                let rec = self.capture.as_ref().filter(|r| r.scope.token == token)?;
                if !permitted(&rec.scope, &event) {
                    return None;
                }
                let callback = rec.callback.clone();
                return Some(Box::new(move || callback(event)));
            }
            Event::Applied { request, ok } => {
                if self.reply.as_ref().is_some_and(|(id, _)| *id == request)
                    && let Some((_, sender)) = self.reply.take()
                {
                    let _ = sender.try_send(ok);
                }
            }
        }
        None
    }
}

fn permitted(scope: &Capture, event: &RecordingEvent) -> bool {
    match event {
        RecordingEvent::Click { x, y, button } => {
            scope.clicks && (1..=3).contains(button) && inside(scope.area, *x, *y)
        }
        RecordingEvent::Shortcut { keys } => scope.shortcuts && crate::labels::valid_shortcut(keys),
    }
}

pub(crate) struct Connection(u64);
impl Connection {
    pub fn publish(id: u64, stop: Stop, out: Sender<Request>) -> Option<Self> {
        let mut hub = HUB.lock().unwrap();
        if hub.connect(Link { id, stop, out }) {
            Some(Self(id))
        } else {
            hub.disconnect(id);
            None
        }
    }
    pub fn dispatch(&self, event: Event) {
        let call = HUB.lock().unwrap().route(self.0, event);
        if let Some(call) = call {
            call()
        }
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        HUB.lock().unwrap().disconnect(self.0)
    }
}

pub fn session_id() -> u64 {
    HUB.lock().unwrap().session()
}
pub fn bind_hotkeys(
    session: u64,
    keys: Vec<Hotkey>,
    callback: impl Fn(u16) + Send + Sync + 'static,
) -> bool {
    HUB.lock().unwrap().bind(session, keys, Arc::new(callback))
}
pub fn activate(window: isize) -> bool {
    window != 0 && HUB.lock().unwrap().send(Request::Activate { window })
}

/// Keep the guard only while the recorder is collecting the enabled effects.
pub struct RecordingGuard(u64);
pub fn subscribe_recording(
    area: Area,
    clicks: bool,
    shortcuts: bool,
    callback: impl Fn(RecordingEvent) + Send + Sync + 'static,
) -> Option<RecordingGuard> {
    if !(clicks || shortcuts) || !valid_area(area) {
        return None;
    }
    let mut hub = HUB.lock().unwrap();
    if hub.capture.is_some() {
        return None;
    }
    let token = next();
    let scope = Capture {
        token,
        area,
        clicks,
        shortcuts,
    };
    hub.capture = Some(Recorder {
        scope,
        callback: Arc::new(callback),
    });
    hub.send(Request::Recording {
        capture: Some(scope),
    });
    Some(RecordingGuard(token))
}
impl Drop for RecordingGuard {
    fn drop(&mut self) {
        let mut hub = HUB.lock().unwrap();
        if hub
            .capture
            .as_ref()
            .is_some_and(|r| r.scope.token == self.0)
        {
            hub.capture = None;
            hub.send(Request::Recording { capture: None });
        }
    }
}

/// The scroll worker owns one guard. A request is never repeated if the
/// response was lost, since repeating an applied burst would skip content.
pub struct ScrollGuard {
    token: u64,
    cancel: Arc<AtomicBool>,
    motion: Arc<AtomicU8>,
}
impl ScrollGuard {
    pub fn begin(area: Area) -> Option<Self> {
        if !valid_area(area) {
            return None;
        }
        let mut hub = HUB.lock().unwrap();
        if hub.scroll.is_some() {
            return None;
        }
        let token = next();
        let cancel = Arc::new(AtomicBool::new(false));
        let motion = Arc::new(AtomicU8::new(0));
        hub.scroll = Some(Scroll {
            token,
            area,
            cancel: cancel.clone(),
            motion: motion.clone(),
        });
        hub.send(Request::BeginScroll { token, area });
        Some(Self {
            token,
            cancel,
            motion,
        })
    }
    /// A single pending wake-up is enough for any burst of manual input.
    /// True denotes the horizontal wheel.
    pub fn take_manual_wheel(&self) -> Option<bool> {
        match self.motion.swap(0, Ordering::AcqRel) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    fn apply(&self, make: impl FnOnce(u64) -> Request) -> bool {
        let (tx, rx) = bounded(1);
        let request = next();
        let stop = {
            let mut hub = HUB.lock().unwrap();
            if self.cancelled()
                || hub.session() == 0
                || hub.reply.is_some()
                || !hub.scroll.as_ref().is_some_and(|s| s.token == self.token)
            {
                return false;
            }
            hub.reply = Some((request, tx));
            if !hub.send(make(request)) {
                hub.reply = None;
                return false;
            }
            hub.link.as_ref().unwrap().stop.clone()
        };
        match rx.recv_timeout(Duration::from_millis(1000)) {
            Ok(ok) => ok,
            Err(_) => {
                stop.cancel();
                false
            }
        }
    }
    pub fn center(&self, target: isize) -> bool {
        target != 0
            && self.apply(|request| Request::Center {
                token: self.token,
                target,
                request,
            })
    }
    pub fn wheel(&self, target: isize, horizontal: bool, notches: i8, count: u8) -> bool {
        target != 0
            && valid_wheel(notches, count)
            && self.apply(|request| Request::Wheel {
                token: self.token,
                target,
                horizontal,
                notches,
                count,
                request,
            })
    }
}
impl Drop for ScrollGuard {
    fn drop(&mut self) {
        let mut hub = HUB.lock().unwrap();
        if hub.scroll.as_ref().is_some_and(|s| s.token == self.token) {
            hub.scroll = None;
            hub.reply = None;
            hub.send(Request::EndScroll { token: self.token });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn make() -> (Hub, crossbeam_channel::Receiver<Request>) {
        let (out, rx) = bounded(2);
        let mut hub = Hub {
            link: None,
            keys: None,
            capture: None,
            scroll: None,
            reply: None,
        };
        assert!(hub.connect(Link {
            id: 8,
            stop: Stop::new().unwrap(),
            out
        }));
        (hub, rx)
    }
    #[test]
    fn stale_unknown_and_suspended_shortcuts_do_nothing() {
        let (mut hub, rx) = make();
        let key = Hotkey {
            id: 17,
            key: 0x2c,
            modifiers: 0,
        };
        assert!(!hub.bind(7, vec![key], Arc::new(|_| panic!())));
        assert!(hub.bind(8, vec![key], Arc::new(|_| {})));
        let Request::Hotkeys { token, .. } = rx.recv().unwrap() else {
            panic!()
        };
        let msg = || Event::Hotkey { token, id: 17 };
        assert!(hub.route(7, msg()).is_none());
        assert!(hub.route(8, Event::Hotkey { token, id: 18 }).is_none());
        assert!(hub.route(8, msg()).is_some());
        assert!(hub.bind(8, vec![], Arc::new(|_| panic!())));
        assert!(hub.route(8, msg()).is_none());
        hub.disconnect(7);
        assert_eq!(hub.session(), 8);
        hub.disconnect(8);
        assert_eq!(hub.session(), 0);
    }
    #[test]
    fn full_queue_fails_closed() {
        let (hub, _rx) = make();
        assert!(hub.send(Request::Activate { window: 1 }));
        assert!(hub.send(Request::Activate { window: 2 }));
        assert!(!hub.send(Request::Activate { window: 3 }));
        assert_eq!(hub.session(), 0);
    }
    #[test]
    fn cancelled_connection_cannot_take_over_a_newer_session() {
        let (mut hub, _rx) = make();
        let (out, _requests) = bounded(1);
        let stop = Stop::new().unwrap();
        stop.cancel();
        assert!(!hub.connect(Link { id: 7, stop, out }));
        assert_eq!(hub.session(), 8);
    }
    #[test]
    fn effects_require_a_matching_capture_and_explicit_options() {
        let c = Capture {
            token: 4,
            area: [-10, 10, 100, 100],
            clicks: true,
            shortcuts: false,
        };
        let click = |x| RecordingEvent::Click {
            x,
            y: 11,
            button: 1,
        };
        assert!(permitted(&c, &click(-1)));
        assert!(!permitted(&c, &click(100)));
        let shortcut = RecordingEvent::Shortcut {
            keys: vec!["Ctrl".into(), "P".into()],
        };
        assert!(!permitted(&c, &shortcut));
        let c = Capture {
            clicks: false,
            shortcuts: true,
            ..c
        };
        assert!(!permitted(&c, &click(33)));
        assert!(permitted(&c, &shortcut));
        assert!(!permitted(
            &c,
            &RecordingEvent::Shortcut {
                keys: vec!["S".into()]
            }
        ));
    }
    #[test]
    fn events_from_prior_scroll_and_recording_sessions_are_ignored() {
        let (mut hub, _rx) = make();
        let cancel = Arc::new(AtomicBool::new(false));
        hub.scroll = Some(Scroll {
            token: 10,
            area: [0, 0, 1, 1],
            cancel: cancel.clone(),
            motion: Arc::new(AtomicU8::new(0)),
        });
        let motion = hub.scroll.as_ref().unwrap().motion.clone();
        let _ = hub.route(
            8,
            Event::ManualWheel {
                token: 9,
                horizontal: true,
            },
        );
        assert_eq!(motion.load(Ordering::Acquire), 0);
        let _ = hub.route(
            8,
            Event::ManualWheel {
                token: 10,
                horizontal: false,
            },
        );
        let _ = hub.route(
            8,
            Event::ManualWheel {
                token: 10,
                horizontal: true,
            },
        );
        assert_eq!(motion.load(Ordering::Acquire), 2);
        let _ = hub.route(8, Event::Escape { token: 9 });
        assert!(!cancel.load(Ordering::Acquire));
        let _ = hub.route(8, Event::Escape { token: 10 });
        assert!(cancel.load(Ordering::Acquire));
        let scope = Capture {
            token: 4,
            area: [0, 0, 100, 100],
            clicks: true,
            shortcuts: false,
        };
        hub.capture = Some(Recorder {
            scope,
            callback: Arc::new(|_| {}),
        });
        let click = |token| Event::Recording {
            token,
            event: RecordingEvent::Click {
                x: 1,
                y: 1,
                button: 1,
            },
        };
        assert!(hub.route(8, click(5)).is_none());
        assert!(hub.route(8, click(4)).is_some());
        hub.capture = None;
        assert!(hub.route(8, click(4)).is_none());
    }
}
