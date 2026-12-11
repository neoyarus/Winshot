using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Documents;

namespace Winshot;

/// <summary>What the person chose in the update window.</summary>
public enum UpdateAlertChoice { Install, RemindLater, Skip }

/// <summary>
/// Sparkle's update window (SUUpdateAlert), which macshot shows when a new version is out: the app icon beside the
/// version line, the release notes in a box, and Skip This Version, Remind Me Later and Install Update. Laid out like
/// Sparkle 2's window, in the system's light or dark appearance like the Settings window.
/// </summary>
internal static class UpdateAlertController
{
    // Sparkle's window: 680 wide with a 235 high notes box, resizable down to 532 wide and a 200 high box.
    private const double ContentWidth = 680, MinContentWidth = 532, NotesHeight = 235, MinNotesHeight = 200;
    private const double Edge = 20, GroupSpacing = 12, IconSize = 64;
    // WPF spaces regular text that follows a bold run in the variable Segoe UI Variable about 6% wider; the static
    // Segoe UI keeps the notes' bold lead-ins and the text after them evenly spaced.
    private static readonly FontFamily NotesFont = new("Segoe UI");

    /// <summary>Shows the window until the person chooses; closing it is Remind Me Later.</summary>
    internal static UpdateAlertChoice Run(string version, string currentVersion, string? notes, bool installable)
    {
        var (window, choice) = Create(version, currentVersion, notes, installable);
        window.ShowDialog();
        return choice();
    }

    internal static (Window Window, Func<UpdateAlertChoice> Choice) Create(string version, string currentVersion, string? notes,
        bool installable, bool? darkAppearance = null)
    {
        bool dark = darkAppearance ?? SystemAppearance.IsDarkMode;
        var background = Gray(dark ? 0x27 : 0xEC);
        var text = Gray(dark ? 0xF1 : 0x19);
        var choice = UpdateAlertChoice.RemindLater;
        var blocks = ReleaseNotes.Parse(notes);
        bool hasNotes = blocks.Count > 0;

        var root = new Grid { Width = ContentWidth, Background = background };
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });

        var title = new Grid { Margin = new Thickness(Edge, 16, Edge, 0) };
        title.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(IconSize) });
        title.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var icon = new Image { Source = AppIcon(), Width = IconSize, Height = IconSize };
        RenderOptions.SetBitmapScalingMode(icon, BitmapScalingMode.HighQuality);
        title.Children.Add(icon);
        var heading = new TextBlock
        {
            Text = L("A new version of macshot is available!"), FontFamily = UIFonts.System, FontSize = 13,
            FontWeight = FontWeights.Bold, Foreground = text, TextTrimming = TextTrimming.CharacterEllipsis,
        };
        var question = new TextBlock
        {
            Text = installable
                ? LF("macshot %@ is now available (you have %@). Would you like to install it now?", version, currentVersion)
                : LF("macshot %@ is now available (you have %@). Would you like to download it now?", version, currentVersion),
            FontFamily = UIFonts.System, FontSize = 11, Foreground = text, TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 6, 0, 0),
        };
        var lines = new StackPanel { Margin = new Thickness(8, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center, Children = { heading, question } };
        Grid.SetColumn(lines, 1);
        title.Children.Add(lines);
        root.Children.Add(title);

        var box = new Border
        {
            Margin = new Thickness(Edge, GroupSpacing, Edge, 0), Height = NotesHeight, CornerRadius = new CornerRadius(6),
            BorderThickness = new Thickness(1), BorderBrush = Gray(dark ? 0x52 : 0xC4),
            Background = Gray(dark ? 0x1E : 0xFF), Visibility = hasNotes ? Visibility.Visible : Visibility.Collapsed,
        };
        if (hasNotes)
        {
            var scroll = new ScrollViewer
            {
                Style = MacControls.OverlayScrollStyle, Resources = Palette(dark), Focusable = false,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                Content = NotesView(blocks, text, LinkBrush(dark)),
            };
            AutomationProperties.SetName(scroll, L("Release Notes"));
            box.Child = scroll;
        }
        Grid.SetRow(box, 1);
        root.Children.Add(box);

        Window window = null!;
        void Choose(UpdateAlertChoice chosen)
        {
            choice = chosen;
            window.Close();
        }
        // Remind Me Later and Install Update are the same width, Skip This Version at least as wide (as in Sparkle).
        var buttons = new Grid { Margin = new Thickness(Edge, GroupSpacing, Edge, Edge) };
        Grid.SetIsSharedSizeScope(buttons, true);
        foreach (var width in new[] { "Auto", "*", "Auto", "12", "Auto" })
            buttons.ColumnDefinitions.Add(width switch
            {
                "Auto" => new ColumnDefinition { Width = GridLength.Auto, SharedSizeGroup = "Choice" },
                "*" => new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) },
                _ => new ColumnDefinition { Width = new GridLength(GroupSpacing) },
            });
        var skip = Button(L("Skip This Version"), dark, () => Choose(UpdateAlertChoice.Skip));
        var later = Button(L("Remind Me Later"), dark, () => Choose(UpdateAlertChoice.RemindLater));
        later.IsCancel = true;
        var install = Button(installable ? L("Install Update") : L("Download"), dark, () => Choose(UpdateAlertChoice.Install), isDefault: true);
        Grid.SetColumn(later, 2);
        Grid.SetColumn(install, 4);
        buttons.Children.Add(skip);
        buttons.Children.Add(later);
        buttons.Children.Add(install);
        Grid.SetRow(buttons, 2);
        root.Children.Add(buttons);

        window = new Window
        {
            Title = L("Software Update"), Icon = AppIcon(), Content = root, Background = background,
            SizeToContent = SizeToContent.WidthAndHeight, WindowStartupLocation = WindowStartupLocation.CenterScreen,
            // Without notes there's nothing to see more of, so Sparkle doesn't let that window be resized.
            ResizeMode = hasNotes ? ResizeMode.CanResize : ResizeMode.NoResize,
        };
        window.SourceInitialized += (_, _) => window.SetDarkTitleBar(dark);
        window.ContentRendered += (_, _) =>
        {
            if (hasNotes)
            {
                // Opened at Sparkle's size; from then on the notes box takes whatever the window is resized to.
                window.SizeToContent = SizeToContent.Manual;
                window.MinWidth = window.ActualWidth - (ContentWidth - MinContentWidth);
                window.MinHeight = window.ActualHeight - (NotesHeight - MinNotesHeight);
                root.Width = double.NaN;
                box.Height = double.NaN;
            }
            // A daily check finds updates while another app is in front.
            window.MakeKeyAndOrderFront();
            install.Focus();
        };
        return (window, () => choice);
    }

    /// <summary>The notes as macshot's appcast styles them: 13 px text, 14 px headings, lists indented 18 px.</summary>
    internal static FrameworkElement NotesView(IReadOnlyList<ReleaseNotes.Block> blocks, Brush text, Brush link)
    {
        var stack = new StackPanel { Margin = new Thickness(12) };
        double previousBottom = double.NaN;
        foreach (var block in blocks)
        {
            // Margins as in the appcast's CSS (h3 12/6, li 4/4, p 1em), collapsing between neighbours like a web page's.
            var (top, bottom) = block.Kind switch
            {
                ReleaseNotes.BlockKind.Heading => (12.0, 6.0),
                ReleaseNotes.BlockKind.ListItem => (4.0, 4.0),
                _ => (13.0, 13.0),
            };
            FrameworkElement element;
            if (block.Kind == ReleaseNotes.BlockKind.ListItem)
            {
                var item = new Grid();
                item.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto, MinWidth = 18 });
                item.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                var marker = RichText([new ReleaseNotes.Span(block.Marker ?? "•")], 13, text, link);
                marker.HorizontalAlignment = HorizontalAlignment.Right;
                marker.Margin = new Thickness(0, 0, 6, 0);
                var body = RichText(block.Spans, 13, text, link);
                foreach (var line in new[] { marker, body })
                {
                    line.LineHeight = 13 * 1.5;
                    line.LineStackingStrategy = LineStackingStrategy.BlockLineHeight;
                }
                Grid.SetColumn(body, 1);
                item.Children.Add(marker);
                item.Children.Add(body);
                element = item;
            }
            else if (block.Kind == ReleaseNotes.BlockKind.Heading)
            {
                var size = block.Level switch { 1 => 18.0, 2 => 16.0, _ => 14.0 };
                var line = RichText(block.Spans, size, text, link);
                line.FontWeight = FontWeights.Bold;
                element = line;
            }
            else element = RichText(block.Spans, 13, text, link);
            element.Margin = new Thickness(0, double.IsNaN(previousBottom) ? 0 : Math.Max(previousBottom, top), 0, 0);
            previousBottom = bottom;
            stack.Children.Add(element);
        }
        return stack;
    }

    private static TextBlock RichText(IReadOnlyList<ReleaseNotes.Span> spans, double size, Brush text, Brush link)
    {
        var block = new TextBlock { FontFamily = NotesFont, FontSize = size, Foreground = text, TextWrapping = TextWrapping.Wrap };
        foreach (var span in spans)
        {
            Inline inline = new Run(span.Text);
            if (span.Code)
            {
                inline.FontFamily = UIFonts.Monospaced;
                inline.FontSize = size - 1;
            }
            if (span.Link is { } url)
            {
                var hyperlink = new Hyperlink(inline) { Foreground = link, ToolTip = url };
                hyperlink.Click += (_, _) => Shell.Open(url);
                inline = hyperlink;
            }
            if (span.Bold) inline = new Bold(inline);
            if (span.Italic) inline = new Italic(inline);
            block.Inlines.Add(inline);
        }
        return block;
    }

    private static Button Button(string title, bool dark, Action click, bool isDefault = false)
    {
        var button = MacControls.Button(title, _ => click());
        button.IsDefault = isDefault;
        button.Resources = Palette(dark, filled: isDefault);
        button.FontSize = 13;
        button.FontWeight = FontWeights.Normal;
        button.Height = 28;
        button.MinWidth = 120;
        button.Padding = new Thickness(14, 0, 14, 0);
        return button;
    }

    /// <summary>The colours the shared Mac controls draw with, for this window's appearance; <paramref name="filled"/>
    /// gives the default button its accent-coloured face.</summary>
    private static ResourceDictionary Palette(bool dark, bool filled = false)
    {
        var ink = dark ? Colors.White : Colors.Black;
        var accent = dark ? Color.FromRgb(10, 132, 255) : Color.FromRgb(0, 122, 255);
        var colors = new ResourceDictionary
        {
            ["MacBackground"] = Gray(dark ? 0x27 : 0xEC),
            ["MacLabel"] = Gray(dark ? 0xF1 : 0x19),
            ["MacSecondary"] = Gray(dark ? 0xAF : 0x63),
            ["MacMuted"] = Gray(dark ? 0x82 : 0x79),
            ["MacSurface"] = MacControls.Brush(ink.WithAlpha(dark ? 0.12 : 0.055)),
            ["MacTrack"] = MacControls.Brush(ink.WithAlpha(0.23)),
            ["MacHover"] = MacControls.Brush(ink.WithAlpha(0.16)),
            ["MacAccent"] = MacControls.Brush(accent),
            ["MacSelection"] = MacControls.Brush(accent.WithAlpha(0.30)),
            ["MacPressed"] = MacControls.Brush(accent.WithAlpha(0.60)),
        };
        if (filled)
        {
            colors["MacSurface"] = MacControls.Brush(accent);
            colors["MacLabel"] = MacControls.Brush(Colors.White);
            colors["MacHover"] = MacControls.Brush(Blend(accent, Colors.White, 0.12));
            colors["MacPressed"] = MacControls.Brush(Blend(accent, Colors.Black, 0.15));
        }
        return colors;
    }

    private static Color Blend(Color color, Color with, double amount) => Color.FromRgb(
        (byte)Math.Round(color.R + (with.R - color.R) * amount),
        (byte)Math.Round(color.G + (with.G - color.G) * amount),
        (byte)Math.Round(color.B + (with.B - color.B) * amount));

    private static SolidColorBrush Gray(int value) => MacControls.Brush(Color.FromRgb((byte)value, (byte)value, (byte)value));

    private static SolidColorBrush LinkBrush(bool dark) =>
        MacControls.Brush(dark ? Color.FromRgb(93, 173, 255) : Color.FromRgb(0, 102, 204));

    private static BitmapImage AppIcon() =>
        new(new Uri("pack://application:,,,/Winshot;component/Resources/Images/AppIcon256.png"));
}
