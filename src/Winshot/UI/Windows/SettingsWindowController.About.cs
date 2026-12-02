using System.Text;
using System.Windows.Controls;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private static string BuildNumber => typeof(SettingsWindowController).Assembly.GetName().Version?.ToString() ?? "?";

    private FrameworkElement MakeAboutTabView()
    {
        var stack = new StackPanel { Margin = new Thickness(20, 30, 20, 0) };
        void Center(FrameworkElement view, double bottom)
        {
            view.HorizontalAlignment = HorizontalAlignment.Center;
            Put(stack, view, bottom);
        }
        Center(new Image { Source = AppIcon(), Width = 80, Height = 80 }, 12);
        var name = Text(BuildVariant.DisplayName, 22);
        name.FontWeight = FontWeights.Bold;
        Center(name, 8);
        Center(Note(LF("Version %@ (%@)", AppInfo.Version, BuildNumber), 12), 20);
        var description = Text(L("A free, open-source screenshot & screen recording tool for macOS.\nFully native, built with Swift and AppKit."));
        description.TextWrapping = TextWrapping.Wrap;
        description.TextAlignment = TextAlignment.Center;
        Center(description, 20);
#if OFFLINE
        var offline = Note(L("Offline build: upload and cloud storage integrations are removed. Update checks may still connect to MacShot's update server. Screenshots and recordings stay local unless you share or save them yourself."), 12);
        offline.TextAlignment = TextAlignment.Center;
        Center(offline, 20);
#endif
        Center(Text(L("Licensed under the GPLv3"), 11, Tertiary), 20);
        var copy = Button(L("Copy Screen Info"), async button => await CopyScreenInfo(button));
        copy.FontSize = 11;
        Center(copy, 8);
        Center(Note(L("Copies display and capture diagnostics to clipboard"), tertiary: true), 0);
        return stack;
    }

    private static async Task CopyScreenInfo(Button button)
    {
        button.IsEnabled = false;
        try
        {
            var result = await Task.Run(() =>
            {
                var info = new StringBuilder()
                    .AppendLine($"{BuildVariant.DisplayName} {AppInfo.Version} ({BuildNumber})")
                    .AppendLine(Environment.OSVersion.VersionString)
                    .AppendLine().AppendLine("=== Monitor Info ===");
                foreach (var screen in ScreenInfo.All)
                {
                    info.AppendLine($"{screen.DeviceName}:")
                        .AppendLine($"  Bounds: {screen.PixelBounds}")
                        .AppendLine($"  Work area: {screen.PixelWorkArea}")
                        .AppendLine($"  Scale: {screen.Scale}")
                        .AppendLine();
                }
                info.AppendLine("=== Screen Capture Info ===");
                try
                {
                    foreach (var capture in ScreenGrabber.CaptureAllScreens(false))
                    {
                        var image = capture.Image;
                        info.AppendLine($"{capture.Screen.DeviceName}:")
                            .AppendLine($"  Bitmap size: {image.PixelWidth} × {image.PixelHeight}")
                            .AppendLine($"  DPI: {image.DpiX} × {image.DpiY}")
                            .AppendLine($"  Pixel format: {image.Format}")
                            .AppendLine($"  Bits per pixel: {image.Format.BitsPerPixel}")
                            .AppendLine();
                    }
                }
                catch (Exception ex) { info.AppendLine($"Capture error: {ex.Message}"); }
                return info.ToString();
            });
            Clipboard.SetText(result);
            button.Content = L("Copied!");
            await Task.Delay(TimeSpan.FromSeconds(1.5));
        }
        catch (Exception ex)
        {
            Log.Error("Failed to copy display and capture diagnostics", ex);
        }
        finally
        {
            button.Content = L("Copy Screen Info");
            button.IsEnabled = true;
        }
    }
}
