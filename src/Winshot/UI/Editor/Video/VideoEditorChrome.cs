using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Shell;

namespace Winshot;

public sealed class VideoEditorTopBar : Grid
{
    internal const double BarHeight = 52;
    internal EditorCaptionButtons CaptionButtons { get; } = new(BarHeight);
    public VideoIconButton UndoButton { get; }
    public VideoIconButton RedoButton { get; }
    public TextBlock TitleLabel { get; } = VideoEditorStyle.Label("", 13, 600);
    public TextBlock SubtitleLabel { get; } = VideoEditorStyle.Label("", 11, color: VideoEditorStyle.TextTertiary, mono: true);
    public TextBlock StatusLabel { get; } = VideoEditorStyle.Label("", 11.5, 500, VideoEditorStyle.TextSecondary);
    public VideoPillButton ExportButton { get; }
    public VideoPillButton CopyButton { get; }

    public VideoEditorTopBar(VideoEditorWindowController target)
    {
        Height = BarHeight;
        Background = VideoEditorStyle.Window.ToBrush();
        UndoButton = new("arrow.uturn.backward", 13, L("Undo"), target.UndoAction);
        RedoButton = new("arrow.uturn.forward", 13, L("Redo"), target.RedoAction);
        WindowChrome.SetIsHitTestVisibleInChrome(UndoButton, true);
        WindowChrome.SetIsHitTestVisibleInChrome(RedoButton, true);
        var edits = VideoEditorStyle.Stack(Orientation.Horizontal, 2, UndoButton, RedoButton);
        edits.HorizontalAlignment = HorizontalAlignment.Left;
        edits.VerticalAlignment = VerticalAlignment.Center;
        edits.Margin = new Thickness(84, 0, 0, 0);
        Children.Add(edits);

        ExportButton = new VideoPillButton(L("Export"), "square.and.arrow.up").Primary();
        ExportButton.Click += (_, _) => target.ShowExportPanel(ExportButton);
        CopyButton = new(L("Copy"), "doc.on.doc", target.CopyAction) { ToolTip = L("Copy the edited video to the clipboard") };
        ExportButton.Height = CopyButton.Height = 30;
        WindowChrome.SetIsHitTestVisibleInChrome(CopyButton, true);
        WindowChrome.SetIsHitTestVisibleInChrome(ExportButton, true);
        var actions = VideoEditorStyle.Stack(Orientation.Horizontal, 8, CopyButton, ExportButton);
        actions.HorizontalAlignment = HorizontalAlignment.Right;
        actions.VerticalAlignment = VerticalAlignment.Center;
        actions.Margin = new Thickness(0, 0, 16 + EditorCaptionButtons.TotalWidth, 0);
        Children.Add(actions);

        TitleLabel.TextAlignment = SubtitleLabel.TextAlignment = TextAlignment.Center;
        var titles = VideoEditorStyle.Stack(Orientation.Vertical, 1, TitleLabel, SubtitleLabel);
        titles.HorizontalAlignment = HorizontalAlignment.Center;
        titles.VerticalAlignment = VerticalAlignment.Center;
        Children.Add(titles);

        StatusLabel.TextAlignment = TextAlignment.Right;
        StatusLabel.HorizontalAlignment = HorizontalAlignment.Right;
        Children.Add(StatusLabel);
        void FitLabels()
        {
            titles.MaxWidth = ActualWidth * .4;
            var right = actions.ActualWidth + 30 + EditorCaptionButtons.TotalWidth;
            StatusLabel.Margin = new Thickness(0, 0, right, 0);
            StatusLabel.MaxWidth = Math.Max(0, (ActualWidth - titles.ActualWidth) / 2 - right - 12);
        }
        SizeChanged += (_, _) => FitLabels();
        actions.SizeChanged += (_, _) => FitLabels();
        titles.SizeChanged += (_, _) => FitLabels();

        Children.Add(new Border { Background = VideoEditorStyle.Separator.ToBrush(), Height = 1, VerticalAlignment = VerticalAlignment.Bottom });
        Children.Add(CaptionButtons);
    }
}

public sealed class VideoStageToolbar : Border
{
    internal static readonly string[] AspectLabels = [L("Auto"), "16:9", "9:16", "1:1", "4:3", "3:4", "4:5", "16:10"];
    public ComboBox AspectPopup { get; }
    public VideoPillButton CropButton { get; }
    public VideoPillButton ResetCropButton { get; }
    private bool refreshing;

    public VideoStageToolbar(VideoEditorWindowController target)
    {
        Height = 44;
        Background = VideoEditorStyle.Stage.ToBrush();
        CropButton = new(L("Crop"), "crop", target.ToggleCrop) { Height = 26 };
        ResetCropButton = new(L("Reset"), action: target.ResetCrop) { Height = 26, Visibility = Visibility.Collapsed };
        AspectPopup = VideoEditorStyle.PopUpButton(AspectLabels, 0);
        AspectPopup.Height = 24;
        AspectPopup.VerticalAlignment = VerticalAlignment.Center;
        AspectPopup.ToolTip = L("Aspect ratio");
        AutomationProperties.SetName(AspectPopup, L("Aspect ratio"));
        AspectPopup.SelectionChanged += (_, _) =>
        {
            if (!refreshing && AspectPopup.SelectedIndex >= 0) target.AspectChanged((VideoAspectRatio)AspectPopup.SelectedIndex);
        };
        var stack = VideoEditorStyle.Stack(Orientation.Horizontal, 8, VideoEditorStyle.Icon("aspectratio", 13, VideoEditorStyle.TextSecondary),
            AspectPopup, Divider(), CropButton, ResetCropButton);
        stack.HorizontalAlignment = HorizontalAlignment.Center;
        stack.VerticalAlignment = VerticalAlignment.Center;
        Child = stack;
    }

    public void SetAspect(VideoAspectRatio aspect)
    {
        refreshing = true;
        AspectPopup.SelectedIndex = (int)aspect;
        refreshing = false;
    }

    internal static Border Divider() => new()
    {
        Width = 1, Height = 18, Background = VideoEditorStyle.Separator.ToBrush(),
        VerticalAlignment = VerticalAlignment.Center
    };
}

public sealed class VideoTransportBar : Grid
{
    public VideoPillButton AddButton { get; }
    public VideoPillButton AutoZoomButton { get; }
    public VideoIconButton PlayButton { get; }
    public VideoIconButton PreviousButton { get; }
    public VideoIconButton NextButton { get; }
    public TextBlock TimeLabel { get; } = VideoEditorStyle.Label("0:00.00", 13, 600, mono: true);
    public TextBlock DurationLabel { get; } = VideoEditorStyle.Label("/ 0:00.00", 13, color: VideoEditorStyle.TextTertiary, mono: true);
    public VideoIconButton MuteButton { get; }
    public VideoIconButton ZoomOutButton { get; }
    public VideoIconButton ZoomInButton { get; }
    public VideoPillButton FitButton { get; }

    public VideoTransportBar(VideoEditorWindowController target)
    {
        Height = 50;
        Background = VideoEditorStyle.Panel.ToBrush();
        AddButton = new(L("Add"), "plus", chevron: true);
        AddButton.Click += (_, _) => target.ShowAddMenu(AddButton);
        AutoZoomButton = new(L("Auto Zoom"), "wand.and.stars", target.AutoZoom);
        PlayButton = new("play.fill", 16, L("Play"), target.TogglePlayAction) { Width = 36, Height = 34, CornerRadius = 17, Tint = Colors.White };
        PreviousButton = new("backward.end.fill", 12, L("Previous edit"), target.PreviousEditAction);
        NextButton = new("forward.end.fill", 12, L("Next edit"), target.NextEditAction);
        MuteButton = new("speaker.wave.2.fill", 13, L("Mute"), target.ToggleMuteAction);
        ZoomOutButton = new("minus.magnifyingglass", 13, L("Zoom out timeline"), target.TimelineZoomOut);
        ZoomInButton = new("plus.magnifyingglass", 13, L("Zoom in timeline"), target.TimelineZoomIn);
        FitButton = new(L("Fit"), action: target.TimelineFit);

        var divider = VideoStageToolbar.Divider();
        var left = VideoEditorStyle.Stack(Orientation.Horizontal, 8, AddButton, AutoZoomButton);
        var center = VideoEditorStyle.Stack(Orientation.Horizontal, 6, TimeLabel, DurationLabel, divider, PreviousButton, PlayButton, NextButton);
        DurationLabel.Margin = new Thickness(4, 0, 0, 0);
        divider.Margin = new Thickness(14, 0, 0, 0);
        PreviousButton.Margin = new Thickness(10, 0, 0, 0);
        var right = VideoEditorStyle.Stack(Orientation.Horizontal, 4, MuteButton, VideoStageToolbar.Divider(), ZoomOutButton, FitButton, ZoomInButton);
        left.HorizontalAlignment = HorizontalAlignment.Left;
        left.Margin = new Thickness(14, 0, 0, 0);
        center.HorizontalAlignment = HorizontalAlignment.Center;
        right.HorizontalAlignment = HorizontalAlignment.Right;
        right.Margin = new Thickness(0, 0, 14, 0);
        foreach (var stack in new[] { left, center, right })
        {
            stack.VerticalAlignment = VerticalAlignment.Center;
            Children.Add(stack);
        }
        Children.Add(new Border { Height = 1, Background = VideoEditorStyle.Separator.ToBrush(), VerticalAlignment = VerticalAlignment.Top });
    }

    public void SetPlaying(bool playing)
    {
        PlayButton.Symbol = playing ? "pause.fill" : "play.fill";
        var text = playing ? L("Pause") : L("Play");
        PlayButton.ToolTip = text;
        AutomationProperties.SetName(PlayButton, text);
    }

    public void SetMuted(bool muted)
    {
        MuteButton.Symbol = muted ? "speaker.slash.fill" : "speaker.wave.2.fill";
        MuteButton.IsActive = muted;
        var text = muted ? L("Unmute") : L("Mute");
        MuteButton.ToolTip = text;
        AutomationProperties.SetName(MuteButton, text);
    }

    public static string Format(double seconds)
    {
        var hundredths = (long)Math.Round(Math.Max(0, seconds) * 100, MidpointRounding.AwayFromZero);
        var minutes = hundredths / 6000;
        var s = hundredths / 100 % 60;
        var fraction = hundredths % 100;
        return minutes >= 60 ? $"{minutes / 60}:{minutes % 60:00}:{s:00}.{fraction:00}" : $"{minutes}:{s:00}.{fraction:00}";
    }
}
