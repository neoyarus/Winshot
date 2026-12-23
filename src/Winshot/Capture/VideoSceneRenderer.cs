using System.Numerics;
using System.Runtime.InteropServices;
using SharpGen.Runtime;
using Vortice;
using Vortice.Direct2D1;
using GradientStop = Vortice.Direct2D1.GradientStop;
using GaussianBlur = Vortice.Direct2D1.Effects.GaussianBlur;
using DriverType = Vortice.Direct3D.DriverType;
using Vortice.Direct3D11;
using Vortice.DirectWrite;
using Vortice.DXGI;
using Vortice.Mathematics;
using AlphaMode = Vortice.DCommon.AlphaMode;
using PixelFormat = Vortice.DCommon.PixelFormat;
using D2DEllipse = Vortice.Direct2D1.Ellipse;

namespace Winshot;

/// <summary>Direct2D scene renderer. Preview and encoder share these render passes.</summary>
public sealed class VideoSceneRenderer : IDisposable
{
    public const double MaxShutter = 1d / 40;
    private static readonly PixelFormat Premultiplied = new(Format.B8G8R8A8_UNorm, AlphaMode.Premultiplied);
    private static readonly PixelFormat Opaque = new(Format.B8G8R8A8_UNorm, AlphaMode.Ignore);

    private readonly VideoSceneSnapshot scene;
    private readonly ID3D11Device d3d;
    private readonly ID2D1Factory1 factory;
    private readonly ID2D1Device device;
    private readonly ID2D1DeviceContext context;
    private readonly IDWriteFactory write;
    private readonly ID2D1SolidColorBrush brush;
    private readonly ID2D1Bitmap1 baseScene;
    private readonly ID2D1Bitmap1 output;
    private readonly ID2D1Bitmap1 readback;
    private readonly ID2D1Bitmap1 artwork;
    private readonly ID2D1Bitmap1 cursorBlur;
    private readonly Dictionary<BitmapSource, ID2D1Bitmap1> sprites = [];
    private readonly Dictionary<VideoTextRasterizer.Spec, ID2D1Bitmap1> textCache = [];
    private readonly Dictionary<(string Text, bool Caption), ID2D1Bitmap1> labelCache = [];
    // Goes with the renderer; ArrayPool.Shared would keep a buffer the size of a frame long after the editor closes.
    private byte[] uploadBuffer = [];
    private readonly int width;
    private readonly int height;
    private readonly Rect canvas;
    private readonly double shortSide;

    public VideoSceneRenderer(VideoSceneSnapshot scene)
    {
        this.scene = scene;
        width = (int)scene.Layout.CanvasSize.Width;
        height = (int)scene.Layout.CanvasSize.Height;
        canvas = new Rect(0, 0, width, height);
        shortSide = Math.Min(width, height);
        try
        {
            d3d = D3D11.D3D11CreateDevice(DriverType.Hardware, DeviceCreationFlags.BgraSupport);
        }
        catch (SharpGenException)
        {
            d3d = D3D11.D3D11CreateDevice(DriverType.Warp, DeviceCreationFlags.BgraSupport);
        }
        try
        {
            using var dxgi = d3d.QueryInterface<IDXGIDevice>();
            factory = D2D1.D2D1CreateFactory<ID2D1Factory1>(Vortice.Direct2D1.FactoryType.SingleThreaded);
            device = factory.CreateDevice(dxgi);
            context = device.CreateDeviceContext(DeviceContextOptions.None);
            context.TextAntialiasMode = Vortice.Direct2D1.TextAntialiasMode.Grayscale;
            write = DWrite.DWriteCreateFactory<IDWriteFactory>(Vortice.DirectWrite.FactoryType.Shared);
            brush = context.CreateSolidColorBrush(new Color4(0, 0, 0, 1));
            baseScene = Target(width, height);
            output = Target(width, height);
            artwork = Target(width, height);
            cursorBlur = Target(width, height);
            readback = context.CreateBitmap(new SizeI(width, height),
                new BitmapProperties1(Premultiplied, 96, 96, BitmapOptions.CpuRead | BitmapOptions.CannotDraw));
            RenderArtwork();
        }
        catch { Dispose(); throw; }
    }

    public BitmapSource Render(BitmapSource content, double time, IReadOnlyList<VideoCensorSnapshot> censors,
        IReadOnlyList<EffectsCompositionInstruction.TextSnapshot> texts, BitmapSource? webcamFrame = null)
    {
        using var source = Upload(content, opaque: true);
        var activeCensors = censors.Where(c => c.Opacity(time) > 0.001).ToArray();
        using var redacted = activeCensors.Length > 0 ? ApplyCensors(source, content.PixelWidth, content.PixelHeight, activeCensors, time) : null;
        Draw(baseScene, () =>
        {
            DrawImage(artwork, canvas);
            var layout = scene.Layout;
            var crop = new Rect(layout.Crop.X * content.PixelWidth, layout.Crop.Y * content.PixelHeight,
                layout.Crop.Width * content.PixelWidth, layout.Crop.Height * content.PixelHeight);
            Masked(layout.VideoRect, layout.CornerRadius, () => DrawImage(redacted ?? source, layout.VideoRect, crop));
            if (scene.Frame.Enabled && scene.Frame.Border)
            {
                double line = Math.Max(1, shortSide / 1080 * 1.5);
                var inset = layout.VideoRect;
                inset.Inflate(-line / 2, -line / 2);
                if (!inset.IsEmpty) StrokeRound(inset, Math.Max(0, layout.CornerRadius - line / 2), new(1, 1, 1, 0.22), line);
            }
        });

        var camera = scene.Camera.State(time);
        var zoom = camera.Transform(scene.Layout.CanvasSize);
        var activeTexts = texts.Where(t => t.Opacity(time) > 0.001)
            .Select(t => (Snapshot: t, Image: TextBitmap(t.Spec), Opacity: t.Opacity(time))).ToArray();
        var key = scene.KeystrokeStyle.Show ? KeystrokeTimeline.Active(time, scene.Keystrokes) : null;
        var caption = scene.CaptionStyle.Show ? CaptionTimeline.Active(time, scene.Captions) : null;
        var keyBitmap = key is { } activeKey ? LabelBitmap(activeKey.Label.Text, false) : null;
        var captionBitmap = caption is { } activeCaption ? LabelBitmap(activeCaption.Caption.Text, true) : null;
        using var webcam = webcamFrame is not null && scene.Webcam?.Style.Show == true ? Upload(webcamFrame, opaque: true) : null;

        bool hasPointer = scene.Cursor is { Style.Show: true } cursor && DrawPointerBlur(cursor, camera, time);
        Draw(output, () =>
        {
            ApplyCamera(camera, time);
            foreach (var text in activeTexts)
                DrawImage(text.Image, Rect.Transform(scene.Layout.CanvasRect(text.Snapshot.Rect), zoom), opacity: text.Opacity);
            if (scene.Cursor is { Style.Show: true } cursor)
            {
                DrawClick(cursor, camera, time);
                if (hasPointer) DrawImage(cursorBlur, canvas, opacity: cursor.Opacity(time));
            }
            if (webcam is not null && webcamFrame is not null && scene.Webcam is { } cameraLayer)
                DrawWebcam(webcam, webcamFrame.PixelWidth, webcamFrame.PixelHeight, cameraLayer, camera.Zoom, time);
            if (keyBitmap is not null) DrawLabel(keyBitmap, scene.KeystrokeStyle.Position, key!.Value.Opacity);
            if (captionBitmap is not null) DrawLabel(captionBitmap, scene.CaptionStyle.Position, caption!.Value.Opacity);
        });
        return Read();
    }

    private ID2D1Bitmap1 ApplyCensors(ID2D1Bitmap1 source, int w, int h, VideoCensorSnapshot[] censors, double time)
    {
        var sourceBounds = new Rect(0, 0, w, h);
        ID2D1Bitmap1 current = source;
        try
        {
            foreach (var censor in censors)
            {
                var region = new Rect(censor.Rect.X * w, censor.Rect.Y * h, censor.Rect.Width * w, censor.Rect.Height * h);
                region.Intersect(sourceBounds);
                if (region.IsEmpty || region.Width < 1 || region.Height < 1) continue;
                double opacity = censor.Opacity(time);
                using var pixelated = censor.Style == VideoCensorStyle.Pixelate
                    ? Target(Math.Max(1, (int)Math.Ceiling(region.Width / VideoCensorSegment.PixelateBlockSize)),
                        Math.Max(1, (int)Math.Ceiling(region.Height / VideoCensorSegment.PixelateBlockSize))) : null;
                if (pixelated is not null)
                {
                    var lower = new Rect(0, 0, pixelated.PixelSize.Width, pixelated.PixelSize.Height);
                    Draw(pixelated, () => DrawImage(current, lower, region, interpolation: InterpolationMode.NearestNeighbor));
                }

                var next = Target(w, h);
                try
                {
                    Draw(next, () =>
                    {
                        DrawImage(current, sourceBounds);
                        if (censor.Style == VideoCensorStyle.Solid)
                        {
                            FillRound(region, 0, new VideoRGBA(0, 0, 0, opacity));
                            return;
                        }
                        if (pixelated is not null)
                        {
                            DrawImage(pixelated, region, opacity: opacity, interpolation: InterpolationMode.NearestNeighbor);
                            return;
                        }
                        context.PushAxisAlignedClip(Raw(region), AntialiasMode.Aliased);
                        context.PushLayer(new LayerParameters1
                        {
                            ContentBounds = Raw(region), Opacity = (float)opacity, MaskTransform = Matrix3x2.Identity
                        }, null!);
                        try { DrawBlur(current, VideoCensorSegment.BlurRadius, border: BorderMode.Hard); }
                        finally { context.PopLayer(); context.PopAxisAlignedClip(); }
                    });
                }
                catch { next.Dispose(); throw; }
                if (current != source) current.Dispose();
                current = next;
            }
            if (current != source) return current;
            var copy = Target(w, h);
            Draw(copy, () => DrawImage(source, sourceBounds));
            return copy;
        }
        catch
        {
            if (current != source) current.Dispose();
            throw;
        }
    }

    private void RenderArtwork()
    {
        using var background = scene.Background is { } image ? Upload(image) : null;
        using var layer = Target(width, height);
        Draw(layer, () =>
        {
            if (!scene.Layout.DrawsBackground) return;
            if (background is not null)
            {
                DrawImage(background, canvas, AspectFillSource(scene.Background!.PixelWidth, scene.Background.PixelHeight, canvas));
                return;
            }
            if (scene.Frame.Background.Kind == VideoBackgroundKind.Color)
            {
                FillRound(canvas, 0, scene.Frame.Background.Color with { A = 1 });
                return;
            }
            VideoGradientCatalog.Draw(context, canvas, scene.Frame.Background.Kind == VideoBackgroundKind.Gradient
                ? scene.Frame.Background.GradientID : "linear-0");
        });

        double strength = scene.Frame.Enabled ? scene.Frame.Shadow : 0, unit = shortSide / 1080;
        using var shadow = strength > 0.001 ? Target(width, height) : null;
        if (shadow is not null)
            Draw(shadow, () => FillRound(scene.Layout.VideoRect, scene.Layout.CornerRadius, VideoRGBA.Black));
        Draw(artwork, () =>
        {
            context.Clear(new Color4(0, 0, 0, 1));
            double blur = scene.Frame.Background.Blur * shortSide * 0.045;
            if (scene.Layout.DrawsBackground && blur > 0.001) DrawBlur(layer, blur, border: BorderMode.Hard);
            else DrawImage(layer, canvas);
            if (shadow is not null)
            {
                DrawShadow(shadow, unit * (18 + 70 * strength), unit * (4 + 18 * strength), 0.28 + 0.4 * strength, canvas);
                DrawShadow(shadow, unit * (6 + 8 * strength), unit * 3, 0.18 + 0.2 * strength, canvas);
            }
        });
    }

    private void DrawShadow(ID2D1Bitmap1 shadow, double radius, double offset, double opacity, Rect bounds)
    {
        context.PushLayer(new LayerParameters1
        {
            ContentBounds = Raw(bounds), Opacity = (float)opacity, MaskTransform = Matrix3x2.Identity
        }, null!);
        try { DrawBlur(shadow, radius, offset); }
        finally { context.PopLayer(); }
    }

    private void DrawBlur(ID2D1Bitmap1 image, double radius, double offset = 0, BorderMode border = BorderMode.Soft)
    {
        using var blur = new GaussianBlur(context) { StandardDeviation = (float)Math.Clamp(radius, 0, 250), BorderMode = border };
        blur.SetInput(0, image, true);
        context.DrawImage(blur, new Vector2(0, (float)offset));
    }

    private void ApplyCamera(CameraState camera, double time)
    {
        var layout = scene.Layout;
        var current = camera.Transform(layout.CanvasSize);
        double shutter = MaxShutter * scene.CameraMotionBlur;
        var previous = scene.Camera.State(time - shutter).Transform(layout.CanvasSize);
        double distance = Math.Max((current.Transform(canvas.TopLeft) - previous.Transform(canvas.TopLeft)).Length,
            (current.Transform(canvas.BottomRight) - previous.Transform(canvas.BottomRight)).Length);
        int samples = shutter > 0 && distance >= 1.5 ? Math.Clamp((int)(distance / 3), 3, 10) : 1;
        context.Clear(new Color4(0, 0, 0, 0));
        context.PrimitiveBlend = samples > 1 ? PrimitiveBlend.Add : PrimitiveBlend.SourceOver;
        try
        {
            for (int i = 0; i < samples; i++)
            {
                double at = samples == 1 ? time : time - shutter * (1 - (double)i / (samples - 1));
                var transform = scene.Camera.State(at).Transform(layout.CanvasSize);
                context.Transform = NativeMatrix(transform);
                DrawImage(baseScene, canvas, opacity: 1d / samples);
            }
        }
        finally
        {
            context.Transform = Matrix3x2.Identity;
            context.PrimitiveBlend = PrimitiveBlend.SourceOver;
        }
    }

    public static Point OutputPoint(Point content, VideoSceneLayout layout, CameraState camera) =>
        camera.Transform(layout.CanvasSize).Transform(layout.CanvasPoint(content));

    private bool DrawPointerBlur(VideoCursorLayer cursor, CameraState camera, double time)
    {
        if (cursor.Opacity(time) <= 0.01 || cursor.Position(time) is not Point position) return false;
        double scale = cursor.PixelsPerPoint * scene.Layout.ContentScale * camera.Zoom * cursor.Style.Size;
        if (cursor.Style.PressBounce) scale *= CursorClickEffect.PressScale(time, cursor.Clicks);
        double shutter = MaxShutter * cursor.Style.MotionBlur;
        var earlier = cursor.Position(time - shutter);
        var previous = scene.Camera.State(time - shutter);
        double distance = earlier is Point prev ? (OutputPoint(position, scene.Layout, camera) -
            OutputPoint(prev, scene.Layout, previous)).Length : 0;
        int samples = shutter > 0 && distance > 4 * Math.Max(1, scale / 2) ? Math.Clamp((int)(distance / 6), 3, 12) : 1;
        int w = Math.Max(1, width), h = Math.Max(1, height);
        using var sample = samples > 1 ? Target(w, h) : null;
        ID2D1Bitmap1? accumulator = null;
        try
        {
            if (sample is null)
            {
                Draw(cursorBlur, () => DrawPointer(cursor, time, camera, position, scale, cursor.Sprite(time)));
                return true;
            }
            // Weight each sample's premultiplied contribution once. Add the samples, then composite the resulting alpha.
            accumulator = Target(w, h);
            Draw(accumulator, () => { });
            var sprite = cursor.Sprite(time);
            for (int i = 0; i < samples; i++)
            {
                double t = time - shutter * (1 - (double)i / (samples - 1));
                if (cursor.Position(t) is not Point point) continue;
                var at = scene.Camera.State(t);
                Draw(sample, () => DrawPointer(cursor, t, at, point, scale, sprite));
                Draw(accumulator, () =>
                {
                    context.PrimitiveBlend = PrimitiveBlend.Add;
                    try { DrawImage(sample, canvas, opacity: 1d / samples); }
                    finally { context.PrimitiveBlend = PrimitiveBlend.SourceOver; }
                }, clear: false);
            }
            Draw(cursorBlur, () => DrawImage(accumulator, canvas));
            return true;
        }
        finally { accumulator?.Dispose(); }
    }

    private void DrawPointer(VideoCursorLayer cursor, double time, CameraState camera, Point p, double scale, CursorSprite? sprite)
    {
        var o = OutputPoint(p, scene.Layout, camera);
        double aspect = scene.Layout.ContentSize.Width / scene.Layout.ContentSize.Height;
        double tilt = CursorSway.Angle(time, cursor.Track, cursor.Style.Sway, aspect);
        context.Transform = Matrix3x2.CreateRotation((float)-tilt, new Vector2((float)o.X, (float)o.Y));
        try
        {
            if (sprite is not null)
            {
                if (!sprites.TryGetValue(sprite.Image, out var bitmap))
                {
                    bitmap = Upload(sprite.Image);
                    sprites[sprite.Image] = bitmap;
                }
                DrawImage(bitmap, new Rect(o.X - sprite.Hotspot.X * scale, o.Y - sprite.Hotspot.Y * scale,
                    sprite.Size.Width * scale, sprite.Size.Height * scale));
                return;
            }
            switch (cursor.Style.Appearance)
            {
                case VideoCursorAppearance.Dot:
                    Ellipse(o, 7 * scale, VideoRGBA.White);
                    Ellipse(o, 5 * scale, new VideoRGBA(0.08, 0.08, 0.08, 0.92));
                    break;
                case VideoCursorAppearance.Ring:
                    Ellipse(o, 5.7 * scale, VideoRGBA.White, 2.6 * scale);
                    break;
                default:
                    DrawArrow(o, scale);
                    break;
            }
        }
        finally { context.Transform = Matrix3x2.Identity; }
    }

    private void DrawArrow(Point point, double scale)
    {
        using var geometry = factory.CreatePathGeometry();
        using (var sink = geometry.Open())
        {
            Vector2 P(double x, double y) => new((float)(point.X + x * scale), (float)(point.Y + y * scale));
            sink.BeginFigure(P(0, 0), FigureBegin.Filled);
            sink.AddLines([P(0, 17), P(4, 13), P(7, 20), P(10, 19), P(7, 12), P(13, 12)]);
            sink.EndFigure(FigureEnd.Closed);
            sink.Close();
        }
        SetColor(VideoRGBA.Black);
        context.FillGeometry(geometry, brush);
        SetColor(VideoRGBA.White);
        context.DrawGeometry(geometry, brush, (float)(1.4 * scale));
    }

    private void DrawClick(VideoCursorLayer cursor, CameraState camera, double time)
    {
        var style = cursor.Style;
        if (style.ClickEffect == VideoClickEffect.None || CursorClickEffect.ActiveClick(time, cursor.Clicks) is not { } active ||
            cursor.Position(active.Click.Time) is not Point p) return;
        var o = OutputPoint(p, scene.Layout, camera);
        double scale = cursor.PixelsPerPoint * scene.Layout.ContentScale * camera.Zoom * style.Size;
        double progress = active.Progress, eased = 1 - Math.Pow(1 - progress, 3);
        if (style.ClickEffect == VideoClickEffect.Spotlight)
        {
            double strength = Math.Sin(Math.Min(1, progress * 1.3) * Math.PI) * 0.42;
            if (strength <= 0.005) return;
            float radius = (float)(60 * scale * 1.9);
            var stops = new GradientStop[]
            {
                new(0, new Color4(0, 0, 0, 0)), new(1 / 1.9f, new Color4(0, 0, 0, 0)),
                new(1, new Color4(0, 0, 0, (float)strength))
            };
            using var stopCollection = context.CreateGradientStopCollection(stops);
            using var spotlight = context.CreateRadialGradientBrush(new RadialGradientBrushProperties(
                new((float)o.X, (float)o.Y), Vector2.Zero, radius, radius), stopCollection);
            context.FillRectangle(Raw(canvas), spotlight);
            return;
        }
        if (style.ClickEffect == VideoClickEffect.Ripple)
        {
            double diameter = (14 + 46 * eased) * scale, opacity = Math.Pow(1 - progress, 1.6) * 0.85;
            double thickness = diameter * 10 / 256;
            double radius = diameter / 2 - thickness;
            Ellipse(o, radius, style.ClickColor with { A = style.ClickColor.A * opacity * 0.32 });
            Ellipse(o, radius, style.ClickColor with { A = style.ClickColor.A * opacity * 0.95 }, thickness);
        }
        else
        {
            double diameter = (52 - 30 * eased) * scale, opacity = Math.Sin(progress * Math.PI) * 0.95;
            double thickness = diameter * 16 / 256;
            Ellipse(o, diameter / 2 - thickness, style.ClickColor with { A = style.ClickColor.A * opacity }, thickness);
        }
    }

    public static Rect WebcamRect(VideoCameraStyle style, CameraPlacementTrack? placement, VideoSceneLayout layout,
        double zoom, double time)
    {
        double w = layout.CanvasSize.Width, h = layout.CanvasSize.Height, shortSide = Math.Min(w, h);
        double aspect = style.Shape switch { VideoCameraShape.RoundedRect => 16d / 9, VideoCameraShape.Vertical => 3d / 4, _ => 1 };
        double shrink = style.ShrinkOnZoom && zoom > 1.001 ? 1 - 0.35 * Math.Min(1, (zoom - 1) / 0.8) : 1;
        if (style.FollowsRecording && placement?.SampleAt(time) is { } sample)
        {
            double contentShort = Math.Min(layout.ContentSize.Width, layout.ContentSize.Height) * layout.ContentScale;
            double size = Math.Min(sample.Size * contentShort * shrink, shortSide);
            double bw = Math.Min(size * aspect, w);
            var c = layout.CanvasPoint(new Point(sample.CenterX, sample.CenterY));
            return new(Math.Clamp(c.X - bw / 2, 0, w - bw), Math.Clamp(c.Y - size / 2, 0, h - size), bw, size);
        }
        double height = style.Size * shortSide * shrink, width = Math.Min(w, height * aspect), margin = shortSide * 0.035;
        var anchor = style.Position.Anchor();
        return new(margin + (w - width - 2 * margin) * anchor.X, margin + (h - height - 2 * margin) * anchor.Y, width, height);
    }

    private void DrawWebcam(ID2D1Bitmap1 bitmap, int w, int h, VideoWebcamLayer webcam, double zoom, double time)
    {
        var style = webcam.Style;
        var rect = WebcamRect(style, webcam.Placement, scene.Layout, zoom, time);
        if (rect.Width <= 1 || rect.Height <= 1) return;
        double radius = Math.Min(rect.Width, rect.Height) * (style.Shape == VideoCameraShape.Circle ? 0.5 : 0.16);
        if (style.Shadow)
        {
            double spread = shortSide * 0.012;
            for (int i = 6; i >= 1; i--)
            {
                var shadow = rect;
                shadow.Offset(0, shortSide * 0.006);
                shadow.Inflate(spread * i / 6, spread * i / 6);
                FillRound(shadow, radius + spread * i / 6, new(0, 0, 0, 0.09));
            }
        }
        double rim = Math.Max(1, shortSide * 0.002);
        var outline = rect;
        outline.Inflate(rim, rim);
        FillRound(outline, radius + rim, new(1, 1, 1, 0.35));
        Masked(rect, radius, () =>
        {
            if (style.Mirror)
                context.Transform = Matrix3x2.CreateScale(-1, 1, new((float)(rect.X + rect.Width / 2), 0));
            try { DrawImage(bitmap, rect, AspectFillSource(w, h, rect)); }
            finally { context.Transform = Matrix3x2.Identity; }
        });
    }

    private ID2D1Bitmap1 TextBitmap(VideoTextRasterizer.Spec spec)
    {
        if (textCache.TryGetValue(spec, out var existing)) return existing;
        int w = Math.Clamp(spec.PixelWidth, 2, 8192), h = Math.Clamp(spec.PixelHeight, 2, 8192);
        var bitmap = Target(w, h);
        try
        {
            Draw(bitmap, () =>
            {
                var rect = new Rect(0, 0, w, h);
                if (spec.BgStyle != VideoTextSegment.BackgroundStyle.None)
                {
                    double radius = spec.BgStyle == VideoTextSegment.BackgroundStyle.Rounded ? Math.Min(Math.Min(w, h) * 0.25, h * 0.3) : 0;
                    FillRound(rect, radius, spec.BgColor);
                }
                double scale = Math.Max(1, spec.RenderHeight) / 1080d;
                double size = Math.Clamp(spec.FontSize * scale, 8, Math.Max(8, h * 0.78));
                double pad = size * 0.18;
                using var layout = VideoTextRasterizer.Layout(write, spec.Text, size, w - 2 * pad, h - pad,
                    spec.FontFamily, spec.Bold, spec.Italic, spec.Alignment, centerVertically: true);
                VideoTextRasterizer.Draw(context, layout, brush, new Point(pad, pad / 2), spec.TextColor, 1,
                    spec.OutlineEnabled ? spec.OutlineWidth * scale : 0, spec.OutlineColor);
            });
            textCache.Add(spec, bitmap);
            return bitmap;
        }
        catch { bitmap.Dispose(); throw; }
    }

    private ID2D1Bitmap1 LabelBitmap(string text, bool caption)
    {
        var key = (text, caption);
        if (labelCache.TryGetValue(key, out var existing)) return existing;
        double size = shortSide / 1080 * (caption ? scene.CaptionStyle.FontSize : 34 * scene.KeystrokeStyle.Size);
        double padX = size * (caption ? 0.44 : 0.65), padY = size * (caption ? 0.2 : 0.36);
        double maxWidth = width * (caption ? 0.86 : 0.85) - padX * 2;
        using var layout = VideoTextRasterizer.Layout(write, text, size, maxWidth, height);
        var metrics = layout.Metrics;
        int w = Math.Max(2, (int)Math.Ceiling(metrics.Width + padX * 2 + 1));
        int h = Math.Max(2, (int)Math.Ceiling(metrics.Height + padY * 2));
        var bitmap = Target(w, h);
        try
        {
            Draw(bitmap, () =>
            {
                bool light = !caption && scene.KeystrokeStyle.LightAppearance;
                var fg = light ? new VideoRGBA(0.08, 0.08, 0.08) : VideoRGBA.White;
                var bg = light ? new VideoRGBA(1, 1, 1, 0.92) : new VideoRGBA(0.08, 0.08, 0.09, 0.82);
                if (!caption || scene.CaptionStyle.Background)
                    FillRound(new Rect(0, 0, w, h), size * (caption ? 0.2 : 0.42), bg);
                VideoTextRasterizer.Draw(context, layout, brush, new Point(padX - metrics.Left, padY - metrics.Top), fg, 1,
                    caption && !scene.CaptionStyle.Background ? Math.Max(0.75, size * 0.07) : 0, VideoRGBA.Black);
            });
            if (labelCache.Count >= 128)
            {
                var oldest = labelCache.First();
                oldest.Value.Dispose();
                labelCache.Remove(oldest.Key);
            }
            labelCache.Add(key, bitmap);
            return bitmap;
        }
        catch { bitmap.Dispose(); throw; }
    }

    private void DrawLabel(ID2D1Bitmap1 bitmap, VideoOverlayPosition position, double opacity)
    {
        double margin = shortSide * 0.05;
        var anchor = position.Anchor();
        double w = bitmap.PixelSize.Width, h = bitmap.PixelSize.Height;
        DrawImage(bitmap, new Rect(margin + (width - w - 2 * margin) * anchor.X,
            margin + (height - h - 2 * margin) * anchor.Y, w, h), opacity: opacity);
    }

    private ID2D1Bitmap1 Target(int w, int h) =>
        context.CreateBitmap(new SizeI(w, h), new BitmapProperties1(Premultiplied, 96, 96, BitmapOptions.Target));

    private unsafe ID2D1Bitmap1 Upload(BitmapSource bitmap, bool opaque = false)
    {
        var pixelFormat = opaque ? PixelFormats.Bgr32 : PixelFormats.Pbgra32;
        if (bitmap.Format != pixelFormat) bitmap = new FormatConvertedBitmap(bitmap, pixelFormat, null, 0);
        int pitch = bitmap.PixelWidth * 4;
        int length = checked(pitch * bitmap.PixelHeight);
        if (uploadBuffer.Length < length) uploadBuffer = GC.AllocateUninitializedArray<byte>(length);
        bitmap.CopyPixels(uploadBuffer, pitch, 0);
        fixed (byte* buffer = uploadBuffer)
            return context.CreateBitmap(new SizeI(bitmap.PixelWidth, bitmap.PixelHeight), (IntPtr)buffer, (uint)pitch,
                new BitmapProperties1(opaque ? Opaque : Premultiplied, 96, 96));
    }

    private BitmapSource Read()
    {
        readback.CopyFromBitmap(output).CheckError();
        var data = readback.Map(MapOptions.Read);
        try
        {
            int stride = width * 4;
            byte[] bytes = new byte[checked(stride * height)];
            for (int y = 0; y < height; y++)
                Marshal.Copy(data.Bits + y * (int)data.Pitch, bytes, y * stride, stride);
            var result = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgr32, null, bytes, stride);
            result.Freeze();
            return result;
        }
        finally { readback.Unmap(); }
    }

    private void Draw(ID2D1Bitmap1 target, Action action, bool clear = true)
    {
        context.Target = target;
        context.BeginDraw();
        try
        {
            if (clear) context.Clear(new Color4(0, 0, 0, 0));
            action();
        }
        finally
        {
            try { context.EndDraw().CheckError(); }
            finally { context.Target = null; }
        }
    }

    private void Masked(Rect rect, double radius, Action draw)
    {
        if (radius <= 0.5)
        {
            context.PushAxisAlignedClip(Raw(rect), AntialiasMode.Aliased);
            try { draw(); }
            finally { context.PopAxisAlignedClip(); }
            return;
        }
        using var mask = factory.CreateRoundedRectangleGeometry(Rounded(rect, radius));
        context.PushLayer(new LayerParameters1
        {
            ContentBounds = Raw(rect), GeometricMask = mask, MaskAntialiasMode = AntialiasMode.PerPrimitive,
            MaskTransform = Matrix3x2.Identity, Opacity = 1
        }, null!);
        try { draw(); }
        finally { context.PopLayer(); }
    }

    private void FillRound(Rect rect, double radius, VideoRGBA color)
    {
        SetColor(color);
        context.FillRoundedRectangle(Rounded(rect, radius), brush);
    }

    private void StrokeRound(Rect rect, double radius, VideoRGBA color, double line)
    {
        SetColor(color);
        context.DrawRoundedRectangle(Rounded(rect, radius), brush, (float)line);
    }

    private void Ellipse(Point point, double radius, VideoRGBA color, double line = 0)
    {
        if (radius <= 0) return;
        SetColor(color);
        var ellipse = new D2DEllipse(new((float)point.X, (float)point.Y), (float)radius, (float)radius);
        if (line > 0) context.DrawEllipse(ellipse, brush, (float)line);
        else context.FillEllipse(ellipse, brush);
    }

    private void SetColor(VideoRGBA color) => brush.Color = NativeColor(color, 1);

    internal static Color4 NativeColor(VideoRGBA color, double opacity) =>
        new((float)color.R, (float)color.G, (float)color.B, (float)(color.A * opacity));

    private void DrawImage(ID2D1Bitmap1 bitmap, Rect destination, Rect? source = null, double opacity = 1,
        InterpolationMode interpolation = InterpolationMode.Linear) =>
        context.DrawBitmap(bitmap, Raw(destination), (float)opacity, interpolation, source is Rect rect ? Raw(rect) : null, null);

    internal static RawRectF Raw(Rect rect) => new((float)rect.Left, (float)rect.Top, (float)rect.Right, (float)rect.Bottom);
    private static RoundedRectangle Rounded(Rect rect, double radius) => new(Raw(rect), (float)radius, (float)radius);

    private static Matrix3x2 NativeMatrix(Matrix matrix) => new((float)matrix.M11, (float)matrix.M12,
        (float)matrix.M21, (float)matrix.M22, (float)matrix.OffsetX, (float)matrix.OffsetY);

    private static Rect AspectFillSource(double w, double h, Rect destination)
    {
        double factor = Math.Max(destination.Width / w, destination.Height / h);
        double cropWidth = destination.Width / factor, cropHeight = destination.Height / factor;
        return new((w - cropWidth) / 2, (h - cropHeight) / 2, cropWidth, cropHeight);
    }

    public void Dispose()
    {
        foreach (var item in sprites.Values) item.Dispose();
        foreach (var item in textCache.Values) item.Dispose();
        foreach (var item in labelCache.Values) item.Dispose();
        readback?.Dispose();
        cursorBlur?.Dispose();
        artwork?.Dispose();
        output?.Dispose();
        baseScene?.Dispose();
        brush?.Dispose();
        write?.Dispose();
        context?.Dispose();
        device?.Dispose();
        factory?.Dispose();
        d3d.Dispose();
    }
}
