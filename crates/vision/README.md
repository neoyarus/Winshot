# winshot-vision

This crate handles Windows OCR, QR and barcode reading, redaction geometry,
foreground masks and explicit translation requests. All operations block, so
run them on a worker thread. Images are straight RGBA with a top-left origin.
Rectangles are half-open and use physical pixels. Word offsets index UTF-8
bytes in the containing line or scan.

## Calling the library

- `scan` reads text and symbols concurrently. `Scan::copy_text` falls back to
  the QR and barcode payloads if no text was recognized. `web_url` checks
  whether a payload is suitable for an explicit Open action.
- `scan_with_languages` tries the Windows language profile first, followed by
  additional app language tags and English. Install the relevant Windows OCR language
  packs for additional languages.
- `text_boxes` supplies the unpadded line boxes used for marker snapping.
  `redact_areas` supplies padded rectangles for sensitive text, all text, faces
  or people. `Rect::xywh` converts a rectangle to the annotation canvas format.
  `redact_with_options` accepts a subset of the keys in `PII_TYPES`.
  Use `redact_with_options_scaled` to keep the original text and face margins
  in logical units on high-DPI displays.
- `remove_background` multiplies the original alpha channel by the ISNet
  foreground mask and preserves the image dimensions.
- Only `translate` and `translate_while` use the network. Call one after an explicit
  translation request. Both send the given text and target language to Google
  Translate. The latter can stop future requests when a result window closes.
  `translation_overlays` maps an existing translation back to the source image
  locally, without resending it.

Review automatic redactions before sharing. Editable projects retain the
underlying image and annotations. Export the rendered image when sharing a
redacted capture.

## Runtime assets

OCR uses Windows Runtime APIs. The Rust barcode reader works independently of
OCR language packs and model files. For ONNX inference, stage the x64 native
`onnxruntime.dll` from ONNX Runtime 1.24 and its `DirectML.dll` beside
`Winshot.exe`. The models belong in `Resources/Models` beside the executable.
The library never downloads missing files.

| Model | Function | Fallback |
| --- | --- | --- |
| `ppocr_v5_mobile_det.onnx` | Identify missing words and fit letter bounds | Windows OCR alone |
| `retinaface_mv2.onnx` | Detect faces across image scales | Windows face analysis when supported |
| `yunet_n_dynamic.onnx` | Propose small faces for RetinaFace confirmation | Standard RetinaFace search |
| `yolox_s.onnx` | Detect people | Return an installation error |
| `isnet-general-use.onnx` | Remove backgrounds | Return an installation error |

Inference starts on the CPU. After startup, Winshot reads
`%LOCALAPPDATA%\Winshot\inference-device.json` or times each feature on the CPU
and any available hardware GPUs. A GPU must beat the CPU by more than 10%.
The cache uses the same format as Winshot 1.0.14.

The environment variable `WINSHOT_VISION_DEVICE` accepts `cpu` or `directml`
for diagnostics. After a DirectML failure, Winshot retries on the CPU and
uses it until the next restart. Model sessions expire after 60 seconds of
inactivity.

## Verification

```powershell
cargo test -p winshot-vision
cargo clippy -p winshot-vision --all-targets -- -D warnings
cargo test -p winshot-vision --lib -- --include-ignored --test-threads=1
```

The last command exercises the native APIs and all five models. It needs
English OCR, Windows face analysis, Segoe UI and the runtime assets listed
above. Debug builds and tests can reuse assets staged under `dist/publish`.
The tests generate fixtures in memory and make no translation requests.
