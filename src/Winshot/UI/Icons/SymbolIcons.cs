using System.Collections.Concurrent;
using System.IO.Compression;
using System.Reflection;

namespace Winshot;

/// <summary>
/// SF Symbols replacement. macshot names its icons with SF Symbol names
/// (<c>NSImage(systemSymbolName: "pin.fill")</c>); SF Symbols may not be used outside Apple platforms,
/// so each name is mapped to the closest open-source Phosphor glyph (MIT) here.
///
/// Ported code keeps using the SF Symbol names: <c>SymbolIcons.Image("pin.fill", color)</c>.
/// You can also ask for a Phosphor glyph directly with a "ph:" prefix: <c>"ph:sparkle"</c>,
/// <c>"ph:push-pin-fill"</c>. Unknown names log once and fall back to a neutral glyph.
///
/// All geometry is normalized to a 0…256 box (<see cref="ViewBox"/>).
/// </summary>
public static class SymbolIcons
{
    public static readonly Rect ViewBox = new(0, 0, 256, 256);

    /// <summary>SF Symbol name → Phosphor glyph name (append "-fill" for the filled weight).</summary>
    private static readonly Dictionary<string, string> Aliases = new(StringComparer.Ordinal)
    {
        // Toolbar tools
        ["cursorarrow"] = "cursor",
        ["scribble"] = "scribble",
        ["scribble.variable"] = "scribble",
        ["line.diagonal"] = "_line",
        ["arrow.up.right"] = "arrow-up-right",
        ["rectangle"] = "_rect",
        ["oval"] = "_oval",
        ["circle"] = "circle",
        ["circle.fill"] = "circle-fill",
        ["highlighter"] = "highlighter",
        ["paintbrush.pointed.fill"] = "paint-brush-fill",
        ["paintbrush.pointed"] = "paint-brush",
        ["paintbrush"] = "paint-brush",
        ["1.circle.fill"] = "number-circle-one-fill",
        ["1.circle"] = "number-circle-one",
        ["_custom.checkerboard"] = "checkerboard",
        ["checkerboard.rectangle"] = "checkerboard",
        ["sun.max"] = "sun",
        ["sun.max.fill"] = "sun-fill",
        ["sun.min"] = "sun-dim",
        ["magnifyingglass"] = "magnifying-glass",
        ["face.smiling"] = "smiley",
        ["eyedropper"] = "eyedropper",
        ["eyedropper.halffull"] = "eyedropper",
        ["ruler"] = "ruler",
        ["arrow.uturn.backward"] = "arrow-u-up-left",
        ["arrow.uturn.forward"] = "arrow-u-up-right",
        ["circle.righthalf.filled.inverse"] = "circle-half",
        ["circle.lefthalf.filled"] = "circle-half",
        ["slider.horizontal.3"] = "sliders-horizontal",
        ["sparkles"] = "sparkle",
        ["person.crop.circle.dashed"] = "user-circle-dashed",
        ["person.crop.circle"] = "user-circle",
        ["person.crop.square"] = "user-square",
        // Right toolbar / actions
        ["xmark"] = "x",
        ["xmark.circle"] = "x-circle",
        ["xmark.circle.fill"] = "x-circle-fill",
        ["plus.circle"] = "plus-circle",
        ["plus.circle.fill"] = "plus-circle-fill",
        ["arrow.up.and.down.and.arrow.left.and.right"] = "arrows-out-cardinal",
        ["arrow.up.forward.app"] = "arrow-square-up-right",
        ["arrow.up.right.square"] = "arrow-square-up-right",
        ["doc.on.doc"] = "copy",
        ["square.on.square"] = "copy-simple",
        ["square.and.arrow.down"] = "tray-arrow-down",
        ["square.and.arrow.down.fill"] = "tray-arrow-down-fill",
        ["square.and.arrow.down.on.square"] = "tray-arrow-down",
        ["square.and.arrow.up"] = "export",
        ["icloud.and.arrow.up"] = "cloud-arrow-up",
        ["pin.fill"] = "push-pin-fill",
        ["pin"] = "push-pin",
        ["doc.text.viewfinder"] = "scan",
        ["text.viewfinder"] = "scan",
        ["viewfinder"] = "scan",
        ["camera.viewfinder"] = "scan",
        ["translate"] = "translate",
        ["scroll"] = "scroll",
        ["video.fill"] = "video-camera-fill",
        ["video"] = "video-camera",
        // Recording toolbar
        ["record.circle"] = "record",
        ["record.circle.fill"] = "record-fill",
        ["cursorarrow.click.2"] = "cursor-click",
        ["cursorarrow.click"] = "cursor-click",
        ["cursorarrow.rays"] = "cursor-click",
        ["cursorarrow.motionlines"] = "cursor",
        ["keyboard"] = "keyboard",
        ["speaker.wave.2.fill"] = "speaker-high-fill",
        ["speaker.wave.2"] = "speaker-high",
        ["speaker.slash"] = "speaker-slash",
        ["speaker.slash.fill"] = "speaker-slash-fill",
        ["mic"] = "microphone",
        ["mic.fill"] = "microphone-fill",
        ["mic.slash"] = "microphone-slash",
        ["mic.slash.fill"] = "microphone-slash-fill",
        ["web.camera"] = "webcam",
        ["web.camera.fill"] = "webcam-fill",
        ["camera"] = "camera",
        ["camera.fill"] = "camera-fill",
        ["camera.aperture"] = "aperture",
        ["gearshape"] = "gear-six",
        ["gearshape.fill"] = "gear-six-fill",
        ["gear"] = "gear",
        // Tray menu
        ["crop"] = "crop",
        ["crop.rotate"] = "crop",
        ["desktopcomputer"] = "desktop",
        ["arrow.counterclockwise.circle"] = "arrow-counter-clockwise",
        ["arrow.counterclockwise.circle.fill"] = "arrow-counter-clockwise",
        ["arrow.counterclockwise"] = "arrow-counter-clockwise",
        ["arrow.clockwise"] = "arrow-clockwise",
        ["timer"] = "timer",
        ["photo.stack"] = "images",
        ["menubar.dock.rectangle"] = "monitor",
        ["clock.arrow.circlepath"] = "clock-counter-clockwise",
        ["square.grid.2x2"] = "squares-four",
        ["photo.on.rectangle.angled"] = "images",
        ["film"] = "film-strip",
        ["folder"] = "folder",
        ["doc.on.clipboard"] = "clipboard-text",
        ["arrow.triangle.2.circlepath"] = "arrows-clockwise",
        // Editors / misc
        ["aspectratio"] = "frame-corners",
        ["backward.end.fill"] = "skip-back-fill",
        ["forward.end.fill"] = "skip-forward-fill",
        ["play.fill"] = "play-fill",
        ["pause.fill"] = "pause-fill",
        ["stop.fill"] = "stop-fill",
        ["stop.circle.fill"] = "stop-circle-fill",
        ["stop.circle"] = "stop-circle",
        ["captions.bubble"] = "chat-centered-text",
        ["text.bubble"] = "chat-text",
        ["character.cursor.ibeam"] = "cursor-text",
        ["chevron.down"] = "caret-down",
        ["chevron.up"] = "caret-up",
        ["chevron.left"] = "caret-left",
        ["chevron.right"] = "caret-right",
        ["chevron.up.chevron.down"] = "caret-up-down",
        ["doc.text"] = "file-text",
        ["eye"] = "eye",
        ["eye.slash"] = "eye-slash",
        ["flip.horizontal"] = "flip-horizontal",
        ["flip.vertical"] = "flip-vertical",
        ["gauge.with.dots.needle.67percent"] = "gauge",
        ["info.circle"] = "info",
        ["line.3.horizontal"] = "list",
        ["lock.shield"] = "shield-check",
        ["lock"] = "lock",
        ["lock.open"] = "lock-open",
        ["minus.circle.fill"] = "minus-circle-fill",
        ["minus.magnifyingglass"] = "magnifying-glass-minus",
        ["plus.magnifyingglass"] = "magnifying-glass-plus",
        ["pencil"] = "pencil-simple",
        ["photo"] = "image",
        ["photo.badge.plus"] = "image",
        ["photo.artframe"] = "frame-corners",
        ["plus"] = "plus",
        ["minus"] = "minus",
        ["rectangle.badge.plus"] = "selection-plus",
        ["rectangle.dashed"] = "selection",
        ["square.dashed"] = "selection",
        ["rectangle.ratio.16.to.9"] = "rectangle",
        ["rotate.left"] = "arrow-counter-clockwise",
        ["rotate.right"] = "arrow-clockwise",
        ["scissors"] = "scissors",
        ["scope"] = "crosshair",
        ["snowflake"] = "snowflake",
        ["square.stack.3d.up"] = "stack",
        ["text.aligncenter"] = "text-align-center",
        ["text.alignleft"] = "text-align-left",
        ["text.alignright"] = "text-align-right",
        ["textformat"] = "text-aa",
        ["textformat.size"] = "text-aa",
        ["bold"] = "text-b",
        ["italic"] = "text-italic",
        ["underline"] = "text-underline",
        ["strikethrough"] = "text-strikethrough",
        ["trash"] = "trash",
        ["trash.fill"] = "trash-fill",
        ["wand.and.stars"] = "magic-wand",
        ["waveform"] = "waveform",
        ["arrow.left.and.right.righttriangle.left.righttriangle.right"] = "arrows-horizontal",
        ["arrow.up.and.down.righttriangle.up.righttriangle.down"] = "arrows-vertical",
        ["checkmark"] = "check",
        ["checkmark.circle.fill"] = "check-circle-fill",
        ["link"] = "link",
        ["hand.raised"] = "hand",
        ["number"] = "hash",
        ["square"] = "square",
        ["rectangle.fill"] = "rectangle-fill",
        ["star"] = "star",
        ["star.fill"] = "star-fill",
        ["heart"] = "heart",
        ["heart.fill"] = "heart-fill",
        ["questionmark.circle"] = "question",
        ["exclamationmark.triangle"] = "warning",
        ["exclamationmark.triangle.fill"] = "warning-fill",
        ["paintpalette"] = "palette",
        ["sidebar.left"] = "sidebar",
        ["square.and.pencil"] = "note-pencil",
        ["rectangle.on.rectangle"] = "copy",
        ["arrow.down.circle"] = "arrow-circle-down",
        ["moon"] = "moon",
        ["bubble.left"] = "chat",
        ["globe"] = "globe",
        ["magnifyingglass.circle"] = "magnifying-glass",
        ["arrow.down.to.line"] = "download-simple",
        ["arrow.up.to.line"] = "upload-simple",
        ["square.and.arrow.up.on.square"] = "export",
        ["qrcode"] = "qr-code",
        ["qrcode.viewfinder"] = "qr-code",
        ["safari"] = "compass",
        ["doc"] = "file",
        ["externaldrive"] = "hard-drive",
        ["icloud"] = "cloud",
        ["arrow.right"] = "arrow-right",
        ["arrow.left"] = "arrow-left",
        ["arrow.up"] = "arrow-up",
        ["arrow.down"] = "arrow-down",
        ["ellipsis"] = "dots-three",
        ["ellipsis.circle"] = "dots-three-circle",
        ["person"] = "user",
        ["person.fill"] = "user-fill",
        ["bolt"] = "lightning",
        ["bolt.fill"] = "lightning-fill",
        ["app"] = "app-window",
        ["macwindow"] = "app-window",
        ["rectangle.inset.filled"] = "rectangle",
        ["hand.point.up.left"] = "hand-pointing",
        ["hand.tap"] = "hand-tap",
        ["music.note"] = "music-note",
        ["film.stack"] = "film-strip",
        ["rectangle.split.3x1"] = "columns",
        ["timeline.selection"] = "brackets-curly",
        ["text.cursor"] = "cursor-text",
        ["character"] = "text-t",
        ["a.magnify"] = "magnifying-glass",
        ["speedometer"] = "gauge",
        ["tortoise"] = "turtle",
        ["hare"] = "rabbit",
    };

    // Simple shapes drawn to match SF Symbols more closely than any Phosphor glyph.
    private static readonly Dictionary<string, string> CustomPaths = new(StringComparer.Ordinal)
    {
        // Diagonal line (line.diagonal): rounded 16-unit stroke from bottom-left to top-right.
        ["_line"] = "F1 M 50.34,194.34 L 194.34,50.34 A 8,8,0,0,1,205.66,61.66 L 61.66,205.66 A 8,8,0,0,1,50.34,194.34 Z",
        // Outline rectangle (rectangle) 3:2-ish.
        ["_rect"] = "F0 M 40,64 H 216 A 16,16,0,0,1,232,80 V 176 A 16,16,0,0,1,216,192 H 40 A 16,16,0,0,1,24,176 V 80 A 16,16,0,0,1,40,64 Z M 40,80 V 176 H 216 V 80 Z",
        // Outline horizontal ellipse (oval).
        ["_oval"] = "F0 M 128,56 C 189.86,56,240,88.24,240,128 C 240,167.76,189.86,200,128,200 C 66.14,200,16,167.76,16,128 C 16,88.24,66.14,56,128,56 Z M 128,72 C 74.98,72,32,97.07,32,128 C 32,158.93,74.98,184,128,184 C 181.02,184,224,158.93,224,128 C 224,97.07,181.02,72,128,72 Z",
    };

    private static Dictionary<string, string>? _regular;
    private static Dictionary<string, string>? _fill;
    private static readonly object LoadLock = new();
    private static readonly ConcurrentDictionary<string, Geometry> GeometryCache = new(StringComparer.Ordinal);
    private static readonly ConcurrentDictionary<string, byte> Warned = new(StringComparer.Ordinal);

    /// <summary>Registers or overrides an alias at runtime (feature code that needs a new SF name).</summary>
    public static void Alias(string sfSymbol, string phosphorName)
    {
        lock (LoadLock) Aliases[sfSymbol] = phosphorName;
        GeometryCache.TryRemove(sfSymbol, out _);
    }

    public static bool Has(string name) => Resolve(name) != null;

    /// <summary>Frozen geometry in the 0…256 <see cref="ViewBox"/>; null if the name is unknown.</summary>
    public static Geometry? Geometry(string name)
    {
        if (string.IsNullOrEmpty(name)) return null;
        if (GeometryCache.TryGetValue(name, out var g)) return g;
        var resolved = Resolve(name);
        if (resolved == null)
        {
            if (Warned.TryAdd(name, 0)) Log.Warn($"SymbolIcons: no mapping for '{name}'");
            resolved = Resolve("ph:question");
            if (resolved == null) return null;
        }
        g = resolved;
        GeometryCache[name] = g;
        return g;
    }

    private static Geometry? Resolve(string name)
    {
        string? pathData = null;
        if (name == "_app.statusbar") return BuildStatusBarIcon();
        if (CustomPaths.TryGetValue(name, out var custom)) pathData = custom;
        else
        {
            string phosphor;
            if (name.StartsWith("ph:", StringComparison.Ordinal)) phosphor = name[3..];
            else
            {
                string? alias;
                lock (LoadLock) Aliases.TryGetValue(name, out alias);
                if (alias == null) return null;
                if (CustomPaths.TryGetValue(alias, out var c2)) { pathData = c2; phosphor = ""; }
                else phosphor = alias;
            }
            if (pathData == null)
            {
                EnsureLoaded();
                if (phosphor.EndsWith("-fill", StringComparison.Ordinal) && _fill!.TryGetValue(phosphor[..^5], out var f)) pathData = f;
                else if (_regular!.TryGetValue(phosphor, out var r)) pathData = r;
            }
        }
        if (pathData == null) return null;
        try
        {
            var geo = System.Windows.Media.Geometry.Parse(pathData);
            geo.Freeze();
            return geo;
        }
        catch (Exception ex)
        {
            Log.Error($"SymbolIcons: bad path for '{name}'", ex);
            return null;
        }
    }

    private static Geometry BuildStatusBarIcon()
    {
        // Round-capped strokes in a 24-unit box → filled outline geometry in the 0…256 symbol box.
        var group = new GeometryGroup { FillRule = FillRule.Nonzero };
        foreach (var (data, width) in AppGlyphs.TrayStrokes)
        {
            var stroke = System.Windows.Media.Geometry.Parse(data);
            var pen = new Pen(Brushes.Black, width)
            {
                StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round,
            };
            group.Children.Add(stroke.GetWidenedPathGeometry(pen, 0.01, ToleranceType.Absolute));
        }
        double s = 256.0 / AppGlyphs.TrayViewBox;
        group.Transform = new ScaleTransform(s, s);
        var flat = PathGeometry.CreateFromGeometry(group);
        flat.FillRule = FillRule.Nonzero;
        flat.Freeze();
        return flat;
    }

    private static void EnsureLoaded()
    {
        if (_regular != null) return;
        lock (LoadLock)
        {
            if (_regular != null) return;
            using var s = Assembly.GetExecutingAssembly().GetManifestResourceStream("Icons.phosphor.json.gz")
                          ?? throw new InvalidOperationException("Icon resource missing");
            using var gz = new GZipStream(s, CompressionMode.Decompress);
            var doc = JsonSerializer.Deserialize<Dictionary<string, Dictionary<string, string>>>(gz)!;
            _fill = doc["fill"];
            _regular = doc["regular"];
        }
    }

    // MARK: - Rendering

    /// <summary>Draws the symbol into <paramref name="rect"/> (aspect-fit, centered).</summary>
    public static void Draw(DrawingContext dc, string name, Rect rect, Brush brush)
    {
        var g = Geometry(name);
        if (g == null || rect.IsEmpty) return;
        double s = Math.Min(rect.Width, rect.Height) / 256.0;
        dc.PushTransform(new MatrixTransform(s, 0, 0, s, rect.X + (rect.Width - 256 * s) / 2, rect.Y + (rect.Height - 256 * s) / 2));
        dc.DrawGeometry(brush, null, g);
        dc.Pop();
    }

    /// <summary>Resolution-independent ImageSource (NSImage(systemSymbolName:) tinted).</summary>
    public static DrawingImage Image(string name, Color color)
    {
        var g = Geometry(name) ?? System.Windows.Media.Geometry.Empty;
        var group = new DrawingGroup();
        group.Children.Add(new GeometryDrawing(Brushes.Transparent, null, new RectangleGeometry(ViewBox)));
        group.Children.Add(new GeometryDrawing(color.ToBrush(), null, g));
        var img = new DrawingImage(group);
        img.Freeze();
        return img;
    }

    /// <summary>Rasterized square bitmap (tray/menu images, cursors).</summary>
    public static BitmapSource Render(string name, int pixelSize, Color color, double paddingFraction = 0)
    {
        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            double pad = pixelSize * paddingFraction;
            Draw(dc, name, new Rect(pad, pad, pixelSize - 2 * pad, pixelSize - 2 * pad), color.ToBrush());
        }
        var rtb = new RenderTargetBitmap(pixelSize, pixelSize, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }
}

/// <summary>
/// Lightweight element that draws a symbol (NSImageView with an SF Symbol / template image).
/// </summary>
public class SymbolIcon : FrameworkElement
{
    public static readonly DependencyProperty SymbolProperty = DependencyProperty.Register(
        nameof(Symbol), typeof(string), typeof(SymbolIcon), new FrameworkPropertyMetadata("", FrameworkPropertyMetadataOptions.AffectsRender));
    public static readonly DependencyProperty ForegroundProperty = DependencyProperty.Register(
        nameof(Foreground), typeof(Brush), typeof(SymbolIcon), new FrameworkPropertyMetadata(Brushes.White, FrameworkPropertyMetadataOptions.AffectsRender));
    public static readonly DependencyProperty SymbolSizeProperty = DependencyProperty.Register(
        nameof(SymbolSize), typeof(double), typeof(SymbolIcon), new FrameworkPropertyMetadata(16.0, FrameworkPropertyMetadataOptions.AffectsMeasure | FrameworkPropertyMetadataOptions.AffectsRender));

    public string Symbol { get => (string)GetValue(SymbolProperty); set => SetValue(SymbolProperty, value); }
    public Brush Foreground { get => (Brush)GetValue(ForegroundProperty); set => SetValue(ForegroundProperty, value); }
    /// <summary>Point size of the glyph box (SF Symbol pointSize).</summary>
    public double SymbolSize { get => (double)GetValue(SymbolSizeProperty); set => SetValue(SymbolSizeProperty, value); }

    public SymbolIcon() { SnapsToDevicePixels = true; }

    protected override Size MeasureOverride(Size availableSize) => new(SymbolSize, SymbolSize);

    protected override void OnRender(DrawingContext dc)
    {
        double s = SymbolSize;
        var r = new Rect((ActualWidth - s) / 2, (ActualHeight - s) / 2, s, s);
        SymbolIcons.Draw(dc, Symbol, r, Foreground);
    }
}
