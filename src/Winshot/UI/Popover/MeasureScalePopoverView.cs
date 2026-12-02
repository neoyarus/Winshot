using System.Globalization;
using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed class MeasureScalePopoverView : StackPanel
{
    public const string LastUnitKey = "measureScaleUnit";
    private const double ContentWidth = 302;
    private static readonly MeasureUnit[] Units = Enum.GetValues<MeasureUnit>();
    private readonly double? referencePoints;
    private readonly double pixelsPerPoint;
    private readonly TextBox lengthField;
    private readonly ComboBox unitPopup;
    private readonly TextBlock errorLabel;

    public MeasureScalePopoverView(double? referencePoints, double pixelsPerPoint, MeasureCalibration? current)
    {
        this.referencePoints = referencePoints is { } points && double.IsFinite(points) && points >= 1 ? points : null;
        this.pixelsPerPoint = double.IsFinite(pixelsPerPoint) && pixelsPerPoint > 0 ? pixelsPerPoint : 1;

        Width = 330;
        Cursor = Cursors.Arrow;
        var stack = new StackPanel { Margin = new Thickness(14) };
        Children.Add(stack);
        Add(stack, MacControls.Label(L("Measure Scale"), 13, weight: 600));
        string[] titles = Units.Select(UnitTitle).ToArray();
        unitPopup = MacControls.PopUpButton(titles, Array.IndexOf(Units, current?.Unit ?? PreferredUnit));
        AutomationProperties.SetName(unitPopup, L("Units"));
        var placeholder = L("e.g. 90 mm or 3 1/2 in");
        lengthField = MacControls.TextField(placeholder: placeholder, width: 165);
        AutomationProperties.SetName(lengthField, placeholder);
        errorLabel = new TextBlock { Text = " ", FontSize = 11, Foreground = MacControls.Brush(MacColors.SystemRed),
            FontFamily = UIFonts.System, TextTrimming = TextTrimming.CharacterEllipsis, Width = ContentWidth };

        if (this.referencePoints is { } reference)
        {
            double pixels = Math.Round(reference * this.pixelsPerPoint, MidpointRounding.AwayFromZero);
            Add(stack, Wrapping(LF("This line is %d px long. How long is it in real life?", (int)Math.Min(pixels, int.MaxValue))));
            if (current is { } calibration)
                lengthField.Text = MeasureLengthFormatter.String(calibration.Length(reference), calibration.Unit);
            Add(stack, Pair(lengthField, unitPopup));
            Add(stack, errorLabel);
            Add(stack, MacControls.Button(L("Set Scale"), _ => Apply()));
            lengthField.TextChanged += (_, _) =>
            {
                errorLabel.Text = " ";
                if (MeasureLengthParser.Parse(lengthField.Text, SelectedUnit) is { } parsed)
                    unitPopup.SelectedIndex = Array.IndexOf(Units, parsed.Unit);
            };
            lengthField.KeyDown += (_, e) =>
            {
                if (e.Key != Key.Enter) return;
                e.Handled = true;
                Apply();
            };
            Loaded += (_, _) => Dispatcher.BeginInvoke(() =>
            {
                if (!IsLoaded) return;
                lengthField.Focus();
                lengthField.SelectAll();
            }, DispatcherPriority.Input);
        }
        else
        {
            Add(stack, Wrapping(L("Draw or select a measure line along something whose length you know, then enter that length.")));
            var button = MacControls.Button(L("Draw Reference Line"), _ => OnDrawReference?.Invoke());
            if (current == null) button.IsDefault = true;
            Add(stack, button);
        }

        if (current is { } existing)
        {
            var separator = new Border { Height = 1, Width = ContentWidth };
            MacControls.Theme(separator);
            separator.SetResourceReference(Border.BackgroundProperty, "MacSurface");
            Add(stack, separator);
            double perUnit = existing.PointsPerUnit * this.pixelsPerPoint;
            int digits = perUnit >= 100 ? 0 : perUnit >= 10 ? 1 : 2;
            Add(stack, Wrapping(LF("Current scale: 1 %@ = %@ px", Symbol(existing.Unit),
                MeasureLengthFormatter.Decimal(perUnit, digits))));
            var displayUnit = MacControls.PopUpButton(titles, Array.IndexOf(Units, existing.Unit), index =>
            {
                var unit = Units[index];
                Defaults.Set(LastUnitKey, Symbol(unit));
                OnChangeUnit?.Invoke(unit);
            });
            AutomationProperties.SetName(displayUnit, L("Show lengths in"));
            Add(stack, Pair(MacControls.Label(L("Show lengths in")), displayUnit));
            Add(stack, MacControls.Button(L("Remove Scale"), _ => OnRemove?.Invoke()));
        }

        Add(stack, Wrapping(L("Real-world lengths are estimates. They are only reliable for things in the same plane as the reference line."),
            10, 0.55));
    }

    public Action<MeasureCalibration>? OnApply { get; set; }
    public Action? OnRemove { get; set; }
    public Action<MeasureUnit>? OnChangeUnit { get; set; }
    public Action? OnDrawReference { get; set; }

    public Size PreferredSize
    {
        get { Measure(new Size(Width, double.PositiveInfinity)); return DesiredSize; }
    }

    public static MeasureUnit PreferredUnit
    {
        get
        {
            var raw = Defaults.String(LastUnitKey);
            foreach (var unit in Units)
                if (Symbol(unit) == raw) return unit;
            return RegionInfo.CurrentRegion.IsMetric ? MeasureUnit.Millimeters : MeasureUnit.Inches;
        }
    }

    public static string UnitTitle(MeasureUnit unit) => unit switch
    {
        MeasureUnit.Millimeters => L("Millimeters (mm)"),
        MeasureUnit.Centimeters => L("Centimeters (cm)"),
        MeasureUnit.Meters => L("Meters (m)"),
        MeasureUnit.Inches => L("Inches (in)"),
        MeasureUnit.Feet => L("Feet (ft)"),
        _ => ""
    };

    internal static string Symbol(MeasureUnit unit) => unit switch
    {
        MeasureUnit.Millimeters => "mm",
        MeasureUnit.Centimeters => "cm",
        MeasureUnit.Meters => "m",
        MeasureUnit.Inches => "in",
        MeasureUnit.Feet => "ft",
        _ => ""
    };

    private MeasureUnit SelectedUnit => unitPopup.SelectedIndex >= 0 ? Units[unitPopup.SelectedIndex] : PreferredUnit;

    private void Apply()
    {
        if (referencePoints is not { } reference) return;
        if (MeasureLengthParser.Parse(lengthField.Text, SelectedUnit) is not { } length ||
            MeasureCalibration.FromReference(reference, length) is not { } calibration)
        {
            errorLabel.Text = L("Enter a length, like 90 mm, 3.5 in or 3 1/2 in.");
            System.Media.SystemSounds.Beep.Play();
            return;
        }
        Defaults.Set(LastUnitKey, Symbol(length.Unit));
        OnApply?.Invoke(calibration);
    }

    private static void Add(StackPanel stack, FrameworkElement view)
    {
        view.HorizontalAlignment = HorizontalAlignment.Left;
        if (stack.Children.Count > 0) view.Margin = new Thickness(0, 8, 0, 0);
        stack.Children.Add(view);
    }

    private static StackPanel Pair(FrameworkElement a, FrameworkElement b)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        b.Margin = new Thickness(6, 0, 0, 0);
        row.Children.Add(a);
        row.Children.Add(b);
        return row;
    }

    private static TextBlock Wrapping(string text, double size = 11.5, double alpha = 0.85)
    {
        var label = MacControls.Label(text, size, alpha);
        label.TextWrapping = TextWrapping.Wrap;
        label.Width = ContentWidth;
        return label;
    }
}
