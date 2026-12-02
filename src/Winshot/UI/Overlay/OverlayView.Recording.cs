using NAudio.CoreAudioApi;
using System.Windows.Controls;

namespace Winshot;

public partial class OverlayView
{
    public int? SessionRecordingFPS { get; set; }
    public string? SessionRecordingOnStop { get; set; }
    public int? SessionRecordingDelay { get; set; }
    public bool? SessionHideRecordingHUD { get; set; }

    public bool IsScrollCapturing { get; private set; }
    public int ScrollCaptureStripCount { get; set; }
    public Size ScrollCapturePixelSize { get; set; }
    public int ScrollCaptureMaxHeight { get; set; }
    public bool ScrollCaptureAutoScrolling { get; set; }
    private ScrollCaptureHUDPanel? scrollCaptureHUDPanel;
    private int scrollEscape;
    private WebcamOverlay? webcamSetupPreview;
    private DispatcherTimer? microphoneMeter;
    private MMDevice? microphoneDevice;

    public void StartScrollCaptureMode()
    {
        if (IsScrollCapturing)
            return;
        IsScrollCapturing = true;
        ScrollCaptureStripCount = 0;
        ScrollCapturePixelSize = default;
        ScrollCaptureAutoScrolling = false;
        scrollEscape = GlobalHotkeys.Register(0x1B, GlobalHotkeys.Modifiers.None,
            () => OverlayDelegate?.OverlayViewDidRequestCancelScrollCapture());
        var panel = new ScrollCaptureHUDPanel();
        panel.HudView.OnStop = () => OverlayDelegate?.OverlayViewDidRequestStopScrollCapture();
        panel.HudView.OnToggleAutoScroll = () => OverlayDelegate?.OverlayViewDidRequestToggleAutoScroll();
        panel.PreviewKeyDown += (_, e) => e.Handled = HandleKeyDown(e.Key, Keyboard.Modifiers, e.IsRepeat);
        scrollCaptureHUDPanel = panel;
        UpdateScrollCaptureHUD();
        panel.Show();
        panel.ExcludeFromCapture();
        RepositionToolbars();
        DrawAllLayers();
    }

    public void StopScrollCaptureMode()
    {
        if (!IsScrollCapturing)
            return;
        IsScrollCapturing = false;
        GlobalHotkeys.Unregister(scrollEscape);
        scrollEscape = 0;
        scrollCaptureHUDPanel?.Close();
        scrollCaptureHUDPanel = null;
        RepositionToolbars();
        DrawAllLayers();
    }

    public void UpdateScrollCaptureHUD()
    {
        var panel = scrollCaptureHUDPanel;
        if (panel == null)
            return;
        panel.HudView.Update(ScrollCaptureStripCount, ScrollCapturePixelSize, CaptureRenderScale, ScrollCaptureMaxHeight, ScrollCaptureAutoScrolling);
        if (CaptureScreen is { } screen)
            panel.Position(screen.LocalToGlobalPixel(SelectionRect), screen);
        else if (Window.GetWindow(this) is { IsVisible: true } window)
            panel.Position(SelectionRect, window);
    }

    public void RefreshSelectionChrome()
    {
        DrawChrome();
        DrawLive();
        RepositionToolbars();
    }

    private void ShowKeystrokeModeMenu(FrameworkElement anchor)
    {
        bool all = Defaults.Bool("keystrokeShowAll");
        ShowNativeMenu(anchor,
        [
            new NativeMenuItem(L("Shortcuts Only"), () => Defaults.Set("keystrokeShowAll", false)) { IsChecked = !all },
            new NativeMenuItem(L("All Keystrokes"), () => Defaults.Set("keystrokeShowAll", true)) { IsChecked = all }
        ]);
    }

    private void ShowMicDeviceMenu(FrameworkElement anchor)
    {
        bool enabled = Defaults.Bool("recordMicAudio");
        var preferred = Defaults.String("selectedMicDeviceUID");
        var items = new List<NativeMenuItem>
        {
            new(L("None"), () => SetMicAudio(false)) { IsChecked = !enabled },
            NativeMenuItem.Separator()
        };
        try
        {
            using var enumerator = new MMDeviceEnumerator();
            if (preferred == null && enumerator.HasDefaultAudioEndpoint(DataFlow.Capture, Role.Multimedia))
            {
                using var defaultDevice = enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Multimedia);
                preferred = defaultDevice.ID;
            }
            foreach (var device in enumerator.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active))
            {
                using (device)
                {
                    var id = device.ID;
                    items.Add(new NativeMenuItem(device.FriendlyName, () =>
                    {
                        Defaults.Set("selectedMicDeviceUID", id);
                        SetMicAudio(true);
                    }) { IsChecked = enabled && preferred == id });
                }
            }
        }
        catch (Exception ex)
        {
            Log.Warn($"Microphone enumeration failed: {ex.Message}");
        }
        ShowNativeMenu(anchor, items);
    }

    private void SetMicAudio(bool enabled)
    {
        Defaults.Set("recordMicAudio", enabled);
        if (enabled)
            StartMicLevelMonitor();
        else
            StopMicLevelMonitor();
        RebuildToolbarLayout();
    }

    public void StartMicLevelMonitor()
    {
        StopMicLevelMonitor();
        if (!IsRecording || !Defaults.Bool("recordMicAudio"))
            return;
        try
        {
            using var enumerator = new MMDeviceEnumerator();
            microphoneDevice = Defaults.String("selectedMicDeviceUID") is { Length: > 0 } id
                ? enumerator.GetDevice(id)
                : enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Multimedia);
            microphoneMeter = new DispatcherTimer(DispatcherPriority.Background, Dispatcher)
            {
                Interval = TimeSpan.FromMilliseconds(100)
            };
            microphoneMeter.Tick += ReadMicrophoneLevel;
            microphoneMeter.Start();
        }
        catch (Exception ex)
        {
            Log.Warn($"Microphone level monitoring failed: {ex.Message}");
        }
    }

    private void ReadMicrophoneLevel(object? sender, EventArgs e)
    {
        try
        {
            SetMicrophoneButtonLevel(microphoneDevice?.AudioMeterInformation.MasterPeakValue ?? 0);
        }
        catch (Exception ex)
        {
            Log.Warn(ex.Message);
            StopMicLevelMonitor();
        }
    }

    private void SetMicrophoneButtonLevel(float level)
    {
        var button = rightStrip.ButtonViews.FirstOrDefault(item => item.Action == ToolbarButtonAction.MicAudio);
        if (button != null)
            button.MicLevel = level;
    }

    public void StopMicLevelMonitor()
    {
        microphoneMeter?.Stop();
        microphoneMeter = null;
        microphoneDevice?.Dispose();
        microphoneDevice = null;
        SetMicrophoneButtonLevel(0);
    }

    private void ToggleWebcamOverlay()
    {
        ToggleDefault("recordWebcam");
        UpdateWebcamSetupPreview();
    }

    private async void ShowWebcamDeviceMenu(FrameworkElement anchor)
    {
        bool enabled = Defaults.Bool("recordWebcam");
        var selected = Defaults.String("selectedCameraDeviceUID");
        var items = new List<NativeMenuItem>
        {
            new(L("None"), () =>
            {
                Defaults.Set("recordWebcam", false);
                DismissWebcamPreview();
                RebuildToolbarLayout();
            }) { IsChecked = !enabled },
            NativeMenuItem.Separator()
        };
        try
        {
            var cameras = await WebcamOverlay.AvailableCameras();
            foreach (var camera in cameras)
            {
                selected ??= camera.Id;
                items.Add(new NativeMenuItem(camera.Name, () =>
                {
                    Defaults.Set("selectedCameraDeviceUID", camera.Id);
                    Defaults.Set("recordWebcam", true);
                    DismissWebcamPreview();
                    UpdateWebcamSetupPreview();
                    RebuildToolbarLayout();
                }) { IsChecked = enabled && selected == camera.Id });
            }
        }
        catch (Exception ex)
        {
            Log.Warn($"Camera enumeration failed: {ex.Message}");
        }
        if (IsRecording && IsVisible)
            ShowNativeMenu(anchor, items);
    }

    public void UpdateWebcamSetupPreview()
    {
        if (!IsRecording || !Defaults.Bool("recordWebcam") || CaptureScreen is not { } screen || !HasArea(SelectionRect)
            || !IsLoaded)
        {
            DismissWebcamPreview();
            return;
        }
        try
        {
            if (webcamSetupPreview == null)
            {
                var preview = new WebcamOverlay(screen);
                preview.OnPreviewFailure = ex =>
                {
                    if (!ReferenceEquals(preview, webcamSetupPreview))
                        return;
                    DismissWebcamPreview();
                    Log.Warn($"Webcam preview unavailable: {ex.Message}");
                };
                preview.StartPreview(Defaults.String("selectedCameraDeviceUID"));
                preview.SetDraggable(true);
                webcamSetupPreview = preview;
                preview.Show();
                preview.ExcludeFromCapture();
            }
            var position = Defaults.String("webcamPosition") switch
            {
                "bottomLeft" => WebcamPosition.BottomLeft, "topLeft" => WebcamPosition.TopLeft,
                "topRight" => WebcamPosition.TopRight, _ => WebcamPosition.BottomRight
            };
            var shape = Defaults.String("webcamShape") == "roundedRect" ? WebcamShape.RoundedRect : WebcamShape.Circle;
            webcamSetupPreview.Configure(position, WebcamSizeExtensions.SavedPoints, shape, screen.LocalToGlobalPixel(SelectionRect),
                WebcamPlacement.SavedFreeCenter);
        }
        catch (Exception ex)
        {
            DismissWebcamPreview();
            Log.Warn($"Webcam preview unavailable: {ex.Message}");
        }
    }

    private void DismissWebcamPreview()
    {
        var preview = DetachWebcamSetupPreview();
        if (preview == null)
            return;
        preview.StopPreview();
        preview.Close();
    }

    public WebcamOverlay? DetachWebcamSetupPreview()
    {
        var preview = webcamSetupPreview;
        webcamSetupPreview = null;
        return preview;
    }

    public void ShowRecordingSettingsPopover(FrameworkElement? anchorView)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;

        var grid = new Grid { Width = 240, Margin = new Thickness(10, 8, 10, 8) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(78) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(140) });
        int fps = SessionRecordingFPS ?? Defaults.Integer("recordingFPS", 30);
        int[] rates = [15, 30, 60, 120];
        AddRow(L("FPS:"), Picker(rates.Select(value => value.ToString()).ToArray(),
            Array.FindIndex(rates, value => value >= fps) is var index && index >= 0 ? index : 3, i => SessionRecordingFPS = rates[i]));
        string[] modes = ["editor", "finder", "clipboard", "save"];
        int whenDone = Math.Max(0, Array.IndexOf(modes, SessionRecordingOnStop ?? Defaults.String("recordingOnStop", "editor")));
        AddRow(L("When done:"), Picker([L("Open editor"), L("Show in Finder"), L("Copy to clipboard"), L("Save + copy to clipboard")],
            whenDone, i => SessionRecordingOnStop = modes[i]));

        int[] delays = [0, 3, 5, 10, 30];
        int delay = Math.Max(0, Array.IndexOf(delays, SessionRecordingDelay ?? Defaults.Integer("captureDelaySeconds")));
        AddRow(L("Delay:"), Picker(delays.Select(value => value == 0 ? L("None") : LF("%d seconds", value)).ToArray(),
            delay, i => SessionRecordingDelay = delays[i]));

        if (Defaults.Bool("recordWebcam"))
        {
            string[] positions = ["bottomLeft", "bottomRight", "topLeft", "topRight"];
            int position = Math.Max(0, Array.IndexOf(positions, Defaults.String("webcamPosition", "bottomRight")));
            AddRow(L("Cam pos:"), Picker(["↙", "↘", "↖", "↗"], position, i =>
            {
                Defaults.Set("webcamPosition", positions[i]);
                UpdateWebcamSetupPreview();
            }));
            var size = new Slider
            {
                Minimum = WebcamSizeExtensions.MinPoints, Maximum = WebcamSizeExtensions.MaxPoints, Value = WebcamSizeExtensions.SavedPoints
            };
            size.ValueChanged += (_, e) =>
            {
                WebcamSizeExtensions.Save(e.NewValue);
                UpdateWebcamSetupPreview();
            };
            AddRow(L("Cam size:"), size);
            AddRow(L("Cam shape:"), Picker(["●", "▢"], Defaults.String("webcamShape") == "roundedRect" ? 1 : 0, i =>
            {
                Defaults.Set("webcamShape", i == 0 ? "circle" : "roundedRect");
                UpdateWebcamSetupPreview();
            }));
        }

        var hide = new CheckBox
        {
            Content = L("Hide controls"), Foreground = ToolbarLayout.IconColor.ToBrush(),
            IsChecked = SessionHideRecordingHUD ?? Defaults.Bool("hideRecordingHUD"), VerticalAlignment = VerticalAlignment.Center
        };
        hide.Checked += (_, _) => SessionHideRecordingHUD = true;
        hide.Unchecked += (_, _) => SessionHideRecordingHUD = false;
        AddRow("", hide);
        ShowPopover(grid, new Size(240, 16 + grid.RowDefinitions.Count * 28), anchorView, SelectionRect);

        void AddRow(string label, FrameworkElement control)
        {
            int row = grid.RowDefinitions.Count;
            grid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(28) });
            var text = new TextBlock
            {
                Text = label, FontSize = 11, FontFamily = UIFonts.System, Foreground = ToolbarLayout.SecondaryLabelColor.ToBrush(),
                VerticalAlignment = VerticalAlignment.Center
            };
            control.Height = 22;
            Grid.SetRow(text, row);
            Grid.SetRow(control, row);
            Grid.SetColumn(control, 1);
            grid.Children.Add(text);
            grid.Children.Add(control);
        }

        static ComboBox Picker(string[] choices, int selected, Action<int> changed)
        {
            var combo = new ComboBox { ItemsSource = choices, SelectedIndex = selected, FontSize = 11 };
            combo.SelectionChanged += (_, _) =>
            {
                if (combo.SelectedIndex >= 0)
                    changed(combo.SelectedIndex);
            };
            return combo;
        }
    }
}
