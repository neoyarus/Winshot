# Area: studio-engine — video editor model, timeline math, scene rendering, playback & export

Branch: `port/studio-engine`. Stubs file: `src/Winshot/_Stubs/studio-engine.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `Model/`: VideoProject, VideoCutSegment, VideoSpeedSegment, VideoFreezeSegment, VideoZoomSegment, VideoTextSegment, VideoCensorSegment → `src/Winshot/Model/`
- `Capture/`: CursorTelemetry, CursorMotion, KeystrokeTimeline, CameraPlacementTrack, VideoSceneGeometry, VideoSceneRenderer, VideoSceneBuilder, VideoCompositionBuilder, VideoCompositionRendering, VideoEffectSnapshot, VideoExportEncodingPlan, VideoExportJob, VideoRenderGeometry, VideoTextRasterizer, VideoTimelineMapping, EffectsVideoCompositor, CancellableRenderQueue, MediaExportPump, PreparedVideoSource, VideoCaptionTranscriber → `src/Winshot/Capture/`
- `Services/VideoSourceSnapshot.swift` → `src/Winshot/Services/`
- `UI/Editor/Video/`: VideoRenderPlanner, VideoEditorExporter, VideoEditorPlayback → `src/Winshot/UI/Editor/Video/`
- Tests → `tests/Winshot.Tests/Studio/`: port `CursorTelemetryTests`, `VideoTimelineMediaTests`, project decoding, camera path / auto-zoom planner, cut/speed/freeze mapping, keystroke/caption segmentation and every other `macshotTests` file covering these sources.

## Decisions already made
- Read reference CLAUDE.md "Video editor (Studio)" and the video rules in "Coding Conventions" — they are binding: **one render path** for preview and every export (`VideoRenderPlanner` → compositor → `VideoSceneRenderer`), precomputed pure motion (cursor smoothing, camera path) so scrubbing/playback/export produce identical frames, motion blur weighting alpha only, webcam track in lockstep with cuts/speed/freeze, cadence rules, export bitrate plans, GIF export via GIFExporter (recording area owns GIFExporter; you provide the processed-timeline frame source it consumes — define that API from the Swift and document it).
- `VideoProject` and all segment models: lenient JSON (same field names as Swift Codable), autosave beside a recording (`<take>.project.json`) or in `AppPaths.VideoProjectsDirectory`.
- `CursorTelemetry`: keep the `cursor.mstl` binary format layout exactly as Swift writes it (so the recorder area can write it); coordinates converted to top-left origin consistently (document it).
- Decoding: Media Foundation Source Reader (Vortice.MediaFoundation) with D3D11 hardware decoding (`MF_SOURCE_READER_D3D_MANAGER`) producing BGRA frames/textures; frame-accurate seeking with a small decoded-frame cache for scrubbing; audio via Source Reader PCM.
- Scene rendering: **Direct2D** (Vortice.Direct2D1) on a D3D11 device — background art (gradients/wallpaper/color/image), framed recording with padding/rounded corners/shadow, crop, camera zoom path with motion blur, text segments (DirectWrite), pointer sprite + click effects, keystroke labels, captions, webcam bubble, censor regions (pixelate/blur) — at preview scale for playback and full scale for export. Expose the rendered frame to WPF preview cheaply (e.g. `D3DImage` interop is hard; acceptable: read back to a `WriteableBitmap` at preview resolution on a background thread, or `D2D` → shared surface if you can make it reliable).
- Playback (`VideoEditorPlayback`): audio-clocked playback (WASAPI render via NAudio or MF) driving frame rendering; play/pause/seek/loop exactly as Swift.
- Export (`VideoEditorExporter`, `VideoExportJob`, `MediaExportPump`): MF Sink Writer H.264/AAC at High/Medium/Low plans, GIF via recording area's exporter, progress + cancellation, atomic publish (`AtomicMediaSave` is services area — stub), exports outlive windows (`MediaExportCoordinator` — services, stub).
- `VideoCaptionTranscriber`: on-device speech → caption words with timestamps using `System.Speech.Recognition` (add the `System.Speech` package): `SetInputToWaveFile` on a 16 kHz mono PCM WAV extracted from the recording's audio; map recognized phrases/word timings to the Swift caption model. If no recognizer is installed, behave like macshot when speech recognition is unavailable.
- Keep heavy work off the UI thread; cancellable render queue semantics as in Swift.

## Deliverable checks
- Build 0 errors; ported tests pass.
- `[SelfTestCheck("studio.render")]`: synthesize a short test MP4 (you may use your own MF writer helper for the fixture), build a `VideoProject` with background, padding, zoom segment, text segment, cut, cursor telemetry and keystrokes, render a few frames through the real scene renderer to PNGs, and export a 2-second MP4 through the real export path; report timings.
