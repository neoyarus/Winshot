#if !OFFLINE
using System.Text;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private StackPanel? _uploadHistory;
    private Action? _refreshGoogleAccount;

    private FrameworkElement MakeUploadsTabView()
    {
        var (scroll, stack) = Pane(top: 0);
        Heading(stack, L("Upload Provider"));
        Put(stack, Row(L("Provider:"), StringPopup("uploadProvider",
        [
            ("imgbb", L("imgbb (images only)")),
            ("gdrive", L("Google Drive (images + videos)")),
            ("s3", L("S3-Compatible (images + videos)")),
        ])), 16);

        AddGoogleDriveSettings(stack);
        AddS3Settings(stack);
        Heading(stack, "imgbb");
        Put(stack, Row(L("API key:"), UploadField(IntelligenceUploadSecrets.ImgbbApiKey,
            L("Leave empty to use default"), secret: true, trim: true)), 4);
        Put(stack, Indented(Note(L("A shared key is included. Get your own free key at imgbb.com/api if you hit rate limits. Images only (no video support)."))), 20);

        Heading(stack, L("Upload History"));
        _uploadHistory = new StackPanel();
        Put(stack, _uploadHistory);
        return scroll;
    }

    private TextBox UploadField(string key, string placeholder, string fallback = "", bool secret = false, bool trim = false)
    {
        var value = secret ? IntelligenceUploadSecrets.Get(key) ?? fallback : Defaults.String(key, fallback);
        var field = Field(value, 360, mono: true, placeholder: placeholder);
        CommitOnEnterOrBlur(field, () =>
        {
            string text = trim ? field.Text.Trim() : field.Text;
            if (text == value) return;
            if (secret) IntelligenceUploadSecrets.Set(key, text);
            else Defaults.Set(key, text);
            value = text;
        });
        return field;
    }

    private void AddGoogleDriveSettings(Panel stack)
    {
        Heading(stack, L("Google Drive"));
        var drive = GoogleDriveUploader.Shared;
        var account = Text("", 11);
        Button signIn = null!;
        signIn = Button(L("Sign In with Google"), button =>
        {
            if (drive.IsSignedIn)
            {
                drive.SignOut();
                Update();
                return;
            }
            button.IsEnabled = false;
            var owner = Window;
            try
            {
                drive.SignIn(owner, success =>
                {
                    MainThread.Async(() =>
                    {
                        button.IsEnabled = true;
                        Update();
                        if (!success) return;
                        if (Window == owner) owner?.MakeKeyAndOrderFront();
                        drive.FetchUserEmail(completion: () => MainThread.Async(Update));
                    });
                });
            }
            catch (Exception ex)
            {
                button.IsEnabled = true;
                Log.Error("Google Drive sign-in failed", ex);
            }
        });

        void Update()
        {
            account.Text = drive.IsSignedIn ? drive.UserEmail ?? L("Signed in") : L("Not signed in");
            account.Foreground = drive.IsSignedIn ? Foreground : Secondary;
            signIn.Content = drive.IsSignedIn ? L("Sign Out") : L("Sign In with Google");
        }

        _refreshGoogleAccount = Update;
        Update();
        Put(stack, Row(L("Account:"), account), 6);
        Put(stack, Indented(signIn), 10);
        Put(stack, Row(L("Folder:"), UploadField("gdriveFolderName", GoogleDriveUploader.DefaultFolderName)), 4);
        var folderNote = L("Files are uploaded to this folder in your Google Drive. Leave empty to use \"macshot\". macshot can only use folders it created itself, so a folder you made in Drive with the same name won't be reused. A new one is created instead. Everything stays private and nothing is shared publicly.");
        // Every translation quotes the folder name as "macshot"; only that quoted name is lowercase.
        Put(stack, Indented(Note(folderNote.Replace($"\"{PlatformText.AppName}\"", $"\"{GoogleDriveUploader.DefaultFolderName}\"", StringComparison.Ordinal))), 16);
    }

    private void AddS3Settings(Panel stack)
    {
        Heading(stack, L("S3-Compatible Storage"));
        Put(stack, Row(L("Endpoint:"), UploadField("s3Endpoint", "https://abc123.r2.cloudflarestorage.com")), 6);
        Put(stack, Row(L("Region:"), UploadField("s3Region", "auto", fallback: "auto")), 6);
        Put(stack, Row(L("Bucket:"), UploadField("s3Bucket", "my-bucket")), 6);
        Put(stack, Row(L("Access Key:"), UploadField(IntelligenceUploadSecrets.S3AccessKeyId,
            "AKIAIOSFODNN7EXAMPLE", secret: true)), 6);
        var secretLabel = L("Secret Key:");
        Put(stack, Row(secretLabel, S3SecretField(secretLabel)), 6);
        Put(stack, Row(L("Public URL:"), UploadField("s3PublicURLBase", "https://cdn.example.com")), 4);
        Put(stack, Indented(Note(L("Base URL for public access. If empty, the S3 endpoint URL is used (may not be publicly accessible)."))), 6);
        Put(stack, Row(L("Path Prefix:"), UploadField("s3PathPrefix", "screenshots/{year}/{month}/{day}/")), 4);
        const string tokens = "{year}/{month}/{day}";
        Put(stack, Indented(Text($"{tokens} → {S3Uploader.Config.ExpandDatePlaceholders(tokens)}", 10, Secondary, mono: true)), 8);
        AddToggle(stack, L("Make uploads publicly readable"), "s3PublicRead", spacing: 4);
        Put(stack, Indented(Note(L("Sends the public-read ACL so uploaded files are viewable by anyone with the link. Needed for AWS S3, DigitalOcean Spaces, MinIO and Backblaze B2, which store objects privately by default. Leave off for Cloudflare R2, which has no ACLs and rejects the header."))), 8);

        var status = Text("", 11, Secondary);
        status.MaxWidth = 260;
        status.TextTrimming = TextTrimming.CharacterEllipsis;
        var test = Button(L("Test Connection"), button =>
        {
            var uploader = S3Uploader.Shared;
            void ShowStatus(string message, Brush color)
            {
                status.Text = message;
                status.Foreground = color;
                status.ToolTip = message;
            }

            // Commit the focused field before snapshotting the provider's configuration.
            Keyboard.Focus(button);
            if (!uploader.IsConfigured)
            {
                ShowStatus(L("Fill in endpoint, bucket, and credentials first"), Paint(MacColors.SystemOrange));
                return;
            }
            button.IsEnabled = false;
            ShowStatus(L("Testing..."), Secondary);
            var data = Encoding.UTF8.GetBytes($"{PlatformText.AppName} connection test");
            var filename = $".winshot_test_{Guid.NewGuid().ToString("N")[..8]}.txt";
            uploader.Upload(data, filename, "text/plain", (_, error) => MainThread.Async(() =>
            {
                button.IsEnabled = true;
                if (error == null) ShowStatus(L("Connection successful!"), Paint(MacColors.SystemGreen));
                else ShowStatus(error.Message, Paint(MacColors.SystemRed));
            }));
        });
        Put(stack, Indented(Across(8, test, status)), 4);
        Put(stack, Indented(Note(L("Works with AWS S3, Cloudflare R2, MinIO, DigitalOcean Spaces, Backblaze B2, and other S3-compatible services. Supports images and videos."))), 16);
    }

    private FrameworkElement S3SecretField(string name)
    {
        const string key = IntelligenceUploadSecrets.S3SecretAccessKey;
        var value = IntelligenceUploadSecrets.Get(key) ?? "";
        var field = SettingsPalette(new PasswordBox
        {
            Password = value, FontFamily = UIFonts.Monospaced, FontSize = 11,
            Style = (Style)SettingsStyles["SettingsPasswordBox"],
        });
        field.FontFamily = UIFonts.Monospaced;
        AutomationProperties.SetName(field, name.TrimEnd(':'));
        var placeholder = Text("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", 11, Tertiary, mono: true);
        placeholder.IsHitTestVisible = false;
        placeholder.Margin = new Thickness(5, 0, 4, 0);
        var content = new Grid { Width = 360 };
        content.Children.Add(field);
        content.Children.Add(placeholder);

        void UpdatePlaceholder()
        {
            using var password = field.SecurePassword;
            placeholder.Visibility = password.Length == 0 && !field.IsKeyboardFocused
                ? Visibility.Visible : Visibility.Collapsed;
        }
        void Commit()
        {
            string text = field.Password;
            if (text == value) return;
            IntelligenceUploadSecrets.Set(key, text);
            value = text;
        }
        field.PasswordChanged += (_, _) => UpdatePlaceholder();
        field.IsKeyboardFocusedChanged += (_, _) => UpdatePlaceholder();
        field.LostKeyboardFocus += (_, _) => Commit();
        field.KeyDown += (_, e) =>
        {
            if (e.Key != Key.Enter) return;
            e.Handled = true;
            Commit();
        };
        UpdatePlaceholder();
        return content;
    }

    private void ReloadUploadsTab()
    {
        _refreshGoogleAccount?.Invoke();
        if (_uploadHistory == null) return;
        _uploadHistory.Children.Clear();
        var history = Defaults.Json("imgbbUploads") as JsonArray;
        if (history == null || history.Count == 0)
        {
            var note = Note(L("No uploads yet."), 13);
            note.TextAlignment = TextAlignment.Center;
            Put(_uploadHistory, note);
            return;
        }

        foreach (var item in history.Reverse().OfType<JsonObject>())
        {
            var inner = new StackPanel();
            Put(inner, UploadUrlRow("URL", ReadLink(item, "link")), 6);
            Put(inner, UploadUrlRow("DEL", ReadLink(item, "deleteURL")));
            Put(_uploadHistory, Box(inner, 8, .5), 6);
        }
    }

    private static string ReadLink(JsonObject item, string key) =>
        item[key] is JsonValue value && value.TryGetValue<string>(out var link) ? link : "";

    private FrameworkElement UploadUrlRow(string tag, string link)
    {
        var row = new DockPanel { Height = 24 };
        var label = Text(tag, 10, Secondary);
        label.Width = 34;
        label.Margin = new Thickness(0, 0, 6, 0);
        label.FontWeight = FontWeights.SemiBold;
        row.Children.Add(label);
        var copy = Button(L("Copy"), button =>
        {
            try
            {
                if (link.Length == 0) Clipboard.Clear();
                else Clipboard.SetText(link);
            }
            catch (Exception ex) { Log.Error("Could not copy upload link", ex); return; }
            button.Content = L("Copied!");
            MainThread.AsyncAfter(1.5, () => button.Content = L("Copy"));
        });
        copy.Width = 52;
        copy.FontSize = 11;
        copy.Margin = new Thickness(8, 0, 0, 0);
        DockPanel.SetDock(copy, Dock.Right);
        row.Children.Add(copy);
        var text = Field(link, mono: true);
        text.IsReadOnly = true;
        text.Background = Brushes.Transparent;
        text.BorderThickness = new Thickness(0);
        text.Foreground = tag == "URL" ? Foreground : Secondary;
        text.ToolTip = link;
        row.Children.Add(text);
        return row;
    }
}
#endif
