using System.Windows.Controls;
using System.Windows.Interop;
using static Winshot.ImageContextMenu;

namespace Winshot;

public sealed class HistoryOverlayController
{
    private const double PanelHeight = 240;
    private const double AnimationDuration = .12;
    private Window? panel;
    private Window? backdropWindow;
    private HistoryPanelView? contentView;
    private IDisposable? historyObserver;
    private CancellationTokenSource? animation;
    private Rect panelFrame;
    private bool dragInProgress;
    private bool contextMenuOpen;
    private bool dialogOpen;
    private DispatcherTimer? shareOwnerTimeout;
    private readonly Dictionary<string, Task> pendingTransforms = [];
    public Action? OnDismiss { get; set; }

    public void Show()
    {
        if (panel != null) return;
        if (EditorWindowChrome.PreferredScreen() is not { } screen) { OnDismiss?.Invoke(); return; }
        Rect pixels = EditorWindowChrome.PixelRect(screen.PixelBounds);
        Rect work = EditorWindowChrome.PixelRect(screen.PixelWorkArea);
        var backdrop = new Border { Background = Colors.Black.WithAlpha(1 / 255.0).ToBrush() };
        backdrop.MouseDown += (_, _) => Dismiss();
        backdropWindow = EditorWindowChrome.Panel(backdrop);
        backdropWindow.SetPixelBounds(EditorWindowChrome.PixelFrame(pixels));
        backdropWindow.OrderFrontRegardless();

        double width = Math.Max(1, Math.Min(pixels.Width - 40 * screen.Scale, 1200 * screen.Scale));
        panelFrame = new Rect(pixels.Left + (pixels.Width - width) / 2, work.Top, width, PanelHeight * screen.Scale);
        contentView = new HistoryPanelView(this);
        panel = EditorWindowChrome.Panel(contentView, activate: true);
        var win = panel;
        win.Opacity = 0;
        win.SetPixelBounds(EditorWindowChrome.PixelFrame(HiddenFrame()));
        win.Deactivated += (_, _) =>
        {
            if (!contextMenuOpen && !dialogOpen && !dragInProgress && panel == win) Dismiss();
        };
        if (HwndSource.FromHwnd(win.Handle) is { } source) source.AddHook(HorizontalWheelHook);
        win.MakeKeyAndOrderFront();
        contentView.Focus();
        ReloadEntries();
        historyObserver = AppNotifications.Observe(ScreenshotHistory.DidChange, _ => ReloadEntries());
        Animate(win, panelFrame, -3, 1);
    }

    private nint HorizontalWheelHook(nint hwnd, int message, nint wParam, nint lParam, ref bool handled)
    {
        const int horizontalMouseWheel = 0x020E;
        if (message == horizontalMouseWheel && contentView is { } view)
        {
            view.ScrollBy((short)((long)wParam >> 16) * 2.0 / 3);
            handled = true;
        }
        return 0;
    }

    private Rect HiddenFrame()
    {
        var result = panelFrame;
        result.Y -= panelFrame.Height;
        return result;
    }

    private void Animate(Window window, Rect frame, double curve, double opacity, Action? completed = null)
    {
        animation?.Cancel();
        animation?.Dispose();
        animation = new CancellationTokenSource();
        EditorWindowChrome.AnimateWindow(window, frame, AnimationDuration, curve, opacity, animation.Token, completed);
    }

    private void ReloadEntries() => contentView?.LoadEntries(ScreenshotHistory.Shared.Entries);

    public void HideForDrag()
    {
        dragInProgress = true;
        animation?.Cancel();
        backdropWindow?.Hide();
        if (panel != null) panel.Opacity = 0;
    }

    public void ConfirmClearHistory()
    {
        Dismiss(immediate: true);
        AppController.Shared.ConfirmClearHistory();
    }

    public void Dismiss() => Dismiss(immediate: dragInProgress);

    private void Dismiss(bool immediate)
    {
        if (panel is not { } win) return;
        panel = null;
        shareOwnerTimeout?.Stop();
        shareOwnerTimeout = null;
        historyObserver?.Dispose();
        historyObserver = null;
        backdropWindow?.Close();
        backdropWindow = null;
        contentView?.Dispose();
        contentView = null;

        if (immediate)
        {
            animation?.Cancel();
            Finished();
        }
        else Animate(win, HiddenFrame(), 3, 0, Finished);

        void Finished()
        {
            win.Close();
            var dismissed = OnDismiss;
            OnDismiss = null;
            dismissed?.Invoke();
        }
    }

    private static HistoryEntry? EntryAt(int index)
    {
        var entries = ScreenshotHistory.Shared.Entries;
        return index >= 0 && index < entries.Count ? entries[index] : null;
    }

    public void CopyAndDismiss(int index)
    {
        if (EntryAt(index) == null) return;
        ScreenshotHistory.Shared.CopyEntry(index);
        if (Defaults.Bool("playCopySound", true)) CaptureSound.Shared.Play();
        Dismiss();
    }

    public void DeleteEntry(int index)
    {
        if (EntryAt(index) is { } entry) ScreenshotHistory.Shared.RemoveEntry(entry.Id);
        ReloadEntries();
    }

    public async void OpenInEditor(int index)
    {
        if (EntryAt(index) is not { } entry) return;
        var history = ScreenshotHistory.Shared;
        var owner = panel;
        var (editable, image) = await Task.Run(() =>
        {
            var data = entry.HasAnnotations ? history.LoadEditableCapture(entry) : null;
            return (data, data == null ? history.LoadImage(entry) : null);
        });
        if (owner == null || panel != owner || (editable == null && image == null)) return;
        Dismiss(immediate: true);
        if (editable != null)
            DetachedEditorWindowController.Open(editable.RawImage, annotations: editable.Annotations,
                historyEntryID: entry.Id, editState: editable.EditState);
        else
            DetachedEditorWindowController.Open(image!, historyEntryID: entry.Id, disableBeautify: true);
    }

    public async void PinToScreen(int index)
    {
        var owner = panel;
        if (await LoadImage(index) is not { } image || owner == null || panel != owner) return;
        Dismiss();
        AppController.Shared.ShowPin(image);
    }

    public async void QuickLook(int index)
    {
        if (EntryAt(index) is not { } entry) return;
        var file = ScreenshotHistory.Shared.FileURL(entry);
        Dismiss(immediate: true);
        if (await Task.Run(() => BitmapUtil.TryLoad(file)) is { } image)
            EditorWindowChrome.QuickLook(image, file);
    }

    public async void SaveToFile(int index)
    {
        if (EntryAt(index) is not { } entry) return;
        var owner = panel;
        if (await Task.Run(() => ScreenshotHistory.Shared.LoadImage(entry)) is not { } image ||
            owner == null || panel != owner) return;
        var template = Defaults.String(FilenameFormatter.UserDefaultsKey) ?? FilenameFormatter.DefaultTemplate;
        var filename = $"{FilenameFormatter.Format(template, date: entry.Timestamp)}.{ImageEncoder.FileExtension}";
        dialogOpen = true;
        ImageSaveService.ShowSavePanel(image, suggestedFilename: filename, sheetWindow: panel, completion: _ => dialogOpen = false);
    }

#if !OFFLINE
    public async void UploadEntry(int index)
    {
        var owner = panel;
        if (await LoadImage(index) is not { } image || owner == null || panel != owner) return;
        Dismiss(immediate: true);
        AppController.Shared.UploadImage(image);
    }
#endif

    public async void RunOCR(int index)
    {
        var owner = panel;
        if (await LoadImage(index) is not { } image || owner == null || panel != owner) return;
        Dismiss(immediate: true);
        AppController.Shared.RunOCR(image);
    }

    public async void TransformEntry(int index, ImageContextTransform transform)
    {
        if (EntryAt(index) is not { } entry) return;
        var prior = pendingTransforms.GetValueOrDefault(entry.Id) ?? Task.CompletedTask;
        var task = TransformAfter(prior, entry.Id);
        pendingTransforms[entry.Id] = task;
        try { await task; }
        finally
        {
            if (pendingTransforms.GetValueOrDefault(entry.Id) == task) pendingTransforms.Remove(entry.Id);
        }

        async Task TransformAfter(Task previous, string id)
        {
            try
            {
                await previous;
                var history = ScreenshotHistory.Shared;
                if (history.Entries.FirstOrDefault(item => item.Id == id) is not { } current) return;
                var image = await Task.Run(() => history.LoadImage(current)?.MacshotTransformed(transform));
                if (image == null) return;
                var published = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                history.UpdateEntry(id, image, null, null, completion: _ => published.TrySetResult());
                await published.Task;
            }
            catch (Exception ex) { Log.Error("Could not transform history image", ex); }
        }
    }

    public void OpenEntry(int index)
    {
        if (EntryAt(index) is not { } entry) return;
        var file = ScreenshotHistory.Shared.FileURL(entry);
        Dismiss(immediate: true);
        EditorNative.OpenWith(IntPtr.Zero, file);
    }

    public async void ShareEntry(int index)
    {
        if (EntryAt(index) is not { } entry || panel is not { } win) return;
        var file = ScreenshotHistory.Shared.FileURL(entry);
        // Keep the HWND alive for the shell's deferred DataRequested event.
        backdropWindow?.Close();
        backdropWindow = null;
        animation?.Cancel();
        win.Opacity = 0;
        dialogOpen = true;
        var leftForShare = false;
        win.Deactivated += (_, _) => leftForShare = true;
        win.Activated += (_, _) =>
        {
            if (leftForShare && panel == win) Dismiss(immediate: true);
        };
        try
        {
            await ShareService.Share(file, win.Handle);
            if (panel == win) shareOwnerTimeout = MainThread.AsyncAfter(30, () => Dismiss(immediate: true));
        }
        catch (Exception ex)
        {
            Log.Error("Could not share history image", ex);
            Dismiss(immediate: true);
        }
    }

    private static Task<BitmapSource?> LoadImage(int index) => EntryAt(index) is { } entry
        ? Task.Run(() => ScreenshotHistory.Shared.LoadImage(entry)) : Task.FromResult<BitmapSource?>(null);

    public void ShowContextMenu(int globalIndex, Point point, FrameworkElement view)
    {
        if (EntryAt(globalIndex) is not { } entry || panel is not { } owner) return;
        int CurrentIndex()
        {
            var entries = ScreenshotHistory.Shared.Entries;
            for (int i = 0; i < entries.Count; i++)
                if (entry.Id == entries[i].Id) return i;
            return -1;
        }

        var items = new List<NativeMenuItem>
        {
            Item(L("Copy"), "doc.on.doc", () => CopyAndDismiss(CurrentIndex()), "Ctrl+C"),
            Item(L("Save As..."), "square.and.arrow.down", () => SaveToFile(CurrentIndex()), "Ctrl+S"),
            NativeMenuItem.Separator(),
            Item(L("Open in Editor"), "pencil", () => OpenInEditor(CurrentIndex()), "Ctrl+E"),
            Item(L("Pin to Screen"), "pin.fill", () => PinToScreen(CurrentIndex()))
        };
#if !OFFLINE
        items.Add(Item(L("Upload"), "icloud.and.arrow.up", () => UploadEntry(CurrentIndex())));
#endif
        items.Add(Item(L("Quick Look"), "eye", () => QuickLook(CurrentIndex()), "Space"));
        items.Add(Item(L("Run OCR & QR"), "text.viewfinder", () => RunOCR(CurrentIndex())));
        items.Add(NativeMenuItem.Separator());
        AddTransformItems(items, transform => TransformEntry(CurrentIndex(), transform));
        items.Add(NativeMenuItem.Separator());
        items.Add(OpenWithItem(() => OpenEntry(CurrentIndex())));
        items.Add(ShareItem(() => ShareEntry(CurrentIndex())));
        items.Add(NativeMenuItem.Separator());
        items.Add(Item(L("Delete"), "trash", () => DeleteEntry(CurrentIndex()), "Delete"));

        contextMenuOpen = true;
        try { NativeMenu.Show(items, view.PointToScreen(point), owner.Handle); }
        finally { contextMenuOpen = false; }
    }

    internal static FrameworkElement RenderView(IReadOnlyList<HistoryEntry> entries)
    {
        var view = new HistoryPanelView(null);
        view.LoadEntries(entries);
        return view;
    }

    private sealed class HistoryPanelView : FrameworkElement, IDisposable
    {
        private enum HistoryFilter { All, Screenshots, Gifs }
        private const double CardWidth = 200, CardHeight = 160, CardGap = 14, SidePadding = 24, TopBarHeight = 50;
        private const double CardStride = CardWidth + CardGap;
        private const int PreviewCacheLimit = 150, PreviewPrefetchLookahead = 12;
        private readonly HistoryOverlayController? controller;
        private IReadOnlyList<HistoryEntry> entries = [];
        private List<int> filteredIndices = [];
        private HistoryFilter activeFilter;
        private int hoveredIndex = -1;
        private int selectedIndex = -1;
        private readonly Rect[] filterTabs = new Rect[3];
        private Rect trashButtonRect;
        private double scrollOffset;
        private Point? mouseDownPoint;
        private string? pressedEntryID;
        private bool disposed;
        private readonly Dictionary<HistoryEntry, BitmapSource?> previews = [];
        private readonly LinkedList<HistoryEntry> previewOrder = [];
        private readonly HashSet<HistoryEntry> previewLoads = [];

        public HistoryPanelView(HistoryOverlayController? controller)
        {
            this.controller = controller;
            Focusable = true;
            RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);
            SizeChanged += (_, _) => PrefetchPreviews();
        }

        public void LoadEntries(IReadOnlyList<HistoryEntry> updated)
        {
            var current = updated.ToHashSet();
            foreach (var old in previews.Keys.Where(entry => !current.Contains(entry)).ToArray())
            {
                previews.Remove(old);
                previewOrder.Remove(old);
            }
            previewLoads.RemoveWhere(entry => !current.Contains(entry));
            entries = updated.ToArray();
            ApplyFilter();
        }

        private void ApplyFilter()
        {
            filteredIndices = Enumerable.Range(0, entries.Count).Where(i => activeFilter switch
            {
                HistoryFilter.Screenshots => entries[i].FileExtension.Equals("png", StringComparison.OrdinalIgnoreCase),
                HistoryFilter.Gifs => entries[i].FileExtension.Equals("gif", StringComparison.OrdinalIgnoreCase),
                _ => true
            }).ToList();
            selectedIndex = filteredIndices.Count == 0 ? -1 : 0;
            hoveredIndex = -1;
            scrollOffset = 0;
            PrefetchPreviews();
            InvalidateVisual();
        }

        private double MaxScroll => Math.Max(0, SidePadding * 2 + filteredIndices.Count * CardStride - CardGap - ActualWidth);

        private Rect CardRect(int index) => new(SidePadding + index * CardStride - scrollOffset, TopBarHeight + 8, CardWidth, CardHeight);

        private (int Start, int End) VisibleRange(int lookahead = 0) =>
            (Math.Max(0, (int)Math.Floor((scrollOffset - SidePadding - CardWidth) / CardStride) + 1 - lookahead),
             Math.Min(filteredIndices.Count, (int)Math.Ceiling((scrollOffset + ActualWidth - SidePadding) / CardStride) + lookahead));

        private void PrefetchPreviews()
        {
            if (disposed || controller == null) return;
            var (start, end) = VisibleRange(PreviewPrefetchLookahead);
            for (int i = start; i < end; i++)
                RequestPreview(entries[filteredIndices[i]]);
        }

        private async void RequestPreview(HistoryEntry entry)
        {
            if (entry.Thumbnail != null || previews.ContainsKey(entry) || !previewLoads.Add(entry)) return;
            var urls = ScreenshotHistory.Shared.PreviewURLs(entry);
            BitmapSource? image = null;
            try { image = await Task.Run(() => HistoryImageSnapshot.Preview(urls)); }
            catch (Exception ex) { Log.Error("History preview failed", ex); }
            if (disposed || !previewLoads.Remove(entry)) return;
            previews[entry] = image;
            previewOrder.AddLast(entry);
            while (previews.Count > PreviewCacheLimit && previewOrder.First is { } first)
            {
                previews.Remove(first.Value);
                previewOrder.RemoveFirst();
            }
            InvalidateVisual();
        }

        private BitmapSource? CachedPreview(HistoryEntry entry)
        {
            if (entry.Thumbnail != null) return entry.Thumbnail;
            if (!previews.TryGetValue(entry, out var bitmap)) return null;
            previewOrder.Remove(entry);
            previewOrder.AddLast(entry);
            return bitmap;
        }

        protected override void OnRender(DrawingContext context)
        {
            var bounds = new Rect(RenderSize);
            if (bounds.Width < 1 || bounds.Height < TopBarHeight) return;
            var background = ColorExtensions.White(.10, .92);
            context.DrawRoundedRectangle(background.ToBrush(), new Pen(Colors.White.WithAlpha(.08).ToBrush(), 1),
                new Rect(.5, .5, bounds.Width - 1, bounds.Height - 1), 14, 14);
            DrawFilterTabs(context);
            if (filteredIndices.Count == 0)
            {
                EditorWindowChrome.DrawCentered(context, L("No captures yet"),
                    new Rect(0, TopBarHeight, bounds.Width, bounds.Height - TopBarHeight), 14, Colors.White.WithAlpha(.3), 500);
                return;
            }
            var clip = new Rect(0, TopBarHeight, bounds.Width, bounds.Height - TopBarHeight);
            context.PushClip(new RectangleGeometry(clip));
            var (start, end) = VisibleRange();
            for (int i = start; i < end; i++)
                DrawCard(context, entries[filteredIndices[i]], CardRect(i), i == hoveredIndex, i == selectedIndex);
            var transparent = background.WithAlpha(0);
            if (scrollOffset > 0)
                context.DrawRectangle(new LinearGradientBrush(background, transparent, 0), null, new Rect(0, clip.Y, 30, clip.Height));
            if (scrollOffset < MaxScroll)
                context.DrawRectangle(new LinearGradientBrush(transparent, background, 0), null, new Rect(bounds.Width - 30, clip.Y, 30, clip.Height));
            context.Pop();
        }

        private void DrawFilterTabs(DrawingContext context)
        {
            const double gap = 6;
            var titles = new[] { L("All"), L("Screenshots"), L("GIFs") };
            var widths = titles.Select(title => UIFonts.Text(title, 13, Colors.White, 500).Width + 32).ToArray();
            double x = (ActualWidth - widths.Sum() - gap * (widths.Length - 1)) / 2;
            for (int i = 0; i < widths.Length; i++)
            {
                var tab = new Rect(x, 13, widths[i], 26);
                filterTabs[i] = tab;
                bool active = (int)activeFilter == i;
                context.DrawRoundedRectangle((active ? ToolbarLayout.AccentColor : Colors.White.WithAlpha(.1)).ToBrush(), null, tab, 13, 13);
                EditorWindowChrome.DrawCentered(context, titles[i], tab, 13, Colors.White.WithAlpha(active ? 1 : .55), 500);
                x += tab.Width + gap;
            }
            trashButtonRect = new Rect(ActualWidth - SidePadding - 22, 15, 22, 22);
            SymbolIcons.Draw(context, "trash", new Rect(trashButtonRect.X + 5, trashButtonRect.Y + 5, 12, 12), Colors.White.WithAlpha(.45).ToBrush());
        }

        private void DrawCard(DrawingContext context, HistoryEntry entry, Rect rect, bool hovered, bool selected)
        {
            bool lifted = hovered || selected;
            context.DrawRoundedRectangle(Colors.White.WithAlpha(lifted ? .12 : .05).ToBrush(), null, rect, 10, 10);
            if (lifted)
            {
                var outline = rect;
                outline.Inflate(-1, -1);
                context.DrawRoundedRectangle(null, new Pen(ToolbarLayout.AccentColor.WithAlpha(.7).ToBrush(), 1.5), outline, 9, 9);
            }
            var imageArea = new Rect(rect.X + 8, rect.Y + 8, rect.Width - 16, rect.Height - 28 - 8);
            if (CachedPreview(entry) is { } image)
            {
                var imageBounds = EditorWindowChrome.Fit(BitmapUtil.PointSize(image), imageArea);
                context.PushClip(new RectangleGeometry(imageBounds, 6, 6));
                context.DrawImage(image, imageBounds);
                if (hovered) context.DrawRectangle(Colors.Black.WithAlpha(.35).ToBrush(), null, imageBounds);
                context.Pop();
                if (hovered)
                    EditorWindowChrome.DrawCentered(context, L("Click to copy · Drag to app"), imageBounds, 10, Colors.White.WithAlpha(.9), 600);
            }
            else context.DrawRoundedRectangle(Colors.White.WithAlpha(.03).ToBrush(), null, imageArea, 6, 6);

            EditorWindowChrome.DrawCentered(context, $"{entry.PixelWidth} x {entry.PixelHeight}  ·  {entry.TimeAgoString}",
                new Rect(rect.X, rect.Bottom - 28, rect.Width, 28), 11, Colors.White.WithAlpha(lifted ? .85 : .45), 500);
        }

        protected override void OnMouseWheel(MouseWheelEventArgs e)
        {
            ScrollBy(-e.Delta * 2.0 / 3);
            e.Handled = true;
        }

        public void ScrollBy(double delta)
        {
            scrollOffset = Math.Clamp(scrollOffset + delta, 0, MaxScroll);
            UpdateHover(Mouse.GetPosition(this));
            PrefetchPreviews();
            InvalidateVisual();
        }

        private int IndexAt(Point point)
        {
            int index = (int)Math.Floor((point.X + scrollOffset - SidePadding) / CardStride);
            return index >= 0 && index < filteredIndices.Count && CardRect(index).Contains(point) ? index : -1;
        }

        private void UpdateHover(Point point)
        {
            int index = IndexAt(point);
            if (index == hoveredIndex) return;
            hoveredIndex = index;
            if (index >= 0) selectedIndex = index;
            Cursor = index >= 0 ? Cursors.Hand : Cursors.Arrow;
            InvalidateVisual();
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            var position = e.GetPosition(this);
            UpdateHover(position);
            if (mouseDownPoint is not { } down || (position - down).Length < 4) return;
            var entry = entries.FirstOrDefault(item => item.Id == pressedEntryID);
            mouseDownPoint = null;
            pressedEntryID = null;
            ReleaseMouseCapture();
            if (controller == null || entry == null) return;
            var file = ScreenshotHistory.Shared.FileURL(entry);
            if (!File.Exists(file)) return;
            controller.HideForDrag();
            EditorWindowChrome.DragFile(this, file, CachedPreview(entry));
            controller.Dismiss();
        }

        protected override void OnMouseLeave(MouseEventArgs e)
        {
            hoveredIndex = -1;
            Cursor = Cursors.Arrow;
            InvalidateVisual();
        }

        protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
        {
            var point = e.GetPosition(this);
            for (int i = 0; i < filterTabs.Length; i++)
            {
                if (!filterTabs[i].Contains(point)) continue;
                activeFilter = (HistoryFilter)i;
                ApplyFilter();
                return;
            }
            var trash = trashButtonRect;
            trash.Inflate(4, 4);
            if (trash.Contains(point)) { controller?.ConfirmClearHistory(); return; }
            var index = IndexAt(point);
            if (index < 0) { controller?.Dismiss(); return; }
            mouseDownPoint = point;
            pressedEntryID = entries[filteredIndices[index]].Id;
            CaptureMouse();
        }

        protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
        {
            var id = pressedEntryID;
            pressedEntryID = null;
            mouseDownPoint = null;
            ReleaseMouseCapture();
            if (id == null) return;
            for (int i = 0; i < entries.Count; i++)
            {
                if (entries[i].Id != id) continue;
                controller?.CopyAndDismiss(i);
                break;
            }
        }

        protected override void OnLostMouseCapture(MouseEventArgs e)
        {
            mouseDownPoint = null;
            pressedEntryID = null;
        }

        protected override void OnMouseRightButtonUp(MouseButtonEventArgs e)
        {
            var point = e.GetPosition(this);
            int index = IndexAt(point);
            if (index >= 0) controller?.ShowContextMenu(filteredIndices[index], point, this);
        }

        protected override void OnKeyDown(KeyEventArgs e)
        {
            int index = selectedIndex < 0 ? -1 : filteredIndices[selectedIndex];
            bool ctrl = Keyboard.Modifiers == ModifierKeys.Control;
            if (ctrl && e.Key == Key.C) controller?.CopyAndDismiss(index);
            else if (ctrl && e.Key == Key.S) controller?.SaveToFile(index);
            else if (ctrl && e.Key == Key.E) controller?.OpenInEditor(index);
            else if (e.Key == Key.Escape) controller?.Dismiss();
            else if (e.Key is Key.Left or Key.Right) MoveSelection(e.Key == Key.Left ? -1 : 1);
            else if (e.Key == Key.Enter) controller?.CopyAndDismiss(index);
            else if (e.Key == Key.Space && !ctrl) controller?.QuickLook(index);
            else if (e.Key is Key.Delete or Key.Back) controller?.DeleteEntry(index);
            else return;
            e.Handled = true;
        }

        private void MoveSelection(int direction)
        {
            if (filteredIndices.Count == 0) return;
            selectedIndex = Math.Clamp(selectedIndex + direction, 0, filteredIndices.Count - 1);
            var rect = CardRect(selectedIndex);
            if (rect.Left < SidePadding) scrollOffset += rect.Left - SidePadding;
            else if (rect.Right > ActualWidth - SidePadding) scrollOffset += rect.Right - (ActualWidth - SidePadding);
            scrollOffset = Math.Clamp(scrollOffset, 0, MaxScroll);
            PrefetchPreviews();
            InvalidateVisual();
        }

        public void Dispose()
        {
            disposed = true;
            previews.Clear();
            previewOrder.Clear();
            previewLoads.Clear();
        }
    }
}
