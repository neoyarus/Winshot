using Vortice.Direct2D1;
using Vortice.DirectWrite;
using Vortice.WIC;
using Color4 = Vortice.Mathematics.Color4;

namespace Winshot;

public static class StampEmojis
{
    public static IReadOnlyList<(string Icon, IReadOnlyList<string> Emojis)> Categories { get; } =
    [
        ("😀", ["😀", "😂", "🤣", "😍", "🤔", "😎", "🤯", "😱", "😤", "🥳", "🤡", "💩", "👻", "🤖", "👽", "😈", "🙈", "🙉", "🙊", "💪", "👏", "🙌", "🤝", "🫡"]),
        ("👆", ["👆", "👇", "👈", "👉", "👍", "👎", "✊", "👊", "🤞", "✌️", "🤟", "🫵", "☝️", "👋", "🖐️", "✋"]),
        ("✅", ["✅", "❌", "⚠️", "❓", "❗", "⛔", "🚫", "💯", "✏️", "🗑️", "📌", "🔒", "🔓", "🏷️", "📎", "🔗", "⬆️", "⬇️", "⬅️", "➡️", "↩️", "🔄", "➕", "➖"]),
        ("🔥", ["🔥", "💡", "⭐", "❤️", "💀", "🐛", "🎯", "🚀", "🎉", "💣", "🧨", "⚡", "💥", "🔔", "📢", "🏆", "🛑", "🚧", "🏗️", "🧪", "🔬", "💻", "📱", "🖥️"]),
        ("🚩", ["🚩", "🏁", "📍", "💬", "💭", "🗯️", "👁️", "👀", "🔍", "🔎", "📝", "📋", "📊", "📈", "📉", "🗂️"]),
    ];

    public static IReadOnlyList<string> Common { get; } = ["👆", "👇", "👈", "👉", "✅", "❌", "⚠️", "❓", "🔥", "🐛", "👀", "💡", "🎯", "⭐", "❤️", "👍", "👎"];

    public static BitmapSource RenderEmoji(string emoji, double size = 128)
    {
        var image = ModelEmojiRenderer.Render(emoji, size);
        if (image is not null)
            return image;

        var type = new Typeface(UIFonts.Emoji, FontStyles.Normal, FontWeights.Normal, FontStretches.Normal);
        var text = new FormattedText(emoji, System.Globalization.CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
            type, size * .85, Brushes.Black, 2);
        return BitmapUtil.Render(new Size(size, size), 2, dc =>
            dc.DrawText(text, new Point((size - text.Width) / 2, (size - text.Height) / 2)));
    }

    public static void LoadStampImage(Action<BitmapSource> completion, Window? owner = null)
    {
        var dialog = new Microsoft.Win32.OpenFileDialog { Multiselect = false, CheckFileExists = true };
        if ((owner is null ? dialog.ShowDialog() : dialog.ShowDialog(owner)) == true &&
            BitmapUtil.TryLoad(dialog.FileName) is { } image)
            completion(image);
    }
}

public sealed class StampToolHandler : AnnotationToolHandler
{
    public AnnotationTool Tool => AnnotationTool.Stamp;

    public Annotation? Start(Point point, AnnotationCanvas canvas)
    {
        if (canvas.CurrentStampImage is null)
        {
            canvas.CurrentStampEmoji = StampEmojis.Common[0];
            canvas.CurrentStampImage = StampEmojis.RenderEmoji(canvas.CurrentStampEmoji);
        }
        var image = canvas.CurrentStampImage;
        if (image is null)
            return null;

        double size = canvas.CurrentStampSize;
        double aspect = image.Width / Math.Max(image.Height, 1);
        var corner = new Vector((aspect >= 1 ? size : size * aspect) / 2, (aspect >= 1 ? size / aspect : size) / 2);
        var annotation = new Annotation(Tool, point - corner, point + corner, Colors.Transparent, 0) { StampImage = image };
        AnnotationToolHandlerExtensions.Commit(annotation, canvas, appendToCache: false, resetActive: false);
        return null;
    }

    public void Update(Point point, bool shiftHeld, AnnotationCanvas canvas) { }
    public void Finish(AnnotationCanvas canvas) { }
}

internal static class ModelEmojiRenderer
{
    internal static bool CanDrawFlag(string flag)
    {
        if (Render(flag, 24) is not { } image)
            return false;

        // Unsupported flags render as monochrome regional-indicator letters.
        var pixels = BitmapUtil.GetBgraPixels(image, out _);
        for (int i = 0; i < pixels.Length; i += 4)
        {
            if (pixels[i + 3] > 32 && (pixels[i] != pixels[i + 1] || pixels[i + 1] != pixels[i + 2]))
                return true;
        }
        return false;
    }

    internal static unsafe BitmapSource? Render(string emoji, double size)
    {
        if (!double.IsFinite(size) || size is <= 0 or > 4096)
            throw new ArgumentOutOfRangeException(nameof(size));
        uint dimension = (uint)Math.Max(1, Math.Round(size * 2));
        try
        {
            using var wic = new IWICImagingFactory();
            using var bitmap = wic.CreateBitmap(dimension, dimension, Vortice.WIC.PixelFormat.Format32bppPBGRA, BitmapCreateCacheOption.CacheOnLoad);
            using var d2d = D2D1.D2D1CreateFactory<ID2D1Factory>();
            using var target = d2d.CreateWicBitmapRenderTarget(bitmap, new RenderTargetProperties(
                new Vortice.DCommon.PixelFormat(Vortice.DXGI.Format.B8G8R8A8_UNorm, Vortice.DCommon.AlphaMode.Premultiplied)));
            using var directWrite = DWrite.DWriteCreateFactory<IDWriteFactory>();
            using var format = directWrite.CreateTextFormat(UIFonts.Emoji.Source, null, Vortice.DirectWrite.FontWeight.Normal,
                Vortice.DirectWrite.FontStyle.Normal, Vortice.DirectWrite.FontStretch.Normal, dimension * .85f, "en-us");
            format.TextAlignment = Vortice.DirectWrite.TextAlignment.Center;
            format.ParagraphAlignment = ParagraphAlignment.Center;
            format.WordWrapping = WordWrapping.NoWrap;
            using var brush = target.CreateSolidColorBrush(new Color4(0, 0, 0, 1));
            target.BeginDraw();
            target.Clear(new Color4(0, 0, 0, 0));
            target.DrawText(emoji, format, new Vortice.Mathematics.Rect(0, 0, dimension, dimension), brush, DrawTextOptions.EnableColorFont);
            target.EndDraw().CheckError();

            uint stride = dimension * 4;
            var pixels = new byte[dimension * stride];
            fixed (byte* output = pixels)
                bitmap.CopyPixels(new Vortice.Mathematics.RectI(0, 0, (int)dimension, (int)dimension), stride, (uint)pixels.Length, (IntPtr)output);
            return BitmapUtil.FromBgraPixels(pixels, (int)dimension, (int)dimension, 96 * dimension / size, premultiplied: true);
        }
        catch (Exception e) when (e is System.Runtime.InteropServices.COMException or SharpGen.Runtime.SharpGenException)
        {
            Log.Debug($"Color emoji rendering failed: {e.Message}");
            return null;
        }
    }
}
