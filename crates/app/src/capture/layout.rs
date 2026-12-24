//! The two strips and size box share the selection's monitor. Leave room
//! for a tool's options row even while a tool without options is selected.
use super::bounded;
use egui::{Pos2, Rect, Vec2, pos2, vec2};

pub(super) struct Controls {
    pub tools: Pos2,
    pub output: Rect,
    pub resolution: Pos2,
}

impl Controls {
    pub fn layout(selection: Rect, anchor: Rect, screen: Rect, tools: Vec2, strip: Vec2) -> Self {
        let safe = screen.shrink(4.);
        let strip = strip.min(safe.size());
        let right = anchor.right() < screen.right() - 50.;
        let left = anchor.left() > screen.left() + 50.;
        let narrow = !right && !left && anchor.width() < screen.width() * 0.5;
        let x = if narrow {
            anchor.right() - strip.x
        } else if right {
            anchor.right() + 6.
        } else if left {
            anchor.left() - strip.x - 6.
        } else {
            selection.right() - strip.x - 6.
        };
        let y = if narrow {
            anchor.bottom() + 6.
        } else {
            anchor.top()
        };
        let mut output = Rect::from_min_size(bounded(pos2(x, y), strip, safe), strip);

        let reserve = vec2(tools.x.min(safe.width()), 78.);
        let bx = (anchor.center().x - reserve.x / 2.).clamp(safe.left(), safe.right() - reserve.x);
        let candidates = [anchor.bottom() + 6., anchor.top() - 6. - reserve.y]
            .map(|y| Rect::from_min_size(pos2(bx, y), reserve));
        let occupied = candidates
            .into_iter()
            .filter(|r| r.top() >= safe.top() && r.bottom() <= safe.bottom())
            .min_by_key(|r| r.intersects(output))
            .unwrap_or_else(|| {
                let inside = pos2(bx, selection.bottom() - reserve.y - 6.);
                Rect::from_min_size(bounded(inside, reserve, safe), reserve)
            });
        if tools.x > 0. && occupied.intersects(output) {
            for min in [
                pos2(occupied.right() + 4., output.top()),
                pos2(occupied.left() - 4. - strip.x, output.top()),
                pos2(output.left(), occupied.bottom() + 4.),
                pos2(output.left(), occupied.top() - 4. - strip.y),
            ] {
                let candidate = Rect::from_min_size(min, strip);
                if safe.contains_rect(candidate) {
                    output = candidate;
                    break;
                }
            }
        }

        let size = vec2(178., 34.);
        let x = selection.center().x - 72.;
        let top = selection.top() - 8. - size.y;
        let visible = Rect::from_min_size(occupied.min, tools);
        let safe = screen.shrink(2.);
        let fallback = bounded(pos2(x, top), size, safe);
        let resolution = [
            top,
            selection.bottom() + 8.,
            selection.top() + 8.,
            selection.bottom() - 8. - size.y,
        ]
        .into_iter()
        .filter(|y| *y >= safe.top() && *y + size.y <= safe.bottom())
        .map(|y| pos2(fallback.x, y))
        .min_by_key(|p| {
            let rect = Rect::from_min_size(*p, size);
            let area = |r: Rect| rect.intersect(r).size().max(Vec2::ZERO);
            [output, visible]
                .into_iter()
                .map(|r| {
                    let v = area(r);
                    (v.x * v.y).round() as i32
                })
                .sum::<i32>()
        })
        .unwrap_or(fallback);
        Self {
            tools: occupied.min,
            output,
            resolution,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_follow_wpf_clearances_on_either_side_of_the_region() {
        let screen = Rect::from_min_size(pos2(1280., 10.), vec2(1920., 1080.));
        let size = vec2(754., 76.);
        let strip = vec2(40., 414.);
        for x in [1280., 1588., 2950.] {
            for y in [10., 300., 780.] {
                let rect = Rect::from_min_size(pos2(x, y), vec2(250., 300.));
                let c = Controls::layout(rect, rect, screen, size, strip);
                let bottom = Rect::from_min_size(c.tools, size);
                let box_ = Rect::from_min_size(c.resolution, vec2(178., 34.));
                assert!(screen.contains_rect(bottom) && screen.contains_rect(c.output));
                assert!(screen.contains_rect(box_));
                assert!(!bottom.intersects(rect) && !bottom.intersects(c.output));
                assert!(!bottom.intersects(box_) && !c.output.intersects(box_));
            }
        }
    }

    #[test]
    fn a_wide_capture_places_outputs_and_tools_just_inside_the_monitor() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900., 700.));
        let c = Controls::layout(screen, screen, screen, vec2(754., 76.), vec2(40., 414.));
        assert_eq!(c.output.min, pos2(854., 4.));
        assert_eq!(c.tools, pos2(73., 616.));
        assert_eq!(c.resolution.y, 8.);
    }
}
