use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Shape};

use super::*;

fn alpha(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.get_pixel(x, y)[3]
}

/// Drawn area in the 0..256 box.
fn bounds(name: &str) -> [u32; 4] {
    let image = icon(name, 256, [255; 4]).unwrap();
    let drawn = image
        .enumerate_pixels()
        .filter(|(_, _, pixel)| pixel[3] > 127);
    drawn.fold([256, 256, 0, 0], |[l, t, r, b], (x, y, _)| {
        [l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]
    })
}

#[test]
fn every_symbol_resolves_and_draws() {
    let names = ALIASES
        .iter()
        .chain(CUSTOM_PATHS)
        .map(|(name, _)| *name)
        .chain([STATUS_BAR, FALLBACK]);
    for name in names {
        assert!(has_icon(name), "{name}");
        let image = icon(name, 24, [255; 4]).unwrap_or_else(|| panic!("{name} does not draw"));
        assert!(image.pixels().any(|pixel| pixel[3] > 0), "{name} is blank");
    }
    assert_eq!(
        ALIAS_MAP.len(),
        ALIASES.len(),
        "a symbol name is listed twice"
    );
}

#[test]
fn every_phosphor_path_parses_inside_the_view_box() {
    assert!(GLYPHS.regular.len() > 1000);
    for (name, data) in GLYPHS.regular.iter().chain(&GLYPHS.fill) {
        let path = parse_path(data.strip_prefix("F1").unwrap()).unwrap_or_else(|| panic!("{name}"));
        let bounds = path.compute_tight_bounds().unwrap();
        // A wrong origin after a closed subpath would push shapes outside the box.
        assert!(
            bounds.left() >= -1.0
                && bounds.top() >= -1.0
                && bounds.right() <= 257.0
                && bounds.bottom() <= 257.0,
            "{name}: {bounds:?}"
        );
    }
}

#[test]
fn icons_carry_color_and_scaled_alpha() {
    let image = icon("circle.fill", 64, [10, 20, 30, 128]).unwrap();
    assert_eq!(image.dimensions(), (64, 64));
    assert_eq!(image.get_pixel(32, 32).0, [10, 20, 30, 128]);
    assert_eq!(image.get_pixel(0, 0).0, [10, 20, 30, 0]);
    assert!(
        image.pixels().any(|pixel| pixel[3] > 0 && pixel[3] < 128),
        "edges are not antialiased"
    );
}

#[test]
fn custom_shapes_match_their_geometry() {
    assert_eq!(bounds("rectangle"), [24, 64, 232, 192]);
    assert_eq!(bounds("oval"), [16, 56, 240, 200]);
    let rectangle = icon("rectangle", 256, [255; 4]).unwrap();
    assert_eq!(
        (alpha(&rectangle, 30, 128), alpha(&rectangle, 128, 128)),
        (255, 0)
    );
    let line = icon("line.diagonal", 256, [255; 4]).unwrap();
    assert_eq!((alpha(&line, 128, 128), alpha(&line, 60, 60)), (255, 0));
    // The W's right stroke and the gap between the brackets at the top of the tray glyph.
    let tray = icon(STATUS_BAR, 240, [255; 4]).unwrap();
    assert_eq!(
        (
            alpha(&tray, 35, 65),
            alpha(&tray, 120, 35),
            alpha(&tray, 93, 145)
        ),
        (255, 0, 255)
    );
}

#[test]
fn names_resolve_like_the_symbol_table() {
    let white = |name| icon(name, 32, [255; 4]);
    assert_eq!(white("pin.fill"), white("ph:push-pin-fill"));
    assert_ne!(white("pin.fill"), white("pin"));
    assert!(white("ph:sparkle").is_some());
    for unknown in ["", "no.such.symbol", "ph:no-such-glyph", "ph:", "-fill"] {
        assert!(!has_icon(unknown) && white(unknown).is_none(), "{unknown}");
    }
    assert!(icon("pin", 0, [255; 4]).is_none());
    assert!(icon("pin", MAX_ICON_SIZE + 1, [255; 4]).is_none());
}

struct Frame {
    response: Response,
    shapes: Vec<Shape>,
    selection: Color32,
}

fn run(ctx: &egui::Context, events: Vec<Event>, scale: f32, name: &str, selected: bool) -> Frame {
    let mut result = None;
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0))),
        events,
        ..RawInput::default()
    };
    input
        .viewports
        .entry(input.viewport_id)
        .or_default()
        .native_pixels_per_point = Some(scale);
    let output = ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            result = Some((
                icon_button(ui, name, "", selected),
                ui.visuals().selection.bg_fill,
            ));
        });
    });
    let (response, selection) = result.unwrap();
    Frame {
        response,
        selection,
        shapes: output
            .shapes
            .into_iter()
            .map(|clipped| clipped.shape)
            .collect(),
    }
}

fn image_shape(frame: &Frame) -> (Rect, egui::TextureId) {
    frame
        .shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Rect(rect) => rect
                .brush
                .as_ref()
                .map(|brush| (rect.rect, brush.fill_texture_id)),
            Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                Some((mesh.calc_bounds(), mesh.texture_id))
            }
            _ => None,
        })
        .expect("the button draws a texture")
}

fn is_filled_with(frame: &Frame, color: Color32) -> bool {
    frame.shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == color && rect.rect == frame.response.rect))
}

#[test]
fn button_is_flat_with_a_pixel_aligned_icon() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let ctx = egui::Context::default();
        let frame = run(&ctx, vec![], scale, "pin.fill", false);
        assert_eq!(frame.response.rect.size(), vec2(30.0, 30.0));
        assert!(!is_filled_with(&frame, frame.selection));
        let (rect, _) = image_shape(&frame);
        assert!(
            (rect.width() - 17.0).abs() <= 0.5 / scale + 0.001,
            "{scale}: {rect:?}"
        );
        assert!((rect.center() - frame.response.rect.center()).length() < 1.0);
        for edge in [
            rect.left() * scale,
            rect.top() * scale,
            rect.right() * scale,
        ] {
            assert!((edge - edge.round()).abs() < 0.01, "{scale}: {rect:?}");
        }
        assert!(is_filled_with(
            &run(&ctx, vec![], scale, "pin.fill", true),
            frame.selection
        ));
    }
}

#[test]
fn button_reuses_textures_and_shows_a_fallback() {
    let ctx = egui::Context::default();
    let texture = |name| image_shape(&run(&ctx, vec![], 1.0, name, false)).1;
    let pin = texture("pin.fill");
    assert_eq!(texture("pin.fill"), pin);
    assert_ne!(texture("pin"), pin);
    let unknown = texture("no.such.symbol");
    assert_eq!(unknown, texture(FALLBACK));
    assert_eq!(unknown, texture("another.unknown"));
}

#[test]
fn button_reports_clicks() {
    let ctx = egui::Context::default();
    let center = run(&ctx, vec![], 1.0, "pin", false).response.rect.center();
    let button = |pressed| Event::PointerButton {
        pos: center,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    assert!(
        !run(
            &ctx,
            vec![Event::PointerMoved(center), button(true)],
            1.0,
            "pin",
            false
        )
        .response
        .clicked()
    );
    assert!(
        run(&ctx, vec![button(false)], 1.0, "pin", false)
            .response
            .clicked()
    );
}
