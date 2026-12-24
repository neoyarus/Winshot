# winshot-canvas

The annotation canvas of Winshot: an image with editable annotations on it, the toolbar that styles them, and the
renderer for the screen and the exported file. The overlay and the detached editor use the same `Canvas`.

The host app owns everything around it: choosing the capture area, zoom and scrolling, crop and flip buttons, image
effects, saving, uploading, text recognition and file dialogs. Windows only: text goes through DirectWrite.

```no_run
use winshot_canvas::{Canvas, CanvasEvent};

struct Editor { canvas: Canvas }

impl Editor {
    fn ui(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let size = self.canvas.canvas_rect();
            let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(size.w as f32, size.h as f32));
            self.canvas.show(ui, rect);
        });
        egui::Area::new("tools".into()).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -20.0]).show(ctx, |ui| {
            self.canvas.toolbar(ui);
        });
        for event in self.canvas.take_events() {
            if event == CanvasEvent::SettingsChanged {
                let _json = self.canvas.settings().to_json(); // save it
            }
        }
        // Read your own shortcuts here, after `show`.
    }
}
```

## Units

- `Canvas::with_scale(image, scale)` takes the pixels per canvas unit. Pass the capture's monitor scale (1.5 at
  150 %), or strokes and text come out thinner than on that monitor. Pass the same scale when loading annotations of
  the C# app: their coordinates are in these units, and the capture's PNG has the scale in its DPI (`dpi / 96`).
- `Canvas::new(image)` is scale 1: one pixel per unit.
- `redact`, `redact_all`, `set_text_lines` and `crop` take image pixels. `Annotation` geometry is in canvas units.

## Showing it

`show(ui, rect)` draws the image into `rect`, in egui points, and handles input. Zoom and scroll by changing `rect`;
annotations stay sharp because they are drawn at the screen's resolution, and only the visible part is.

- Anything outside `rect` is clipped, except the selection's handles, which may stick out. They are clipped by the
  `Ui`, so leave room around the image, and draw your own selection frame before calling `show`.
- **Call `show` before you read shortcuts.** It removes the key events it uses. Escape reaches you only when there is
  nothing left to deselect or cancel.
- `config.interactive = false` only draws, for example while recording or moving the capture area.
- After growing or cropping, `size()` changes. Compute `rect` from it every frame.
- Annotation copy and paste support the original WPF format and the Rust format. For image-only clipboards,
  detect Ctrl+V in the host, try `paste()`, then pass the bitmap to `paste_image` if it returns `false`.
- In the frozen desktop overlay, call `show_external_sampler(ui, desktop, screen, selected)` for the portion of
  the eyedropper outside the capture.

## Toolbar

`toolbar(ui)` draws the tool strip and the options row, in the size `toolbar_size()` returns. The options row can be
wider than the strip, so keep the toolbar centered on a fixed point.

- `toolbar_with(ui, |canvas, ui| …)` adds your buttons after Redo. `strip_button` makes them match, and `paint_icon`
  draws any Phosphor icon by name.
- `config.options_above` puts the options row on top, for a strip at the bottom of a window.
- `toolbar_with_options(ui, extra, width, row)` replaces the tool options with a host panel such as Beautify.
- `config.show_tool_shortcuts` enables the configured key labels in tooltips.
- `config.tools`, `config.theme`, `config.shortcuts` and `config.translate` set the tools, colors, keys and language.
  Interface strings are the C# app's English ones, so its `.strings` files work as the translation. Return the string
  itself where they have none; a few tooltips are new.
- Text uses egui's proportional and monospace fonts. Install Segoe UI for the original look.

## Settings

`Settings::from_json` and `to_json` use the keys and values of the C# app's settings file, so that file can be passed
in as it is. Unknown keys are ignored and unreadable values keep their default. `CanvasEvent::SettingsChanged` arrives
on every frame of a slider drag. Wait a moment before writing. A missing `presetColors` loads the built-in
palette. An empty list leaves the preset section empty.

## Changing the image

Each of these is one undo step, and moves the annotations along:

| Call | |
|---|---|
| `crop(x, y, w, h)` | Annotations outside are kept, so undo and growing bring them back. |
| `flip_horizontal()`, `flip_vertical()` | |
| `invert_colors()` | Inverts source RGB, retaining transparency and drawing colors. |
| `replace_base(image)` | Annotations stay where they are. |
| `add_image(image)` | Adds a movable picture. |
| `paste_image(image)` | Fits a movable picture inside the existing image and keeps the active tool. |
| `add_all(annotations)` | Adds a group which also undoes together after a save and reload. |
| `set_translation(overlays)` | Replaces the translated lines. Pass an empty list to remove them. |
| `expand_to_fit()` | Grows the image to hold every annotation. Set `config.grow_to_fit` in the editor to do this after each move. |

For effects that stay adjustable, use `set_display_base(Some(adjusted))`. It is shown and exported instead of the base,
which `base()` still returns. Changing the base drops it, so make a new one when `base_id()` changes. Things drawn
around the image, such as a gradient background, belong around the result of `render()`.

When the capture area changes on a frozen screen, call `reselect(image, dx, dy)` with the old origin minus
the new origin in pixels. It shifts the current annotations and undo history without adding an undo step.
`source_id()` identifies the current source independently of `is_inverted()`.

## Events

`take_events()` after each frame:

| Event | Answer |
|---|---|
| `RecognizeText` | Reply with `set_text_lines(&[[x, y, w, h]])` for smart markers and text-only censors. On failure or cancellation call `cancel_text_recognition()` to discard pending redactions and allow retry. |
| `Redact(kind)` | `redact_all(&boxes)`. For `SensitiveText`, `settings().enabled_redact_types` lists what to look for. Hide the buttons with `config.auto_redact = false`. |
| `PickStampImage` | `set_stamp_image(image)` |
| `ColorPicked(color)` | Nothing; the code is already on the clipboard. |
| `SettingsChanged` | Save the settings. |

## Saving

- `render()` is the finished image in full resolution.
- `render_without_translation()` keeps adjustments and redactions in the source sent to translation.
- `annotations_json()` and `load_annotations(json)` use the C# app's format, in both directions. Loading fails as a
  whole if one annotation is unreadable, since skipping a censor would show what it hides. Fall back to the flattened
  image then. Opening a project remembers up to 500 undo steps, grouping adjacent layers with the same group ID.
- `revision()` identifies the document's state for "unsaved changes". Undoing back restores the number.

## Where it differs from the C# app

- Added pictures lie under the censors, and censors cover them. In the C# app a censor could not hide a pasted picture.
- Loupes show censors instead of magnifying what is under them.
- Editing a text keeps one undo step and the text's place in the order. One-line text keeps to one line when its font
  changes.
- Emoji inside text are in color.
- Translucent arrows and numbers have no darker spots where their parts overlap.
- The Crop tool is not on the toolbar; the host crops.

## Tests

`cargo test -p winshot-canvas` runs the canvas in a headless egui and leaves screenshots in
`target/tmp/canvas-tests`. `tests/speed.rs` times a 4K capture on request.

Debug builds draw slowly. This in the workspace's `Cargo.toml` makes them usable:

```toml
[profile.dev.package."*"]
opt-level = 2
```

Icons are [Phosphor](https://phosphoricons.com) ([MIT license](../../src/Winshot/Resources/Icons/PHOSPHOR-LICENSE.txt)).
