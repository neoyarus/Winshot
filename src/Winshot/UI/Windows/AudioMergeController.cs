using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed class AudioMergeController
{
    private Window? _window;
    private MediaExportCoordinator.Job? _job;
    private Action<string>? _completion;
    private string? _source;
    private Slider _mic = null!, _system = null!;
    private Button _merge = null!, _keep = null!;
    private TextBlock _title = null!;
    private Canvas _content = null!;

    public Action<Exception>? OnFailure { get; set; }

    public async void Show(string url, Action<string> completion)
    {
        if (_completion is not null) return;
        _source = url;
        _completion = completion;
        int count;
        try { count = await AudioTrackMixer.TrackCount(url); }
        catch (Exception ex) { ReportFailure(ex); Deliver(url); return; }
        if (count < 2) { Deliver(url); return; }

        _content = new Canvas
        {
            Width = 380, Height = 160, Background = RecordingOverlayWindow.Brush(Color.FromRgb(40, 40, 40))
        };
        var panel = _window = new Window
        {
            Title = L("Audio Tracks"), Content = _content, SizeToContent = SizeToContent.WidthAndHeight,
            ResizeMode = ResizeMode.NoResize, WindowStartupLocation = WindowStartupLocation.CenterScreen,
            Topmost = true, ShowInTaskbar = false
        };
        panel.SourceInitialized += (_, _) => { panel.MakeToolWindow(); panel.SetDarkTitleBar(true); };
        panel.PreviewKeyDown += (_, e) =>
        {
            if (e.Key != Key.Escape) return;
            Keep();
            e.Handled = true;
        };
        panel.Closing += (_, e) =>
        {
            if (_job is null) return;
            e.Cancel = true;
            _job.Cancel();
        };
        panel.Closed += (_, _) =>
        {
            if (_window != panel) return;
            _window = null;
            Deliver(url);
        };

        _title = Label("Adjust volume for each audio track:", 20, 14, 340, 18, 12, 500);
        _mic = Slider("Microphone:", 42);
        _system = Slider("System audio:", 72);
        _merge = Button("Merge Audio", 250, StartMerge);
        _merge.IsDefault = true;
        _keep = Button("Keep Separate", 125, Keep);
        panel.MakeKeyAndOrderFront();
    }

    private TextBlock Label(string key, double x, double y, double width, double height, double size, int weight)
    {
        var text = new TextBlock
        {
            Text = L(key), FontSize = size, FontFamily = UIFonts.System, FontWeight = FontWeight.FromOpenTypeWeight(weight),
            Foreground = Brushes.White, Width = width, Height = height
        };
        Place(text, x, y);
        return text;
    }

    private Slider Slider(string key, double y)
    {
        Label(key, 20, y, 90, 18, 11, 400);
        var slider = new Slider { Width = 225, Height = 22, Maximum = 1, Value = 1, IsMoveToPointEnabled = true };
        AutomationProperties.SetName(slider, L(key));
        Place(slider, 115, y);
        return slider;
    }

    private Button Button(string key, double x, Action action)
    {
        var button = new Button { Width = 115, Height = 30, Content = L(key), FontFamily = UIFonts.System };
        button.Click += (_, _) => action();
        Place(button, x, 118);
        return button;
    }

    private void Place(FrameworkElement element, double x, double y)
    {
        Canvas.SetLeft(element, x);
        Canvas.SetTop(element, y);
        _content.Children.Add(element);
    }

    private void StartMerge()
    {
        if (_job is not null || _source is not string source) return;
        var destination = Path.Combine(Path.GetDirectoryName(source)!,
            $"{Path.GetFileNameWithoutExtension(source)}_mixed_{Guid.NewGuid()}.mp4");
        float[] volumes = [(float)_mic.Value, (float)_system.Value];
        _mic.IsEnabled = _system.IsEnabled = _merge.IsEnabled = false;
        _keep.Content = L("Cancel");
        _title.Text = $"{L("Exporting...")} 0%";
        var indicator = new ProgressBar { Width = 340, Height = 8, Maximum = 1 };
        Place(indicator, 20, 36);

        try
        {
            var job = MediaExportCoordinator.Shared.Start(Path.GetFileName(source), L("Exporting..."),
                (cancellation, progress) => AudioTrackMixer.Export(source, destination, volumes, cancellation, progress), error =>
                {
                    _job = null;
                    if (error is not null and not OperationCanceledException) ReportFailure(error);
                    Deliver(error is null ? destination : source);
                });
            _job = job;
            job.OnChange = () =>
            {
                if (job.IsFinished) return;
                _keep.IsEnabled = job.CanCancel;
                _title.Text = job.IsCancelling ? L("Cancelling...") : job.Status;
                if (!job.IsCancelling && job.Progress is double progress)
                {
                    indicator.Value = progress;
                    _title.Text += $" {(int)(progress * 100)}%";
                }
            };
        }
        catch (Exception ex) { ReportFailure(ex); Deliver(source); }
    }

    private void Keep()
    {
        if (_job is not null) { _job.Cancel(); return; }
        if (_source is { } source) Deliver(source);
    }

    private void ReportFailure(Exception error)
    {
        if (OnFailure is { } failure) failure(error);
        else new Alert { MessageText = L("Export failed"), InformativeText = error.Message }.RunModal(_window);
    }

    private void Deliver(string result)
    {
        var completion = _completion;
        if (completion is null) return;
        _completion = null;
        var window = _window;
        _window = null;
        window?.Close();
        completion(result);
    }
}
