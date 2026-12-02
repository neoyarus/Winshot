using System.Windows.Controls;

namespace Winshot;

/// <summary>The floating scroll controls, with the same chrome as the capture toolbar.</summary>
public sealed class ScrollCaptureHUDView : Panel
{
    private const double Pad = 8, BarHeight = 36, ButtonHeight = 24, StopWidth = 56;
    private const double LabelInset = 2, TextSize = 12;
    private readonly HudButton autoScrollButton;
    private readonly HudButton stopButton;
    private IDisposable? colorsObserver;
    private string infoLabel = L("Scroll Capture");
    private bool isAutoScrolling;

    public Action? OnStop { get; set; }
    public Action? OnToggleAutoScroll { get; set; }

    public ScrollCaptureHUDView()
    {
        autoScrollButton = new HudButton(L("Auto Scroll"), MacColors.SystemBlue);
        autoScrollButton.Click += (_, _) => OnToggleAutoScroll?.Invoke();
        stopButton = new HudButton(L("Stop"), MacColors.SystemRed);
        stopButton.Click += (_, _) => OnStop?.Invoke();
        Children.Add(autoScrollButton);
        Children.Add(stopButton);
        Loaded += (_, _) => colorsObserver ??= AppNotifications.Observe(
            ToolbarNotifications.ToolbarColorsDidChange, _ =>
            {
                if (Dispatcher.CheckAccess()) InvalidateVisual();
                else Dispatcher.BeginInvoke(InvalidateVisual);
            });
        Unloaded += (_, _) =>
        {
            colorsObserver?.Dispose();
            colorsObserver = null;
        };
    }

    public void Update(int stripCount, Size pixelSize, double backingScale, int maxScrollHeight = 0, bool autoScrolling = false)
    {
        int pointWidth = (int)(pixelSize.Width / backingScale), pointHeight = (int)(pixelSize.Height / backingScale);
        infoLabel = pointWidth > 0 && pointHeight > 0
            ? $"{L("Scroll Capture")}  ·  {pointWidth}×{pointHeight}"
            : L("Scroll Capture");
        isAutoScrolling = autoScrolling;
        autoScrollButton.Content = autoScrolling ? L("Scrolling...") : L("Auto Scroll");
        autoScrollButton.Tint = autoScrolling ? MacColors.SystemOrange : MacColors.SystemBlue;
        autoScrollButton.InvalidateVisual();
        InvalidateMeasure();
        InvalidateVisual();
    }

    private double AutoWidth => isAutoScrolling ? 90 : 86;

    private FormattedText InfoText() =>
        UIFonts.Text(infoLabel, TextSize, ToolbarLayout.IconColor, UIFonts.Weight.Medium,
            pixelsPerDip: VisualTreeHelper.GetDpi(this).PixelsPerDip);

    public Size HudSize => new(InfoText().Width + 2 * LabelInset + AutoWidth + StopWidth + 4 * Pad, BarHeight);

    protected override Size MeasureOverride(Size availableSize)
    {
        autoScrollButton.Measure(new Size(AutoWidth, ButtonHeight));
        stopButton.Measure(new Size(StopWidth, ButtonHeight));
        return HudSize;
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        double buttonY = (BarHeight - ButtonHeight) / 2;
        double stopX = finalSize.Width - Pad - StopWidth;
        autoScrollButton.Arrange(new Rect(stopX - Pad - AutoWidth, buttonY, AutoWidth, ButtonHeight));
        stopButton.Arrange(new Rect(stopX, buttonY, StopWidth, ButtonHeight));
        return finalSize;
    }

    protected override void OnRender(DrawingContext dc)
    {
        dc.DrawRoundedRectangle(ToolbarLayout.BgColor.ToBrush(), null,
            new Rect(RenderSize), ToolbarLayout.CornerRadius, ToolbarLayout.CornerRadius);
        var label = InfoText();
        double labelWidth = ActualWidth - AutoWidth - StopWidth - 4 * Pad - 2 * LabelInset;
        if (labelWidth <= 0) return;
        label.MaxTextWidth = labelWidth;
        label.MaxLineCount = 1;
        label.Trimming = TextTrimming.CharacterEllipsis;
        dc.DrawText(label, new Point(Pad + LabelInset, (BarHeight - label.Height) / 2));
    }

    private sealed class HudButton : Button
    {
        internal Color Tint { get; set; }

        internal HudButton(string title, Color tint)
        {
            Content = title;
            Tint = tint;
            Focusable = false;
            Template = new ControlTemplate(typeof(Button));
        }

        protected override void OnPropertyChanged(DependencyPropertyChangedEventArgs e)
        {
            base.OnPropertyChanged(e);
            if (e.Property == IsPressedProperty || e.Property == ContentProperty) InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            dc.DrawRoundedRectangle(Tint.WithAlpha(IsPressed ? 0.65 : 0.85).ToBrush(), null, new Rect(RenderSize), 12, 12);
            var text = UIFonts.Text((string)Content, TextSize, Colors.White, UIFonts.Weight.Semibold,
                pixelsPerDip: VisualTreeHelper.GetDpi(this).PixelsPerDip);
            text.MaxTextWidth = Math.Max(1, ActualWidth - Pad);
            text.MaxLineCount = 1;
            text.Trimming = TextTrimming.CharacterEllipsis;
            dc.DrawText(text, new Point((ActualWidth - text.Width) / 2, (ActualHeight - text.Height) / 2));
        }
    }
}

/// <summary>A nonactivating window keeps the HUD clickable above a click-through overlay.</summary>
public sealed class ScrollCaptureHUDPanel : Window
{
    public ScrollCaptureHUDView HudView { get; } = new();

    public ScrollCaptureHUDPanel()
    {
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.NoResize;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        Width = 300;
        Height = 36;
        Content = HudView;
        SourceInitialized += (_, _) =>
        {
            this.MakeToolWindow();
            this.MakeNonActivating();
            this.ExcludeFromCapture();
        };
    }

    /// <summary>Positions in y-down DIPs, using the work area to avoid the taskbar.</summary>
    public static Rect HudFrame(Size size, Rect selectionScreenRect, Rect screenFrame, Rect visibleFrame, double topInset = 0)
    {
        const double margin = 4, gap = 6;
        var selection = selectionScreenRect.IsEmpty ? new Rect(0, 0, 0, 0) : selectionScreenRect;
        double y = selection.Bottom + gap;
        double bottomLimit = visibleFrame.Bottom - size.Height - margin;
        if (y > bottomLimit) y = selection.Top - size.Height - gap;
        double topLimit = (topInset > 0 ? screenFrame.Top + topInset : visibleFrame.Top) + margin;
        y = Math.Min(Math.Max(y, topLimit), bottomLimit);
        double x = selection.Left + (selection.Width - size.Width) / 2;
        x = Math.Max(visibleFrame.Left + margin, Math.Min(x, visibleFrame.Right - size.Width - margin));
        return new Rect(x, y, size.Width, size.Height);
    }

    /// <summary>Positions the HUD using overlay-local DIPs.</summary>
    public void Position(Rect selectionRect, Window overlayWindow)
    {
        var screen = overlayWindow.Screen;
        Point origin = overlayWindow.PointToScreen(new Point());
        var selection = new Rect(origin.X + selectionRect.X * screen.Scale, origin.Y + selectionRect.Y * screen.Scale,
            selectionRect.Width * screen.Scale, selectionRect.Height * screen.Scale);
        Position(selection, screen);
    }

    /// <summary>Positions the HUD for a selection in global physical pixels.</summary>
    public void Position(Rect captureRect, ScreenInfo screen)
    {
        var frame = HudFrame(HudView.HudSize, screen.GlobalPixelToLocal(captureRect), screen.LocalBounds, screen.LocalWorkArea);
        this.SetPixelBounds(screen.LocalToGlobalPixel(frame).ToInt32Rect());
    }
}
