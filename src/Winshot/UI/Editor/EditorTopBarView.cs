using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Shell;

namespace Winshot;

public class EditorTopBarView : DockPanel
{
    internal const double BarHeight = 32;
    internal EditorCaptionButtons CaptionButtons { get; } = new(BarHeight);
    private readonly TextBlock sizeLabel = EditorWindowChrome.Label("", 11, Colors.White, 500, mono: true);
    private readonly TextBlock zoomLabel = EditorWindowChrome.Label("100% ▾", 11, Colors.White, 500, mono: true);
    private readonly Button doneButton;
    private readonly Button zoomButton;
    private readonly Border border = new() { Height = .5 };
    private readonly List<SymbolIcon> toolIcons = [];
    private IDisposable? colorsObserver;
    public OverlayView? OverlayView { get; set; }
    public CenteringClipView? ClipView { get; set; }
    public EditorDragHandleView DragHandle { get; } = new();
    public Action? OnDone { get; set; }
    public Action? OnSaveProject { get; set; }

    public EditorTopBarView()
    {
        Height = BarHeight;
        Cursor = Cursors.Arrow;
        LastChildFill = true;
        var left = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var right = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new(0, 0, 12, 0) };
        SetDock(CaptionButtons, Dock.Right);
        Children.Add(CaptionButtons);
        SetDock(border, Dock.Bottom);
        Children.Add(border);

        doneButton = EditorWindowChrome.Button(EditorWindowChrome.Label(L("Done"), 12, ToolbarLayout.AccentColor, 600), () => OnDone?.Invoke(), radius: 4);
        doneButton.Margin = new Thickness(0, 0, 12, 0);
        doneButton.Padding = new Thickness(8, 3, 8, 3);
        HideDoneButton();
        WindowChrome.SetIsHitTestVisibleInChrome(doneButton, true);
        WindowChrome.SetIsHitTestVisibleInChrome(DragHandle, true);
        right.Children.Add(doneButton);
        right.Children.Add(DragHandle);
        zoomButton = EditorWindowChrome.Button(zoomLabel, ShowZoomMenu, radius: 4);
        zoomButton.Height = 22;
        zoomButton.Margin = new Thickness(10, 0, 0, 0);
        WindowChrome.SetIsHitTestVisibleInChrome(zoomButton, true);
        right.Children.Add(zoomButton);
        SetDock(right, Dock.Right);
        Children.Add(right);

        sizeLabel.Margin = new Thickness(12, 0, 0, 0);
        left.Children.Add(sizeLabel);
        AddTool(left, "crop", L("Crop"), CropClicked, 16);
        AddTool(left, "arrow.left.and.right.righttriangle.left.righttriangle.right", L("Flip Horizontal"), () => OverlayView?.FlipImageHorizontally(), 4);
        AddTool(left, "arrow.up.and.down.righttriangle.up.righttriangle.down", L("Flip Vertical"), () => OverlayView?.FlipImageVertically(), 4);
        AddTool(left, "rectangle.badge.plus", L("Add Capture"), () => OverlayView?.OverlayDelegate?.OverlayViewDidRequestAddCapture(), 12);
        AddTool(left, "square.and.arrow.down.on.square", L("Save as Editable Project (⇧⌘S)"), () =>
        {
            OverlayView?.CommitTextFieldIfNeeded();
            OnSaveProject?.Invoke();
        }, 12);
        Children.Add(left);

        ApplyHudColors();
        Loaded += (_, _) =>
        {
            ApplyHudColors();
            colorsObserver ??= AppNotifications.Observe(ToolbarNotifications.ToolbarColorsDidChange, _ => ApplyHudColors());
        };
        Unloaded += (_, _) =>
        {
            colorsObserver?.Dispose();
            colorsObserver = null;
        };
    }

    private void AddTool(Panel parent, string symbol, string toolTip, Action action, double leading)
    {
        var icon = EditorWindowChrome.Icon(symbol, 13, Colors.White);
        toolIcons.Add(icon);
        var button = EditorWindowChrome.Button(icon, action, 24, 22, 4);
        button.Margin = new Thickness(leading, 0, 0, 0);
        button.ToolTip = toolTip;
        AutomationProperties.SetName(button, toolTip);
        WindowChrome.SetIsHitTestVisibleInChrome(button, true);
        parent.Children.Add(button);
    }

    private void ApplyHudColors()
    {
        Background = ToolbarLayout.BgColor.ToBrush();
        CaptionButtons.SetDark(!ToolbarLayout.UsesLightPalette);
        border.Background = ColorExtensions.White(ToolbarLayout.UsesLightPalette ? .82 : .25, 1).ToBrush();
        var secondary = ToolbarLayout.IconColor.WithAlpha(.45).ToBrush();
        sizeLabel.Foreground = secondary;
        zoomLabel.Foreground = secondary;
        var icon = ToolbarLayout.IconColor.WithAlpha(.85).ToBrush();
        foreach (var item in toolIcons) item.Foreground = icon;
        ((TextBlock)doneButton.Content).Foreground = ToolbarLayout.AccentColor.ToBrush();
        DragHandle.InvalidateVisual();
    }

    public void UpdateSizeLabel(int width, int height) => sizeLabel.Text = $"{width} × {height}";
    public void UpdateZoom(double magnification)
    {
        zoomLabel.Text = $"{(int)(magnification * 100)}% ▾";
        AutomationProperties.SetName(zoomButton, zoomLabel.Text);
    }

    public void ShowDoneButton() => doneButton.Visibility = Visibility.Visible;
    public void HideDoneButton() => doneButton.Visibility = Visibility.Collapsed;

    private void CropClicked()
    {
        if (OverlayView is not { } view) return;
        view.CurrentTool = view.CurrentTool == AnnotationTool.Crop ? AnnotationTool.Arrow : AnnotationTool.Crop;
        view.RebuildToolbarLayout();
        view.InvalidateVisual();
    }

    private void ShowZoomMenu()
    {
        if (ClipView is not { } clip || Window.GetWindow(this) is not { } window) return;
        var items = new List<NativeMenuItem>
        {
            new(L("Zoom In"), () => clip.SetMagnification(clip.Magnification * 1.25)) { Shortcut = "Ctrl++" },
            new(L("Zoom Out"), () => clip.SetMagnification(clip.Magnification / 1.25)) { Shortcut = "Ctrl+-" },
            NativeMenuItem.Separator(),
            new(L("Fit Canvas"), () => clip.FitCanvas()) { Shortcut = "Ctrl+1" },
            NativeMenuItem.Separator()
        };
        foreach (var preset in new[] { .5, 1.0, 2.0 })
        {
            items.Add(new NativeMenuItem($"{preset:P0}".Replace(" ", ""), () => clip.SetMagnification(preset))
            {
                IsChecked = Math.Abs(clip.Magnification - preset) < .01,
                Shortcut = preset == 1 ? "Ctrl+0" : null
            });
        }
        NativeMenu.Show(items, zoomButton.PointToScreen(new Point(0, -2)), window.Handle, alignBottom: true);
    }
}
