use crate::platform::desktop::{Monitor, Region};

/// Width and margin are in DIPs. The two nonactivating windows are placed in
/// physical desktop pixels, including the translucent drop shadow.
pub(super) const SHADOW: f32 = 12.;
const IMAGE_WIDTH: f32 = 200.;

#[derive(Clone, Copy)]
pub(super) struct Placement {
    area: Region,
    monitor: Monitor,
    pub hud: Region,
}

impl Placement {
    pub fn new(area: Region, monitor: Monitor) -> Self {
        let mut this = Self {
            area,
            monitor,
            hud: area,
        };
        this.hud = this.controls(300.);
        this
    }

    pub fn controls(&self, width: f32) -> Region {
        let work = self.monitor.work;
        let px = |v: f32| (v * self.monitor.scale).round_ties_even() as i32;
        let gap = px(6.);
        let inset = px(4.).min((work.w.min(work.h) / 2) as i32);
        let safe = Region::new(
            work.x + inset,
            work.y + inset,
            work.w - 2 * inset as u32,
            work.h - 2 * inset as u32,
        );
        let (width, height) = (px(width.ceil()), px(36.));
        let x = self.area.center().0 - width / 2;
        let below = self.area.bottom() + gap;
        let y = if below + height <= safe.bottom() {
            below
        } else {
            self.area.y - gap - height
        };
        Region::new(x, y, width as u32, height as u32).inside(safe)
    }

    pub fn preview(&self, (w, h): (u32, u32)) -> Option<Region> {
        if w == 0 || h == 0 {
            return None;
        }
        let scale = self.monitor.scale as f64;
        let px = |v: f64| (v * scale).round_ties_even() as i32;
        let span = px(f64::from(IMAGE_WIDTH + 2. * SHADOW));
        // As in ScrollCapturePreviewPanel, pick the side using the full display,
        // then grow upward from the capture's lower edge toward the work area.
        let screen = self.monitor.bounds;
        let x = if screen.right() - self.area.right() >= span {
            self.area.right()
        } else if self.area.x - screen.x >= span {
            self.area.x - span
        } else {
            return None;
        };
        let ceiling = f64::from(self.monitor.work.y) + 20. * scale;
        let bottom = f64::from(self.area.bottom()) + 1.25 * scale;
        let desired = (8. + f64::from(IMAGE_WIDTH - 8.) * f64::from(h) / f64::from(w)) * scale;
        let height = desired.min((bottom - ceiling).max(100. * scale));
        let top = (bottom - height).max(ceiling);
        let shadow = f64::from(SHADOW) * scale;
        Some(Region::new(
            x,
            (top - shadow).round_ties_even() as i32,
            span as u32,
            (height + 2. * shadow).round_ties_even() as u32,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORK: Region = Region::new(0, 30, 1200, 770);
    const MONITOR: Monitor = Monitor {
        bounds: WORK,
        work: WORK,
        scale: 1.,
    };

    #[test]
    fn controls_prefer_below_then_above_and_respect_work_area() {
        let middle = Region::new(300, 80, 500, 600);
        let hud = Placement::new(middle, MONITOR).hud;
        assert_eq!(hud.center().0, middle.center().0);
        assert_eq!(hud.y, middle.bottom() + 6);
        let low = Region::new(300, 180, 500, 615);
        assert_eq!(Placement::new(low, MONITOR).hud.bottom(), low.y - 6);
        for region in [
            WORK,
            Region::new(-10, -15, 1300, 980),
            Region::new(1180, 40, 10, 1),
            Region::new(0, 0, 0, 0),
            Region::new(5000, 5000, 40, 50),
        ] {
            let hud = Placement::new(region, MONITOR).controls(319.);
            assert_eq!(WORK.clip(hud), Some(hud));
            assert_eq!((hud.w, hud.h), (319, 36));
        }
    }

    #[test]
    fn negative_dpi_scaled_monitor_has_room_for_two_auxiliary_windows() {
        let work = Region::new(-2400, -80, 2400, 1450);
        let sheet = Region::new(-1550, -80, 880, 1450);
        let p = Placement::new(
            sheet,
            Monitor {
                bounds: work,
                work,
                scale: 2.,
            },
        );
        let preview = p.preview((880, 5900)).unwrap();
        assert_eq!(preview.y, work.y + 2 * (20 - 12));
        assert_eq!(preview.x, sheet.right());
        assert_eq!(work.clip(p.hud), Some(p.hud));
        // A full-height selection leaves the excluded controls at top center.
        assert_eq!(p.hud.y, work.y + 8);
        assert_eq!(p.hud.center().0, sheet.center().0);
        assert!(sheet.clip(preview).is_none());
        assert!(preview.clip(p.hud).is_none());
        assert_eq!((preview.w, p.hud.h), (448, 72));
    }

    #[test]
    fn preview_flips_left_and_grows_upward_only_when_it_fits() {
        let middle = Placement::new(Region::new(300, 80, 500, 600), MONITOR);
        assert_eq!(
            middle.preview((500, 750)),
            Some(Region::new(800, 373, 224, 320))
        );
        assert_eq!(
            middle.preview((500, 9000)),
            Some(Region::new(800, 38, 224, 655))
        );
        let right = Placement::new(Region::new(350, 0, 700, 600), MONITOR);
        assert_eq!(right.preview((700, 600)).unwrap().x, 126);
        let wide = Placement::new(Region::new(100, 0, 1000, 600), MONITOR);
        assert!(wide.preview((1000, 600)).is_none());
        let short = Placement::new(Region::new(50, 35, 300, 20), MONITOR);
        assert_eq!(
            short.preview((300, 700)).unwrap(),
            Region::new(350, 38, 224, 124)
        );
    }
}
