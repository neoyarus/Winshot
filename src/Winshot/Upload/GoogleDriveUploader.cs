#if !OFFLINE
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;

namespace Winshot;

/// <summary>Uploads private files to the user's selected Drive folder.</summary>
public sealed class GoogleDriveUploader
{
    // Winshot's own Google OAuth client ("Desktop app" type, project winshot). For installed apps Google
    // treats the client secret as non-confidential: it ships inside the app (RFC 8252 + PKCE protect the flow).
    private const string DefaultClientID = "1084802141663-ktt5cuolt1h2l3jl62ecjs09cjad8934.apps.googleusercontent.com";
    private const string DefaultClientSecret = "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";
    private const string Scope = "https://www.googleapis.com/auth/drive.file email";
    private const string FilesURL = "https://www.googleapis.com/drive/v3/files";
    private const string UploadURL = "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart";
    private const string FolderType = "application/vnd.google-apps.folder";
    private const string UserEmailKey = "gdriveUserEmail";
    private const string CredentialsKey = IntelligenceUploadSecrets.GoogleDriveRefreshToken;

    private readonly HttpClient _session;
    private readonly string? _tokenFile;
    private readonly string _clientID;
    private readonly string? _clientSecret;
    private readonly TimeSpan _retryDelay;
    private readonly object _gate = new();
    private Account _account = new();
    private int _folderGeneration;
    private (string Name, string ID)? _cachedFolder;
    private Task<string>? _tokenRefresh;
    private readonly Dictionary<string, Task<string>> _folderRequests = new(StringComparer.Ordinal);

    public static GoogleDriveUploader Shared { get; } = new();

    /// <param name="tokenFileURL">Isolated credential store for local HTTP fixtures.</param>
    public GoogleDriveUploader(HttpClient? session = null, string? tokenFileURL = null, TimeSpan? retryDelay = null,
        string? clientID = null, string? clientSecret = null)
    {
        _session = session ?? UploadTransport.CreateSession(600);
        _tokenFile = tokenFileURL;
        _clientID = clientID ?? DefaultClientID;
        _clientSecret = clientSecret ?? (clientID == null ? DefaultClientSecret : null);
        _retryDelay = retryDelay ?? TimeSpan.FromSeconds(2);
    }

    private sealed class Account
    {
        public CancellationTokenSource Cancellation { get; } = new();
    }

    private sealed record TokenData(string? AccessToken = null, string? RefreshToken = null, double? Expiry = null);

    public bool IsSignedIn { get { lock (_gate) return LoadTokens().RefreshToken is { Length: > 0 }; } }
    public string? UserEmail => Defaults.String(UserEmailKey);
    /// <summary>Lowercase like macshot's default folder ("macshot").</summary>
    internal static string DefaultFolderName { get; } = PlatformText.AppName.ToLowerInvariant();
    private string FolderName => Defaults.String("gdriveFolderName")?.Trim() is { Length: > 0 } name ? name : DefaultFolderName;

    public async void SignIn(Window? window, Action<bool> completion)
    {
        var success = await SignInAsync().ConfigureAwait(false);
        void Finish()
        {
            if (success && window is { IsVisible: true }) window.Activate();
            completion(success);
        }
        if (Application.Current != null) MainThread.Async(Finish);
        else Finish();
    }

    public async Task<bool> SignInAsync(CancellationToken cancellationToken = default, Action<string>? openBrowser = null)
    {
        Account account;
        Account previous;
        CancellationTokenSource deadline;
        lock (_gate)
        {
            previous = ResetAccount();
            account = _account;
            deadline = CancellationTokenSource.CreateLinkedTokenSource(account.Cancellation.Token, cancellationToken);
        }
        _ = CancelAccountAsync(previous);
        using (deadline)
        {
            deadline.CancelAfter(TimeSpan.FromMinutes(5));
            try
            {
                using var listener = new TcpListener(IPAddress.Loopback, 0);
                listener.Start();
                var redirect = new Uri($"http://127.0.0.1:{((IPEndPoint)listener.LocalEndpoint).Port}/");
                string verifier = NewSecret();
                string challenge = Base64Url(SHA256.HashData(Encoding.ASCII.GetBytes(verifier)));
                string state = NewSecret();
                var authUrl = WithQuery("https://accounts.google.com/o/oauth2/v2/auth", new Dictionary<string, string>
                {
                    ["client_id"] = _clientID, ["redirect_uri"] = redirect.AbsoluteUri, ["response_type"] = "code",
                    ["scope"] = Scope, ["code_challenge"] = challenge, ["code_challenge_method"] = "S256",
                    ["access_type"] = "offline", ["prompt"] = "consent", ["state"] = state,
                });
                (openBrowser ?? Shell.Open)(authUrl);
                var code = await ReceiveCodeAsync(listener, redirect, state, deadline.Token).ConfigureAwait(false);
                if (code == null) return false;
                using var request = TokenRequest(new Dictionary<string, string>
                {
                    ["code"] = code, ["redirect_uri"] = redirect.AbsoluteUri,
                    ["grant_type"] = "authorization_code", ["code_verifier"] = verifier,
                });
                var response = await JsonResponseAsync(request, deadline.Token).ConfigureAwait(false);
                string access = MainThread.Sync(() =>
                {
                    lock (_gate)
                    {
                        CheckAccount(account);
                        var token = SaveTokenResponse(response, LoadTokens().RefreshToken, L("Invalid authentication response"));
                        if (_tokenFile == null) Defaults.Remove(UserEmailKey);
                        return token;
                    }
                });
                _ = FetchUserEmailForAccountAsync(access, account);
                return true;
            }
            catch (Exception error)
            {
                Log.Debug($"Drive sign-in failed: {error.GetType().Name}");
                return false;
            }
        }
    }

    public void SignOut()
    {
        var previous = MainThread.Sync(() =>
        {
            lock (_gate)
            {
                var account = ResetAccount();
                if (_tokenFile == null)
                {
                    IntelligenceUploadSecrets.Set(CredentialsKey, null);
                    Defaults.Remove(UserEmailKey);
                }
                else File.Delete(_tokenFile);
                return account;
            }
        });
        _ = CancelAccountAsync(previous);
    }

    public async void FetchUserEmail(string? accessToken = null, Action? completion = null)
    {
        Account account;
        lock (_gate)
        {
            account = _account;
            accessToken ??= LoadTokens().AccessToken;
        }
        if (accessToken != null) await FetchUserEmailForAccountAsync(accessToken, account).ConfigureAwait(false);
        if (completion == null) return;
        if (Application.Current != null) MainThread.Async(completion);
        else completion();
    }

    public void InvalidateFolderCache()
    {
        lock (_gate)
        {
            _folderGeneration++;
            _cachedFolder = null;
            _folderRequests.Clear();
        }
    }

    public void UploadImage(BitmapSource image, Action<string?, Exception?> completion, Action<double>? progress = null) =>
        Upload(new UploadPayload.Image(image), FilenameFormatter.DefaultImageFilename(fileExtension: "png"), "image/png", completion, progress);

    public void UploadVideo(string url, Action<string?, Exception?> completion, Action<double>? progress = null) =>
        Upload(new UploadPayload.File(url), Path.GetFileName(url),
            Path.GetExtension(url).Equals(".gif", StringComparison.OrdinalIgnoreCase) ? "image/gif" : "video/mp4", completion, progress);

    public void Upload(byte[] data, string filename, string mimeType, Action<string?, Exception?> completion,
        Action<double>? progress = null) => Upload(new UploadPayload.Data(data), filename, mimeType, completion, progress);

    public void Upload(UploadPayload payload, string filename, string mimeType, Action<string?, Exception?> completion,
        Action<double>? progress = null)
    {
        var snapshot = payload.Snapshot();
        Account account;
        lock (_gate) account = _account;
        var folder = FolderName;
        UploadJob.Start(filename, () => UploadCoreAsync(snapshot, filename, mimeType, folder, account, progress, default), completion);
    }

    public Task<string> UploadAsync(UploadPayload payload, string filename, string mimeType,
        Action<double>? progress = null, CancellationToken cancellationToken = default)
    {
        Account account;
        lock (_gate) account = _account;
        return UploadCoreAsync(payload.Snapshot(), filename, mimeType, FolderName, account, progress, cancellationToken);
    }

    private async Task<string> UploadCoreAsync(UploadPayload payload, string filename, string mimeType, string folderName,
        Account account, Action<double>? progress, CancellationToken cancellationToken)
    {
        using var lifetime = BindAccount(account, cancellationToken);
        var token = lifetime.Token;
        using var source = await Task.Run(() => new PreparedUploadBody(payload), token).ConfigureAwait(false);
        var folder = await DestinationFolderAsync(folderName, account).WaitAsync(token).ConfigureAwait(false);
        var access = await ValidTokenAsync(account).WaitAsync(token).ConfigureAwait(false);
        using var idsRequest = Authorized(HttpMethod.Get, FilesURL + "/generateIds?count=1&space=drive", access);
        var ids = await JsonResponseAsync(idsRequest, token).ConfigureAwait(false);
        var fileID = (ids["ids"] as JsonArray)?.FirstOrDefault()?.GetValue<string>();
        if (string.IsNullOrEmpty(fileID)) throw Error(L("Drive returned no upload ID"));
        var metadata = JsonSerializer.SerializeToUtf8Bytes(new { id = fileID, name = filename, parents = new[] { folder } });
        string boundary = Guid.NewGuid().ToString();
        using var body = await Task.Run(() => new PreparedUploadBody(source, metadata, mimeType, boundary), token).ConfigureAwait(false);
        for (int attempt = 1; attempt <= 3; attempt++)
        {
            token.ThrowIfCancellationRequested();
            access = await ValidTokenAsync(account).WaitAsync(token).ConfigureAwait(false);
            using var request = Authorized(HttpMethod.Post, UploadURL, access);
            HttpResponseMessage response;
            try
            {
                response = await UploadTransport.UploadAsync(_session, request, body,
                    $"multipart/related; boundary={boundary}", progress, token).ConfigureAwait(false);
            }
            catch (Exception error) when (attempt < 3 && !token.IsCancellationRequested &&
                error is HttpRequestException or OperationCanceledException)
            {
                await RetryAsync(attempt, token).ConfigureAwait(false);
                continue;
            }
            using (response)
            {
                lock (_gate) CheckAccount(account);
                if (response.StatusCode == HttpStatusCode.Unauthorized && attempt < 3)
                {
                    await ValidTokenAsync(account, rejectedAccess: access).WaitAsync(token).ConfigureAwait(false);
                    continue;
                }
                if (response.StatusCode == HttpStatusCode.Conflict && attempt > 1) return Link(fileID);
                if ((int)response.StatusCode >= 500 && attempt < 3)
                {
                    await RetryAsync(attempt, token).ConfigureAwait(false);
                    continue;
                }
                if (response.StatusCode == HttpStatusCode.NotFound)
                {
                    lock (_gate)
                        if (_account == account && _cachedFolder?.ID == folder) InvalidateFolderCache();
                }
                var result = await ParseResponseAsync(response, token).ConfigureAwait(false);
                lock (_gate) CheckAccount(account);
                if (StringValue(result, "id") != fileID) throw Error(L("Upload returned an unexpected file ID"));
                return Link(fileID);
            }
        }
        throw Error(L("Upload could not be completed"));
    }

    private Task RetryAsync(int attempt, CancellationToken token) => Task.Delay(_retryDelay * attempt, token);
    private static string Link(string id) => $"https://drive.google.com/file/d/{Uri.EscapeDataString(id)}/view";

    private Task<string> ValidTokenAsync(Account account, string? rejectedAccess = null)
    {
        lock (_gate)
        {
            CheckAccount(account);
            var tokens = LoadTokens();
            if (tokens.AccessToken is { Length: > 0 } access && access != rejectedAccess && tokens.Expiry > EpochNow)
                return Task.FromResult(access);
            if (_tokenRefresh is { IsCompleted: false }) return _tokenRefresh;
            if (tokens.RefreshToken is not { Length: > 0 } refresh) throw Error(L("Not signed in"));
            var cancellation = account.Cancellation.Token;
            return _tokenRefresh = ObserveBackgroundFault(Task.Run(() => RefreshAsync(account, refresh, cancellation)));
        }
    }

    private async Task<string> RefreshAsync(Account account, string refresh, CancellationToken cancellation)
    {
        using var request = TokenRequest(new Dictionary<string, string> { ["refresh_token"] = refresh, ["grant_type"] = "refresh_token" });
        var response = await JsonResponseAsync(request, cancellation).ConfigureAwait(false);
        return MainThread.Sync(() =>
        {
            lock (_gate)
            {
                CheckAccount(account);
                return SaveTokenResponse(response, refresh, L("Authentication expired"));
            }
        });
    }

    private Task<string> DestinationFolderAsync(string name, Account account)
    {
        lock (_gate)
        {
            CheckAccount(account);
            if (_cachedFolder is { } cache && cache.Name == name) return Task.FromResult(cache.ID);
            if (_folderRequests.TryGetValue(name, out var pending) && !pending.IsCompleted) return pending;
            int generation = _folderGeneration;
            return _folderRequests[name] = ObserveBackgroundFault(FindFolderAsync(name, account, generation, account.Cancellation.Token));
        }
    }

    private static Task<string> ObserveBackgroundFault(Task<string> request)
    {
        // A caller can cancel its wait while the shared request is still running.
        _ = request.ContinueWith(failed => _ = failed.Exception, CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously | TaskContinuationOptions.OnlyOnFaulted, TaskScheduler.Default);
        return request;
    }

    private async Task<string> FindFolderAsync(string name, Account account, int generation, CancellationToken cancellation)
    {
        string access = await ValidTokenAsync(account).ConfigureAwait(false);
        var escaped = name.Replace("\\", "\\\\", StringComparison.Ordinal).Replace("'", "\\'", StringComparison.Ordinal);
        var searchURL = WithQuery(FilesURL, new Dictionary<string, string>
        {
            ["q"] = $"name='{escaped}' and mimeType='{FolderType}' and trashed=false", ["fields"] = "files(id)",
        });
        using var search = Authorized(HttpMethod.Get, searchURL, access);
        var json = await JsonResponseAsync(search, cancellation).ConfigureAwait(false);
        lock (_gate) CheckAccount(account);
        if (json["files"] is not JsonArray files) throw Error(L("Folder search returned an invalid response"));
        string? id = files.Count > 0 && files[0] is JsonObject first ? StringValue(first, "id") : null;
        if (string.IsNullOrEmpty(id))
        {
            using var create = Authorized(HttpMethod.Post, FilesURL, access);
            create.Content = new StringContent(JsonSerializer.Serialize(new { name, mimeType = FolderType }), Encoding.UTF8, "application/json");
            var result = await JsonResponseAsync(create, cancellation).ConfigureAwait(false);
            id = StringValue(result, "id");
            if (string.IsNullOrEmpty(id)) throw Error(L("Create folder returned no ID"));
        }
        lock (_gate)
        {
            CheckAccount(account);
            if (generation == _folderGeneration) _cachedFolder = (name, id);
        }
        return id;
    }

    private async Task FetchUserEmailForAccountAsync(string access, Account account)
    {
        try
        {
            using var lifetime = BindAccount(account, default);
            using var request = Authorized(HttpMethod.Get, "https://www.googleapis.com/oauth2/v2/userinfo", access);
            var response = await JsonResponseAsync(request, lifetime.Token).ConfigureAwait(false);
            MainThread.Sync(() =>
            {
                lock (_gate)
                    if (account == _account && _tokenFile == null && StringValue(response, "email") is { } email)
                        Defaults.Set(UserEmailKey, email);
            });
        }
        catch (Exception error) { Log.Debug($"Drive email lookup failed: {error.GetType().Name}"); }
    }

    private Account ResetAccount()
    {
        var previous = _account;
        _account = new Account();
        _tokenRefresh = null;
        InvalidateFolderCache();
        return previous;
    }

    private static async Task CancelAccountAsync(Account previous)
    {
        using var source = previous.Cancellation;
        try { await source.CancelAsync().ConfigureAwait(false); }
        catch (AggregateException error) { Log.Debug($"Drive cancellation failed: {error.GetType().Name}"); }
    }

    private CancellationTokenSource BindAccount(Account account, CancellationToken cancellationToken)
    {
        lock (_gate)
        {
            CheckAccount(account);
            return CancellationTokenSource.CreateLinkedTokenSource(account.Cancellation.Token, cancellationToken);
        }
    }

    private void CheckAccount(Account account)
    {
        if (account != _account) throw Error(L("Account changed during upload"));
    }

    private static double EpochNow => DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() / 1000.0;

    private string SaveTokenResponse(JsonObject response, string? previousRefresh, string error)
    {
        var access = StringValue(response, "access_token");
        var refresh = StringValue(response, "refresh_token") ?? previousRefresh;
        if (string.IsNullOrEmpty(access) || string.IsNullOrEmpty(refresh)) throw Error(error);
        var duration = response["expires_in"] is JsonValue expiry && expiry.TryGetValue<double>(out var seconds) ? seconds : 3600;
        var json = JsonSerializer.Serialize(new TokenData(access, refresh, EpochNow + duration - 60), JsonOptions.Lenient);
        if (_tokenFile == null) IntelligenceUploadSecrets.Set(CredentialsKey, json);
        else AtomicFile.WriteAllBytes(_tokenFile, IntelligenceUploadSecrets.Protect(CredentialsKey, json));
        if (LoadTokens().AccessToken != access) throw Error(L("Could not save authentication"));
        return access;
    }

    private TokenData LoadTokens()
    {
        try
        {
            string? json = _tokenFile == null ? IntelligenceUploadSecrets.Get(CredentialsKey) :
                IntelligenceUploadSecrets.Unprotect(CredentialsKey, File.ReadAllBytes(_tokenFile));
            return json == null ? new() : JsonSerializer.Deserialize<TokenData>(json, JsonOptions.Lenient) ?? new();
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException)
        {
            return new();
        }
    }

    private HttpRequestMessage TokenRequest(Dictionary<string, string> values)
    {
        values["client_id"] = _clientID;
        if (!string.IsNullOrEmpty(_clientSecret)) values["client_secret"] = _clientSecret;
        var request = new HttpRequestMessage(HttpMethod.Post, "https://oauth2.googleapis.com/token")
        {
            Content = new ByteArrayContent(UploadTransport.FormBody(values)),
        };
        request.Content.Headers.ContentType = new MediaTypeHeaderValue("application/x-www-form-urlencoded");
        return request;
    }

    private static HttpRequestMessage Authorized(HttpMethod method, string url, string access)
    {
        var request = new HttpRequestMessage(method, url);
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", access);
        return request;
    }

    private async Task<JsonObject> JsonResponseAsync(HttpRequestMessage request, CancellationToken token)
    {
        using var response = await _session.SendAsync(request, token).ConfigureAwait(false);
        return await ParseResponseAsync(response, token).ConfigureAwait(false);
    }

    private static async Task<JsonObject> ParseResponseAsync(HttpResponseMessage response, CancellationToken token)
    {
        JsonObject? json;
        var data = await response.Content.ReadAsByteArrayAsync(token).ConfigureAwait(false);
        try { json = JsonNode.Parse(data) as JsonObject; }
        catch (JsonException) { json = null; }
        if (response.IsSuccessStatusCode && json != null && !json.ContainsKey("error")) return json;
        var message = json?["error"] is JsonObject error ? StringValue(error, "message") : null;
        throw Error(LF("%@ (HTTP %d)", message ?? L("Invalid server response"), (int)response.StatusCode));
    }

    private static string? StringValue(JsonObject data, string key) =>
        data[key] is JsonValue node && node.TryGetValue<string>(out var value) ? value : null;

    private static string WithQuery(string url, Dictionary<string, string> values) => url + "?" + Encoding.UTF8.GetString(UploadTransport.FormBody(values));
    private static string Base64Url(byte[] bytes) => Convert.ToBase64String(bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_');
    private static string NewSecret() => Base64Url(RandomNumberGenerator.GetBytes(32));
    private static InvalidOperationException Error(string message) => new(message);

    private static async Task<string?> ReceiveCodeAsync(TcpListener listener, Uri redirect, string state, CancellationToken cancellationToken)
    {
        while (true)
        {
            using var client = await listener.AcceptTcpClientAsync(cancellationToken).ConfigureAwait(false);
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            deadline.CancelAfter(TimeSpan.FromSeconds(3));
            try
            {
                using var stream = client.GetStream();
                var line = await ReadRequestLineAsync(stream, deadline.Token).ConfigureAwait(false);
                var parts = line.Split(' ', 3);
                var uri = parts.Length == 3 && parts[0] == "GET" && parts[1].StartsWith("/?", StringComparison.Ordinal) ?
                    new Uri(redirect, parts[1]) : null;
                var query = System.Web.HttpUtility.ParseQueryString(uri?.Query ?? "");
                bool validState = string.Equals(query["state"], state, StringComparison.Ordinal);
                string? code = validState ? query["code"] : null;
                bool final = validState && (code != null || query["error"] != null);
                string status = final ? "200 OK" : "400 Bad Request";
                byte[] body = Encoding.UTF8.GetBytes(final ? L("Google Drive") : "");
                byte[] headers = Encoding.ASCII.GetBytes($"HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n" +
                    $"Content-Length: {body.Length}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
                await stream.WriteAsync(headers, deadline.Token).ConfigureAwait(false);
                await stream.WriteAsync(body, deadline.Token).ConfigureAwait(false);
                if (final) return code;
            }
            catch (Exception error) when (!cancellationToken.IsCancellationRequested &&
                error is IOException or SocketException or OperationCanceledException or UriFormatException) { }
        }
    }

    private static async Task<string> ReadRequestLineAsync(NetworkStream stream, CancellationToken token)
    {
        byte[] buffer = new byte[8192];
        int length = 0;
        while (length < buffer.Length)
        {
            int read = await stream.ReadAsync(buffer.AsMemory(length), token).ConfigureAwait(false);
            if (read == 0) break;
            int end = Array.IndexOf(buffer, (byte)'\n', length, read);
            if (end >= 0) return Encoding.ASCII.GetString(buffer, 0, end).TrimEnd('\r');
            length += read;
        }
        return "";
    }
}
#endif
