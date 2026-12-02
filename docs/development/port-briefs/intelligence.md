# Area: intelligence — OCR, QR, translation, auto-redact, background removal, uploads

Branch: `port/intelligence`. Stubs file: `src/Winshot/_Stubs/intelligence.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `Services/VisionOCR.swift`, `VisionOCR+Routing.swift`, `OCRServiceClient.swift`, `OCRServiceProtocol.swift` → `src/Winshot/Services/VisionOCR.cs` etc. Keep the public entry points and result types (`performTextRecognition`, `performTextAndQRCodeRecognition`, `OCRScanResult`, observation/line/box types…) so callers port unchanged; the XPC service process is a macOS workaround — collapse it into in-process async calls with the same soft timeout semantics.
- `Services/TranslationService.swift`, `TranslationOverlay.swift`, `AutoRedactor.swift`, `PIIRedactionPlanner.swift` → `src/Winshot/Services/`
- `Upload/*.swift` (UploadPayload, PreparedUploadBody, ImgbbUploader, GoogleDriveUploader, S3Uploader) → `src/Winshot/Upload/`
- `UI/Windows/OCRResultController.swift` → `src/Winshot/UI/Windows/OCRResultController.cs`
- New: `src/Winshot/Services/BackgroundRemover.cs`, `FaceDetection.cs` (or inside AutoRedactor, matching how macshot structures Vision calls).
- Tests → `tests/Winshot.Tests/Intelligence/`: port `UploadRequestTests`, upload parts of `UploadAndClipboardTests`, PII/redaction planner tests and any OCR-parsing tests in `macshotTests/` (use local fixtures; never hit live services in tests).

## Decisions already made
- OCR: `Windows.Media.Ocr.OcrEngine` (`TryCreateFromUserProfileLanguages`, or `TryCreateFromLanguage` for a specific language when available). Convert `BitmapSource` → `SoftwareBitmap` (BGRA8). OcrEngine has a max image dimension (`OcrEngine.MaxImageDimension`): tile/downscale large images and map boxes back. Produce lines/words with bounding boxes in the same coordinate conventions the Swift callers expect (convert Vision's normalized bottom-left boxes logic to top-left pixel/point rects consistently, and document it in the type).
- QR/barcodes: ZXing.Net (already referenced) on the same image, all formats macshot's Vision request handles; payload + bounds; Open/Copy actions in the UI as macshot.
- Translation: port the Google Translate API wrapper exactly (same endpoint/params as the Swift). The "Apple (on-device)" provider does not exist on Windows: keep Google only and make provider-selection code fall back to Google without showing any new UI.
- Auto-redact: same regexes and planner (emails, phones, credit cards with Luhn, SSN, IPs, AWS keys, bearer tokens, …), OCR word boxes → redaction annotations with a shared `groupID`. Faces: `Windows.Media.FaceAnalysis.FaceDetector`. People: use the background-removal mask's bounding regions.
- Background removal: ONNX Runtime CPU (`Microsoft.ML.OnnxRuntime` package — add it) running **ISNet general-use** (`isnet-general-use.onnx`, Apache-2.0, from `https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx`). Write `scripts/fetch-models.ps1` that downloads it to `src/Winshot/Resources/Models/` (git-ignored; add the ignore rule) and, if Python with `onnx`+`onnxconverter-common` is available, converts it to FP16 to halve its size; the csproj copies `Resources/Models/*.onnx` to the output when present. Runtime: lazy-load the session once, 1024×1024 input normalization per rembg's ISNet preprocessing, mask upscaled to the original size, alpha-matte applied, trimmed like macshot's result. Must run off the UI thread. If the model file is missing, the feature fails the same way macshot fails on unsupported macOS (no new UI).
- Uploads: port imgbb, S3 (SigV4, streaming payloads, chunking/incremental SHA256 per reference CLAUDE.md rules) and Google Drive. Google OAuth on Windows uses the **loopback redirect** flow (`http://127.0.0.1:<random port>/`, PKCE, system browser via `Shell.Open`) with the same client ID/scopes/folder logic as macshot; store refresh tokens/API keys encrypted with DPAPI (`System.Security.Cryptography.ProtectedData`, add the package if needed) in `Defaults` under the same keys. `HttpClient` with streaming content and progress callbacks; retries reuse the same prepared body (reference CLAUDE.md "Upload bodies and callbacks belong to one job").
- `OCRResultController`: the results window (text, copy, translate, language menus, QR results, Google AI search button) — same layout and behaviour; standard titled window.

## Deliverable checks
- Build 0 errors; tests pass.
- `[SelfTestCheck("intelligence.ocr")]` OCRs a rendered text image + a generated QR code and reports results; `[SelfTestCheck("intelligence.ocrwindow")]` renders the OCR result window; `[SelfTestCheck("intelligence.bgremove")]` runs background removal on a synthetic image when the model is present.
