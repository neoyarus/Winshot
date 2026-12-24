use crate::platform::desktop::Region;

/// Physical desktop coordinates. Keep the HUD accessible even when a
/// selection touches a taskbar or spans more than one display.
#[derive(Clone, Copy)]
pub(super) struct Placement {
    area: Region,
    work: Region,
    scale: f32,
    pub hud: Region,
}

impl Placement {
    pub fn new(area: Region, work: Region, scale: f32) -> Self {
        let px = |v: f32| (v * scale).round() as i32;
        let gap = px(6.);
        let inset = px(4.).min((work.w.min(work.h) / 2) as i32);
        let safe = Region::new(
            work.x + inset,
            work.y + inset,
            work.w - 2 * inset as u32,
            work.h - 2 * inset as u32,
        );
        let (width, height) = (px(380.), px(36.));
        let (cx, cy) = area.center();
        let (x, y) = if area.bottom() + gap + height <= safe.bottom() {
            (cx - width / 2, area.bottom() + gap)
        } else if area.y - gap - height >= safe.y {
            (cx - width / 2, area.y - gap - height)
        } else if area.x - gap - width >= safe.x {
            (area.x - gap - width, cy - height / 2)
        } else if area.right() + gap + width <= safe.right() {
            (area.right() + gap, cy - height / 2)
        } else {
            // Full-screen fallback. Display affinity keeps the controls out
            // of the captured image when no outside location exists.
            (cx - width / 2, safe.y)
        };
        let hud = Region::new(x, y, width as u32, height as u32).inside(safe);
        Self {
            area,
            work,
            scale,
            hud,
        }
    }

    pub fn preview(&self, (w, h): (u32, u32)) -> Option<Region> {
        if w == 0 || h == 0 {
            return None;
        }
        let px = |v: f32| (v * self.scale).round() as i32;
        let bottom = (self.area.bottom() + px(1.25)).min(self.work.bottom());
        let full_height = px(8. + 192. * h as f32 / w as f32);
        for x in [self.area.right() + px(12.), self.area.x - px(212.)] {
            if x < self.work.x + px(12.) || x + px(212.) > self.work.right() {
                continue;
            }
            let mut top = self.work.y + px(20.);
            if x < self.hud.right() && x + px(200.) > self.hud.x && self.hud.y < bottom {
                top = top.max(self.hud.bottom() + px(6.));
            }
            if bottom - top < px(40.) {
                continue;
            }
            let height = full_height.min(bottom - top).max(px(16.));
            return Some(Region::new(
                x,
                bottom - height,
                px(200.) as u32,
                height as u32,
            ));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORK: Region = Region::new(0, 30, 1200, 770);

    #[test]
    fn controls_prefer_below_then_above_and_respect_work_area() {
        let middle = Region::new(300, 80, 500, 600);
        let hud = Placement::new(middle, WORK, 1.).hud;
        assert_eq!(hud.center().0, middle.center().0);
        assert_eq!(hud.y, middle.bottom() + 6);
        let low = Region::new(300, 180, 500, 615);
        assert_eq!(Placement::new(low, WORK, 1.).hud.bottom(), low.y - 6);
        for region in [
            WORK,
            Region::new(-10, -15, 1300, 980),
            Region::new(1180, 40, 10, 1),
            Region::new(0, 0, 0, 0),
            Region::new(5000, 5000, 40, 50),
        ] {
            let hud = Placement::new(region, WORK, 1.).hud;
            assert_eq!(WORK.clip(hud), Some(hud));
            assert_eq!((hud.w, hud.h), (380, 36));
        }
    }

    #[test]
    fn negative_dpi_scaled_monitor_has_room_for_two_auxiliary_windows() {
        let work = Region::new(-2400, -80, 2400, 1450);
        let sheet = Region::new(-1550, -80, 880, 1450);
        let p = Placement::new(sheet, work, 2.);
        let preview = p.preview((880, 5900)).unwrap();
        assert_eq!(work.clip(preview), Some(preview));
        assert_eq!(work.clip(p.hud), Some(p.hud));
        assert!(sheet.clip(p.hud).is_none());
        assert!(sheet.clip(preview).is_none());
        assert!(preview.clip(p.hud).is_none());
        assert_eq!((preview.w, p.hud.h), (400, 72));
    }

    #[test]
    fn preview_flips_left_and_grows_upward_only_when_it_fits() {
        let middle = Placement::new(Region::new(300, 80, 500, 600), WORK, 1.);
        assert_eq!(
            middle.preview((500, 750)),
            Some(Region::new(812, 385, 200, 296))
        );
        assert_eq!(
            middle.preview((500, 9000)),
            Some(Region::new(812, 50, 200, 631))
        );
        let right = Placement::new(Region::new(350, 0, 700, 600), WORK, 1.);
        assert_eq!(right.preview((700, 600)).unwrap().x, 138);
        let wide = Placement::new(Region::new(100, 0, 1000, 600), WORK, 1.);
        assert!(wide.preview((1000, 600)).is_none());
    }
}
