using System.Windows.Controls;
using Microsoft.Win32;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private FrameworkElement MakeCaptureTabView()
    {
        var (scroll, stack) = Pane();
        Heading(stack, L("Capture"));

        var modes = SavePreferenceExtensions.QuickCaptureSettingsOrder;
        Put(stack, Row(L("Enter / Quick Capture:"), Popup(modes.Select(m => m.Title).ToArray(),
            Array.IndexOf(modes, QuickCaptureMode.Current),
            i => SetInteger(SavePreferenceExtensions.QuickCaptureModeKey, (int)modes[i]))), 6);
        AddToggle(stack, L("Also open in Editor"), "quickCaptureOpenEditor");
        AddToggle(stack, L("Close editor after copying"), "closeEditorAfterCopy", spacing: 8);
        Put(stack, Row(L("Pin position:"), Popup([L("Center of screen"), L("Original capture position")],
            Defaults.Integer("pinPlacement"), i => SetInteger("pinPlacement", i))), 8);
        int ocr = Defaults.Integer("ocrAction", Defaults.Bool("autoCopyOCRText", true) ? 0 : 1);
        Put(stack, Row(L("OCR & QR Capture:"), Popup(
            [L("Show window + copy to clipboard"), L("Show window only"), L("Copy to clipboard only")],
            ocr, value => SetInteger("ocrAction", value))), 12);

        AddToggle(stack, L("Open in Editor right after selection"), "openEditorAfterSelection");
        AddToggle(stack, L("Play sound on capture"), "playCopySound", true);
        AddToggle(stack, L("Start captures in move mode"), "startCapturesInMoveMode");
        Put(stack, Indented(Toggle(L("Remember last selected tool"), "rememberLastTool", true,
            enabled => { if (!enabled) OverlayView.ResetRememberedTool(); })), 6);
        AddToggle(stack, L("Show floating thumbnail after capture"), "showFloatingThumbnail", true);
        AddThumbnailSettings(stack);

        AddToggle(stack, L("Show snap alignment guides"), "snapGuidesEnabled", true);
        AddToggle(stack, L("Snap selection edges to image boundaries"), "boundarySnapEnabled", true);
        AddToggle(stack, L("Enhance browser and Electron element snapping"), "browserElementSnapEnabled", true, 4);
        Put(stack, Indented(Note(L("Builds the target app's accessibility tree in Element mode. Disable this if a browser or Electron app becomes slow or has input issues."))), 6);
        AddToggle(stack, L("Capture mouse cursor in screenshot"), "captureCursor");
        AddToggle(stack, L("Double-click selection to copy"), "doubleClickToCopy", true);
        AddToggle(stack, L("Hide capture instructions"), "hideCaptureInstructions");
        AddToggle(stack, L("Disable shadow outside selection"), "disableSelectionOutsideShadow", spacing: 20);

        Heading(stack, L("Output"));
        var actions = Enum.GetValues<SaveActionPreference>();
        Put(stack, Row(L("Save action:"), Popup(actions.Select(a => a.Title).ToArray(),
            (int)SaveActionPreference.Current, i => SetInteger(SavePreferenceExtensions.SaveActionKey, (int)actions[i]))), 8);
        AddSaveFolder(stack, recording: false);
        AddToggle(stack, L("Copy Path"), "copyPathAfterSave", spacing: 8);
        Action refreshPreview = AddFilenameTemplate(stack, recording: false, bottom: 8);
        AddImageFormat(stack, refreshPreview);
        AddHistorySettings(stack);
        AddCaptureMenuOrder(stack);
        return scroll;
    }

    private void AddThumbnailSettings(StackPanel stack)
    {
        var dismiss = Stepper(Defaults.Integer("thumbnailAutoDismiss", 5), 0, 60, 1, 40,
            value => SetInteger("thumbnailAutoDismiss", value));
        Put(stack, Indented(Row(L("  Dismiss after:"), dismiss.Field, dismiss.Buttons, Note(L("sec (0 = never)"), 11))), 6);

        var stacking = Popup([L("Stack (keep all)"), L("Replace (show only latest)")],
            Defaults.Bool("thumbnailStacking", true) ? 0 : 1, i => Defaults.Set("thumbnailStacking", i == 0));
        AddThumbnailPopup(stack, L("  Multiple previews:"), stacking);
        AddThumbnailPopup(stack, L("  Click on preview:"), StringPopup("thumbnailClickAction",
        [
            ("dismiss", L("Dismiss")), ("openEditor", L("Open in Editor")),
            ("copy", L("Copy & dismiss")), ("nothing", L("Do nothing")),
        ]));
        AddThumbnailPopup(stack, L("  When opened in Editor:"), StringPopup("thumbnailEditBehavior",
        [
            ("dismiss", L("Close preview")), ("keep", L("Keep in stack")),
            ("returnAfterClose", L("Return to stack when editor closes")),
        ]));
        AddThumbnailPopup(stack, L("  Position:"), StringPopup("thumbnailCorner", CornerChoices()));

        var scale = Defaults.Double("thumbnailScale", 1);
        scale = double.IsFinite(scale) ? Math.Clamp(scale, .5, 2) : 1;
        var sizeLabel = Text(Percent(scale * 100), 11, Secondary, mono: true);
        var slider = Slider(scale, .5, 2, 120, value =>
        {
            Defaults.Set("thumbnailScale", value);
            sizeLabel.Text = Percent(value * 100);
        });
        Put(stack, Indented(Row(L("  Preview size:"), slider, sizeLabel)), 8);
        AddToggle(stack, L("Fit image in preview (letterbox)"), "thumbnailLetterbox", spacing: 8);
    }

    private void AddThumbnailPopup(Panel stack, string label, ComboBox popup)
    {
        popup.MaxWidth = 182;
        Put(stack, Indented(Row(label, popup)), 8);
    }

    private void AddImageFormat(Panel stack, Action refreshPreview)
    {
        var formats = ImageEncoder.AvailableFormats;
        var clipboardFormat = Toggle(L("Also copy to the clipboard in this format"), "clipboardIncludesImageFormat");
        var qualityLabel = Text(Percent(Math.Truncate(ImageEncoder.Quality * 100)), 12, mono: true);
        qualityLabel.Width = 44;
        var slider = Slider(Math.Truncate(ImageEncoder.Quality * 100), 10, 100, 160, value =>
        {
            int percent = (int)Math.Round(value, MidpointRounding.AwayFromZero);
            qualityLabel.Text = Percent(percent);
            Defaults.Set("imageQuality", percent / 100.0);
        });
        slider.TickFrequency = 1;
        slider.IsSnapToTickEnabled = true;
        var qualityRow = RowWithLabelWidth(L("Quality:"), 140, slider, qualityLabel);
        var qualityCaption = (TextBlock)qualityRow.Children[0];

        void UpdateAvailability(ImageEncoder.Format format)
        {
            slider.IsEnabled = format.HasQuality;
            qualityLabel.Foreground = qualityCaption.Foreground = slider.IsEnabled ? Foreground : Tertiary;
            clipboardFormat.IsEnabled = format != ImageEncoder.Format.Png;
        }
        UpdateAvailability(ImageEncoder.CurrentFormat);
        var format = Popup(formats.Select(f => f.DisplayName).ToArray(),
            Array.IndexOf(formats.ToArray(), ImageEncoder.CurrentFormat), i =>
            {
                var selected = formats[i];
                Defaults.Set("imageFormat", selected.ToString().ToLowerInvariant());
                UpdateAvailability(selected);
                refreshPreview();
            });

        Put(stack, Row(L("Image format:"), format), 6);
        Put(stack, Indented(clipboardFormat), 2);
        Put(stack, Indented(Note(L("PNG is always included so every app can paste"), tertiary: true)), 8);
        Put(stack, qualityRow, 8);
        AddToggle(stack, L("Save at standard resolution (1x)"), "downscaleRetina", spacing: 2);
        Put(stack, Indented(Note(L("Halves dimensions on Retina displays, ~4x smaller files"), tertiary: true)), 6);
    }

    private void AddHistorySettings(Panel stack)
    {
        var size = Stepper(Defaults.Integer("historySize", 10), 0, 50, 1, 40, value =>
        {
            SetInteger("historySize", value);
            ScreenshotHistory.Shared.PruneToMax();
        });

        void EnableSize(bool unlimited)
        {
            size.Field.Opacity = unlimited ? .35 : 1;
            size.Buttons.IsEnabled = !unlimited;
        }

        var unlimited = Toggle(L("Unlimited"), "historyUnlimited", changed: EnableSize);
        unlimited.FontSize = 11;
        EnableSize(unlimited.IsChecked == true);
        Put(stack, Row(L("History size:"), size.Field, size.Buttons, Note(L("(0 = off)"), 11), unlimited), 8);
        Put(stack, Indented(Toggle(L("Order history by last edit"), "historyOrderByLastEdit", true,
            _ => ScreenshotHistory.Shared.ApplyHistoryOrderPreference(persist: true))), 2);
        Put(stack, Indented(Note(L("Edited screenshots move to the top. Off keeps them in capture order."), tertiary: true)), 20);
    }

    private void AddCaptureMenuOrder(Panel stack)
    {
        Heading(stack, L("Menu Bar Order"));
        Put(stack, Indented(Note(L("Choose the order of capture actions in the macshot menu bar menu."))), 6);
        var order = CaptureMenuItemIDs.OrderedItems();
        var rows = new StackPanel();

        void Rebuild()
        {
            rows.Children.Clear();
            for (int index = 0; index < order.Count; index++)
            {
                int itemIndex = index;
                var item = order[index];
                void Move(int direction)
                {
                    int target = itemIndex + direction;
                    (order[itemIndex], order[target]) = (order[target], order[itemIndex]);
                    CaptureMenuItemIDs.SaveOrder(order);
                    Rebuild();
                    NotifyHotkeyChanged();
                    var newRow = (DockPanel)rows.Children[target];
                    Keyboard.Focus((Button)newRow.Children[direction < 0 ? 0 : 1]);
                }
                var up = IconButton("chevron.up", L("Move up"), _ => Move(-1), 26, 24, bordered: true);
                up.IsEnabled = index > 0;
                var down = IconButton("chevron.down", L("Move down"), _ => Move(1), 26, 24, bordered: true);
                down.IsEnabled = index < order.Count - 1;
                var row = new DockPanel { Height = 30 };
                // Add the rightmost item first: DockPanel consumes the outside edge.
                DockPanel.SetDock(down, Dock.Right);
                DockPanel.SetDock(up, Dock.Right);
                up.Margin = new Thickness(8, 0, 8, 0);
                row.Children.Add(down);
                row.Children.Add(up);
                var icon = Icon(item.SymbolName(), 18);
                icon.Margin = new Thickness(0, 0, 8, 0);
                row.Children.Add(icon);
                var title = Text(item.Title());
                title.TextTrimming = TextTrimming.CharacterEllipsis;
                row.Children.Add(title);
                rows.Children.Add(row);
            }
        }

        Rebuild();
        var box = Box(rows, 0);
        box.Padding = new Thickness(8, 6, 8, 6);
        box.MinWidth = 300;
        box.HorizontalAlignment = HorizontalAlignment.Left;
        Put(stack, Indented(box), 8);
        var reset = Button(L("Reset to default"), _ =>
        {
            CaptureMenuItemIDs.ResetOrder();
            order = CaptureMenuItemIDs.OrderedItems();
            Rebuild();
            NotifyHotkeyChanged();
        });
        Put(stack, Indented(reset), 20);
    }

    private void AddSaveFolder(Panel stack, bool recording)
    {
        string DisplayPath() => recording ? SaveDirectoryAccess.RecordingDisplayPath : SaveDirectoryAccess.DisplayPath;
        var path = Field("", recording ? 192 : 240, readOnly: true);
        void UpdatePath()
        {
            var full = DisplayPath();
            path.Text = TruncateMiddle(full, path.Width - 14, path, path.FontFamily, path.FontSize, Foreground);
            path.ToolTip = full;
        }
        UpdatePath();
        var browse = Button(L("Browse…"), _ =>
        {
            string? hint = recording ? SaveDirectoryAccess.RecordingDirectoryHint() : SaveDirectoryAccess.DirectoryHint();
            var dialog = new OpenFolderDialog { Title = L("Save folder:") };
            if (Directory.Exists(hint)) dialog.InitialDirectory = hint;
            if (dialog.ShowDialog(Window) != true) return;
            if (recording) SaveDirectoryAccess.SaveRecordingDirectory(dialog.FolderName);
            else SaveDirectoryAccess.Save(dialog.FolderName);
            UpdatePath();
        });

        var label = L("Save folder:");
        var row = recording ? Row(label, path, browse, Button(L("Clear"), _ =>
        {
            SaveDirectoryAccess.ClearRecordingDirectory();
            UpdatePath();
        })) : Row(label, path, browse);
        Put(stack, row, 8);
    }

    private Action AddFilenameTemplate(Panel stack, bool recording, double bottom)
    {
        string key = recording ? FilenameFormatter.RecordingUserDefaultsKey : FilenameFormatter.UserDefaultsKey;
        string fallback = recording ? FilenameFormatter.DefaultRecordingTemplate : FilenameFormatter.DefaultTemplate;
        var field = Field(Defaults.String(key, fallback), 260, mono: true, placeholder: fallback);
        var preview = Note("");
        preview.TextWrapping = TextWrapping.NoWrap;
        preview.TextTrimming = TextTrimming.CharacterEllipsis;

        void Preview()
        {
            string template = string.IsNullOrWhiteSpace(field.Text) ? fallback : field.Text;
            var sample = new DateTimeOffset(new DateTime(2026, 4, 17, 14, 22, 5));
            var parts = FilenameFormatter.FormatRelativePath(template,
                windowTitle: !recording && template.Contains("{window}") ? "Example Window" : null,
                appName: "Safari", index: template.Contains("{index}") ? 1 : null, date: sample, fallback: fallback);
            var full = $"{L("Preview:")} {string.Join("/", parts)}.{(recording ? "mp4" : ImageEncoder.FileExtension)}";
            preview.Text = TruncateMiddle(full, ContentWidth - 40 - Indent - 12, preview,
                preview.FontFamily, preview.FontSize, Secondary);
        }

        field.TextChanged += (_, _) => { Defaults.Set(key, field.Text); Preview(); };
        CommitOnEnterOrBlur(field, () =>
        {
            if (string.IsNullOrWhiteSpace(field.Text)) field.Text = fallback;
        });
        var reset = Button(L("Reset"), _ =>
        {
            field.Text = fallback;
            Defaults.Set(key, fallback);
            Preview();
        });
        Put(stack, Row(L("Filename:"), field, FilenameInfo(), reset), 2);
        Put(stack, Indented(preview), bottom);
        Preview();
        return Preview;
    }

    // Defaults.Long accepts an exact Int64 when the value was just set in memory.
    private static void SetInteger(string key, int value) => Defaults.Set(key, (long)value);
    private static string Percent(double value) => LF("%d%%", (int)Math.Round(value, MidpointRounding.AwayFromZero));
}
