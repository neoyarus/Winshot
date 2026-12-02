using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed class EditorDragHandleView : Button
{
    public const double DragThreshold = 3;
    public const double PreviewMaxSide = 140;
    private Point? pressPoint;
    private bool dragStarted;
    public Func<BitmapSource?>? ImageProvider { get; set; }
    public Action<bool>? OnDragEnded { get; set; }

    public EditorDragHandleView()
    {
        Width = 40;
        Height = 22;
        Template = new ControlTemplate(typeof(Button));
        Cursor = Cursors.Hand;
        ToolTip = L("Click to copy · Drag to app");
        AutomationProperties.SetName(this, (string)ToolTip);
        MouseEnter += (_, _) => InvalidateVisual();
        MouseLeave += (_, _) => InvalidateVisual();
    }

    protected override void OnRender(DrawingContext context)
    {
        var bounds = new Rect(RenderSize);
        context.DrawRectangle(Brushes.Transparent, null, bounds);
        if (IsMouseOver || IsPressed)
        {
            var hover = ToolbarLayout.UsesLightPalette ? Colors.Black : Colors.White;
            context.DrawRoundedRectangle(hover.WithAlpha(IsPressed ? .16 : .09).ToBrush(), null, bounds, 5, 5);
        }
        var dots = ToolbarLayout.IconColor.WithAlpha(.4).ToBrush();
        foreach (var x in new[] { 5.0, ActualWidth - 9 })
        {
            for (int col = 0; col < 2; col++)
            for (int row = 0; row < 3; row++)
                context.DrawEllipse(dots, null, new Point(x + col * 4, ActualHeight / 2 - 4 + row * 4), 1, 1);
        }
        SymbolIcons.Draw(context, "photo", new Rect((ActualWidth - 12) / 2, (ActualHeight - 12) / 2, 12, 12),
            ToolbarLayout.IconColor.WithAlpha(.85).ToBrush());
    }

    protected override void OnClick()
    {
        base.OnClick();
        if (!dragStarted) CopyAction?.Invoke();
    }

    public Action? CopyAction { get; set; }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        dragStarted = false;
        pressPoint = e.GetPosition(this);
        base.OnMouseLeftButtonDown(e);
        InvalidateVisual();
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        base.OnMouseLeftButtonUp(e);
        pressPoint = null;
        InvalidateVisual();
    }

    protected override async void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        if (dragStarted || e.LeftButton != MouseButtonState.Pressed || pressPoint is not { } origin ||
            (e.GetPosition(this) - origin).Length < DragThreshold) return;

        dragStarted = true;
        ReleaseMouseCapture();
        var image = ImageProvider?.Invoke();
        var file = image == null ? null : await WriteDragFile(image);
        bool accepted = file != null && Mouse.LeftButton == MouseButtonState.Pressed &&
            EditorWindowChrome.DragFile(this, file, image) == DragDropEffects.Copy;
        pressPoint = null;
        InvalidateVisual();
        OnDragEnded?.Invoke(accepted);
    }

    public static Task<string?> WriteDragFile(BitmapSource image, bool png = true) => Task.Run(() =>
    {
        try
        {
            var bytes = png ? BitmapUtil.EncodePng(image) : ImageEncoder.Encode(image);
            if (bytes == null) return null;
            string filename = png ? FilenameFormatter.DefaultImageFilename(fileExtension: "png") : FilenameFormatter.DefaultImageFilename();
            string file = TmpScratchDirectory.MakeURL(filename);
            AtomicFile.WriteAllBytes(file, bytes);
            return file;
        }
        catch (Exception ex)
        {
            Log.Error("Failed to prepare image drag", ex);
            return null;
        }
    });

    public static Size PreviewSize(Size imageSize)
    {
        if (imageSize.Width <= 0 || imageSize.Height <= 0) return new Size(PreviewMaxSide, PreviewMaxSide);
        double scale = Math.Min(1, PreviewMaxSide / Math.Max(imageSize.Width, imageSize.Height));
        return new Size(Math.Max(1, Math.Round(imageSize.Width * scale)), Math.Max(1, Math.Round(imageSize.Height * scale)));
    }
}

