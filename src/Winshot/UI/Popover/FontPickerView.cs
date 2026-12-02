using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public class FontPickerView : ScrollViewer
{
    private const string SystemFamily = "System";
    private const double RowHeight = 26;
    private static readonly string[] PopularFonts =
    [
        SystemFamily, "Helvetica Neue", "Arial", "Georgia", "Times New Roman", "Courier New",
        "Menlo", "SF Mono", "Futura", "Avenir Next", "Gill Sans", "Palatino", "Verdana",
        "Trebuchet MS", "American Typewriter", "Marker Felt", "Chalkboard SE", "Comic Sans MS"
    ];
    private readonly ListBox fonts;
    private static readonly Lazy<IReadOnlyList<string>> Families = new(BuildFamilies);
    private const string Divider = "";

    public FontPickerView(string selectedFamily)
    {
        Width = PreferredSize.Width;
        Height = PreferredSize.Height;
        Focusable = false;
        Cursor = Cursors.Arrow;
        VerticalScrollBarVisibility = ScrollBarVisibility.Disabled;
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled;
        fonts = new ListBox
        {
            Background = Brushes.Transparent,
            BorderThickness = new Thickness(0),
            Padding = new Thickness(0, 4, 0, 4),
            ItemsSource = Families.Value,
            ItemContainerStyle = ItemStyle(),
            ItemTemplate = ItemTemplate(),
            SelectedItem = selectedFamily,
            Template = ListTemplate()
        };
        ScrollViewer.SetVerticalScrollBarVisibility(fonts, ScrollBarVisibility.Auto);
        fonts.SelectionChanged += (_, _) =>
        {
            if (fonts.SelectedItem is string { Length: > 0 } name) OnSelect?.Invoke(name);
        };
        MacControls.Theme(fonts);
        fonts.PreviewMouseLeftButtonDown += (_, e) =>
        {
            if (e.OriginalSource is not DependencyObject source || ItemsControl.ContainerFromElement(fonts, source) is not ListBoxItem item ||
                !item.IsSelected || item.DataContext is not string family || family.Length == 0) return;
            OnSelect?.Invoke(family);
            e.Handled = true;
        };
        Content = fonts;
    }

    public Action<string>? OnSelect { get; set; }
    public Size PreferredSize => new(210, 350);

    public new void ScrollToTop()
    {
        if (fonts.Template.FindName("Scroller", fonts) is ScrollViewer scroll)
            scroll.ScrollToTop();
    }

    private static IReadOnlyList<string> BuildFamilies()
    {
        var available = Fonts.SystemFontFamilies.Select(family => family.Source).ToHashSet(StringComparer.OrdinalIgnoreCase);
        return PopularFonts.Where(name => name == SystemFamily || available.Contains(name))
            .Append(Divider)
            .Concat(available.Except(PopularFonts, StringComparer.OrdinalIgnoreCase).Order(StringComparer.CurrentCultureIgnoreCase))
            .ToArray();
    }

    private static ControlTemplate ListTemplate()
    {
        var scroll = new FrameworkElementFactory(typeof(ScrollViewer), "Scroller");
        scroll.SetValue(StyleProperty, MacControls.OverlayScrollStyle);
        scroll.SetValue(PaddingProperty, new Thickness(0, 4, 0, 4));
        scroll.SetValue(CanContentScrollProperty, true);
        scroll.SetValue(VerticalScrollBarVisibilityProperty, ScrollBarVisibility.Auto);
        scroll.AppendChild(new FrameworkElementFactory(typeof(ItemsPresenter)));
        return new ControlTemplate(typeof(ListBox)) { VisualTree = scroll };
    }

    private static DataTemplate ItemTemplate() => new()
    {
        VisualTree = new FrameworkElementFactory(typeof(FontRow))
    };

    private static Style ItemStyle()
    {
        var style = new Style(typeof(ListBoxItem));
        style.Setters.Add(new Setter(HeightProperty, RowHeight));
        style.Setters.Add(new Setter(Control.TemplateProperty, new ControlTemplate(typeof(ListBoxItem))
        {
            VisualTree = new FrameworkElementFactory(typeof(ContentPresenter))
        }));
        var separator = new DataTrigger { Binding = new System.Windows.Data.Binding(), Value = Divider };
        separator.Setters.Add(new Setter(IsHitTestVisibleProperty, false));
        separator.Setters.Add(new Setter(FocusableProperty, false));
        separator.Setters.Add(new Setter(IsEnabledProperty, false));
        style.Triggers.Add(separator);
        return style;
    }

    private sealed class FontRow : FrameworkElement
    {
        public FontRow()
        {
            DataContextChanged += (_, args) =>
            {
                AutomationProperties.SetName(this, args.NewValue as string ?? "");
                InvalidateVisual();
            };
            Loaded += (_, _) =>
            {
                if (VisualTreeHelper.GetParent(this) is not ContentPresenter { TemplatedParent: ListBoxItem item }) return;
                item.Selected += SelectionChanged;
                item.Unselected += SelectionChanged;
            };
            Unloaded += (_, _) =>
            {
                if (VisualTreeHelper.GetParent(this) is not ContentPresenter { TemplatedParent: ListBoxItem item }) return;
                item.Selected -= SelectionChanged;
                item.Unselected -= SelectionChanged;
            };
            MacControls.ObserveColors(this, InvalidateVisual);
        }

        private void SelectionChanged(object sender, RoutedEventArgs e) => InvalidateVisual();

        protected override void OnRender(DrawingContext dc)
        {
            if (DataContext is not string family) return;
            var icon = ToolbarLayout.IconColor;
            var accent = ToolbarLayout.AccentColor;
            if (family == Divider)
            {
                dc.DrawRectangle(MacControls.Brush(icon.WithAlpha(0.1)), null,
                    new Rect(8, RowHeight / 2 - 0.5, Math.Max(0, ActualWidth - 16), 1));
                return;
            }

            var bounds = new Rect(RenderSize);
            dc.DrawRectangle(Brushes.Transparent, null, bounds);
            bool selected = VisualTreeHelper.GetParent(this) is ContentPresenter { TemplatedParent: ListBoxItem { IsSelected: true } };
            if (selected)
            {
                bounds.Inflate(-4, -1);
                dc.DrawRoundedRectangle(MacControls.Brush(accent.WithAlpha(0.3)), null, bounds, 4, 4);
                MacControls.DrawText(dc, "✓", new Rect(8, 0, 16, RowHeight), 11, accent, 600, visual: this);
            }
            string display = family == SystemFamily ? L("System (Segoe UI Variable)") : family;
            MacControls.DrawText(dc, display, new Rect(selected ? 24 : 10, 0, 0, RowHeight), 13,
                icon.WithAlpha(selected ? 1 : 0.8), family: family == SystemFamily ? UIFonts.System : new FontFamily(family),
                visual: this);
        }
    }
}
