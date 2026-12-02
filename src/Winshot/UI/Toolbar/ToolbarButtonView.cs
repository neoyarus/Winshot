using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;

namespace Winshot;

public class ToolbarButtonView : FrameworkElement
{
    public const double Size = 32;
    private const double Radius = 6;
    private static readonly Rect IconRect = new(9, 9, 14, 14);
    private static readonly Rect CustomRect = new(8, 8, 16, 16);
    private bool hovered;
    private bool pressed;
    private bool isOn;
    private bool hasContextMenu;
    private float micLevel;
    private Color? tintColor;
    private Color? selectedTintColor;
    private Color? swatchColor;
    private string? sfSymbol;
    private Point? suppressHoverStartPoint;
    private bool forwardingDrag;

    public ToolbarButtonView(ToolbarButtonAction action, string? sfSymbol, string tooltip)
    {
        Action = action;
        SfSymbol = sfSymbol;
        TooltipText = tooltip;
        Cursor = Cursors.Arrow;
        Focusable = true;
        MacControls.ObserveColors(this, InvalidateVisual);
    }

    public ToolbarButtonAction Action { get; set; }
    public string? SfSymbol { get => sfSymbol; set { sfSymbol = value; InvalidateVisual(); } }
    public bool IsOn { get => isOn; set { isOn = value; InvalidateVisual(); } }
    public bool IsPressed { get => pressed; set { pressed = value; InvalidateVisual(); } }
    public bool HasContextMenu { get => hasContextMenu; set { hasContextMenu = value; InvalidateVisual(); } }
    public Color TintColor { get => tintColor ?? ToolbarLayout.IconColor; set { tintColor = value; InvalidateVisual(); } }
    public Color? SelectedTintColor { get => selectedTintColor; set { selectedTintColor = value; InvalidateVisual(); } }
    public Color? SwatchColor { get => swatchColor; set { swatchColor = value; InvalidateVisual(); } }
    public float MicLevel
    {
        get => micLevel;
        set
        {
            float previous = micLevel;
            micLevel = float.IsFinite(value) ? Math.Clamp(value, 0, 1) : 0;
            if (Math.Abs(previous - micLevel) > 0.005f || (previous > 0) != (micLevel > 0))
                InvalidateVisual();
        }
    }

    public string TooltipText
    {
        get => ToolTip as string ?? "";
        set
        {
            ToolTip = string.IsNullOrEmpty(value) ? null : value;
            AutomationProperties.SetName(this, value);
        }
    }

    public Action<ToolbarButtonAction>? OnClick { get; set; }
    public new Action<ToolbarButtonAction>? OnMouseDown { get; set; }
    public Action<ToolbarButtonAction, ToolbarButtonView>? OnRightClick { get; set; }
    public Action<ToolbarButtonAction, bool>? OnHover { get; set; }
    public UIElement? DragForwardTarget { get; set; }

    public void Configure(ToolbarButton data)
    {
        if (Action != data.Action) SetHovered(false);
        Action = data.Action;
        isOn = data.IsSelected;
        tintColor = data.TintColor == ToolbarLayout.IconColor ? null : data.TintColor;
        selectedTintColor = data.SelectedTintColor;
        swatchColor = data.BgColor;
        sfSymbol = data.SfSymbol;
        TooltipText = data.Tooltip;
        hasContextMenu = data.HasContextMenu;
        if (Action != ToolbarButtonAction.MicAudio) micLevel = 0;
        OnMouseDown = null;
        DragForwardTarget = null;
        forwardingDrag = false;
        pressed = false;
        InvalidateVisual();
    }

    protected override Size MeasureOverride(Size availableSize) => new(Size, Size);

    protected override void OnRender(DrawingContext dc)
    {
        var bounds = new Rect(RenderSize);
        var icon = ToolbarLayout.IconColor;
        var accent = ToolbarLayout.AccentColor;
        var fill = pressed ? accent.WithAlpha(0.6) : isOn ? accent :
            hovered ? icon.WithAlpha(0.12) : Colors.Transparent;
        dc.DrawRoundedRectangle(MacControls.Brush(fill), null, bounds, Radius, Radius);

        if (micLevel > 0.001)
        {
            dc.PushClip(new RectangleGeometry(bounds, Radius, Radius));
            var height = bounds.Height * micLevel;
            dc.DrawRectangle(MacControls.Brush(MacColors.SystemGreen.WithAlpha(0.45)), null,
                new Rect(0, bounds.Bottom - height, bounds.Width, height));
            dc.Pop();
        }

        if (swatchColor is { } swatch)
        {
            var rect = bounds;
            rect.Inflate(-6, -6);
            dc.DrawRoundedRectangle(MacControls.Brush(swatch), MacControls.Pen(icon.WithAlpha(0.4), 0.5), rect, 4, 4);
            return;
        }

        var tint = isOn ? selectedTintColor ?? icon : TintColor;
        switch (sfSymbol)
        {
            case "_custom.text":
                MacControls.DrawText(dc, "Aa", CustomRect, 14, tint, 600, TextAlignment.Center, visual: this);
                break;
            case "_custom.checkerboard":
                dc.PushClip(new RectangleGeometry(CustomRect, 3, 3));
                for (int y = 0; y < 4; y++)
                for (int x = 0; x < 4; x++)
                    dc.DrawRectangle(MacControls.Brush((x + y) % 2 == 1 ? tint : tint.WithAlpha(0.35)),
                        null, new Rect(8 + x * 4, 8 + y * 4, 4, 4));
                dc.Pop();
                break;
            case { } symbol:
                SymbolIcons.Draw(dc, symbol, IconRect, MacControls.Brush(tint));
                break;
            default:
                return;
        }

        if (hasContextMenu)
        {
            double x = bounds.Right - 3, y = bounds.Bottom - 3;
            dc.DrawGeometry(MacControls.Brush(icon.WithAlpha(0.4)), null,
                MacControls.Polygon(new(x - 4, y), new(x, y), new(x, y - 4)));
        }
    }

    public void SetHovered(bool value)
    {
        if (hovered == value) return;
        hovered = value;
        InvalidateVisual();
        OnHover?.Invoke(Action, value);
    }

    public void ClearInteractionState(bool suppressHoverUntilMouseMoved = false, bool clearPressed = true)
    {
        suppressHoverStartPoint = suppressHoverUntilMouseMoved ? Mouse.GetPosition(this) : null;
        forwardingDrag = false;
        if (clearPressed)
        {
            IsPressed = false;
            if (IsMouseCaptured) ReleaseMouseCapture();
        }
        SetHovered(false);
    }

    private void UpdateHover(Point point)
    {
        if (VisualTreeHelper.GetParent(this) is ToolbarStripView strip && strip.SuppressesHover)
        {
            SetHovered(false);
            return;
        }

        if (suppressHoverStartPoint is { } start)
        {
            if ((point - start).LengthSquared < 9) return;
            suppressHoverStartPoint = null;
        }

        bool inside = new Rect(RenderSize).Contains(point);
        if (inside && VisualTreeHelper.GetParent(this) is ToolbarStripView parent)
            parent.ClearHover(this);
        SetHovered(inside);
    }

    protected override void OnMouseEnter(MouseEventArgs e) => UpdateHover(e.GetPosition(this));

    protected override void OnMouseLeave(MouseEventArgs e)
    {
        suppressHoverStartPoint = null;
        SetHovered(false);
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        if (forwardingDrag && DragForwardTarget is { } target)
        {
            target.RaiseEvent(new MouseEventArgs(e.MouseDevice, e.Timestamp) { RoutedEvent = Mouse.MouseMoveEvent });
            e.Handled = true;
            return;
        }
        UpdateHover(e.GetPosition(this));
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        IsPressed = true;
        CaptureMouse();
        OnMouseDown?.Invoke(Action);
        forwardingDrag = DragForwardTarget is not null;
        e.Handled = true;
    }

    protected override void OnLostMouseCapture(MouseEventArgs e)
    {
        if (!IsMouseCaptured) IsPressed = false;
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        bool wasPressed = IsPressed;
        var target = forwardingDrag ? DragForwardTarget : null;
        forwardingDrag = false;
        IsPressed = false;
        if (IsMouseCaptured) ReleaseMouseCapture();
        e.Handled = true;
        if (target != null)
            target.RaiseEvent(new MouseButtonEventArgs(e.MouseDevice, e.Timestamp, e.ChangedButton)
                { RoutedEvent = Mouse.MouseUpEvent });
        else if (wasPressed && new Rect(RenderSize).Contains(e.GetPosition(this)))
            OnClick?.Invoke(Action);
    }

    protected override void OnMouseRightButtonDown(MouseButtonEventArgs e)
    {
        e.Handled = true;
        OnRightClick?.Invoke(Action, this);
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        if (e.Key is not (Key.Space or Key.Enter)) return;
        e.Handled = true;
        if (!e.IsRepeat) OnClick?.Invoke(Action);
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new ButtonPeer(this);

    private sealed class ButtonPeer(ToolbarButtonView owner) : FrameworkElementAutomationPeer(owner), IInvokeProvider
    {
        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.Button;
        public override object? GetPattern(PatternInterface patternInterface) =>
            patternInterface == PatternInterface.Invoke ? this : base.GetPattern(patternInterface);

        public void Invoke()
        {
            if (!IsEnabled()) throw new ElementNotEnabledException();
            owner.Dispatcher.BeginInvoke(() => owner.OnClick?.Invoke(owner.Action));
        }
    }
}
