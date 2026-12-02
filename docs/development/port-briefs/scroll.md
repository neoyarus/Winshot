# Area: scroll — scroll capture (frame matching, stitching, HUD)

Branch: `port/scroll`. Stubs file: `src/Winshot/_Stubs/scroll.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `Capture/ScrollCaptureController.swift`, `ScrollFrameMatcher.swift`, `ScrollStitcher.swift`, `ScrollFrameAnalyzer.swift` → `src/Winshot/Capture/`
- `UI/Overlay/ScrollCaptureHUDView.swift`, `ScrollCapturePreviewPanel.swift` → `src/Winshot/UI/Overlay/`
- Tests → `tests/Winshot.Tests/Scroll/`: port `macshotTests/ScrollStitcherTests.swift` and every other scroll-related test file **completely and pixel-exactly** (they are the spec for the pure algorithms). Use the same synthetic fixtures (build them with `BitmapUtil.FromBgraPixels`, never with screen-scale-dependent rendering).

## Decisions already made
- The matcher/stitcher/analyzer are pure pixel algorithms: port them 1:1 on BGRA byte arrays (`BitmapUtil.GetBgraPixels`), keeping every threshold and heuristic (navbars, sidebars, fixed backgrounds, pinned boxes, sticky headers shown once, vertical and horizontal scrolling). Optimise with spans/`Vector<T>` where hot, but results must stay identical.
- Frame grabbing: `ScreenGrabber.CaptureGlobalPixels(rect)` every 50 ms while scrolling plus a settled capture after, exactly like macshot's timing. The overlay/HUD windows must not be in the captured pixels: they call `ExcludeFromCapture()` (WDA_EXCLUDEFROMCAPTURE also hides them from BitBlt).
- Scroll detection: low-level mouse hook `WH_MOUSE_LL` for wheel events (vertical and horizontal) plus the timer-based polling macshot uses for wheel animations.
- Auto-scroll: macOS injects scroll events via CGEvent + Accessibility; on Windows inject wheel events with `SendInput` (`MOUSEEVENTF_WHEEL` / `HWHEEL`) at the region's center. No permission prompts.
- HUD: progress bar + stop/copy/cancel buttons and the live preview panel beside the capture region, same layout, colors (ToolbarLayout appearance) and placement logic (flip to the other side when there's no room; global pixels → monitor DIPs).
- Controller callbacks/API keep the Swift shape so the overlay and app areas can drive it (start with rect + screen, stop, cancel, copy, toggle auto-scroll, completion with final image).

## Deliverable checks
- Build 0 errors; all ported scroll tests pass.
- `[SelfTestCheck("scroll.stitch")]`: synthesize a tall "web page" image, slice it into overlapping frames with a fixed header and sidebar, run the real matcher/stitcher and verify the reconstruction; render the HUD + preview panel to PNG.
