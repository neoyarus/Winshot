using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private SymbolIcon InfoIcon(string name, string toolTip, Action<FrameworkElement> show)
    {
        var icon = Icon("info.circle", 16);
        icon.ToolTip = toolTip;
        AutomationProperties.SetName(icon, name);
        icon.MouseEnter += (_, _) => show(icon);
        icon.MouseLeftButtonUp += (_, _) => show(icon);
        return icon;
    }

    private void ShowUrlSchemeInfo(FrameworkElement source) =>
        ShowInfo(source, L("Supported URL Scheme Commands"),
            L("Trigger macshot from Raycast, Alfred, Shortcuts, or any tool that opens URLs."), 440,
        [
            ("winshot://capture", L("Start area capture")),
            ("winshot://capture-fullscreen", L("Capture the full screen")),
            ("winshot://capture-last", L("Re-capture the last selected area")),
            ("winshot://quick-capture", L("Quick capture (uses your Enter action)")),
            ("winshot://ocr", L("Capture area and read text/QR codes")),
            ("winshot://ocr-translate?target=zh-CN", L("Capture, translate, and overlay the text on the image")),
            ("winshot://record", L("Start area recording")),
            ("winshot://record-fullscreen", L("Start full-screen recording")),
            ("winshot://stop-recording", L("Stop the current recording")),
            ("winshot://scroll-capture", L("Start scroll capture")),
            ("winshot://history", L("Open the recent captures overlay")),
            ("winshot://settings", L("Open this settings window")),
            ("winshot://open?file=C:/path.png", L("Open an image file in the editor")),
            ("winshot://edit?id=<id>", L("Open a history entry in the editor (keeps annotations editable)")),
        ]);

    private SymbolIcon FilenameInfo() =>
        InfoIcon(L("Filename tokens"), L("Show available filename tokens"), ShowFilenameTemplateInfo);

    private void ShowFilenameTemplateInfo(FrameworkElement source) =>
        ShowInfo(source, L("Filename Template Tokens"),
            L("The file extension is appended automatically. Slashes and colons in {window} become dashes."), 380,
        [
            ("{date}", "2026-04-17"),
            ("{time}", "14-22-05"),
            ("{timestamp}", "2026-04-17_14-22-05"),
            ("{unix}", "1745592125"),
            ("{window}", L("Captured window title (screenshots only, blank otherwise)")),
            ("{index}", L("Counter for multi-screen captures")),
            ("{random}", L("8-character random string (e.g. k3j7x9q2)")),
            ("{app}", "Safari"),
            ("{yyyy}/{MM}/{dd}", "2026/04/17"),
            ("{HH}.{mm}.{ss}", "14.22.05"),
            ("{ms}", "042"),
        ]);

    private void ShowInfo(FrameworkElement source, string title, string subtitle, double noteWidth,
        IReadOnlyList<(string Token, string Description)> items)
    {
        if (_infoPopup?.IsOpen == true) return;
        var content = new StackPanel();
        var heading = Text(title);
        heading.FontWeight = FontWeights.SemiBold;
        Put(content, heading, 4);
        var note = Note(subtitle, 11);
        note.MaxWidth = noteWidth;
        note.HorizontalAlignment = HorizontalAlignment.Left;
        Put(content, note, 12);
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        for (int i = 0; i < items.Count; i++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            var token = Field(items[i].Token, mono: true);
            token.IsReadOnly = true;
            token.Background = Brushes.Transparent;
            token.BorderThickness = new Thickness(0);
            token.Padding = new Thickness(0);
            token.MinHeight = 0;
            token.Margin = new Thickness(0, 0, 16, 4);
            Grid.SetRow(token, i);
            grid.Children.Add(token);
            var description = Note(items[i].Description, 11);
            description.MaxWidth = noteWidth;
            description.Margin = new Thickness(0, 0, 0, 4);
            Grid.SetRow(description, i);
            Grid.SetColumn(description, 1);
            grid.Children.Add(description);
        }
        Put(content, grid);
        OpenInfoPopup(source, Box(content, 14));
    }

    private void OpenInfoPopup(FrameworkElement source, FrameworkElement content)
    {
        DismissInfo();
        var popup = new Popup
        {
            PlacementTarget = source, Placement = PlacementMode.Top, Child = content,
            AllowsTransparency = true, StaysOpen = false, PopupAnimation = PopupAnimation.Fade,
        };
        _infoPopup = popup;
        popup.Closed += (_, _) =>
        {
            if (_infoPopup == popup) _infoPopup = null;
            popup.Child = null;
            popup.PlacementTarget = null;
        };
        content.PreviewKeyDown += (_, e) =>
        {
            if (e.Key != Key.Escape) return;
            e.Handled = true;
            DismissInfo();
        };
        popup.IsOpen = true;
    }

    private void DismissInfo()
    {
        if (_infoPopup is { } popup) popup.IsOpen = false;
    }
}
