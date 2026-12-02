# Area: model — annotation model, drawing and tool handlers

Branch: `port/model`. Stubs file: `src/Winshot/_Stubs/model.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `Model/Annotation.swift` → `src/Winshot/Model/Annotation.cs` (+ split into partial files `Annotation.Drawing.cs`, `Annotation.HitTest.cs`, … if large). The enum section at the top is ALREADY ported in `Model/AnnotationEnums.cs` — reuse it, don't redefine.
- `Model/AnnotationCodable.swift` → `Model/AnnotationCodable.cs`
- `Model/CaptureEditState.swift`, `Model/LenientDecoding.swift`, `Model/MeasureCalibration.swift`, `Model/SavedCaptureValidation.swift` → same names under `Model/`
- `UI/Tools/*.swift` (AnnotationToolHandler, Arrow/Ellipse/FilledRectangle/Highlight/Line/Loupe/Marker/Measure/Number/Pencil/Pixelate/Rectangle/Stamp tool handlers, EmojiCatalog, OutlineTextRenderer, ScopedUndoTextView, TextEditingController) → `src/Winshot/UI/Tools/`
- `Services/ImageEffects.swift`, `Services/EffectsMigration.swift`, `Services/BoundarySnapIndex.swift`, `Services/PresetColorPalette.swift` → `src/Winshot/Services/`
- `UI/Overlay/ColorWheelRenderer.swift` → `src/Winshot/UI/Overlay/ColorWheelRenderer.cs`
- Tests: port the relevant cases of `macshotTests/AnnotationPersistenceTests.swift`, `MeasureCalibration`-related tests, `OverlayCanvasTests.swift` parts that only touch the model, and any ImageEffects/BoundarySnap tests into `tests/Winshot.Tests/Model/`.

## Decisions already made
- `Annotation` is a reference type with `Clone()`; port every stored property, `Clone()`, codable round-trip and the persistence "census" test (reflect over every field so a missing field fails the test).
- Drawing: `public void Draw(DrawingContext dc)` (and any helper overloads the Swift has, e.g. selection highlight, outline glow) using WPF geometry/pens/brushes. Follow PORTING §4 for y-down conversion of arrowheads, rotation (radians, rotate around the annotation center), text baselines, number pointer cones, measure labels, loupe.
- Pixelate / blur / solid / erase censor modes and "baked" images: CPU on BGRA pixels (parallel loops, SIMD welcome), producing frozen `BitmapSource`s drawn with `dc.DrawImage` + clip. Gaussian blur must look like CIGaussianBlur with the same radius semantics (use a separable gaussian or triple box blur with clamp-to-edge like CIAffineClamp). Erase = sample surrounding colors like macshot.
- Shadows (loupe etc.): emulate NSShadow by drawing a blurred copy (pre-rendered, cached bitmap) — `DrawingContext` has no shadow, and WPF Effects can't be used inside a drawing.
- Rich text: macshot stores `NSAttributedString`. Define a serializable rich-text model (e.g. `AttributedText` with runs: text, font family, size, bold, italic, underline, strikethrough, foreground color; paragraph alignment; background fill & outline colors per macshot) and render it with `FormattedText` (per-run `SetFontWeight/SetFontStyle/SetTextDecorations/SetForegroundBrush`). Keep the JSON field names for annotations exactly as macshot's `CodableAnnotation` uses (they are a file format), and encode attributed text in a lenient way.
- `TextEditingController` edits with a WPF `RichTextBox` placed over the canvas (positioned via the `TextEditingCanvas` interface's canvas↔view transforms), mirroring macshot's NSTextView behaviour: live resizing text box, bold/italic/underline/strikethrough toggles, alignment, font size, colors, commit on click-outside/Esc behaviour, re-edit on click. Give the RichTextBox its own undo stack (ScopedUndoTextView rule) and clear it on commit.
- Image effects (`ImageEffects.swift`, CIFilter brightness/contrast/saturation/sharpness + presets Noir, Mono, Sepia, Chrome, Fade, Instant, Vivid, Tonal…): implement the same math on BGRA pixels (CIColorControls formulas, CISharpenLuminance approximation, CIPhotoEffect* as color matrices/curves matching Apple's look as closely as you can). Must be fast enough for live preview on a 4K image: downscale preview path + full-res for export, parallelised.
- `MeasureCalibration`: same units (mm/cm/m/in/ft), parser and formatter; px vs pt ("pt" = DIPs on Windows).
- Interfaces `AnnotationCanvas`, `TextEditingCanvas`, `AnnotationToolHandler` (C# interfaces, same names, same members translated). OverlayView (overlay area) will implement them — don't implement OverlayView yourself; stub only what you need for compiling tests.
- `EmojiCatalog`: same emoji lists and categories (render with `UIFonts.Emoji`, i.e. Segoe UI Emoji color glyphs).
- `ColorWheelRenderer`: same radial wheel rendering (to a cached BitmapSource).

## Deliverable checks
- Build 0 errors; xUnit tests for codable round trip (+ census), measure parsing/formatting, number formats, lenient decoding of partial/corrupt JSON.
- A `[SelfTestCheck("model.render")]` that renders one of every annotation type (all arrow styles, line styles, fill modes, rotated shapes, text with formatting, numbers with pointer, stamp, pixelate/blur/solid/erase over a test image, measure, loupe, highlight) to `model-annotations.png` so the integrator can eyeball it.
