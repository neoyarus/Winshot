//! Line icons on a 24 unit grid, drawn as shapes so they need no font and stay sharp at any scale.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Undo,
    Redo,
    Export,
    Picture,
    Pointer,
    ZoomIn,
    ZoomOut,
    Keyboard,
    Person,
    Bubble,
    Plus,
    ChevronDown,
    Previous,
    Next,
    Play,
    Pause,
    Speaker,
    Muted,
    Film,
    Scissors,
    Letters,
    Gauge,
    Snowflake,
    Hidden,
    Sparkles,
    Trash,
    Crop,
    Aspect,
    Info,
    Lock,
    Waveform,
    Document,
    Save,
    Copy,
    Folder,
    Upload,
    Close,
}

pub fn draw(painter: &Painter, icon: Icon, rect: Rect, color: Color32) {
    let unit = rect.width().min(rect.height()) / 24.0;
    let origin = rect.center() - Vec2::splat(12.0 * unit);
    let at = |x: f32, y: f32| origin + vec2(x, y) * unit;
    let stroke = Stroke::new((1.9 * unit).max(1.1), color);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|p| at(p.0, p.1)).collect(),
            stroke,
        ));
    };
    let shape = |points: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(
            points.iter().map(|p| at(p.0, p.1)).collect(),
            color,
            Stroke::NONE,
        ));
    };
    let ring = |x: f32, y: f32, r: f32| {
        painter.circle_stroke(at(x, y), r * unit, stroke);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(at(x, y), r * unit, color);
    };
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        let radius = egui::CornerRadius::same((r * unit).round() as u8);
        painter.rect_stroke(
            Rect::from_min_max(at(x0, y0), at(x1, y1)),
            radius,
            stroke,
            StrokeKind::Middle,
        );
    };
    // Angles in degrees, clockwise from the right.
    let arc = |x: f32, y: f32, r: f32, from: f32, to: f32| {
        let points: Vec<Pos2> = (0..=16)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 16.0).to_radians();
                at(x + r * a.cos(), y + r * a.sin())
            })
            .collect();
        painter.add(Shape::line(points, stroke));
    };
    let magnifier = || {
        ring(10.0, 10.0, 6.5);
        line(&[(14.8, 14.8), (20.5, 20.5)]);
        line(&[(7.0, 10.0), (13.0, 10.0)]);
    };
    match icon {
        Icon::Undo => {
            line(&[(8.0, 4.0), (4.0, 8.0), (8.0, 12.0)]);
            line(&[(4.0, 8.0), (14.0, 8.0)]);
            arc(14.0, 13.5, 5.5, -90.0, 90.0);
            line(&[(14.0, 19.0), (9.0, 19.0)]);
        }
        Icon::Redo => {
            line(&[(16.0, 4.0), (20.0, 8.0), (16.0, 12.0)]);
            line(&[(20.0, 8.0), (10.0, 8.0)]);
            arc(10.0, 13.5, 5.5, 90.0, 270.0);
            line(&[(10.0, 19.0), (15.0, 19.0)]);
        }
        Icon::Export => {
            line(&[(12.0, 15.0), (12.0, 3.0)]);
            line(&[(8.0, 7.0), (12.0, 3.0), (16.0, 7.0)]);
            line(&[
                (7.0, 10.5),
                (5.0, 10.5),
                (5.0, 20.5),
                (19.0, 20.5),
                (19.0, 10.5),
                (17.0, 10.5),
            ]);
        }
        Icon::Picture => {
            frame(3.0, 5.0, 21.0, 19.0, 2.5);
            dot(8.0, 9.8, 1.7);
            line(&[
                (5.0, 17.5),
                (10.0, 13.0),
                (13.0, 15.5),
                (16.5, 11.5),
                (20.0, 15.0),
            ]);
        }
        Icon::Pointer => {
            line(&[
                (9.0, 9.0),
                (20.0, 13.0),
                (15.0, 15.0),
                (13.0, 20.0),
                (9.0, 9.0),
            ]);
            line(&[(9.0, 2.5), (9.0, 5.0)]);
            line(&[(2.5, 9.0), (5.0, 9.0)]);
            line(&[(4.2, 4.2), (6.0, 6.0)]);
        }
        Icon::ZoomIn => {
            magnifier();
            line(&[(10.0, 7.0), (10.0, 13.0)]);
        }
        Icon::ZoomOut => magnifier(),
        Icon::Keyboard => {
            frame(2.5, 6.0, 21.5, 18.0, 2.0);
            for x in [6.5, 10.2, 13.8, 17.5] {
                dot(x, 10.0, 1.0);
            }
            line(&[(7.5, 14.3), (16.5, 14.3)]);
        }
        Icon::Person => {
            frame(4.0, 4.0, 20.0, 20.0, 2.5);
            ring(12.0, 10.0, 2.8);
            arc(12.0, 19.5, 5.0, 185.0, 355.0);
        }
        Icon::Bubble => {
            line(&[
                (8.5, 17.0),
                (3.5, 17.0),
                (3.5, 4.5),
                (20.5, 4.5),
                (20.5, 17.0),
                (12.5, 17.0),
                (8.5, 20.8),
                (8.5, 17.0),
            ]);
            line(&[(7.5, 9.0), (16.5, 9.0)]);
            line(&[(7.5, 12.7), (13.0, 12.7)]);
        }
        Icon::Plus => {
            line(&[(12.0, 4.5), (12.0, 19.5)]);
            line(&[(4.5, 12.0), (19.5, 12.0)]);
        }
        Icon::ChevronDown => line(&[(4.0, 8.0), (12.0, 16.0), (20.0, 8.0)]),
        Icon::Previous => {
            shape(&[(19.0, 5.0), (19.0, 19.0), (8.0, 12.0)]);
            line(&[(5.5, 5.0), (5.5, 19.0)]);
        }
        Icon::Next => {
            shape(&[(5.0, 5.0), (16.0, 12.0), (5.0, 19.0)]);
            line(&[(18.5, 5.0), (18.5, 19.0)]);
        }
        Icon::Play => shape(&[(6.5, 3.5), (20.5, 12.0), (6.5, 20.5)]),
        Icon::Pause => {
            shape(&[(6.0, 4.0), (10.0, 4.0), (10.0, 20.0), (6.0, 20.0)]);
            shape(&[(14.0, 4.0), (18.0, 4.0), (18.0, 20.0), (14.0, 20.0)]);
        }
        Icon::Speaker | Icon::Muted => {
            shape(&[(2.5, 9.0), (7.0, 9.0), (7.0, 15.0), (2.5, 15.0)]);
            shape(&[(6.5, 9.0), (12.0, 4.5), (12.0, 19.5), (6.5, 15.0)]);
            if icon == Icon::Speaker {
                arc(12.0, 12.0, 4.0, -45.0, 45.0);
                arc(12.0, 12.0, 8.0, -45.0, 45.0);
            } else {
                line(&[(15.5, 9.0), (21.5, 15.0)]);
                line(&[(21.5, 9.0), (15.5, 15.0)]);
            }
        }
        Icon::Film => {
            frame(3.0, 5.0, 21.0, 19.0, 2.0);
            line(&[(7.5, 5.0), (7.5, 19.0)]);
            line(&[(16.5, 5.0), (16.5, 19.0)]);
            line(&[(7.5, 12.0), (16.5, 12.0)]);
        }
        Icon::Scissors => {
            ring(6.0, 6.5, 2.7);
            ring(6.0, 17.5, 2.7);
            line(&[(8.3, 8.0), (20.5, 17.0)]);
            line(&[(8.3, 16.0), (20.5, 7.0)]);
        }
        Icon::Letters => {
            line(&[(2.5, 18.5), (7.5, 5.5), (12.5, 18.5)]);
            line(&[(4.3, 14.0), (10.7, 14.0)]);
            ring(17.5, 15.0, 3.4);
            line(&[(20.9, 11.2), (20.9, 18.7)]);
        }
        Icon::Gauge => {
            arc(12.0, 14.0, 8.8, 160.0, 380.0);
            line(&[(12.0, 14.0), (16.5, 9.0)]);
            dot(12.0, 14.0, 1.6);
        }
        Icon::Snowflake => {
            for a in [30.0f32, 90.0, 150.0] {
                let (s, c) = a.to_radians().sin_cos();
                line(&[
                    (12.0 - 9.0 * c, 12.0 - 9.0 * s),
                    (12.0 + 9.0 * c, 12.0 + 9.0 * s),
                ]);
                for sign in [-1.0, 1.0] {
                    let tip = (12.0 + 5.2 * c * sign, 12.0 + 5.2 * s * sign);
                    for turn in [-50.0f32, 50.0] {
                        let (s, c) = (a + turn).to_radians().sin_cos();
                        line(&[tip, (tip.0 + 3.0 * c * sign, tip.1 + 3.0 * s * sign)]);
                    }
                }
            }
        }
        Icon::Hidden => {
            arc(12.0, 19.0, 11.0, 220.0, 320.0);
            arc(12.0, 5.0, 11.0, 40.0, 140.0);
            ring(12.0, 12.0, 2.8);
            line(&[(4.5, 20.0), (19.5, 4.0)]);
        }
        Icon::Sparkles => {
            let star = |x: f32, y: f32, r: f32| {
                let k = r * 0.24;
                for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
                    shape(&[
                        (x + dx * r, y + dy * r),
                        (x - dy * k, y + dx * k),
                        (x + dy * k, y - dx * k),
                    ]);
                }
                dot(x, y, k * 1.1);
            };
            star(9.5, 13.0, 8.0);
            star(18.5, 5.5, 4.2);
        }
        Icon::Trash => {
            line(&[(4.0, 6.5), (20.0, 6.5)]);
            line(&[(9.0, 6.5), (9.0, 3.5), (15.0, 3.5), (15.0, 6.5)]);
            line(&[(6.0, 6.5), (7.0, 20.5), (17.0, 20.5), (18.0, 6.5)]);
            line(&[(10.2, 10.5), (10.2, 16.5)]);
            line(&[(13.8, 10.5), (13.8, 16.5)]);
        }
        Icon::Crop => {
            line(&[(6.5, 2.0), (6.5, 17.5), (22.0, 17.5)]);
            line(&[(2.0, 6.5), (17.5, 6.5), (17.5, 22.0)]);
        }
        Icon::Aspect => {
            frame(3.0, 5.0, 21.0, 19.0, 2.0);
            line(&[(7.0, 12.5), (7.0, 9.0), (10.5, 9.0)]);
            line(&[(17.0, 11.5), (17.0, 15.0), (13.5, 15.0)]);
        }
        Icon::Info => {
            ring(12.0, 12.0, 9.2);
            dot(12.0, 7.8, 1.3);
            line(&[(12.0, 11.0), (12.0, 16.8)]);
        }
        Icon::Lock => {
            frame(5.0, 10.5, 19.0, 20.5, 2.0);
            arc(12.0, 8.0, 4.0, 180.0, 360.0);
            line(&[(8.0, 8.0), (8.0, 10.5)]);
            line(&[(16.0, 8.0), (16.0, 10.5)]);
        }
        Icon::Waveform => {
            for (x, r) in [
                (3.5, 2.5),
                (7.8, 6.0),
                (12.0, 9.0),
                (16.2, 5.0),
                (20.5, 2.5),
            ] {
                line(&[(x, 12.0 - r), (x, 12.0 + r)]);
            }
        }
        Icon::Document => {
            line(&[
                (14.0, 2.5),
                (5.5, 2.5),
                (5.5, 21.5),
                (18.5, 21.5),
                (18.5, 7.0),
                (14.0, 2.5),
                (14.0, 7.0),
                (18.5, 7.0),
            ]);
            line(&[(8.7, 12.0), (15.3, 12.0)]);
            line(&[(8.7, 16.0), (15.3, 16.0)]);
        }
        Icon::Save => {
            line(&[(12.0, 3.0), (12.0, 15.0)]);
            line(&[(7.5, 10.5), (12.0, 15.0), (16.5, 10.5)]);
            line(&[(4.0, 16.0), (4.0, 20.5), (20.0, 20.5), (20.0, 16.0)]);
        }
        Icon::Copy => {
            frame(8.0, 8.0, 21.0, 21.0, 2.0);
            line(&[(5., 16.), (3., 16.), (3., 3.), (16., 3.), (16., 5.)]);
        }
        Icon::Folder => {
            line(&[
                (3., 5.),
                (10., 5.),
                (12.5, 7.5),
                (21., 7.5),
                (21., 19.),
                (3., 19.),
                (3., 5.),
            ]);
            line(&[(3., 10.), (21., 10.)]);
        }
        Icon::Upload => {
            line(&[(12., 21.), (12., 10.)]);
            line(&[(8., 14.), (12., 10.), (16., 14.)]);
            arc(7., 12., 5., 90., 260.);
            arc(12., 9., 6., 205., 355.);
            arc(17., 13., 4., -80., 90.);
        }
        Icon::Close => {
            line(&[(5.0, 5.0), (19.0, 19.0)]);
            line(&[(19.0, 5.0), (5.0, 19.0)]);
        }
    }
}

/// Diagonal stripes, clipped to a rectangle.
pub fn hatch(painter: &Painter, rect: Rect, color: Color32) {
    let visible = rect.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let painter = painter.with_clip_rect(rect);
    let stroke = Stroke::new(1.5_f32, color);
    // Anchored to the item, not the view, so the stripes do not crawl while scrolling.
    let first = ((visible.left() - rect.left() - rect.height()) / 7.0)
        .floor()
        .max(-(rect.height() / 7.0).ceil());
    let mut x = rect.left() + first * 7.0;
    while x < visible.right() {
        painter.line_segment(
            [pos2(x, rect.bottom()), pos2(x + rect.height(), rect.top())],
            stroke,
        );
        x += 7.0;
    }
}
