using System.Windows.Controls;

namespace Winshot;

internal static class EditorSelfTest
{
    [SelfTestCheck("editor.render")]
    public static string Render(string outputDirectory)
    {
        var sample = SampleImage();
        VerifyTransforms(sample);
        var (editor, view, topBar, clip) = DetachedEditorWindowController.BuildContent(sample);
        view.ApplySelection(new Rect(BitmapUtil.PointSize(sample)));
        if (editor.Children.Count == 2) AddToolbarFixtures(editor);
        topBar.ShowDoneButton();

        RenderElement(editor, new Size(920, 590), "editor-window.png");
        var origin = view.TranslatePoint(new Point(0, 0), editor);
        if (origin.X <= 0 || origin.Y <= 32 || origin.X + sample.Width >= 920)
            throw new InvalidOperationException($"The canvas did not center inside the editor: {origin}.");
        var editorImage = CaptureElement(editor, new Size(920, 590));
        var canvasCenter = view.TranslatePoint(new Point(sample.Width / 2, sample.Height / 2), editor);
        var canvasPixel = BitmapUtil.PixelAt(editorImage, (int)canvasCenter.X, (int)canvasCenter.Y);
        if (canvasPixel.B <= canvasPixel.R)
            throw new InvalidOperationException("The centered editor canvas did not render.");

        var marginHit = VisualTreeHelper.HitTest(editor, view.TranslatePoint(new Point(-20, 12), editor))?.VisualHit;
        var hitType = marginHit?.GetType().Name;
        while (marginHit is Visual && marginHit != view) marginHit = VisualTreeHelper.GetParent(marginHit);
        if (marginHit != view)
            throw new InvalidOperationException($"The overlay does not receive input in the document margin ({hitType}).");

        clip.SetMagnification(2);
        editor.UpdateLayout();
        if (clip.Magnification != 2 || clip.ScrollableWidth <= 0)
            throw new InvalidOperationException("Zoom did not expand the scroll extent.");
        clip.FitCanvas();
        if (clip.Magnification is < CenteringClipView.MinMagnification or > CenteringClipView.MaxMagnification)
            throw new InvalidOperationException("Fit Canvas exceeded the editor zoom range.");

        var pin = PinWindowController.BuildView(sample, () => { }, () => { }, () => { }, out _, hovered: true);
        var pinHost = new Border { Padding = new Thickness(12), Child = pin };
        RenderElement(pinHost, new Size(364, 236), "editor-pin.png");
        RenderElement(FloatingThumbnailController.RenderView(sample, hovered: false), new Size(240, 160), "editor-thumbnail.png");
        RenderElement(FloatingThumbnailController.RenderView(sample, hovered: true), new Size(240, 160), "editor-thumbnail-hover.png");

        var now = DateTimeOffset.Now;
        var portrait = BitmapUtil.Crop(sample, new Int32Rect(76, 0, 210, sample.PixelHeight));
        var panorama = BitmapUtil.Crop(sample, new Int32Rect(0, 35, sample.PixelWidth, 170));
        var entries = new HistoryEntry[]
        {
            new("1", "png", now.AddSeconds(-14), sample.PixelWidth, sample.PixelHeight, Thumbnail: sample),
            new("2", "png", now.AddMinutes(-3), portrait.PixelWidth, portrait.PixelHeight, Thumbnail: portrait),
            new("3", "gif", now.AddMinutes(-10), panorama.PixelWidth, panorama.PixelHeight, Thumbnail: panorama),
            new("4", "png", now.AddHours(-2), sample.PixelWidth, sample.PixelHeight, Thumbnail: sample),
            new("5", "png", now.AddHours(-3), portrait.PixelWidth, portrait.PixelHeight, Thumbnail: portrait)
        };
        RenderElement(HistoryOverlayController.RenderView(entries), new Size(980, 240), "editor-history.png");
        RenderElement(UploadToastController.RenderView(LF("Uploading... %d%%", 42)), new Size(380, 56), "editor-upload-progress.png");
        var success = UploadToastController.RenderView("", link: "https://example.com/capture");
        RenderElement(success, new Size(380, success.Height), "editor-upload-success.png");
        var failure = UploadToastController.RenderView("", error: LF("Upload failed: %@", L("Network error")));
        RenderElement(failure, new Size(380, failure.Height), "editor-upload-error.png");
        RenderElement(MediaExportProgressController.RenderView(), new Size(420, 130), "editor-export-progress.png");
        RenderElement(new CountdownView { Remaining = 3 }, new Size(140, 140), "editor-countdown.png");
        return "10 PNGs rendered. Verified editor canvas centering, margin hit testing, zoom extent, fit range, and image transforms.";

        void RenderElement(FrameworkElement element, Size size, string filename) =>
            SelfTest.SavePng(CaptureElement(element, size), Path.Combine(outputDirectory, filename));
    }

    private static void VerifyTransforms(BitmapSource sample)
    {
        var topLeft = BitmapUtil.PixelAt(sample, 0, 0);
        var right = sample.MacshotTransformed(ImageContextTransform.RotateRight);
        var left = sample.MacshotTransformed(ImageContextTransform.RotateLeft);
        var horizontal = sample.MacshotTransformed(ImageContextTransform.FlipHorizontal);
        var vertical = sample.MacshotTransformed(ImageContextTransform.FlipVertical);
        if (right.PixelWidth != sample.PixelHeight || right.PixelHeight != sample.PixelWidth ||
            BitmapUtil.PixelAt(right, right.PixelWidth - 1, 0) != topLeft ||
            BitmapUtil.PixelAt(left, 0, left.PixelHeight - 1) != topLeft ||
            BitmapUtil.PixelAt(horizontal, horizontal.PixelWidth - 1, 0) != topLeft ||
            BitmapUtil.PixelAt(vertical, 0, vertical.PixelHeight - 1) != topLeft)
            throw new InvalidOperationException("Image rotation or reflection mapped pixels incorrectly.");
    }

    private static BitmapSource CaptureElement(FrameworkElement element, Size size)
    {
        element.Measure(size);
        element.Arrange(new Rect(size));
        element.UpdateLayout();
        var bitmap = new RenderTargetBitmap((int)size.Width, (int)size.Height, 96, 96, PixelFormats.Pbgra32);
        bitmap.Render(element);
        bitmap.Freeze();
        return bitmap;
    }

    private static void AddToolbarFixtures(Grid container)
    {
        var bottom = ToolbarLayout.BottomButtons(AnnotationTool.Arrow, MacColors.SystemRed);
        var right = ToolbarLayout.RightButtons(isEditorMode: true);
        container.Children.Add(Strip(bottom, Orientation.Horizontal, HorizontalAlignment.Center, VerticalAlignment.Bottom, new Thickness(0, 0, 0, 20)));
        container.Children.Add(Strip(right, Orientation.Vertical, HorizontalAlignment.Right, VerticalAlignment.Top, new Thickness(0, 36, 20, 0)));

        static Border Strip(List<ToolbarButton> items, Orientation orientation, HorizontalAlignment horizontal,
            VerticalAlignment vertical, Thickness margin)
        {
            var buttons = new StackPanel { Orientation = orientation };
            foreach (var item in items)
            {
                var icon = item.SfSymbol is { } symbol
                    ? (UIElement)EditorWindowChrome.Icon(symbol, 19, ToolbarLayout.IconColor)
                    : new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(4), Background = item.BgColor?.ToBrush() };
                var button = EditorWindowChrome.Button(icon, () => { }, 32, 32, 6,
                    item.IsSelected ? ToolbarLayout.AccentColor.ToBrush() : null);
                button.Margin = orientation == Orientation.Horizontal ? new Thickness(1, 0, 1, 0) : new Thickness(0, 1, 0, 1);
                buttons.Children.Add(button);
            }
            return new Border
            {
                Child = buttons, Background = ToolbarLayout.BgColor.ToBrush(), Padding = new Thickness(4),
                CornerRadius = new CornerRadius(6), HorizontalAlignment = horizontal, VerticalAlignment = vertical, Margin = margin,
                IsHitTestVisible = false
            };
        }
    }

    private static BitmapSource SampleImage()
    {
        var size = new Size(680, 340);
        return BitmapUtil.Render(size, 1, context =>
        {
            var sky = new LinearGradientBrush(Color.FromRgb(25, 74, 126), Color.FromRgb(114, 197, 212), 90);
            context.DrawRectangle(sky, null, new Rect(size));
            context.DrawEllipse(Color.FromRgb(252, 219, 154).ToBrush(), null, new Point(535, 85), 32, 32);
            Ridge(Color.FromRgb(77, 118, 155), new Point(0, 252), new Point(112, 142), new Point(198, 205),
                new Point(328, 76), new Point(453, 201), new Point(549, 151), new Point(680, 226));
            Ridge(Color.FromRgb(23, 69, 115), new Point(0, 230), new Point(132, 186), new Point(274, 276),
                new Point(417, 166), new Point(560, 234), new Point(680, 204));
            Ridge(Color.FromRgb(18, 52, 77), new Point(0, 302), new Point(134, 241), new Point(297, 303),
                new Point(477, 273), new Point(680, 309));

            void Ridge(Color color, params Point[] points)
            {
                var geometry = new StreamGeometry();
                using (var figure = geometry.Open())
                {
                    figure.BeginFigure(points[0], isFilled: true, isClosed: true);
                    for (int i = 1; i < points.Length; i++) figure.LineTo(points[i], isStroked: false, isSmoothJoin: false);
                    figure.LineTo(new Point(size.Width, size.Height), false, false);
                    figure.LineTo(new Point(0, size.Height), false, false);
                }
                geometry.Freeze();
                context.DrawGeometry(color.ToBrush(), null, geometry);
            }
        });
    }
}
