using System.Windows.Controls;
using System.Windows.Media.Effects;

namespace Winshot;

/// <summary>Click-through live preview that grows upward beside a scroll selection.</summary>
public sealed class ScrollCapturePreviewPanel : Window
{
    public enum Side { Left, Right }

    private const double PreviewWidth = 200, PreviewMargin = 12, MinimumPreviewHeight = 100;
    private const double SelectionBorderOutset = 1.25, ShadowPadding = 12;
    private readonly Rect captureRect;
    private readonly ScreenInfo targetScreen;
    private readonly Side side;
    private readonly PreviewView imageView = new();
    private readonly Window? overlayWindow;

    /// <summary>Creates the preview if it fits on either side of the global-pixel selection.</summary>
    public static ScrollCapturePreviewPanel? Create(Rect captureRect, ScreenInfo screen, Window? overlayWindow = null)
    {
        var local = screen.GlobalPixelToLocal(captureRect);
        return PreviewSide(local, screen.LocalBounds) is Side side
            ? new ScrollCapturePreviewPanel(local, screen, side, overlayWindow)
            : null;
    }

    private ScrollCapturePreviewPanel(Rect localCaptureRect, ScreenInfo screen, Side side, Window? overlayWindow)
    {
        captureRect = localCaptureRect;
        targetScreen = screen;
        this.side = side;
        this.overlayWindow = overlayWindow;
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.NoResize;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        Content = PreviewContent(imageView);
        SourceInitialized += (_, _) =>
        {
            this.MakeToolWindow();
            this.MakeNonActivating();
            this.SetClickThrough(true);
            this.ExcludeFromCapture();
        };
        Loaded += (_, _) => OrderBelowOverlay();
        Position(new Rect(PreviewX(captureRect, side), captureRect.Bottom + SelectionBorderOutset - MinimumPreviewHeight,
            PreviewWidth, MinimumPreviewHeight));
    }

    public static Side? PreviewSide(Rect captureRect, Rect screenFrame)
    {
        double needed = PreviewWidth + PreviewMargin * 2;
        if (screenFrame.Right - captureRect.Right >= needed) return Side.Right;
        if (captureRect.Left - screenFrame.Left >= needed) return Side.Left;
        return null;
    }

    public static Rect PreviewFrame(Rect captureRect, Rect visibleFrame, Side side, Size imageSize)
    {
        double anchorBottom = captureRect.Bottom + SelectionBorderOutset;
        double ceiling = visibleFrame.Top + 20;
        double availableHeight = Math.Max(MinimumPreviewHeight, anchorBottom - ceiling);
        double desiredHeight = (PreviewWidth - 8) * imageSize.Height / Math.Max(1, imageSize.Width) + 8;
        double height = Math.Min(desiredHeight, availableHeight);
        return new Rect(PreviewX(captureRect, side), Math.Max(ceiling, anchorBottom - height), PreviewWidth, height);
    }

    private static double PreviewX(Rect rect, Side side) =>
        side == Side.Right ? rect.Right + PreviewMargin : rect.Left - PreviewMargin - PreviewWidth;

    public void UpdatePreview(BitmapSource image)
    {
        imageView.SetImage(image);
        Position(PreviewFrame(captureRect, targetScreen.LocalWorkArea, side, BitmapUtil.PointSize(image)));
    }

    private void Position(Rect frame)
    {
        frame.Inflate(ShadowPadding, ShadowPadding);
        this.SetPixelBounds(targetScreen.LocalToGlobalPixel(frame).ToInt32Rect());
    }

    private void OrderBelowOverlay()
    {
        if (overlayWindow is { IsVisible: true, Topmost: true })
            Native.SetWindowPos(this.Handle, overlayWindow.Handle, 0, 0, 0, 0,
                Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE | Native.SWP_NOOWNERZORDER);
    }

    private static Border PreviewContent(PreviewView view) => new()
    {
        Padding = new Thickness(ShadowPadding),
        Child = view
    };

    private sealed class PreviewView : FrameworkElement
    {
        private BitmapSource? image;

        public PreviewView()
        {
            RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);
            Effect = new DropShadowEffect
            {
                BlurRadius = 16,
                ShadowDepth = 3,
                Opacity = 0.35,
                Color = Colors.Black,
            };
            Effect.Freeze();
        }

        public void SetImage(BitmapSource bitmap)
        {
            image = bitmap;
            InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            if (image == null || ActualWidth <= 0 || ActualHeight <= 0) return;
            double scale = Math.Min(ActualWidth / image.PixelWidth, ActualHeight / image.PixelHeight);
            double w = image.PixelWidth * scale, h = image.PixelHeight * scale;
            dc.PushClip(new RectangleGeometry(new Rect(RenderSize), 6, 6));
            dc.DrawImage(image, new Rect((ActualWidth - w) / 2, 0, w, h));
            dc.Pop();
        }
    }

    private static FrameworkElement CreatePreviewForRender(BitmapSource image)
    {
        var view = new PreviewView();
        view.SetImage(image);
        return PreviewContent(view);
    }

    [SelfTestCheck("scroll.stitch")]
    public static string CheckStitch(string outDir)
    {
        const int width = 360, frameHeight = 300, pageHeight = 672;
        const int sidebarWidth = 90, headerHeight = 34;
        const uint paper = 0xFFFFFFFF, sidebar = 0xFFF1F3F7;
        var page = new uint[width * pageHeight];
        Array.Fill(page, paper);
        for (int y = 0; y < pageHeight; y++)
            page.AsSpan(y * width, sidebarWidth).Fill(sidebar);

        static void Fill(uint[] pixels, int x, int y, int w, int h, uint color)
        {
            for (int row = y; row < Math.Min(y + h, pixels.Length / width); row++)
                pixels.AsSpan(row * width + x, w).Fill(color);
        }
        static void TextRows(uint[] pixels, int left, int right, int height, uint tint)
        {
            for (int row = 0; row <= height / 22; row++)
            {
                ulong seed = unchecked((ulong)row * 6364136223846793005UL + 1442695040888963407UL);
                int Next()
                {
                    seed = unchecked(seed * 6364136223846793005UL + 1442695040888963407UL);
                    return (int)(seed >> 33);
                }
                for (int x = left + 10 + Next() % 18; x < right - 24;)
                {
                    int length = 8 + Next() % 36;
                    uint shade = (uint)(Next() % 70);
                    Fill(pixels, x, row * 22 + 5, Math.Min(length, right - 10 - x), 10, tint + shade * 0x010101u);
                    x += length + 5 + Next() % 9;
                }
            }
        }
        TextRows(page, sidebarWidth, 350, pageHeight, 0xFF161C27);
        void AddChrome(uint[] pixels)
        {
            TextRows(pixels, 0, 80, frameHeight - 22, 0xFF273755);
            Fill(pixels, 0, 0, width, headerHeight, 0xFF20283A);
            Fill(pixels, 16, 11, 68, 12, 0xFFB9D7FE);
            Fill(pixels, 225, 13, 43, 8, paper);
            Fill(pixels, 282, 13, 55, 8, paper);
        }
        static byte[] Bytes(uint[] pixels) =>
            System.Runtime.InteropServices.MemoryMarshal.AsBytes(pixels.AsSpan()).ToArray();
        BitmapSource Frame(int y)
        {
            var pixels = page.AsSpan(y * width, width * frameHeight).ToArray();
            AddChrome(pixels);
            return BitmapUtil.FromBgraPixels(Bytes(pixels), width, frameHeight);
        }

        int[] offsets = [0, 37, 90, 151, 230, 300, 372];
        var stitcher = new ScrollStitcher(Frame(offsets[0]));
        foreach (int offset in offsets.Skip(1))
        {
            var outcome = stitcher.Add(Frame(offset));
            if (outcome != ScrollStitcher.Outcome.Appended)
                throw new InvalidOperationException($"Scroll frame at row {offset} reported {outcome}.");
        }
        var stitched = stitcher.Finish();
        AddChrome(page);
        if (stitched.PixelWidth != width || stitched.PixelHeight != pageHeight ||
            !BitmapUtil.GetBgraPixels(stitched, out _).AsSpan().SequenceEqual(Bytes(page)))
            throw new InvalidOperationException("Stitched page differs from the expected pixels.");

        SelfTest.SavePng(stitched, Path.Combine(outDir, "scroll-stitched.png"));
        var size = new Size(width, pageHeight);
        var hud = new ScrollCaptureHUDView();
        hud.Update(offsets.Length, size, 1);
        Render(hud, hud.HudSize, "scroll-hud.png");
        var preview = CreatePreviewForRender(stitched);
        var previewFrame = PreviewFrame(new Rect(50, 120, width, frameHeight), new Rect(0, 0, 1000, 720), Side.Right, size);
        Render(preview, new Size(previewFrame.Width + 2 * ShadowPadding, previewFrame.Height + 2 * ShadowPadding), "scroll-preview.png");
        return $"{offsets.Length} frames, {width}×{pageHeight} exact pixels, HUD and preview rendered";

        void Render(FrameworkElement element, Size renderSize, string filename)
        {
            element.Measure(renderSize);
            element.Arrange(new Rect(renderSize));
            element.UpdateLayout();
            var rendered = new RenderTargetBitmap((int)Math.Ceiling(renderSize.Width), (int)Math.Ceiling(renderSize.Height),
                96, 96, PixelFormats.Pbgra32);
            rendered.Render(element);
            SelfTest.SavePng(rendered, Path.Combine(outDir, filename));
        }
    }
}
