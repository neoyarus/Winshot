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

    internal static FrameworkElement CreatePreviewForRender(BitmapSource image)
    {
        var view = new PreviewView();
        view.SetImage(image);
        return PreviewContent(view);
    }
}
