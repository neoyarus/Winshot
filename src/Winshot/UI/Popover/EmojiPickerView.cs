using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public class EmojiPickerView : Canvas
{
    private const int Cols = 8;
    private const int ScrollRows = 7;
    private const double CellSize = 32;
    private const double Pad = 8;
    private const double SearchHeight = 24;
    private const double TabHeight = 30;
    private const double TabY = Pad + SearchHeight + 6;
    private const double GridY = TabY + TabHeight + 4;
    private const double PickerWidth = 2 * Pad + Cols * CellSize;
    internal static readonly FontFamily EmojiFont = new("Segoe UI Emoji");

    private readonly IReadOnlyList<(string Icon, IReadOnlyList<string> Emojis)> categories;
    private readonly Func<string, IEnumerable<string>> searchCatalog;
    private readonly TextBox searchField;
    private readonly Button clear;
    private readonly ScrollViewer scroll;
    private readonly EmojiGridView grid;
    private readonly List<Button> tabs = [];
    private int categoryIndex;
    private bool ignoringSearch;

    public EmojiPickerView() : this(StampEmojis.Categories.Select(category =>
        (category.Icon, (IReadOnlyList<string>)category.Emojis)).ToArray(),
        text => (text.Length == 0 ? EmojiCatalog.All : EmojiCatalog.Search(text)).Select(entry => entry.Emoji))
    {
    }

    internal EmojiPickerView(IReadOnlyList<(string Icon, IReadOnlyList<string> Emojis)> categories,
        Func<string, IEnumerable<string>> searchCatalog)
    {
        this.categories = categories;
        this.searchCatalog = searchCatalog;
        Width = PickerWidth;
        Cursor = Cursors.Arrow;

        searchField = MacControls.TextField(placeholder: L("Search emoji"));
        searchField.FontSize = 12;
        searchField.Padding = new Thickness(21, 0, 22, 0);
        AutomationProperties.SetName(searchField, L("Search emoji"));
        MacControls.Place(this, searchField, Pad, Pad, Width - 2 * Pad, SearchHeight);
        var magnifier = MacControls.Icon("magnifyingglass", 11);
        magnifier.Opacity = 0.55;
        magnifier.IsHitTestVisible = false;
        MacControls.Place(this, magnifier, Pad + 4, Pad, 14, SearchHeight);

        clear = MacControls.Button(MacControls.Icon("xmark.circle.fill", 12), _ =>
        {
            searchField.Clear();
            searchField.Focus();
        }, bordered: false);
        AutomationProperties.SetName(clear, L("Clear"));
        clear.Padding = new Thickness(0);
        clear.Visibility = Visibility.Collapsed;
        MacControls.Place(this, clear, Width - Pad - 22, Pad + 2, 19, 20);

        grid = new EmojiGridView { Cols = Cols, CellSize = CellSize, OnSelect = Select };
        scroll = new ScrollViewer
        {
            Content = grid,
            Style = MacControls.OverlayScrollStyle,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            PanningMode = PanningMode.VerticalOnly,
        };
        MacControls.Theme(scroll);
        MacControls.Place(this, scroll, Pad - grid.Inset, GridY, Cols * CellSize + 2 * grid.Inset);
        double tabWidth = (Width - 2 * Pad) / (AllIndex + 1);
        for (int i = 0; i <= AllIndex; i++)
        {
            int index = i;
            bool isAll = index == AllIndex;
            var label = isAll ? L("All") : categories[index].Icon;
            FrameworkElement content = isAll ? MacControls.Label(label, 12, weight: 600) : CreateEmoji(label, 16);
            var tab = MacControls.Button(content, _ => ShowCategory(index), bordered: false);
            tab.Padding = new Thickness(0);
            AutomationProperties.SetName(tab, label);
            tabs.Add(tab);
            MacControls.Place(this, tab, Pad + tabWidth * i + 2, TabY + 2, tabWidth - 4, TabHeight - 4);
        }

        searchField.TextChanged += (_, _) =>
        {
            clear.Visibility = searchField.Text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
            if (!ignoringSearch) UpdateSearch(searchField.Text);
        };
        searchField.KeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter && IsSearching && grid.Emojis.Count > 0)
            {
                e.Handled = true;
                Select(grid.Emojis[0]);
            }
            else if (e.Key == Key.Escape && searchField.Text.Length != 0)
            {
                searchField.Clear();
                e.Handled = true;
            }
        };
        ShowCategory(0);
        MacControls.ObserveColors(this, () => { RefreshTabs(); InvalidateVisual(); });
    }

    public Action<string>? OnSelectEmoji { get; set; }
    public int AllIndex => categories.Count;
    public Size PreferredSize => new(Width, Height);
    public IReadOnlyList<string> ShownEmoji => grid.Emojis;
    private bool IsSearching => !string.IsNullOrWhiteSpace(searchField.Text);

    public void ShowCategory(int index)
    {
        if (index < 0 || index > AllIndex) return;
        categoryIndex = index;
        if (searchField.Text.Length > 0)
        {
            ignoringSearch = true;
            searchField.Clear();
            ignoringSearch = false;
        }
        SetGrid(index == AllIndex ? searchCatalog("").ToArray() : categories[index].Emojis,
            index == AllIndex ? ScrollRows : null);
    }

    public void ApplySearch(string text)
    {
        if (searchField.Text != text) searchField.Text = text;
        else UpdateSearch(text);
    }

    private void UpdateSearch(string text)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            SetGrid(categoryIndex == AllIndex ? searchCatalog("").ToArray() : categories[categoryIndex].Emojis,
                categoryIndex == AllIndex ? ScrollRows : null);
            return;
        }
        SetGrid(searchCatalog(text).ToArray(), ScrollRows, 2);
    }

    private void SetGrid(IReadOnlyList<string> emojis, int? cap, int minimumRows = 1)
    {
        grid.Emojis = emojis;
        int rows = Math.Max(minimumRows, (emojis.Count + Cols - 1) / Cols);
        grid.Width = scroll.Width;
        grid.Height = rows * CellSize;
        scroll.Height = Math.Min(rows, cap ?? rows) * CellSize;
        Height = GridY + scroll.Height + Pad;
        scroll.ScrollToTop();
        RefreshTabs();
        PopoverHelper.Resize(this, PreferredSize);
    }

    private void RefreshTabs()
    {
        for (int i = 0; i < tabs.Count; i++)
            tabs[i].Background = !IsSearching && i == categoryIndex
                ? MacControls.Brush(ToolbarLayout.AccentColor.WithAlpha(0.3)) : Brushes.Transparent;
    }

    private void Select(string emoji)
    {
        OnSelectEmoji?.Invoke(emoji);
        PopoverHelper.Dismiss();
    }

    internal static FrameworkElement CreateEmoji(string emoji, double size) => new EmojiGlyph(emoji, size);

    internal static void DrawEmoji(DrawingContext dc, string emoji, double size, Rect bounds, Visual visual)
    {
        var tint = ToolbarLayout.IconColor;
        if (ToolbarEmoji.Image(emoji, size, tint) is { } bitmap)
        {
            var extent = ToolbarEmoji.Extent(size);
            dc.DrawImage(bitmap, new Rect(bounds.X + (bounds.Width - extent) / 2,
                bounds.Y + (bounds.Height - extent) / 2, extent, extent));
        }
        else
        {
            MacControls.DrawText(dc, emoji, bounds, size, tint, alignment: TextAlignment.Center, family: EmojiFont, visual: visual);
        }
    }

    private sealed class EmojiGlyph : FrameworkElement
    {
        private readonly string emoji;
        private readonly double size;

        public EmojiGlyph(string emoji, double size)
        {
            this.emoji = emoji;
            this.size = size;
            IsHitTestVisible = false;
            MacControls.ObserveColors(this, InvalidateVisual);
        }

        protected override Size MeasureOverride(Size availableSize) => new(size + 2, size + 2);
        protected override void OnRender(DrawingContext dc) => DrawEmoji(dc, emoji, size, new Rect(RenderSize), this);
    }

    protected override void OnRender(DrawingContext dc) =>
        dc.DrawRectangle(MacControls.Brush(ToolbarLayout.IconColor.WithAlpha(0.08)), null,
            new Rect(Pad, TabY + TabHeight + 0.5, Width - Pad * 2, 0.5));
}

public sealed class EmojiGridView : FrameworkElement
{
    private IReadOnlyList<string> emojis = [];
    private ScrollViewer? scroll;

    public EmojiGridView()
    {
        Loaded += (_, _) =>
        {
            if (TemplatedParent is ScrollViewer templated) scroll = templated;
            for (DependencyObject? ancestor = VisualTreeHelper.GetParent(this); scroll == null && ancestor != null;
                 ancestor = VisualTreeHelper.GetParent(ancestor))
                scroll = ancestor as ScrollViewer;
            if (scroll != null) scroll.ScrollChanged += OnScrollChanged;
            InvalidateVisual();
        };
        Unloaded += (_, _) =>
        {
            if (scroll != null) scroll.ScrollChanged -= OnScrollChanged;
            scroll = null;
        };
        MacControls.ObserveColors(this, InvalidateVisual);
    }

    public IReadOnlyList<string> Emojis { get => emojis; set { emojis = value; InvalidateVisual(); } }
    public int Cols { get; set; } = 8;
    public double CellSize { get; set; } = 32;
    public double Inset => 4;
    public Action<string>? OnSelect { get; set; }

    public Rect CellRect(int index) =>
        new(Inset + index % Cols * CellSize, index / Cols * CellSize, CellSize, CellSize);

    public int? Index(Point at)
    {
        double x = at.X - Inset;
        if (x < 0 || at.Y < 0 || x >= Cols * CellSize) return null;
        int index = (int)(at.Y / CellSize) * Cols + (int)(x / CellSize);
        return index < emojis.Count ? index : null;
    }

    private void OnScrollChanged(object sender, ScrollChangedEventArgs e) => InvalidateVisual();

    protected override void OnRender(DrawingContext dc)
    {
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        double top = scroll?.VerticalOffset ?? 0;
        double viewport = scroll?.ViewportHeight ?? 224;
        if (viewport <= 0) viewport = 224;
        int start = Math.Max(0, (int)(top / CellSize) * Cols);
        int end = Math.Min(emojis.Count, ((int)Math.Ceiling((top + viewport) / CellSize) + 1) * Cols);
        for (int i = start; i < end; i++)
            EmojiPickerView.DrawEmoji(dc, emojis[i], 22, CellRect(i), this);
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        if (Index(e.GetPosition(this)) is not { } index) return;
        e.Handled = true;
        OnSelect?.Invoke(emojis[index]);
    }
}
