using System.Globalization;
using System.Windows.Controls;

namespace Winshot;

public partial class OverlayView
{
    private double zoomLevel = 1;
    private Point zoomAnchorCanvas;
    private Point zoomAnchorView;
    private double EffectiveZoom => IsInsideScrollView ? 1 : ZoomLevel;
    public virtual double MinZoom => IsEditorMode ? .1 : 1;
    public virtual double MaxZoom => 8;
    public double ZoomLevel { get => zoomLevel; set { zoomLevel = Math.Clamp(value, MinZoom, MaxZoom); UpdateZoomTransform(); } }
    public Point ZoomAnchorCanvas { get => zoomAnchorCanvas; set { zoomAnchorCanvas = value; UpdateZoomTransform(); } }
    public Point ZoomAnchorView { get => zoomAnchorView; set { zoomAnchorView = value; UpdateZoomTransform(); } }
    private TextBox? zoomField;
    private Button? zoomLabel;
    private DispatcherTimer? zoomLabelTimer;
    private Point? panStart;
    private Point panAnchor;
    private Point? selectionDragCropStart;
    private Rect cropPreviewRect;

    public Point CanvasToView(Point point) => IsInsideScrollView ? point : zoomAnchorView + (point - zoomAnchorCanvas) * zoomLevel;
    public Point ViewToCanvas(Point point) => IsInsideScrollView ? point : zoomAnchorCanvas + (point - zoomAnchorView) / zoomLevel;

    private Rect ToViewRect(Rect rect) => rect.IsEmpty ? rect : new Rect(CanvasToView(rect.TopLeft), CanvasToView(rect.BottomRight));
    private Rect ToCanvasRect(Rect rect) => rect.IsEmpty ? rect : new Rect(ViewToCanvas(rect.TopLeft), ViewToCanvas(rect.BottomRight));

    public void ApplyZoomTransform(DrawingContext context) => context.PushTransform(canvasTransform);

    public virtual void EditorZoom(double factor, Point cursorInWindow, bool animated = false) =>
        ZoomAt(ZoomLevel * factor, cursorInWindow);

    public virtual void ResetZoom()
    {
        zoomLevel = 1;
        zoomAnchorCanvas = zoomAnchorView = default;
        panStart = null;
        UpdateZoomTransform();
        HideZoomLabel();
    }

    public void ZoomAt(double zoom, Point anchor)
    {
        if (!double.IsFinite(zoom))
            return;
        double next = Math.Clamp(zoom, MinZoom, MaxZoom);
        if (Math.Abs(next - ZoomLevel) < 1e-9)
            return;

        zoomAnchorCanvas = ViewToCanvas(anchor);
        zoomAnchorView = anchor;
        zoomLevel = next;
        if (!IsEditorMode && next == 1)
            zoomAnchorCanvas = zoomAnchorView = default;
        UpdateZoomTransform();
        ShowZoomLabel();
    }

    private void UpdateZoomTransform()
    {
        var scale = EffectiveZoom;
        var origin = CanvasToView(default);
        canvasTransform.Matrix = new Matrix(scale, 0, 0, scale, origin.X, origin.Y);
        DrawZoomedBackground();
        DrawLive();
    }

    private void DrawZoomedBackground()
    {
        using var dc = visuals.ZoomedScreenshot.RenderOpen();
        if (EffectiveZoom == 1 && canvasTransform.Matrix.IsIdentity && CachedEffectsScreenshot == null
            || IsScrollCapturing || !HasArea(CaptureDrawRect)
            || (CachedEffectsScreenshot ?? ScreenshotImage) is not { } image)
            return;

        dc.PushClip(annotationClip);
        dc.PushTransform(canvasTransform);
        dc.DrawImage(image, CaptureDrawRect);
        dc.Pop();
        dc.Pop();
    }

    protected override void OnMouseWheel(MouseWheelEventArgs e)
    {
        base.OnMouseWheel(e);
        if (e.Handled || IsScrollCapturing || State != SelectionState.Selected)
            return;
        var factor = Math.Pow(1.125, e.Delta / 120.0);
        if (IsInsideScrollView)
            EditorZoom(factor, e.GetPosition(this), animated: true);
        else
            ZoomAt(ZoomLevel * factor, e.GetPosition(this));
        e.Handled = true;
    }

    protected override void OnManipulationStarting(ManipulationStartingEventArgs e)
    {
        base.OnManipulationStarting(e);
        if (State != SelectionState.Selected || IsScrollCapturing)
        {
            e.Cancel();
            return;
        }
        e.ManipulationContainer = this;
        e.Mode = ManipulationModes.Scale | ManipulationModes.Translate;
    }

    protected override void OnManipulationDelta(ManipulationDeltaEventArgs e)
    {
        base.OnManipulationDelta(e);
        var scale = e.DeltaManipulation.Scale;
        var factor = Math.Sqrt(scale.X * scale.Y);
        if (IsInsideScrollView)
            EditorZoom(factor, e.ManipulationOrigin);
        else
        {
            ZoomAt(ZoomLevel * factor, e.ManipulationOrigin);
            if (EffectiveZoom > 1)
            {
                zoomAnchorView += e.DeltaManipulation.Translation;
                UpdateZoomTransform();
            }
        }
        e.Handled = true;
    }

    private void EnableZoomLabel()
    {
        RenderOptions.SetBitmapScalingMode(visuals.ZoomedScreenshot, BitmapScalingMode.NearestNeighbor);
        zoomLabel = new Button
        {
            Padding = new Thickness(8, 2, 8, 2), FontFamily = UIFonts.Monospaced, FontSize = 11,
            Background = ToolbarLayout.BgColor.ToBrush(), Foreground = ToolbarLayout.IconColor.ToBrush(),
            BorderThickness = new Thickness(0), Visibility = Visibility.Collapsed
        };
        zoomLabel.Click += (_, _) => EditZoomLabel();
        chrome.Children.Add(zoomLabel);
        zoomField = new TextBox
        {
            Width = 64, Padding = new Thickness(4, 2, 4, 2), FontFamily = UIFonts.Monospaced, FontSize = 11,
            Visibility = Visibility.Collapsed, HorizontalContentAlignment = HorizontalAlignment.Center
        };
        zoomField.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter)
            {
                EndZoomEditing(apply: true);
                e.Handled = true;
            }
            else if (e.Key == Key.Escape)
            {
                EndZoomEditing(apply: false);
                e.Handled = true;
            }
        };
        zoomField.LostKeyboardFocus += (_, _) =>
        {
            if (zoomField.IsVisible)
                EndZoomEditing(apply: true);
        };
        chrome.Children.Add(zoomField);
        zoomLabelTimer = new DispatcherTimer();
        zoomLabelTimer.Interval = TimeSpan.FromSeconds(1.5);
        zoomLabelTimer.Tick += (_, _) => HideZoomLabel();
    }

    private void ShowZoomLabel()
    {
        if (zoomLabel == null || zoomLabelTimer == null || !HasArea(SelectionRect))
            return;

        zoomLabel.Visibility = Visibility.Visible;
        zoomLabel.BeginAnimation(OpacityProperty, null);
        zoomLabel.Opacity = 1;
        zoomLabel.Content = ZoomLevel.ToString("P0", CultureInfo.CurrentCulture);
        zoomLabel.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        double width = zoomLabel.DesiredSize.Width, height = zoomLabel.DesiredSize.Height;
        double x = Math.Max(4, Math.Min(SelectionRect.Right - width - 8, Bounds.Right - width - 4));
        double y = Math.Max(4, Math.Min(SelectionRect.Top + 8, Bounds.Bottom - height - 4));
        SetLeft(zoomLabel, x);
        SetTop(zoomLabel, y);
        zoomLabelTimer.Stop();
        zoomLabelTimer.Start();
    }

    private void EditZoomLabel()
    {
        if (zoomLabel == null || zoomField == null)
            return;
        zoomLabelTimer?.Stop();
        zoomLabel.Visibility = Visibility.Collapsed;
        SetLeft(zoomField, Math.Max(4, GetLeft(zoomLabel) - 10));
        SetTop(zoomField, GetTop(zoomLabel));
        zoomField.Text = ZoomLevel.ToString("P0", CultureInfo.CurrentCulture);
        zoomField.Visibility = Visibility.Visible;
        zoomField.Focus();
        zoomField.SelectAll();
    }

    private void EndZoomEditing(bool apply)
    {
        if (zoomField == null)
            return;
        var text = zoomField.Text.TrimEnd(' ', '%');
        zoomField.Visibility = Visibility.Collapsed;
        if (apply && double.TryParse(text, NumberStyles.Float, CultureInfo.CurrentCulture, out double percent))
            ZoomAt(percent / 100, Center(SelectionRect));
        Focus();
        ShowZoomLabel();
    }

    private void HideZoomLabel()
    {
        zoomLabelTimer?.Stop();
        if (zoomLabel == null || zoomLabel.Visibility != Visibility.Visible)
            return;
        var animation = new System.Windows.Media.Animation.DoubleAnimation(1, 0, TimeSpan.FromMilliseconds(180));
        animation.Completed += (_, _) =>
        {
            if (zoomLabel.Opacity == 0)
                zoomLabel.Visibility = Visibility.Collapsed;
        };
        zoomLabel.BeginAnimation(OpacityProperty, animation);
    }
}
