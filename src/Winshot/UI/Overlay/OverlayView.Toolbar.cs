using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;
using System.Diagnostics;

namespace Winshot;

public partial class OverlayView
{
    public const string HideBottomToolbarKey = "hideBottomToolbar";
    private readonly Canvas chrome = new() { ClipToBounds = false };
    private readonly ToolbarStripView bottomStrip = new(ToolbarStripView.Orientation.Horizontal);
    private readonly ToolbarStripView rightStrip = new(ToolbarStripView.Orientation.Vertical);
    private readonly ToolOptionsRowView toolOptionsRow = new();
    private readonly ResolutionBoxView resolutionBox = new();
    private readonly OverlayPresetButton presetButton = new();
    private readonly OverlayRecognitionSpinner recognitionSpinner = new();
    private bool showToolbars;
    private bool isRecording;
    private bool isRecognizingText;
    private bool isTranslating;
    private readonly HashSet<object> runningWork = [];
    private Rect optionsRowRect;
    private Rect resolutionBoxRect;
    private FrameworkElement? lastToolbarAnchor;
    private DispatcherTimer? beautifyToolbarTimer;
    private long beautifyToolbarStarted;
    private double beautifyToolbarFrom;
    private double beautifyToolbarTo;
    private double beautifyToolbarProgress = 1;
    public List<ToolbarButton> BottomButtons { get; set; } = [];
    public List<ToolbarButton> RightButtons { get; set; } = [];
    public Rect BottomBarRect { get; set; }
    public Rect RightBarRect { get; set; }

    public bool ShowToolbars
    {
        get => showToolbars;
        set
        {
            if (showToolbars == value)
                return;
            showToolbars = value;
            if (value)
                RebuildToolbarLayout();
            else
                RepositionToolbars();
        }
    }

    public bool IsRecording
    {
        get => isRecording;
        set
        {
            if (isRecording == value)
                return;
            isRecording = value;
            RebuildToolbarLayout();
            DrawChrome();
            DrawBeautifyPreview();
            if (!value)
            {
                StopMicLevelMonitor();
                DismissWebcamPreview();
            }
        }
    }

    public bool TranslateEnabled { get; set; }
    public bool IsTranslating { get => isTranslating; set { isTranslating = value; DrawStatus(); } }
    public bool IsRecognizingText
    {
        get => isRecognizingText;
        set
        {
            isRecognizingText = value;
            if (value)
                ShowToolbars = false;
            DrawStatus();
        }
    }

    /// <summary>Shows the activity indicator over the selection until <see cref="EndWork"/> gets the returned token,
    /// so a model that takes a moment on the CPU doesn't look like an ignored click.</summary>
    public object BeginWork()
    {
        var token = new object();
        runningWork.Add(token);
        DrawStatus();
        return token;
    }

    /// <summary>Ends work begun with <see cref="BeginWork"/>; nothing happens when the overlay was reset since.</summary>
    public void EndWork(object token)
    {
        if (runningWork.Remove(token))
            DrawStatus();
    }

    internal bool IsWorking => runningWork.Count > 0;

    private void InitializeToolbar()
    {
        chrome.Children.Add(bottomStrip);
        chrome.Children.Add(rightStrip);
        chrome.Children.Add(toolOptionsRow);
        chrome.Children.Add(resolutionBox);
        chrome.Children.Add(presetButton);
        chrome.Children.Add(recognitionSpinner);
        toolOptionsRow.OverlayView = this;
        foreach (var strip in new[] { bottomStrip, rightStrip })
        {
            strip.Cursor = Cursors.Arrow;
            strip.OnClick = action => HandleToolbarAction(action);
            strip.OnRightClick = HandleToolbarButtonRightClick;
            strip.PreviewMouseLeftButtonDown += (_, e) =>
            {
                if (FindToolbarButton(e.OriginalSource as DependencyObject) is not { } button)
                    return;
                lastToolbarAnchor = button;
                if (button.Action != ToolbarButtonAction.MoveSelection || State != SelectionState.Selected)
                    return;
                isToolbarMoveDragActive = true;
                if (!ReferenceEquals(VisualTreeHelper.GetParent(chrome), this) && !IsEditorMode)
                    return;
                BeginResize(ResizeHandle.Move, e.GetPosition(this));
                CaptureMouse();
                UpdateCursorForCurrentTool();
                e.Handled = true;
            };
        }
        resolutionBox.OnCommit = (w, h, edited) => { ApplyDisplaySize(w, h, edited); };
        resolutionBox.OnFinishEditing = () => Focus();
        resolutionBox.OnPresets = anchor => ShowResolutionPresetsPopover(anchor, preSelection: false);
        presetButton.MouseLeftButtonUp += (_, e) =>
        {
            ShowResolutionPresetsPopover(presetButton, preSelection: true);
            e.Handled = true;
        };
        UpdateChromePalette();
        RepositionToolbars();
    }

    private static ToolbarButtonView? FindToolbarButton(DependencyObject? item)
    {
        while (item is Visual)
        {
            if (item is ToolbarButtonView button)
                return button;
            item = VisualTreeHelper.GetParent(item);
        }
        return null;
    }

    private void AttachChrome()
    {
        if (ChromeParentView is { } host && !ReferenceEquals(host, this) &&
            !ReferenceEquals(VisualTreeHelper.GetParent(chrome), host))
        {
            if (VisualTreeHelper.GetParent(chrome) is Panel parent)
                parent.Children.Remove(chrome);
            host.Children.Add(chrome);
            host.SizeChanged += ChromeParentSizeChanged;
        }
        RepositionToolbars();
    }

    private void DetachChrome()
    {
        if (VisualTreeHelper.GetParent(chrome) is Panel parent && !ReferenceEquals(parent, this))
        {
            parent.SizeChanged -= ChromeParentSizeChanged;
            parent.Children.Remove(chrome);
            Children.Add(chrome);
        }
    }

    private void ChromeParentSizeChanged(object sender, SizeChangedEventArgs e) => RepositionToolbars();

    public void RebuildToolbarLayout()
    {
        bool hasAnnotations = Annotations.Exists(annotation => annotation.IsMovable);
        BottomButtons = ToolbarLayout.BottomButtons(StartsInSelectionMoveMode ? null : CurrentTool, CurrentColor,
            BeautifyEnabled, BeautifyStyleIndex, hasAnnotations, IsRecording, EffectsActive);
        RightButtons = ToolbarLayout.RightButtons(BeautifyEnabled, BeautifyStyleIndex, hasAnnotations, TranslateEnabled, IsRecording, IsEditorMode);
        if (ShowBeautifyInOptionsRow)
        {
            foreach (var button in BottomButtons)
            {
                if (button.Action is ToolbarButtonAction.Tool || button.Action == ToolbarButtonAction.Beautify)
                    button.IsSelected = button.Action == ToolbarButtonAction.Beautify;
            }
        }
        if (StartsInSelectionMoveMode)
        {
            foreach (var button in RightButtons)
            {
                if (button.Action == ToolbarButtonAction.MoveSelection)
                    button.IsSelected = true;
            }
        }
        UpdateStrip(bottomStrip, BottomButtons);
        UpdateStrip(rightStrip, RightButtons);
        if (ToolHasOptionsRow)
        {
            if (SelectedAnnotation is { } annotation && !ShowBeautifyInOptionsRow)
            {
                if (!ReferenceEquals(toolOptionsRow.EditingAnnotation, annotation))
                    toolOptionsRow.Rebuild(annotation);
            }
            else
            {
                toolOptionsRow.ClearEditingAnnotation();
                toolOptionsRow.Rebuild(CurrentTool);
            }
        }
        UpdateChromePalette();
        RepositionToolbars();
    }

    private static void UpdateStrip(ToolbarStripView strip, List<ToolbarButton> buttons)
    {
        if (strip.ButtonViews.Count == buttons.Count
            && Enumerable.Range(0, buttons.Count).All(i => strip.ButtonViews[i].Action == buttons[i].Action))
            strip.UpdateState(buttons);
        else
            strip.SetButtons(buttons);
    }

    private void RepositionToolbars()
    {
        bool visible = ShowToolbars && State == SelectionState.Selected && !IsScrollCapturing;
        bool bottom = visible && BottomButtons.Count > 0 && (warmingCaptureRendering || !Defaults.Bool(HideBottomToolbarKey));
        bool right = visible && RightButtons.Count > 0;
        bool options = bottom && ToolHasOptionsRow;
        bottomStrip.PassesThrough = rightStrip.PassesThrough = IsEditorMode;
        bottomStrip.Visibility = bottom ? Visibility.Visible : Visibility.Collapsed;
        rightStrip.Visibility = right ? Visibility.Visible : Visibility.Collapsed;
        toolOptionsRow.Visibility = options ? Visibility.Visible : Visibility.Collapsed;
        BottomBarRect = RightBarRect = optionsRowRect = default;
        if (!visible)
        {
            UpdateResolutionBox();
            return;
        }

        var area = IsEditorMode && ChromeParentView is { } parent ? new Rect(parent.RenderSize) : Bounds;
        if (!HasArea(area))
            return;
        var bottomSize = bottom ? MeasureElement(bottomStrip) : default;
        var rightSize = right ? MeasureElement(rightStrip) : default;
        if (options)
            toolOptionsRow.Width = double.NaN;
        var optionSize = options ? MeasureElement(toolOptionsRow) : default;

        var anchor = SelectionRect;
        double beautifyProgress = beautifyToolbarTimer?.IsEnabled == true ? beautifyToolbarProgress : BeautifyEnabled ? 1 : 0;
        if (beautifyProgress > 0 && !IsRecording && HasArea(anchor))
        {
            double pad = Math.Clamp(BeautifyPadding, 0, 1024) * beautifyProgress;
            anchor.Inflate(pad, pad);
            if (BeautifyMode == BeautifyMode.Window && !SelectionIsWindowSnap)
            {
                double title = 28 * beautifyProgress;
                anchor = new Rect(anchor.X, anchor.Y - title, anchor.Width, anchor.Height + title);
            }
        }

        if (IsEditorMode)
        {
            BottomBarRect = new Rect((area.Width - bottomSize.Width) / 2, area.Bottom - bottomSize.Height - 20, bottomSize.Width, bottomSize.Height);
            RightBarRect = new Rect(area.Right - rightSize.Width - 20, area.Top + 36, rightSize.Width, rightSize.Height);
        }
        else
        {
            const double optionReserve = 38;
            bool fitsRight = anchor.Right < area.Right - 50;
            bool fitsLeft = anchor.Left > area.Left + 50;
            bool narrow = !fitsRight && !fitsLeft && anchor.Width < area.Width * .5;
            double rx = narrow ? anchor.Right - rightSize.Width : fitsRight ? anchor.Right + 6
                : fitsLeft ? anchor.Left - rightSize.Width - 6 : SelectionRect.Right - rightSize.Width - 6;
            double ry = narrow ? anchor.Bottom + 6 : anchor.Top;
            rx = ClampInside(rx, rightSize.Width, area.Width);
            ry = ClampInside(ry, rightSize.Height, area.Height);
            var rightFrame = new Rect(rx, ry, rightSize.Width, rightSize.Height);
            double bx = ClampInside(Center(anchor).X - bottomSize.Width / 2, bottomSize.Width, area.Width);
            double below = anchor.Bottom + 6;
            double above = anchor.Top - optionReserve - 6 - bottomSize.Height;
            bool belowFits = below + bottomSize.Height + optionReserve <= area.Bottom - 4;
            bool aboveFits = above >= area.Top + 4;
            bool Overlaps(double y) => new Rect(bx, y, bottomSize.Width, bottomSize.Height + optionReserve).IntersectsWith(rightFrame);
            double by = belowFits && !Overlaps(below) ? below : aboveFits && !Overlaps(above) ? above
                : belowFits ? below : aboveFits ? above : ClampInside(SelectionRect.Bottom - optionReserve - 6 - bottomSize.Height, bottomSize.Height + optionReserve, area.Height);
            var occupied = new Rect(bx, by, bottomSize.Width, bottomSize.Height + optionReserve);
            if (bottom && right && occupied.IntersectsWith(rightFrame))
            {
                if (occupied.Right + 4 + rightSize.Width <= area.Right - 4)
                    rx = occupied.Right + 4;
                else if (occupied.Left - 4 - rightSize.Width >= area.Left + 4)
                    rx = occupied.Left - 4 - rightSize.Width;
                else if (occupied.Bottom + 4 + rightSize.Height <= area.Bottom - 4)
                    ry = occupied.Bottom + 4;
                else if (occupied.Top - 4 - rightSize.Height >= area.Top + 4)
                    ry = occupied.Top - 4 - rightSize.Height;
            }
            BottomBarRect = new Rect(bx, by, bottomSize.Width, bottomSize.Height);
            RightBarRect = new Rect(rx, ry, rightSize.Width, rightSize.Height);
        }

        Place(bottomStrip, BottomBarRect);
        Place(rightStrip, RightBarRect);
        if (options)
        {
            double width = Math.Max(bottomSize.Width, Math.Max(optionSize.Width, toolOptionsRow.ContentWidth));
            double y = IsEditorMode ? BottomBarRect.Top - optionSize.Height - 2 : BottomBarRect.Bottom + 2;
            optionsRowRect = new Rect(ClampInside(Center(BottomBarRect).X - width / 2, width, area.Width), y, width, optionSize.Height);
            toolOptionsRow.Width = width;
            Place(toolOptionsRow, optionsRowRect);
        }
        UpdateResolutionBox();
        UpdateWebcamSetupPreview();
    }

    private void AnimateBeautifyToolbar(bool previous, bool enabled)
    {
        beautifyToolbarFrom = beautifyToolbarTimer?.IsEnabled == true ? beautifyToolbarProgress : previous ? 1 : 0;
        beautifyToolbarTo = enabled ? 1 : 0;
        beautifyToolbarProgress = beautifyToolbarFrom;
        beautifyToolbarStarted = Stopwatch.GetTimestamp();
        beautifyToolbarTimer ??= new DispatcherTimer(TimeSpan.FromSeconds(1d / 60), DispatcherPriority.Render,
            (_, _) =>
            {
                double t = Math.Min(1, Stopwatch.GetElapsedTime(beautifyToolbarStarted).TotalSeconds / .2);
                double eased = 1 - (1 - t) * (1 - t);
                beautifyToolbarProgress = beautifyToolbarFrom + (beautifyToolbarTo - beautifyToolbarFrom) * eased;
                RepositionToolbars();
                if (t >= 1)
                    beautifyToolbarTimer?.Stop();
            }, Dispatcher);
        beautifyToolbarTimer.Start();
    }

    private static double ClampInside(double position, double size, double limit) => Math.Max(4, Math.Min(position, limit - size - 4));
    private static Size MeasureElement(FrameworkElement element)
    {
        element.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        return element.DesiredSize;
    }
    private static void Place(FrameworkElement element, Rect rect)
    {
        SetLeft(element, rect.X);
        SetTop(element, rect.Y);
    }

    public void UpdateResolutionBox()
    {
        bool visible = ShouldShowResolutionBox() && State != SelectionState.Idle && !IsScrollCapturing
            && HasSelectionArea(SelectionRect) && (ShowToolbars || State == SelectionState.Selecting);
        resolutionBox.Visibility = visible ? Visibility.Visible : Visibility.Collapsed;
        resolutionBoxRect = default;
        if (!visible)
            return;

        var (w, h) = SelectionDisplaySize;
        resolutionBox.SetDimensions(w, h);
        resolutionBox.SetActivePresetLabel(LockedAspect != null ? $"{LockedAspect:0.##}:1" : null);
        var size = resolutionBox.PreferredSize;
        double x = Math.Max(2, Math.Min(Center(SelectionRect).X - resolutionBox.DimensionsCenterX, Bounds.Right - size.Width - 2));
        const double gap = 8;
        var top = new Rect(x, SelectionRect.Top - gap - size.Height, size.Width, size.Height);
        var bottom = new Rect(x, SelectionRect.Bottom + gap, size.Width, size.Height);
        var insideTop = new Rect(x, SelectionRect.Top + gap, size.Width, size.Height);
        var insideBottom = new Rect(x, SelectionRect.Bottom - gap - size.Height, size.Width, size.Height);
        bool Fits(Rect rect) => rect.Top >= 2 && rect.Bottom <= Bounds.Bottom - 2;
        double Overlap(Rect rect) => Area(rect, BottomBarRect) + Area(rect, RightBarRect) + Area(rect, optionsRowRect);
        static double Area(Rect rect, Rect other)
        {
            var intersection = Rect.Intersect(rect, other);
            return HasArea(intersection) ? intersection.Width * intersection.Height : 0;
        }
        var candidates = new[] { top, bottom, insideTop, insideBottom };
        resolutionBoxRect = candidates.Where(Fits).OrderBy(Overlap).FirstOrDefault();
        if (!HasArea(resolutionBoxRect))
            resolutionBoxRect = new Rect(x, Math.Max(2, Math.Min(top.Y, Bounds.Bottom - size.Height - 2)), size.Width, size.Height);
        Place(resolutionBox, resolutionBoxRect);
    }

    public bool IsPointOnChrome(Point point)
    {
        return Contains(BottomBarRect) || Contains(RightBarRect) || Contains(optionsRowRect) || Contains(resolutionBoxRect);
        bool Contains(Rect rect) => HasArea(rect) && rect.Contains(point);
    }

    private FrameworkElement? AnchorFor(ToolbarButtonAction action) =>
        bottomStrip.ButtonViews.Concat(rightStrip.ButtonViews).FirstOrDefault(button => button.Action == action) ?? lastToolbarAnchor;

    public void HandleToolbarAction(ToolbarButtonAction action, Point mousePoint = default)
    {
        if (action is ToolbarButtonAction.Tool tool)
        {
            CommitTextFieldIfNeeded();
            ShowBeautifyInOptionsRow = false;
            CurrentTool = tool.Value;
            RebuildToolbarLayout();
            UpdateCursorForCurrentTool();
            DrawLive();
            return;
        }
        if (action is not ToolbarButtonAction.Simple simple)
            return;
        switch (simple.Value)
        {
            case ToolbarSimpleAction.Color: ShowColorPickerPopover(ColorPickerTarget.DrawColor, AnchorFor(action)); break;
            case ToolbarSimpleAction.Loupe: HandleToolbarAction(new ToolbarButtonAction.Tool(AnnotationTool.Loupe)); return;
            case ToolbarSimpleAction.AdjustSelection: AutoAdjustSelection(); break;
            case ToolbarSimpleAction.MoveSelection: ToggleSelectionMoveMode(); return;
            case ToolbarSimpleAction.Undo: Undo(); return;
            case ToolbarSimpleAction.Redo: Redo(); return;
            case ToolbarSimpleAction.Copy: OverlayDelegate?.OverlayViewDidConfirm(); return;
            case ToolbarSimpleAction.Save: OverlayDelegate?.OverlayViewDidRequestSave(); return;
            case ToolbarSimpleAction.Pin: OverlayDelegate?.OverlayViewDidRequestPin(); return;
            case ToolbarSimpleAction.Ocr: OverlayDelegate?.OverlayViewDidRequestOCR(); return;
            case ToolbarSimpleAction.Upload:
                if (Defaults.Bool("uploadConfirmEnabled"))
                    ConfirmUpload();
                else
                    OverlayDelegate?.OverlayViewDidRequestUpload();
                return;
            case ToolbarSimpleAction.Share: OverlayDelegate?.OverlayViewDidRequestShare(AnchorFor(action)); return;
            case ToolbarSimpleAction.AutoRedact: PerformAutoRedact(); return;
            case ToolbarSimpleAction.RemoveBackground: OverlayDelegate?.OverlayViewDidRequestRemoveBackground(); return;
            case ToolbarSimpleAction.InvertColors: InvertImageColors(); return;
            case ToolbarSimpleAction.Effects: ShowEffectsPopover(AnchorFor(action)); break;
            case ToolbarSimpleAction.Beautify:
                CommitTextFieldIfNeeded();
                EnsureCustomBeautifyBackgroundLoaded();
                ShowBeautifyInOptionsRow = true;
                break;
            case ToolbarSimpleAction.BeautifyStyle:
                UpdateBeautifySwatch((BeautifyStyleIndex + 1) % Math.Max(1, BeautifyRenderer.Styles.Count));
                break;
            case ToolbarSimpleAction.Translate:
                TranslateEnabled = !TranslateEnabled;
                if (TranslateEnabled)
                    _ = PerformTranslate(TranslationService.TargetLanguage);
                else
                {
                    intelligenceGeneration++;
                    IsTranslating = false;
                    Annotations.RemoveAll(item => item.Tool == AnnotationTool.TranslateOverlay);
                    RefreshAnnotations(rebuildToolbar: false);
                }
                break;
            case ToolbarSimpleAction.Record: OverlayDelegate?.OverlayViewDidRequestEnterRecordingMode(); return;
            case ToolbarSimpleAction.StartRecord: OverlayDelegate?.OverlayViewDidRequestStartRecording(SelectionRect); return;
            case ToolbarSimpleAction.StopRecord:
            case ToolbarSimpleAction.Cancel: OverlayDelegate?.OverlayViewDidCancel(); return;
            case ToolbarSimpleAction.MouseHighlight: ToggleDefault("recordMouseHighlight"); break;
            case ToolbarSimpleAction.ShowKeystrokes: ToggleDefault("recordKeystroke"); break;
            case ToolbarSimpleAction.SystemAudio: ToggleDefault("recordSystemAudio"); break;
            case ToolbarSimpleAction.MicAudio: SetMicAudio(!Defaults.Bool("recordMicAudio")); return;
            case ToolbarSimpleAction.Webcam: ToggleWebcamOverlay(); break;
            case ToolbarSimpleAction.Detach: OverlayDelegate?.OverlayViewDidRequestDetach(); return;
            case ToolbarSimpleAction.ScrollCapture: OverlayDelegate?.OverlayViewDidRequestScrollCapture(SelectionRect); return;
            case ToolbarSimpleAction.AddCapture: OverlayDelegate?.OverlayViewDidRequestAddCapture(); return;
            case ToolbarSimpleAction.RecordSettings: ShowRecordingSettingsPopover(AnchorFor(action)); break;
            default: return;
        }

        RebuildToolbarLayout();
    }

    private static void ToggleDefault(string key) => Defaults.Set(key, !Defaults.Bool(key));

    private void UpdateToolbarColorSwatch()
    {
        foreach (var button in BottomButtons)
        {
            if (button.Action == ToolbarButtonAction.Color)
                button.BgColor = CurrentColor;
        }
        if (BottomButtons.Count > 0)
            bottomStrip.UpdateState(BottomButtons);
        toolOptionsRow.UpdateSwatchColors();
    }

    private void HandleToolbarButtonRightClick(ToolbarButtonAction action, FrameworkElement anchorView)
    {
        if (action == ToolbarButtonAction.AutoRedact)
            ShowRedactTypePopover(default, anchorView);
        else if (action == ToolbarButtonAction.Upload)
            ShowUploadConfirmPopover(default, anchorView);
        else if (action == ToolbarButtonAction.Translate)
            ShowTranslatePopover(default, anchorView);
        else if (action == ToolbarButtonAction.Save)
        {
            bool saveAs = SaveActionPreference.Current == SaveActionPreference.SaveToFolder;
            var name = Path.GetFileName(SaveDirectoryAccess.DisplayPath);
            ShowNativeMenu(anchorView, [saveAs
                ? new NativeMenuItem(L("Save As..."), () => OverlayDelegate?.OverlayViewDidRequestSaveAs())
                : new NativeMenuItem($"{L("Save to")} {name}", () => OverlayDelegate?.OverlayViewDidRequestFileSave())]);
        }
        else if (action == ToolbarButtonAction.ShowKeystrokes)
            ShowKeystrokeModeMenu(anchorView);
        else if (action == ToolbarButtonAction.MicAudio)
            ShowMicDeviceMenu(anchorView);
        else if (action == ToolbarButtonAction.Webcam)
            ShowWebcamDeviceMenu(anchorView);
    }

    private void ShowNativeMenu(FrameworkElement anchor, List<NativeMenuItem> items)
    {
        if (Window.GetWindow(this) is { } owner && PresentationSource.FromVisual(anchor) != null)
            NativeMenu.Show(items, anchor.PointToScreen(default), new WindowInteropHelper(owner).Handle);
    }

    private sealed class OverlayPresetButton : FrameworkElement
    {
        public OverlayPresetButton()
        {
            Width = 34;
            Height = 28;
            Cursor = Cursors.Hand;
            Visibility = Visibility.Collapsed;
            ToolTip = L("Resolution Presets");
        }

        protected override void OnMouseEnter(MouseEventArgs e) { base.OnMouseEnter(e); InvalidateVisual(); }
        protected override void OnMouseLeave(MouseEventArgs e) { base.OnMouseLeave(e); InvalidateVisual(); }

        protected override void OnRender(DrawingContext context)
        {
            var rect = new Rect(RenderSize);
            context.DrawRoundedRectangle((IsMouseOver ? ToolbarLayout.AccentColor : ToolbarLayout.BgColor).ToBrush(), null, rect, 6, 6);
            SymbolIcons.Draw(context, "aspectratio", new Rect(9, 6, 16, 16), ToolbarLayout.IconColor.ToBrush());
        }
    }

    /// <summary>macshot's activity indicator: a 32 pt spinner on a dark rounded 56 pt square, readable over any
    /// screenshot.</summary>
    private sealed class OverlayRecognitionSpinner : Border
    {
        public const double Side = 56;
        private static readonly Brush Fill = Frozen(new SolidColorBrush(Color.FromArgb(217, 26, 26, 26)));

        public OverlayRecognitionSpinner()
        {
            Width = Height = Side;
            CornerRadius = new CornerRadius(12);
            Background = Fill;
            Padding = new Thickness(12);
            Visibility = Visibility.Collapsed;
            IsHitTestVisible = false;
            var spokes = new Spokes();
            Child = spokes;
            IsVisibleChanged += (_, _) =>
            {
                var animation = IsVisible ? new System.Windows.Media.Animation.DoubleAnimation(0, 360, TimeSpan.FromSeconds(.8))
                {
                    RepeatBehavior = System.Windows.Media.Animation.RepeatBehavior.Forever
                } : null;
                spokes.Rotation.BeginAnimation(RotateTransform.AngleProperty, animation);
            };
        }

        private static T Frozen<T>(T freezable) where T : Freezable
        {
            freezable.Freeze();
            return freezable;
        }

        private sealed class Spokes : FrameworkElement
        {
            private const double Size = 32;
            private static readonly Pen[] Segments = Enumerable.Range(0, 12)
                .Select(index => Frozen(new Pen(Colors.White.WithAlpha(.15 + .85 * index / 11).ToBrush(), 2.8)
                {
                    StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round,
                })).ToArray();
            public readonly RotateTransform Rotation = new(0, Size / 2, Size / 2);

            public Spokes()
            {
                Width = Height = Size;
                IsHitTestVisible = false;
                RenderTransform = Rotation;
            }

            protected override void OnRender(DrawingContext context)
            {
                var center = new Point(Size / 2, Size / 2);
                for (int i = 0; i < Segments.Length; i++)
                {
                    double angle = i * Math.Tau / Segments.Length;
                    var unit = new Vector(Math.Cos(angle), Math.Sin(angle));
                    context.DrawLine(Segments[i], center + unit * 8, center + unit * 13.5);
                }
            }
        }
    }
}
