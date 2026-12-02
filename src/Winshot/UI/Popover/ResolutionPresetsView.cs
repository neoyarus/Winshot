using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed class ResolutionPresetsView : Canvas
{
    public sealed record Row(string Title, bool IsSelected, Action Action);

    private const double RowHeight = 26;
    private const double ColumnWidth = 140;
    private const double HeaderHeight = 22;
    private const double Pad = 8;
    private const double TotalWidth = 281;

    public IReadOnlyList<Row> RatioRows { get; set; } = [];
    public IReadOnlyList<Row> ResolutionRows { get; set; } = [];
    public bool KeepRatioOn { get; set; }
    public Action<bool>? OnToggleKeepRatio { get; set; }
    public bool ShowsKeepRatioToggle { get; set; } = true;
    public bool ShowsUnitSelector { get; set; } = true;
    public int UnitIndex { get; set; }
    public Action<int>? OnPickUnit { get; set; }
    public bool ShowsAutoAdjustButton { get; set; }
    public string? AutoAdjustShortcut { get; set; }
    public Action? OnAutoAdjust { get; set; }

    public ResolutionPresetsView()
    {
        Cursor = Cursors.Arrow;
        MacControls.ObserveColors(this, InvalidateVisual);
    }

    private double ColumnsHeight => HeaderHeight + Math.Max(RatioRows.Count, ResolutionRows.Count) * RowHeight;
    private double FooterHeight => (ShowsKeepRatioToggle && ShowsUnitSelector ? 78 :
        ShowsKeepRatioToggle || ShowsUnitSelector ? 44 : 0) + (ShowsAutoAdjustButton ? 34 : 0);

    public Size PreferredSize => new(TotalWidth, 2 * Pad + ColumnsHeight + FooterHeight);

    public void Build()
    {
        Children.Clear();
        Width = TotalWidth;
        Height = PreferredSize.Height;
        AddColumn(RatioRows, 0, L("Aspect ratio"));
        AddColumn(ResolutionRows, 141, L("Resolution"));
        if (FooterHeight > 0) BuildFooter();
        InvalidateVisual();
    }

    private void AddColumn(IReadOnlyList<Row> rows, double x, string title)
    {
        MacControls.Place(this, MacControls.Label(title.ToUpper(System.Globalization.CultureInfo.CurrentUICulture), 10, 0.5, 600),
            x + 14, Pad, ColumnWidth - 16, HeaderHeight);
        double y = Pad + HeaderHeight;
        foreach (var row in rows)
        {
            var check = MacControls.Label(row.IsSelected ? "✓" : "", 12, weight: 700);
            check.Foreground = MacControls.Brush(MacColors.SystemGreen);
            var content = new Canvas { Width = ColumnWidth - 8, Height = RowHeight - 2 };
            MacControls.Place(content, check, 5, 0, 16, RowHeight - 2);
            MacControls.Place(content, MacControls.Label(row.Title, 12, weight: row.IsSelected ? 600 : 400),
                22, 0, ColumnWidth - 26, RowHeight - 2);
            var button = MacControls.Button(content, _ => row.Action(), bordered: false);
            button.Padding = new Thickness(0);
            AutomationProperties.SetName(button, row.Title);
            MacControls.Place(this, button, x + 4, y + 1, ColumnWidth - 8, RowHeight - 2);
            y += RowHeight;
        }
    }

    private void BuildFooter()
    {
        var footerTop = Pad + ColumnsHeight;
        var footerBottom = footerTop + FooterHeight;
        if (ShowsKeepRatioToggle)
        {
            var label = L("Keep ratio for next captures");
            MacControls.Place(this, MacControls.Label(label), 14, footerTop + 12, TotalWidth - 70, 18);
            var toggle = MacControls.Checkbox("", KeepRatioOn, on =>
            {
                KeepRatioOn = on;
                OnToggleKeepRatio?.Invoke(on);
            }, useSwitch: true);
            AutomationProperties.SetName(toggle, label);
            MacControls.Place(this, toggle, TotalWidth - 43, footerTop + 14);
        }

        if (ShowsUnitSelector)
        {
            double y = ShowsKeepRatioToggle ? footerBottom - 32 - (ShowsAutoAdjustButton ? 34 : 0) : footerTop + 10;
            MacControls.Place(this, MacControls.Label(L("Units")), 14, y + 2, 60, 18);
            var segment = MacControls.Segmented(["px", "pt"], UnitIndex, picked =>
            {
                UnitIndex = picked;
                OnPickUnit?.Invoke(picked);
            }, [40, 40]);
            MacControls.Place(this, segment, TotalWidth - 92, y, 80, 22);
        }

        if (ShowsAutoAdjustButton)
        {
            var title = L("Auto-adjust selection");
            var button = MacControls.Button(MacControls.IconLabel("viewfinder", title), _ => OnAutoAdjust?.Invoke());
            AutomationProperties.SetName(button, title);
            if (!string.IsNullOrEmpty(AutoAdjustShortcut)) button.ToolTip = $"{title} ({AutoAdjustShortcut})";
            MacControls.Place(this, button, 12, footerBottom - 31, TotalWidth - 24, 24);
        }
    }

    protected override void OnRender(DrawingContext dc)
    {
        var divider = MacControls.Brush(ToolbarLayout.IconColor.WithAlpha(0.12));
        dc.DrawRectangle(divider, null, new Rect(ColumnWidth + 0.5, Pad, 1, ColumnsHeight));
        if (FooterHeight > 0) dc.DrawRectangle(divider, null, new Rect(12, Pad + ColumnsHeight - 1, TotalWidth - 24, 1));
    }
}
