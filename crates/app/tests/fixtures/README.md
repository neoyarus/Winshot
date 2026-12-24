# Windows compatibility fixture

The WPF build at `1b0a470` wrote `wpf-annotations.winshot` with its own
`MacshotProjectFile.Snapshot.Encoded` method. Its synthetic 940 × 680 image
and 30 layers come from `AnnotationRenderChecks.Render`. The fixture adds
brightness 0.07, saturation 1.3 and a document calibration of 7 points per
inch. WPF reopened the file as an editable project before it was included
here. It contains no desktop or personal data.

Run `cargo test --locked -p winshot wpf_project_and_history` to check both
save paths. Regenerating this fixture using Rust would stop it from testing
the WPF writer.

The same revision produced the synthetic input pairs `wpf-desktop.png` and
`wpf-layers.json` from `OverlayView.SelfTestOverlayRender`, and `wpf-sample.png`
and `wpf-measure.json` from `EditorSelfTest.Render`. They contain the source
images and WPF layer data before the application drew its controls.

Run `cargo test --locked -p winshot selftest::parity` to exercise both layouts.
Set `WINSHOT_PARITY_DIR` to an empty output directory to keep the screenshots.
