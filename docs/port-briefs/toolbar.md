# Area: toolbar — toolbar strips, tool options row, popovers, resolution box

Branch: `port/toolbar`. Stubs file: `src/Winshot/_Stubs/toolbar.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `UI/Toolbar/ToolbarButtonView.swift`, `ToolbarStripView.swift`, `ToolOptionsRowView.swift` → `src/Winshot/UI/Toolbar/` (ToolbarDefinitions is already ported — reuse it).
- `UI/Popover/*.swift` (PopoverHelper, ColorPickerView, ListPickerView, EmojiPickerView, GradientPickerView, FontPickerView, MeasureScalePopoverView, EffectsPickerView, ResolutionPresetsView, ForeignTextEditing) → `src/Winshot/UI/Popover/`
- `UI/Overlay/ResolutionBoxView.swift`, `UI/Overlay/ResolutionPresets.swift` → `src/Winshot/UI/Overlay/`

## Decisions already made
- These are the most visible pixels of the app (see `reference/macshot/assets/preview.png`: bottom tool strip, emoji row, right action strip, size label). Match sizes, paddings, corner radius (`ToolbarLayout.CornerRadius`), hover/press/selected states (selected = accent-filled rounded square as in the screenshot), icon sizes, tint rules (`TintColor`, `SelectedTintColor`, `ToolbarLayout.IconColor/BgColor/AccentColor`, light palette rules from reference CLAUDE.md "Light/dark mode"), the small corner triangle for `HasContextMenu`, tooltips, and the custom-drawn glyphs `_custom.text` ("Aa") and `_custom.checkerboard`. Icons come from `SymbolIcons` using the same SF names.
- `ToolbarButtonView` / `ToolbarStripView`: WPF `FrameworkElement`s with custom `OnRender` (macshot draws them), horizontal and vertical layouts, rebuilt in place without flicker. Observe `ToolbarNotifications.ToolbarColorsDidChange` and repaint.
- `ToolOptionsRowView` (2k lines): macshot uses real NSSlider / NSSegmentedControl / NSButton / NSTextField controls on a dark rounded bar. Build the same with WPF controls given **custom ControlTemplates that look like the macOS dark/light controls in macshot** (thin track slider with round white knob, segmented control with rounded segments, small checkbox/toggle look). Put these templates in `src/Winshot/UI/Toolbar/MacControlStyles.xaml` (ResourceDictionary, merged by your code, not via App.xaml) so other areas can reuse them; expose a C# helper `MacControls` with factory methods (`Slider`, `Segmented`, `Checkbox`, `PopUpButton`, `TextField`) — other areas (settings, studio-ui) will use these.
- `PopoverHelper`: NSPopover equivalent = WPF `Popup` (`AllowsTransparency=true`, `StaysOpen=false` semantics like NSPopover `.transient`, Esc closes) with macOS popover chrome: rounded panel, 1px subtle border, soft shadow, and the arrow pointing at the anchor on the preferred edge, flipping when there isn't room — same API shape as the Swift static helpers (show relative to a rect in a view, preferred edge, dismiss, isShown). Popover content colors follow `ToolbarLayout` appearance. Popups must appear above the topmost fullscreen overlay window and be excluded from capture.
- `ColorPickerView`: swatches (`PresetColorPalette` — model area, stub), HSB gradient square + hue slider, opacity slider, custom slots, hex entry field, eyedropper hook, exactly as macshot.
- `EmojiPickerView`: categories and grid using `EmojiCatalog` (model area — stub), Segoe UI Emoji rendering, recent row behaviour.
- `GradientPickerView`: beautify gradient style swatches (gradient definitions come from `BeautifyRenderer` — services area, stub the API you need).
- `FontPickerView`: list system font families (WPF `Fonts.SystemFontFamilies`) with the same UI.
- `MeasureScalePopoverView`: uses `MeasureCalibration` (model area — stub).
- `EffectsPickerView`: image effect presets/sliders (`ImageEffects` model area — stub).
- `ResolutionBoxView` + `ResolutionPresetsView`: editable width/height fields, aspect lock, presets list, exactly like macshot.
- Everything that talks back to the overlay does it through the same delegate/closure shapes the Swift code uses (the overlay area ports `OverlayView`; stub what you call).

## Deliverable checks
- Build 0 errors.
- `[SelfTestCheck("toolbar.render")]`: render the bottom strip (all tools, one selected, color swatch, undo/redo, bottom actions), right strip, recording-mode strip, the tool options row for pen/arrow/rect/text/number/censor/measure, each popover (color picker, emoji, gradient, list, measure scale, effects, resolution presets) and the resolution box — in Dark and Light HUD appearance — to PNGs. Compare against `reference/macshot/assets/preview.png` and the website screenshots and iterate until they match.
