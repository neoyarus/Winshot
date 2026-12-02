using System.Windows.Controls;

namespace Winshot;

public class ToolbarStripView : Panel
{
    public enum Orientation { Horizontal, Vertical }

    private const double Padding = 4;
    private const double Spacing = 2;
    private readonly List<ToolbarButtonView> buttonViews = [];
    private readonly Orientation orientation;
    private bool suppressesHover;

    public ToolbarStripView(Orientation orientation)
    {
        this.orientation = orientation;
        Cursor = Cursors.Arrow;
        MacControls.ObserveColors(this, InvalidateVisual);
    }

    public ToolbarStripView(System.Windows.Controls.Orientation orientation)
        : this(orientation == System.Windows.Controls.Orientation.Horizontal ? Orientation.Horizontal : Orientation.Vertical) { }

    public Orientation StripOrientation => orientation;
    public IReadOnlyList<ToolbarButtonView> ButtonViews => buttonViews;
    public bool PassesThrough { get; set; }
    public bool SuppressesHover
    {
        get => suppressesHover;
        set
        {
            suppressesHover = value;
            if (value)
                foreach (var button in buttonViews) button.SetHovered(false);
        }
    }

    public Action<ToolbarButtonAction>? OnClick { get; set; }
    public Action<ToolbarButtonAction, ToolbarButtonView>? OnRightClick { get; set; }
    public Action<ToolbarButtonAction, bool>? OnHover { get; set; }

    public Size PreferredSize
    {
        get
        {
            int count = buttonViews.Count;
            if (count == 0) return new Size();
            double cross = ToolbarButtonView.Size + 2 * Padding;
            double length = count * ToolbarButtonView.Size + (count - 1) * Spacing + 2 * Padding;
            return orientation == Orientation.Horizontal ? new Size(length, cross) : new Size(cross, length);
        }
    }

    public void SetButtons(IReadOnlyList<ToolbarButton> buttons)
    {
        while (buttonViews.Count > buttons.Count)
        {
            var last = buttonViews[^1];
            last.ClearInteractionState();
            Children.Remove(last);
            buttonViews.RemoveAt(buttonViews.Count - 1);
        }
        for (int i = buttonViews.Count; i < buttons.Count; i++)
        {
            var data = buttons[i];
            var view = new ToolbarButtonView(data.Action, data.SfSymbol, data.Tooltip)
            {
                OnClick = action => OnClick?.Invoke(action),
                OnRightClick = (action, anchor) => OnRightClick?.Invoke(action, anchor),
                OnHover = (action, hover) => OnHover?.Invoke(action, hover)
            };
            buttonViews.Add(view);
            Children.Add(view);
        }
        UpdateState(buttons);
        InvalidateMeasure();
    }

    public void UpdateState(IReadOnlyList<ToolbarButton> buttons)
    {
        for (int i = 0; i < Math.Min(buttons.Count, buttonViews.Count); i++)
            buttonViews[i].Configure(buttons[i]);
    }

    public void ClearHover(ToolbarButtonView? except = null)
    {
        if (SuppressesHover) return;
        foreach (var button in buttonViews)
            if (button != except) button.SetHovered(false);
    }

    public void ClearInteractionState(bool suppressHoverUntilMouseMoved = false, bool clearPressed = true)
    {
        foreach (var button in buttonViews)
            button.ClearInteractionState(suppressHoverUntilMouseMoved, clearPressed);
    }

    protected override Size MeasureOverride(Size availableSize)
    {
        foreach (var button in buttonViews)
            button.Measure(new Size(ToolbarButtonView.Size, ToolbarButtonView.Size));
        return PreferredSize;
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        for (int i = 0; i < buttonViews.Count; i++)
        {
            double offset = Padding + i * (ToolbarButtonView.Size + Spacing);
            buttonViews[i].Arrange(new Rect(orientation == Orientation.Horizontal ? offset : Padding,
                orientation == Orientation.Horizontal ? Padding : offset, ToolbarButtonView.Size, ToolbarButtonView.Size));
        }
        return finalSize;
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (buttonViews.Count == 0) return;
        dc.DrawRoundedRectangle(MacControls.Brush(ToolbarLayout.BgColor), null, new Rect(RenderSize),
            ToolbarLayout.CornerRadius, ToolbarLayout.CornerRadius);
    }

    protected override HitTestResult? HitTestCore(PointHitTestParameters hitTestParameters) =>
        PassesThrough ? null : base.HitTestCore(hitTestParameters);

    protected override void OnMouseLeave(MouseEventArgs e) => ClearInteractionState(clearPressed: !SuppressesHover);
    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e) => e.Handled = true;
    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e) => e.Handled = true;
}
