# Winshot imaging

This library works on straight-alpha `image::RgbaImage` pixels. The caller owns capture, UI, file I/O and the application's preference store.

## Image effects and frames

```rust
use winshot_imaging::{Beautify, Effects, Preset, RenderError};
use image::RgbaImage;

fn export(image: &RgbaImage, pixels_per_point: f32) -> Result<RgbaImage, RenderError> {
    let settings = Effects {
        preset: Preset::Chrome,
        beautify: Some(Beautify { style_index: 4, ..Default::default() }),
        ..Default::default()
    };
    let preview = settings.preview_at_scale(image, None, 1280, pixels_per_point);
    assert!(preview.width().max(preview.height()) <= 1280);
    settings.try_render_at_scale(image, None, pixels_per_point)
}
```

- Use `adjust` or `adjust_in_place` to apply color controls without changing dimensions. `Preset::ALL` follows the persisted order. `preset.name()` returns the English localization key. `preset.swatch(size)` renders a square color target. Vivid uses fixed brightness, contrast and saturation to match existing captures.
- `STYLE_NAMES` lists 18 mesh and 30 linear styles. `style_swatch(index, size)` returns a square image in the original picker orientation.
- `Beautify::dimensions` and `content_origin` calculate the frame layout in physical pixels. Padding, title bar and radii scale with pixels per point. Pass `1.0` for 96 DPI or the capture DPI divided by 96. A snapped window keeps its own outline. The original background always extends to the edge of the canvas.
- Supply a custom background instead of `None` for a centered crop that fills the canvas. For a transparent canvas, disable `background_enabled`. Shadows use the source alpha in Rounded mode.
- `preview` and `render` assume 96 DPI. The infallible methods omit the frame if it would exceed 128 megapixels. Use `try_render_at_scale` for export to report this condition instead.
- Small reductions and fractional frame origins interpolate in premultiplied alpha. Larger reductions and scrolling previews use bounded area sampling to avoid color fringes and keep long capture updates proportional to the thumbnail size.
- For an editable frame use `preview_layers` under the live source and apply its corner patches above the marks. For a full-resolution frame with a fractional origin use `preview_with_source` instead. It includes the sampled screenshot in its backdrop, so only draw annotations between the two layers.
- Serialize `Effects` with serde to read and write Winshot's flat `CaptureEditState` keys. Invalid fields fall back independently. Preserve the separate `customBeautifyBackgroundPNG` and `measureCalibration` properties on the containing project when updating the effect keys. Only pass a decoded image to the renderer.

## Snapping

Build `BoundarySnapIndex::new(screen.clone())` from the shared frozen desktop image. `vertical(x, y_min, y_max, radius)` and `horizontal(y, x_min, x_max, radius)` work in physical image pixels. The nearest qualifying coordinate is returned. The origin-aware `nearest_vertical` and `nearest_horizontal` accept a display-space rectangle and return both display and pixel coordinates. The index reads the shared pixels and declines screens over 40 megapixels.

## Scroll capture

```rust
use image::RgbaImage;
use winshot_imaging::{Outcome, ScrollStitcher};

fn stitch(first: RgbaImage, rest: impl Iterator<Item=RgbaImage>) -> RgbaImage {
    let mut capture = ScrollStitcher::new(first);
    for frame in rest {
        match capture.push(frame) {
            Outcome::Appended => { let _thumbnail = capture.preview(360); }
            Outcome::LimitReached => break,
            Outcome::Pending | Outcome::NoMovement | Outcome::NoMatch => continue,
        }
    }
    capture.finish()
}
```

Take overlapping frames at identical pixel coordinates. Run matching on the capture worker. The first successful movement selects the axis and direction. Supply `with_axis` when the wheel already specified it. Use `push_with(frame, pointer, forward)` with an optional `[left, top, width, height]` in viewport pixels. For process lists, the hovered row bounds make a better exclusion than the small pointer itself. Set `forward` for automatic scrolling so repeated lines prefer a forward match.

A matching session keeps its reference through transient failures, re-anchoring after eight misses. Short steps accumulate until a full step or `finish`. A reverse scroll revisits existing rows. Fixed bottom content is held for `finish` and won't appear in each preview. Turn off this detection with `with_pinned_content(false)` to keep every newly exposed strip intact. `FrameView` in the `scroll` module also supports padded 32-bit rows for independent scrollbar and frozen-header analysis.

The default budget is 100 million output pixels and a viewport up to 16,384 pixels per side. Use `with_pixel_limit` to lower it. After `LimitReached`, call `finish` to recover the last complete result. Overlap is necessary for registration. Indistinguishable repeated content can make the exact number of rows unknowable without a motion hint.

## Checks

```powershell
cargo test -p winshot-imaging
cargo clippy -p winshot-imaging --all-targets -- -D warnings
```

All tests use generated in-memory images. They exercise original project keys, high-DPI framing, transparent shadows, color controls, mesh coverage and scroll fixtures including hover highlights, sticky sidebars, repeated rows, a playing video and a floating footer.
