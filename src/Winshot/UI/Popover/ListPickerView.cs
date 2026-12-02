using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public class ListPickerView : StackPanel
{
    public sealed record Item(string Title, bool IsSelected, ImageSource? Icon = null, bool IsEnabled = true,
        string? Subtitle = null)
    {
        public string Key { get; init; } = Title;
        public Item(string key, string title, bool isSelected) : this(title, isSelected) => Key = key;
    }

    private const double RowHeight = 28;
    private const double Pad = 6;
    private IReadOnlyList<Item> items = [];

    public ListPickerView()
    {
        Margin = new Thickness(0);
        Cursor = Cursors.Arrow;
    }

    public IReadOnlyList<Item> Items
    {
        get => items;
        set
        {
            items = value;
            RebuildRows();
        }
    }

    public Action<string>? OnSelect { get; set; }
    public Action<int>? OnSelectIndex { get; set; }

    public void SetItems(IReadOnlyList<Item> value) => Items = value;

    public Size PreferredSize
    {
        get
        {
            double width = 100;
            foreach (var item in items)
                width = Math.Max(width, MacControls.Format(item.Title, this, 13, Colors.Black).Width);
            return new Size(Math.Ceiling(width + 44), items.Count * RowHeight + 2 * Pad);
        }
    }

    private void RebuildRows()
    {
        Children.Clear();
        for (int i = 0; i < items.Count; i++)
        {
            int index = i;
            var item = items[i];
            var drawing = new Row(item);
            var button = MacControls.Button(drawing, _ =>
            {
                OnSelect?.Invoke(item.Key);
                OnSelectIndex?.Invoke(index);
            }, bordered: false);
            button.ClickMode = ClickMode.Press;
            button.Height = RowHeight;
            button.IsEnabled = item.IsEnabled;
            button.HorizontalContentAlignment = HorizontalAlignment.Stretch;
            button.VerticalContentAlignment = VerticalAlignment.Stretch;
            button.Padding = new Thickness(0);
            button.Template = new ControlTemplate(typeof(Button))
            {
                VisualTree = new FrameworkElementFactory(typeof(ContentPresenter))
            };
            button.Margin = new Thickness(0, i == 0 ? Pad : 0, 0, i == items.Count - 1 ? Pad : 0);
            AutomationProperties.SetName(button, item.Title);
            Children.Add(button);
        }
        MinWidth = 140;
        if (items.Count == 0) MinHeight = 2 * Pad;
        PopoverHelper.Resize(this, PreferredSize);
    }

    public void ScrollToSelected()
    {
        for (int i = 0; i < items.Count; i++)
        {
            if (!items[i].IsSelected) continue;
            var element = (FrameworkElement)Children[i];
            element.BringIntoView(new Rect(0, -RowHeight, element.ActualWidth, 3 * RowHeight));
            return;
        }
    }

    private sealed class Row : FrameworkElement
    {
        private readonly Item item;

        public Row(Item item)
        {
            this.item = item;
            MacControls.ObserveColors(this, InvalidateVisual);
        }

        protected override void OnMouseEnter(MouseEventArgs e) => InvalidateVisual();
        protected override void OnMouseLeave(MouseEventArgs e) => InvalidateVisual();

        protected override void OnRender(DrawingContext dc)
        {
            var icon = ToolbarLayout.IconColor;
            double alpha = item.IsEnabled ? 1 : 0.35;
            var background = IsMouseOver && item.IsEnabled ? icon.WithAlpha(0.1) : Colors.Transparent;
            dc.DrawRoundedRectangle(MacControls.Brush(background), null,
                new Rect(3, 1, Math.Max(0, ActualWidth - 6), Math.Max(0, ActualHeight - 2)), 4, 4);
            if (item.IsSelected)
                MacControls.DrawText(dc, "✓", new Rect(8, 0, 16, ActualHeight), 12,
                    ToolbarLayout.AccentColor.WithAlpha(alpha), 600, visual: this);
            var title = MacControls.Format(item.Title, this, 11, icon.WithAlpha((item.IsSelected ? 1 : 0.7) * alpha), 500);
            dc.DrawText(title, new Point(24, (ActualHeight - title.Height) / 2));
            if (item.Subtitle is { } subtitle)
                MacControls.DrawText(dc, subtitle, new Rect(28 + title.Width, 0, 0, ActualHeight), 9,
                    icon.WithAlpha(0.35 * alpha), visual: this);
        }
    }
}
