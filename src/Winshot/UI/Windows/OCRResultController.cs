using System.Globalization;
using System.Text.RegularExpressions;
using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed class OCRResultController
{
    private readonly record struct Document(string Text, bool Translated);
    private readonly record struct TranslationEdit(Document Before, Document After);

    private readonly string _originalText;
    private readonly IReadOnlyList<QRCodePayload> _qrCodes;
    private readonly TextBox _text;
    private readonly TextBlock _count;
    private readonly TextBlock _languageName;
    private readonly Button _translate;
    private readonly Grid _findBar;
    private readonly TextBox _query;
    private readonly TranslationSpinner _spinner;
    private readonly Brush _primary;
    private readonly Brush _secondary;
    private readonly Brush _surface;
    private readonly Brush _separator;
    private readonly Brush _buttonFill;
    private readonly ControlTemplate _buttonTemplate;
    private readonly CancellationTokenSource _lifetime = new();
    private readonly Stack<TranslationEdit> _undoTranslations = new();
    private readonly Stack<TranslationEdit> _redoTranslations = new();
    private string _languageCode;
    private string _lastText;
    private bool _translated;
    private bool _replacing;
    private int _translationGeneration;

    public Window? Window { get; private set; }
    public FrameworkElement Content { get; }
    public Action? OnClose { get; set; }

    public OCRResultController(string text, BitmapSource? image, IReadOnlyList<QRCodePayload>? qrCodes = null)
    {
        _originalText = text;
        _qrCodes = qrCodes ?? [];
        bool dark = SystemAppearance.IsDarkMode;
        _primary = Gray(dark ? 223 : 30);
        _secondary = Gray(dark ? 160 : 94);
        _surface = Gray(dark ? 38 : 246);
        _separator = Gray(dark ? 59 : 218);
        _buttonFill = Gray(dark ? 55 : 255);
        _buttonTemplate = ButtonTemplate();

        var root = new Grid { Background = _surface, UseLayoutRounding = true, SnapsToDevicePixels = true };
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(image == null ? 0 : 240) });
        root.ColumnDefinitions.Add(new ColumnDefinition());
        if (image != null)
        {
            var preview = new Border
            {
                Background = Colors.Black.WithAlpha(0.25).ToBrush(),
                BorderBrush = _separator,
                BorderThickness = new Thickness(0, 0, 1, 0),
                Padding = new Thickness(12),
                Child = new Image { Source = image, Stretch = Stretch.Uniform, ClipToBounds = true },
            };
            root.Children.Add(preview);
        }

        var right = new Grid();
        Grid.SetColumn(right, 1);
        root.Children.Add(right);
        right.RowDefinitions.Add(new RowDefinition { Height = new GridLength(52) });
        right.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        right.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        right.RowDefinitions.Add(new RowDefinition { Height = new GridLength(_qrCodes.Count == 0 ? 0 : Math.Min(46 + _qrCodes.Count * 36, 168)) });
        right.RowDefinitions.Add(new RowDefinition { Height = new GridLength(52) });

        var header = new DockPanel { Margin = new Thickness(12, 0, 12, 0), LastChildFill = true, ClipToBounds = true };
        Dock(header, Label(L("Translate to:"), 12, _secondary), System.Windows.Controls.Dock.Left, 8);
        var language = TranslationService.AvailableLanguages.FirstOrDefault(item => item.Code == TranslationService.TargetLanguage);
        if (language == default) language = TranslationService.AvailableLanguages[0];
        _languageCode = language.Code;
        _languageName = Label(L(language.Name), 13, _primary);
        _languageName.TextTrimming = TextTrimming.CharacterEllipsis;
        var languageContent = new DockPanel { Margin = new Thickness(6, 0, 8, 0) };
        var arrow = new Image
        {
            Source = SymbolIcons.Image("chevron.up.chevron.down", dark ? GrayColor(223) : GrayColor(30)),
            Width = 10, Height = 10, Margin = new Thickness(5, 0, 0, 0),
        };
        DockPanel.SetDock(arrow, System.Windows.Controls.Dock.Right);
        languageContent.Children.Add(arrow);
        languageContent.Children.Add(_languageName);
        var languageButton = Button(L("Translate to:"), 150, 24, () => { });
        languageButton.Content = languageContent;
        languageButton.HorizontalContentAlignment = HorizontalAlignment.Stretch;
        languageButton.Click += (_, _) => ShowLanguages(languageButton);
        Dock(header, languageButton, System.Windows.Controls.Dock.Left, 8);
        _translate = Button(L("Translate"), 100, 24, ToggleTranslation);
        Dock(header, _translate, System.Windows.Controls.Dock.Left, 8);
        _spinner = new TranslationSpinner(dark ? GrayColor(223) : GrayColor(30))
        {
            Width = 16, Height = 16, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed,
        };
        Dock(header, _spinner, System.Windows.Controls.Dock.Left, 8);
        _count = Label("", 11, Gray(dark ? 115 : 114));
        _count.TextAlignment = TextAlignment.Right;
        _count.TextTrimming = TextTrimming.CharacterEllipsis;
        header.Children.Add(_count);
        Add(right, Rule(header, bottom: true), 0);

        _lastText = string.IsNullOrWhiteSpace(text) ? L("(No text detected in the selected area)") : text;
        _text = new TextBox
        {
            Text = _lastText, AcceptsReturn = true, AcceptsTab = false, IsUndoEnabled = true,
            FontFamily = UIFonts.Monospaced, FontSize = 13, TextWrapping = TextWrapping.Wrap,
            BorderThickness = new Thickness(0), Background = Brushes.Transparent,
            Padding = new Thickness(14), Foreground = _primary, CaretBrush = _primary,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        };
        _text.TextChanged += TextChanged;
        UpdateTextAppearance();
        Add(right, _text, 2);

        _query = new TextBox
        {
            FontFamily = UIFonts.System, FontSize = 12, Background = _surface, Foreground = _primary, Margin = new Thickness(4, 0, 4, 0),
            Padding = new Thickness(4, 2, 4, 2), Width = 180, VerticalContentAlignment = VerticalAlignment.Center,
        };
        AutomationProperties.SetName(_query, L("Find"));
        _query.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter)
            {
                Find(Keyboard.Modifiers.HasFlag(ModifierKeys.Shift));
                e.Handled = true;
            }
        };
        _findBar = new Grid { Visibility = Visibility.Collapsed, Height = 32, Background = _surface };
        var findRow = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 0, 12, 0) };
        findRow.Children.Add(_query);
        findRow.Children.Add(Button(L("‹"), 24, 24, () => Find(previous: true)));
        findRow.Children.Add(Button(L("›"), 24, 24, () => Find(previous: false)));
        findRow.Children.Add(Button(L("Done"), 50, 24, CloseFind));
        _findBar.Children.Add(findRow);
        Add(right, Rule(_findBar, bottom: true), 1);

        if (_qrCodes.Count > 0) Add(right, Rule(MakeQrSection(), bottom: false), 3);
        var footer = new StackPanel
        {
            Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right,
            Margin = new Thickness(0, 0, 10, 0),
        };
        var search = Button(L("AI Search"), 100, 24, OpenAISearch);
        search.Margin = new Thickness(0, 0, 10, 0);
        footer.Children.Add(search);
        var copy = Button(L("Copy  ⌘↩"), 100, 24, CopyAll);
        footer.Children.Add(copy);
        Add(right, Rule(footer, bottom: false), 4);

        Content = root;
        Window = new Window
        {
            Title = _qrCodes.Count == 0 ? L("Text Recognition") : L("Text & QR Recognition"),
            MinWidth = 480, MinHeight = 300, SizeToContent = SizeToContent.WidthAndHeight,
            ResizeMode = ResizeMode.CanResize, WindowStyle = WindowStyle.SingleBorderWindow,
            WindowStartupLocation = WindowStartupLocation.CenterScreen,
            Topmost = true, ShowInTaskbar = false, Background = _surface,
            Content = new Border { Child = root, Width = 720, Height = 460 },
        };
        Window.SourceInitialized += (_, _) => Window?.SetDarkTitleBar(dark);
        Window.Activated += (_, _) =>
        {
            copy.Background = SystemAppearance.AccentColor.ToBrush();
            copy.Foreground = Brushes.White;
        };
        Window.Deactivated += (_, _) =>
        {
            copy.Background = _buttonFill;
            copy.Foreground = _primary;
        };
        Window.PreviewKeyDown += PreviewKeyDown;
        Window.Closed += (_, _) =>
        {
            _spinner.Stop();
            _lifetime.Cancel();
            _lifetime.Dispose();
            _text.IsUndoEnabled = false;
            _undoTranslations.Clear();
            _redoTranslations.Clear();
            Window = null;
            var onClose = OnClose;
            OnClose = null;
            try { onClose?.Invoke(); }
            finally { AppController.Shared.ReturnFocusIfNeeded(); }
        };
    }

    public void Show()
    {
        if (Window is not { } window) return;
        if (!window.IsVisible && window.Content is Border border)
        {
            window.Show();
            var screen = ScreenInfo.UnderCursor;
            var work = screen.PixelWorkArea;
            double width = window.ActualWidth;
            double height = window.ActualHeight;
            window.SizeToContent = SizeToContent.Manual;
            border.ClearValue(FrameworkElement.WidthProperty);
            border.ClearValue(FrameworkElement.HeightProperty);
            int pixelsWide = (int)Math.Round(width * screen.Scale), pixelsHigh = (int)Math.Round(height * screen.Scale);
            window.SetPixelBounds(new Int32Rect(work.X + (work.Width - pixelsWide) / 2,
                work.Y + (work.Height - pixelsHigh) / 2, pixelsWide, pixelsHigh));
        }
        window.MakeKeyAndOrderFront();
        window.Dispatcher.BeginInvoke(() => { _text.Focus(); _text.SelectAll(); }, DispatcherPriority.Input);
    }

    public void Close() => Window?.Close();

    private Grid MakeQrSection()
    {
        var section = new Grid { ClipToBounds = true };
        section.RowDefinitions.Add(new RowDefinition { Height = new GridLength(32) });
        var title = Label(_qrCodes.Count == 1 ? L("QR Code") : L("QR Codes"), 12, _secondary);
        title.FontWeight = FontWeights.SemiBold;
        title.Margin = new Thickness(14, 0, 0, 0);
        section.Children.Add(title);
        // At the reference section's 168 point cap, only three rows fit.
        int index = 0;
        foreach (var code in _qrCodes.Take(3))
        {
            section.RowDefinitions.Add(new RowDefinition { Height = new GridLength(36) });
            var row = new DockPanel { Margin = new Thickness(14, 0, 12, 6) };
            var url = code.Url;
            var copy = Button(L("Copy"), 56, 24, () => Clipboard.SetText(code.Value));
            Dock(row, copy, System.Windows.Controls.Dock.Right, url == null ? 0 : 8);
            if (url != null)
                Dock(row, Button(L("Open Link"), 86, 24, () => Shell.Open(url.AbsoluteUri)), System.Windows.Controls.Dock.Right, 0);
            var value = new TextBox
            {
                Text = code.Value, IsReadOnly = true, FontFamily = UIFonts.Monospaced, FontSize = 12,
                VerticalContentAlignment = VerticalAlignment.Center, Foreground = _primary,
                BorderThickness = new Thickness(0), Background = Brushes.Transparent, Margin = new Thickness(0, 0, 14, 0),
            };
            value.SizeChanged += (_, _) => FitQrText(value, code.Value);
            value.GotKeyboardFocus += (_, _) => value.Text = code.Value;
            value.LostKeyboardFocus += (_, _) => FitQrText(value, code.Value);
            row.Children.Add(value);
            Add(section, row, ++index);
        }
        return section;
    }

    private void FitQrText(TextBox field, string full)
    {
        if (field.IsKeyboardFocusWithin || field.ActualWidth <= 0) return;
        double width = field.ActualWidth - 4;
        var dpi = VisualTreeHelper.GetDpi(field).PixelsPerDip;
        double Measure(string value) => UIFonts.Text(value, 12, Colors.Black, mono: true, pixelsPerDip: dpi).WidthIncludingTrailingWhitespace;
        if (Measure(full) <= width) { field.Text = full; return; }
        var offsets = StringInfo.ParseCombiningCharacters(full);
        int low = 0, high = offsets.Length;
        string abbreviated = "…";
        while (low < high)
        {
            int count = (low + high + 1) / 2;
            int prefix = (count + 1) / 2, suffix = count / 2;
            int start = prefix == offsets.Length ? full.Length : offsets[prefix];
            int end = suffix == 0 ? full.Length : offsets[offsets.Length - suffix];
            var candidate = full[..start] + "…" + full[end..];
            if (Measure(candidate) <= width) { low = count; abbreviated = candidate; }
            else high = count - 1;
        }
        field.Text = abbreviated;
    }

    private void ShowLanguages(Button owner)
    {
        if (Window is not { } window) return;
        var languages = TranslationService.AvailableLanguages.Select(language => new NativeMenuItem(L(language.Name), () =>
        {
            _languageCode = language.Code;
            _languageName.Text = L(language.Name);
            TranslationService.TargetLanguage = language.Code;
            if (_translated || !_translate.IsEnabled) PerformTranslation(language.Code);
        }) { IsChecked = language.Code == _languageCode }).ToList();
        NativeMenu.Show(languages, owner.PointToScreen(new Point(0, owner.ActualHeight)), window.Handle);
    }

    private void ToggleTranslation()
    {
        if (_translated) ReplaceText(new Document(_originalText, false));
        else PerformTranslation(_languageCode);
    }

    private async void PerformTranslation(string targetLang)
    {
        var source = _translated ? _originalText : _text.Text;
        if (string.IsNullOrWhiteSpace(source) || source == L("(No text detected in the selected area)")) return;
        int generation = ++_translationGeneration;
        _translate.IsEnabled = false;
        _spinner.Start();
        try
        {
            var lines = source.ReplaceLineEndings("\n").Split('\n').Select(line => line.Trim()).ToArray();
            var translated = await TranslationService.TranslateBatchAsync(lines, targetLang, _lifetime.Token);
            if (Window != null && generation == _translationGeneration)
                ReplaceText(new Document(string.Join("\n", translated), true));
        }
        catch (Exception error)
        {
            if (Window is { } window && generation == _translationGeneration)
                Alert.Show(L("Translation Failed"), error.Message, owner: window);
        }
        finally
        {
            if (Window != null && generation == _translationGeneration)
            {
                _spinner.Stop();
                _translate.IsEnabled = true;
            }
        }
    }

    private void ReplaceText(Document document)
    {
        var before = new Document(_text.Text, _translated);
        _translated = document.Translated;
        _replacing = true;
        try
        {
            _text.BeginChange();
            _text.SelectAll();
            _text.SelectedText = document.Text;
            _text.Select(0, 0);
            _text.EndChange();
        }
        finally { _replacing = false; }
        _undoTranslations.Push(new TranslationEdit(before, document with { Text = _text.Text }));
        _redoTranslations.Clear();
        _lastText = _text.Text;
        UpdateTextAppearance();
    }

    private void TextChanged(object sender, TextChangedEventArgs e)
    {
        var current = _text.Text;
        if (!_replacing)
        {
            if (e.UndoAction == UndoAction.Undo && _undoTranslations.TryPeek(out var edit) &&
                edit.After.Text == _lastText && edit.Before.Text == current)
            {
                _redoTranslations.Push(_undoTranslations.Pop());
                _translated = edit.Before.Translated;
            }
            else if (e.UndoAction == UndoAction.Redo && _redoTranslations.TryPeek(out edit) &&
                edit.Before.Text == _lastText && edit.After.Text == current)
            {
                _undoTranslations.Push(_redoTranslations.Pop());
                _translated = edit.After.Translated;
            }
            else if (e.UndoAction is UndoAction.Create or UndoAction.Merge or UndoAction.Clear)
                _redoTranslations.Clear();
        }
        _lastText = current;
        UpdateTextAppearance();
    }

    private void UpdateTextAppearance()
    {
        bool missing = _text.Text == L("(No text detected in the selected area)");
        var measured = missing ? "" : _text.Text.ReplaceLineEndings("\n");
        _text.Foreground = missing ? _secondary : _primary;
        _count.Text = LF("%d chars · %d words", new StringInfo(measured).LengthInTextElements, Regex.Matches(measured, @"\S+").Count);
        _translate.Content = _translated ? L("Show Original") : L("Translate");
    }

    private void CopyAll()
    {
        var value = _text.Text == L("(No text detected in the selected area)") ?
            string.Join("\n", _qrCodes.Select(code => code.Value)) : _text.Text;
        if (value.Length == 0) return;
        Clipboard.SetText(value);
        Close();
    }

    private void OpenAISearch()
    {
        if (_text.Text.Length == 0) return;
        Shell.Open("https://www.google.com/search?q=" + Uri.EscapeDataString(_text.Text) + "&csuir=1&udm=50");
        Close();
    }

    private void PreviewKeyDown(object sender, KeyEventArgs e)
    {
        var modifiers = Keyboard.Modifiers;
        if (modifiers == ModifierKeys.Control && e.Key == Key.Enter) CopyAll();
        else if (modifiers == ModifierKeys.Control && e.Key == Key.W) Close();
        else if (modifiers == ModifierKeys.Control && e.Key == Key.F)
        {
            _findBar.Visibility = Visibility.Visible;
            _query.Focus();
            _query.SelectAll();
        }
        else if (e.Key == Key.Escape && _findBar.Visibility == Visibility.Visible) CloseFind();
        else if ((e.Key == Key.F3 && modifiers is ModifierKeys.None or ModifierKeys.Shift) ||
                 (e.Key == Key.G && modifiers is ModifierKeys.Control or (ModifierKeys.Control | ModifierKeys.Shift)))
            Find(modifiers.HasFlag(ModifierKeys.Shift));
        else if (_text.IsKeyboardFocusWithin)
        {
            var command = EditorCommandShortcutManager.ActionFor(e);
            if (command == EditorCommandShortcutManager.Action.Undo) _text.Undo();
            else if (command == EditorCommandShortcutManager.Action.Redo) _text.Redo();
            else return;
        }
        else return;
        e.Handled = true;
    }

    private void Find(bool previous)
    {
        var query = _query.Text;
        if (query.Length == 0) return;
        var source = _text.Text;
        int index = _text.SelectionStart;
        if (previous)
        {
            index = index > 0 ? source.LastIndexOf(query, index - 1, StringComparison.CurrentCultureIgnoreCase) : -1;
            if (index < 0) index = source.LastIndexOf(query, StringComparison.CurrentCultureIgnoreCase);
        }
        else
        {
            index = source.IndexOf(query, index + _text.SelectionLength, StringComparison.CurrentCultureIgnoreCase);
            if (index < 0) index = source.IndexOf(query, StringComparison.CurrentCultureIgnoreCase);
        }
        if (index < 0) return;
        _text.Focus();
        _text.Select(index, query.Length);
        _text.ScrollToLine(_text.GetLineIndexFromCharacterIndex(index));
    }

    private void CloseFind()
    {
        _findBar.Visibility = Visibility.Collapsed;
        _text.Focus();
    }

    private Button Button(string title, double width, double height, Action click)
    {
        var button = new Button
        {
            Content = title, Width = width, Height = height, Template = _buttonTemplate, Background = _buttonFill,
            Foreground = _primary, FontFamily = UIFonts.System, FontSize = 13, VerticalAlignment = VerticalAlignment.Center,
            HorizontalContentAlignment = HorizontalAlignment.Center, VerticalContentAlignment = VerticalAlignment.Center,
        };
        AutomationProperties.SetName(button, title);
        button.Click += (_, _) => click();
        return button;
    }

    private static ControlTemplate ButtonTemplate()
    {
        var border = new FrameworkElementFactory(typeof(Border), "Chrome");
        border.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
        border.SetValue(Border.CornerRadiusProperty, new CornerRadius(6));
        var content = new FrameworkElementFactory(typeof(ContentPresenter));
        content.SetValue(FrameworkElement.HorizontalAlignmentProperty, new TemplateBindingExtension(Control.HorizontalContentAlignmentProperty));
        content.SetValue(FrameworkElement.VerticalAlignmentProperty, new TemplateBindingExtension(Control.VerticalContentAlignmentProperty));
        border.AppendChild(content);
        var template = new ControlTemplate(typeof(Button)) { VisualTree = border };
        var hover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
        hover.Setters.Add(new Setter(UIElement.OpacityProperty, 0.8, "Chrome"));
        template.Triggers.Add(hover);
        var pressed = new Trigger { Property = System.Windows.Controls.Button.IsPressedProperty, Value = true };
        pressed.Setters.Add(new Setter(UIElement.OpacityProperty, 0.65, "Chrome"));
        template.Triggers.Add(pressed);
        var disabled = new Trigger { Property = UIElement.IsEnabledProperty, Value = false };
        disabled.Setters.Add(new Setter(UIElement.OpacityProperty, 0.45, "Chrome"));
        template.Triggers.Add(disabled);
        return template;
    }

    private Border Rule(UIElement child, bool bottom)
    {
        var border = new Border
        {
            Child = child, BorderBrush = _separator,
            BorderThickness = bottom ? new Thickness(0, 0, 0, 1) : new Thickness(0, 1, 0, 0),
        };
        if (child == _findBar)
            border.SetBinding(UIElement.VisibilityProperty, new System.Windows.Data.Binding("Visibility") { Source = child });
        return border;
    }

    private static TextBlock Label(string text, double fontSize, Brush foreground) => new()
    {
        Text = text, FontSize = fontSize, FontFamily = UIFonts.System, Foreground = foreground,
        VerticalAlignment = VerticalAlignment.Center,
    };

    private static void Dock(DockPanel parent, FrameworkElement child, System.Windows.Controls.Dock dock, double gap)
    {
        DockPanel.SetDock(child, dock);
        child.Margin = dock == System.Windows.Controls.Dock.Left ? new Thickness(0, 0, gap, 0) : new Thickness(gap, 0, 0, 0);
        parent.Children.Add(child);
    }

    private static void Add(Grid grid, UIElement child, int row)
    {
        Grid.SetRow(child, row);
        grid.Children.Add(child);
    }

    private static Color GrayColor(int shade) => Color.FromRgb((byte)shade, (byte)shade, (byte)shade);
    private static Brush Gray(int shade) => GrayColor(shade).ToBrush();

    private sealed class TranslationSpinner(Color color) : FrameworkElement
    {
        private DispatcherTimer? _timer;
        private int _frame;

        public void Start()
        {
            if (_timer != null) return;
            Visibility = Visibility.Visible;
            _timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(80) };
            _timer.Tick += (_, _) => { _frame = (_frame + 1) % 12; InvalidateVisual(); };
            _timer.Start();
        }

        public void Stop()
        {
            _timer?.Stop();
            _timer = null;
            Visibility = Visibility.Collapsed;
        }

        protected override void OnRender(DrawingContext dc)
        {
            for (int i = 0; i < 12; i++)
            {
                double angle = 2 * Math.PI * i / 12;
                var axis = new Vector(Math.Cos(angle), Math.Sin(angle));
                var center = new Point(8, 8);
                var opacity = (12 - (12 + _frame - i) % 12) / 12.0;
                dc.DrawLine(new Pen(color.WithAlpha(opacity).ToBrush(), 1.4), center + axis * 4, center + axis * 7);
            }
        }
    }
}
