//! Element mode asks the underlying application for geometry on a worker.
//! The frozen overlay covers the desktop, so ElementFromPoint would find us.
use super::desktop::{Region, SnapWindow};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::time::{Duration, Instant};
use windows::Win32::{Foundation::HWND, System::Com::*, UI::Accessibility::*};

type Probe = (SnapWindow, (i32, i32));
pub struct Elements {
    probes: Sender<Probe>,
    results: Receiver<(usize, Region)>,
    last: Option<(usize, Region)>,
    requested: Option<(usize, (i32, i32), Instant)>,
}
impl Elements {
    pub fn start() -> Self {
        let (probes, rx) = bounded::<Probe>(1);
        let (tx, results) = bounded(2);
        std::thread::spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            if let Ok(uia) =
                CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            {
                let _ = uia.SetConnectionTimeout(300);
                let _ = uia.SetTransactionTimeout(200);
                while let Ok((window, point)) = rx.recv() {
                    let best = hit_test(&uia, window, point).unwrap_or(window.bounds);
                    if tx.send((window.id, best)).is_err() {
                        break;
                    }
                }
            }
            CoUninitialize();
        });
        Self {
            probes,
            results,
            last: None,
            requested: None,
        }
    }
    pub fn at(&mut self, window: SnapWindow, point: (i32, i32)) -> Region {
        for result in self.results.try_iter() {
            self.last = Some(result);
        }
        if !self.requested.is_some_and(|(id, p, when)| {
            id == window.id && (p == point || when.elapsed() < Duration::from_millis(60))
        }) && self.probes.try_send((window, point)).is_ok()
        {
            self.requested = Some((window.id, point, Instant::now()));
        }
        self.last
            .filter(|(id, rect)| *id == window.id && rect.contains(point.0, point.1))
            .map(|s| s.1)
            .unwrap_or(window.bounds)
    }
}
fn hit_test(ui: &IUIAutomation, window: SnapWindow, point: (i32, i32)) -> Option<Region> {
    unsafe {
        let walker = ui.RawViewWalker().ok()?;
        let mut node = ui.ElementFromHandle(HWND(window.id as _)).ok()?;
        let mut best = window.bounds;
        let start = Instant::now();
        for _ in 0..24 {
            let Ok(mut child) = walker.GetFirstChildElement(&node) else {
                break;
            };
            let mut next = None;
            for _ in 0..128 {
                if start.elapsed() > Duration::from_millis(160) {
                    return Some(best);
                }
                if let Ok(r) = child.CurrentBoundingRectangle() {
                    let area = Region::new(
                        r.left,
                        r.top,
                        r.right.saturating_sub(r.left).max(0) as u32,
                        r.bottom.saturating_sub(r.top).max(0) as u32,
                    );
                    if area.w >= 3 && area.h >= 3 && area.contains(point.0, point.1) {
                        best = area.clip(best).unwrap_or(best);
                        next = Some(child);
                        break;
                    }
                }
                let Ok(sibling) = walker.GetNextSiblingElement(&child) else {
                    break;
                };
                child = sibling;
            }
            let Some(inner) = next else {
                break;
            };
            node = inner;
        }
        Some(best)
    }
}
