//! The ring of colors a right-click opens.

use egui::{Color32, Painter, Pos2, Stroke, vec2};

use crate::color::Color;

const RADIUS: f32 = 72.0;
const SWATCH: f32 = 12.0;
const COUNT: usize = 16;

pub(crate) struct Wheel {
    pub center: Pos2,
    /// Open without holding the button.
    pub sticky: bool,
    hovered: Option<usize>,
}

fn swatch(i: usize) -> Color {
    match i {
        0..12 => Color::from_hsv(i as f64 / 12.0, 0.85, 1.0),
        12 => Color::WHITE,
        13 => Color::from_components(0.7, 0.7, 0.7, 1.0),
        14 => Color::from_components(0.4, 0.4, 0.4, 1.0),
        _ => Color::BLACK,
    }
}

impl Wheel {
    pub const REACH: f32 = RADIUS + SWATCH + 8.0;

    pub fn new(center: Pos2, sticky: bool) -> Wheel {
        Wheel { center, sticky, hovered: None }
    }

    pub fn point_at(&mut self, p: Pos2) {
        let d = p - self.center;
        let step = std::f32::consts::TAU / COUNT as f32;
        // Swatch 0 is at the bottom, and the others follow counterclockwise.
        let angle = (-d.y).atan2(d.x) + std::f32::consts::FRAC_PI_2;
        self.hovered = (d.length() >= RADIUS * 0.25).then(|| (angle / step).round().rem_euclid(COUNT as f32) as usize);
    }

    pub fn color(&self) -> Option<Color> {
        self.hovered.map(|i| swatch(i % COUNT))
    }

    pub fn paint(&self, painter: &Painter, current: Color) {
        painter.circle_filled(self.center, Self::REACH, Color32::from_black_alpha(89));
        for i in 0..COUNT {
            let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / COUNT as f32;
            let p = self.center + vec2(angle.cos(), -angle.sin()) * RADIUS;
            let active = self.hovered == Some(i);
            let radius = if active { SWATCH + 3.0 } else { SWATCH };
            if active {
                painter.circle_filled(p, radius + 2.0, Color32::from_black_alpha(102));
            }
            let border = Stroke::new(
                if active { 2.5_f32 } else { 1.0_f32 },
                Color32::from_white_alpha(if active { 255 } else { 128 }),
            );
            painter.circle(p, radius, swatch(i), border);
            if !active && swatch(i).close_to(current, 5) {
                let mark = [vec2(-2.8, 0.4), vec2(-0.4, 2.6), vec2(3.2, -2.4)].map(|v| p + v);
                painter.line(mark.to_vec(), Stroke::new(2.0_f32, Color32::from(swatch(i).contrast(0.6))));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn colors_start_at_the_bottom_and_go_counterclockwise() {
        let mut wheel = Wheel::new(pos2(100.0, 100.0), false);
        wheel.point_at(pos2(100.0, 100.0));
        assert_eq!(wheel.color(), None);
        wheel.point_at(pos2(100.0, 200.0));
        assert_eq!(wheel.color(), Some(swatch(0)));
        wheel.point_at(pos2(200.0, 100.0));
        assert_eq!(wheel.color(), Some(swatch(4)));
    }
}
