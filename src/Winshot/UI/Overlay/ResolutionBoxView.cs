using System.Globalization;
using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed class ResolutionBoxView : Canvas
{
    public enum EditedDimension { Width, Height, Both }

    private const double Pad = 6;
    private const double FieldWidth = 56;
    private const double FieldHeight = 22;
    private const double Gap = 4;
    private const double TimesWidth = 12;
    private const double ButtonWidth = 30;
    private readonly TextBox widthField;
    private readonly TextBox heightField;
    private readonly Button presetsButton;
    private readonly SymbolIcon presetsIcon;
    private bool endingEdit;
    private bool presetIsActive;
    private int lastWidth;
    private int lastHeight;

    public ResolutionBoxView()
    {
        Width = PreferredSize.Width;
        Height = PreferredSize.Height;
        Focusable = true;
        KeyboardNavigation.SetIsTabStop(this, false);
        Cursor = Cursors.Arrow;
        widthField = AddField(L("Width"), Pad, EditedDimension.Width);
        heightField = AddField(L("Height"), Pad + FieldWidth + 2 * Gap + TimesWidth, EditedDimension.Height);
        var times = MacControls.Label("×", 13, 0.55);
        times.HorizontalAlignment = HorizontalAlignment.Center;
        times.TextAlignment = TextAlignment.Center;
        MacControls.Place(this, times, Pad + FieldWidth + Gap, Pad + 2, TimesWidth, FieldHeight - 2);
        presetsIcon = MacControls.Icon(SymbolIcons.Has("aspectratio") ? "aspectratio" : "rectangle.ratio.16.to.9", 13);
        presetsButton = MacControls.Button(presetsIcon, button => OnPresets?.Invoke(button), bordered: false);
        presetsButton.Padding = new Thickness(0);
        AutomationProperties.SetName(presetsButton, L("Aspect ratio & resolution presets"));
        MacControls.Place(this, presetsButton, Width - Pad - ButtonWidth, Pad, ButtonWidth, FieldHeight);
        SetActivePresetLabel(null);
        MacControls.ObserveColors(this, ApplyHudColors);
        ApplyHudColors();
    }

    public Action<int, int, EditedDimension>? OnCommit { get; set; }
    public Action? OnFinishEditing { get; set; }
    public Action<FrameworkElement>? OnPresets { get; set; }

    public Size PreferredSize => new(2 * Pad + 2 * FieldWidth + 3 * Gap + TimesWidth + ButtonWidth, FieldHeight + 2 * Pad);
    public double DimensionsCenterX => Pad + FieldWidth + Gap + TimesWidth / 2;
    public bool IsActivelyEditing => widthField.IsKeyboardFocused || heightField.IsKeyboardFocused;

    private TextBox AddField(string name, double x, EditedDimension edited)
    {
        var field = MacControls.TextField(width: FieldWidth);
        field.BorderThickness = new Thickness(0);
        field.FontSize = 12;
        field.FontWeight = FontWeights.Medium;
        field.FontFamily = UIFonts.Monospaced;
        field.TextAlignment = TextAlignment.Center;
        AutomationProperties.SetName(field, name);
        field.GotKeyboardFocus += (_, _) => field.SelectAll();
        field.PreviewTextInput += (_, e) => e.Handled = e.Text.Any(character => character is < '0' or > '9');
        DataObject.AddPastingHandler(field, (_, e) =>
        {
            if (e.DataObject.GetData(DataFormats.UnicodeText) is not string text ||
                text.Any(character => character is < '0' or > '9')) e.CancelCommand();
        });
        field.KeyDown += (_, e) =>
        {
            if (e.Key is not (Key.Enter or Key.Escape)) return;
            e.Handled = true;
            endingEdit = true;
            try
            {
                Keyboard.Focus(this);
                Commit(edited);
            }
            finally
            {
                endingEdit = false;
                Dispatcher.BeginInvoke(() => OnFinishEditing?.Invoke());
            }
        };
        field.LostKeyboardFocus += (_, _) => { if (!endingEdit) Commit(edited); };
        MacControls.Place(this, field, x, Pad, FieldWidth, FieldHeight);
        return field;
    }

    public void SetDimensions(int w, int h)
    {
        lastWidth = w;
        lastHeight = h;
        if (!widthField.IsKeyboardFocused) widthField.Text = Format(w);
        if (!heightField.IsKeyboardFocused) heightField.Text = Format(h);
    }

    public void SetActivePresetLabel(string? label)
    {
        presetIsActive = label != null;
        presetsButton.ToolTip = label == null ? L("Aspect ratio & resolution presets") : $"{L("Presets")} — {label}";
        presetsIcon.Foreground = MacControls.Brush(presetIsActive ? ToolbarLayout.AccentColor : ToolbarLayout.IconColor);
    }

    private static string Format(int value) => value.ToString(CultureInfo.InvariantCulture);
    private static bool Parse(string text, out int value) =>
        int.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out value) && value is >= 1 and <= 100000;

    private void Commit(EditedDimension edited)
    {
        if (!Parse(widthField.Text, out var w) || !Parse(heightField.Text, out var h))
        {
            SetDimensions(lastWidth, lastHeight);
            return;
        }
        OnCommit?.Invoke(w, h, edited);
    }

    private void ApplyHudColors()
    {
        InvalidateVisual();
        var icon = ToolbarLayout.IconColor;
        presetsIcon.Foreground = MacControls.Brush(presetIsActive ? ToolbarLayout.AccentColor : icon);
        foreach (var field in new[] { widthField, heightField })
        {
            field.Foreground = MacControls.Brush(icon);
            field.Background = MacControls.Brush(icon.WithAlpha(0.12));
        }
    }

    protected override void OnRender(DrawingContext dc) =>
        dc.DrawRoundedRectangle(MacControls.Brush(ToolbarLayout.BgColor), null, new Rect(RenderSize), 6, 6);
}
