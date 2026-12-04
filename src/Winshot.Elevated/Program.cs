using System.Diagnostics;
using System.Security;
using System.Text;
using static Winshot.ElevatedProtocol;

namespace Winshot.Elevated;

internal static class Program
{
    /// <summary>
    /// <c>--serve "&lt;Winshot.exe&gt;"</c> (the scheduled task), <c>--install "&lt;Winshot.exe&gt;" "&lt;signed manifest&gt;"
    /// &lt;user SID&gt;</c> (Winshot, through one UAC prompt) or <c>--uninstall</c> (the uninstaller, through UAC).
    /// </summary>
    private static int Main(string[] args)
    {
        // Load system DLLs only from System32, never from the folder this copy runs in.
        Native.SetDefaultDllDirectories(Native.LOAD_LIBRARY_SEARCH_SYSTEM32);
        try
        {
            return args switch
            {
                ["--serve", var winshot] => Server.Run(winshot),
                ["--install", var winshot, var manifest, var sid] => Setup.Install(winshot, manifest, sid),
                ["--uninstall"] => Setup.Uninstall(),
                _ => 2,
            };
        }
        catch (Exception)
        {
            return 1;
        }
    }
}

/// <summary>Copies the helper to Program Files, registers its task, removes both, and replaces the helper with a
/// newer one the signed release manifest vouches for.</summary>
internal static class Setup
{
    private const string ReplacedSuffix = ".replaced-";
    private static string SchTasks => Path.Combine(Environment.SystemDirectory, "schtasks.exe");
    private static string OwnPath => Environment.ProcessPath ?? throw new InvalidOperationException("No process path.");

    public static string OwnSha256() => Sha256Hex(ReadSmallFile(OwnPath, 64L << 20));

    /// <summary>
    /// Runs as administrator from Winshot's folder. Checks that this copy, Winshot.exe and Winshot.dll are the ones
    /// the signed manifest lists, copies this file to Program Files (where only administrators can change it, so no
    /// other program can swap what the task runs) and registers the task for this user.
    /// </summary>
    public static int Install(string winshotExe, string manifestPath, string userSid)
    {
        if (Native.ProcessUserSid(Native.GetCurrentProcessId()) != userSid) return 3; // elevated as another account
        winshotExe = Path.GetFullPath(winshotExe);
        string folder = Path.GetDirectoryName(winshotExe)!;
        if (!string.Equals(Path.GetFileName(winshotExe), "Winshot.exe", StringComparison.OrdinalIgnoreCase) ||
            !string.Equals(Path.GetDirectoryName(Path.GetFullPath(OwnPath)), folder, StringComparison.OrdinalIgnoreCase))
            return 4;

        var envelope = Encoding.UTF8.GetString(ReadSmallFile(manifestPath, MaxMessageBytes));
        var (_, files) = ReadSignedManifest(envelope, UpdateVerification.TrustedPublicKeys);
        if (VerifyInstalledFiles(files, folder, [.. VerifiedWinshotFiles, HelperFileName]) is not null) return 5;

        byte[] helper = ReadSmallFile(OwnPath, 64L << 20);
        if (!Matches(helper, files[HelperFileName])) return 5;
        Directory.CreateDirectory(HelperDirectory);
        if (!string.Equals(Path.GetFullPath(OwnPath), InstalledHelperPath, StringComparison.OrdinalIgnoreCase))
            Replace(InstalledHelperPath, helper);

        string xml = Path.Combine(HelperDirectory, $"task-{Guid.NewGuid():N}.xml");
        try
        {
            File.WriteAllText(xml, TaskXml(userSid, winshotExe), Encoding.Unicode);
            return Run(SchTasks, $"/create /tn \"{TaskName(userSid)}\" /xml \"{xml}\" /f") == 0 ? 0 : 6;
        }
        finally { TryDelete(xml); }
    }

    /// <summary>Removes this user's task, and the helper itself once no other user's task needs it.</summary>
    public static int Uninstall()
    {
        string sid = Native.ProcessUserSid(Native.GetCurrentProcessId()) ?? "";
        Run(SchTasks, $"/delete /tn \"{TaskName(sid)}\" /f");
        var (code, output) = RunWithOutput(SchTasks, "/query /fo csv /nh");
        if (code == 0 && !output.Contains(TaskName("").TrimEnd(), StringComparison.OrdinalIgnoreCase))
        {
            // A helper whose Winshot just quit waits a few seconds for it to come back: stop it so its file can go.
            foreach (var process in Process.GetProcessesByName(Path.GetFileNameWithoutExtension(HelperFileName)))
            {
                using (process)
                {
                    if (process.Id == Environment.ProcessId ||
                        !string.Equals(Native.ProcessImagePath((uint)process.Id), InstalledHelperPath, StringComparison.OrdinalIgnoreCase))
                        continue;
                    try
                    {
                        process.Kill();
                        process.WaitForExit(3000);
                    }
                    catch (Exception ex) when (ex is InvalidOperationException or System.ComponentModel.Win32Exception) { }
                }
            }
            try { Directory.Delete(HelperDirectory, recursive: true); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
        }
        return 0;
    }

    /// <summary>Replaces the running Program Files copy with <paramref name="source"/> (the new helper in Winshot's
    /// folder) when its bytes are the ones the verified manifest lists.</summary>
    public static (bool Replaced, string Detail) ReplaceSelf(string source, IReadOnlyDictionary<string, SignedFile> files, string winshotFolder)
    {
        if (!string.Equals(Path.GetFullPath(source), Path.Combine(winshotFolder, HelperFileName), StringComparison.OrdinalIgnoreCase))
            return (false, "not Winshot's copy of the helper");
        if (!string.Equals(Path.GetFullPath(OwnPath), InstalledHelperPath, StringComparison.OrdinalIgnoreCase))
            return (false, "this helper doesn't run from Program Files");
        if (!files.TryGetValue(HelperFileName, out var expected)) return (false, "the release manifest doesn't list the helper");
        byte[] bytes;
        try { bytes = ReadSmallFile(source, 64L << 20); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return (false, ex.Message); }
        if (!Matches(bytes, expected)) return (false, "the new helper doesn't match the release manifest");
        if (Sha256Hex(bytes) == OwnSha256()) return (false, "already up to date");
        try
        {
            Replace(InstalledHelperPath, bytes);
            return (true, "replaced");
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return (false, ex.Message); }
    }

    /// <summary>Deletes copies a replacement moved aside (they were still running then).</summary>
    public static void RemoveReplacedCopies()
    {
        if (!Directory.Exists(HelperDirectory)) return;
        foreach (var file in Directory.EnumerateFiles(HelperDirectory, HelperFileName + ReplacedSuffix + "*")) TryDelete(file);
        foreach (var file in Directory.EnumerateFiles(HelperDirectory, HelperFileName + ".new-*")) TryDelete(file);
    }

    private static bool Matches(byte[] bytes, SignedFile expected) =>
        bytes.LongLength == expected.Size && Sha256Hex(bytes) == expected.Sha256;

    /// <summary>
    /// Writes the new copy beside the old one, moves a running old copy aside, then moves the new one in; puts the old
    /// one back if that fails, so the task always has a program to run. One replacement at a time across sessions.
    /// </summary>
    private static void Replace(string target, byte[] bytes)
    {
        using var mutex = new Mutex(false, @"Global\Winshot.Elevated.Replace");
        bool owned = false;
        try
        {
            try { owned = mutex.WaitOne(TimeSpan.FromSeconds(30)); }
            catch (AbandonedMutexException) { owned = true; }
            if (!owned) throw new IOException("Another helper replacement is still running.");

            string id = Guid.NewGuid().ToString("N");
            string fresh = $"{target}.new-{id}", aside = target + ReplacedSuffix + id;
            File.WriteAllBytes(fresh, bytes);
            bool movedAside = false;
            try
            {
                if (File.Exists(target))
                {
                    File.Move(target, aside);
                    movedAside = true;
                }
                File.Move(fresh, target);
            }
            catch
            {
                if (movedAside && !File.Exists(target)) File.Move(aside, target);
                TryDelete(fresh);
                throw;
            }
        }
        finally
        {
            if (owned) mutex.ReleaseMutex();
        }
    }

    private static string TaskXml(string userSid, string winshotExe) => $"""
        <?xml version="1.0" encoding="UTF-16"?>
        <Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
          <RegistrationInfo>
            <Description>Lets Winshot's shortcuts, recordings and scroll capture work while an app running as administrator is in front (Settings, Run as administrator).</Description>
          </RegistrationInfo>
          <Principals>
            <Principal id="User">
              <UserId>{SecurityElement.Escape(userSid)}</UserId>
              <LogonType>InteractiveToken</LogonType>
              <RunLevel>HighestAvailable</RunLevel>
            </Principal>
          </Principals>
          <Settings>
            <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
            <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
            <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
            <AllowHardTerminate>true</AllowHardTerminate>
            <StartWhenAvailable>false</StartWhenAvailable>
            <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
            <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
            <AllowStartOnDemand>true</AllowStartOnDemand>
            <Enabled>true</Enabled>
            <Hidden>false</Hidden>
            <RunOnlyIfIdle>false</RunOnlyIfIdle>
            <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
            <Priority>4</Priority>
          </Settings>
          <Actions Context="User">
            <Exec>
              <Command>{SecurityElement.Escape(InstalledHelperPath)}</Command>
              <Arguments>--serve "{SecurityElement.Escape(winshotExe)}"</Arguments>
            </Exec>
          </Actions>
        </Task>
        """;

    private static int Run(string exe, string arguments) => RunWithOutput(exe, arguments).Code;

    private static (int Code, string Output) RunWithOutput(string exe, string arguments)
    {
        using var process = Process.Start(new ProcessStartInfo(exe, arguments)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            RedirectStandardInput = true,
        })!;
        process.StandardInput.Close();
        string output = process.StandardOutput.ReadToEnd();
        process.StandardError.ReadToEnd();
        process.WaitForExit();
        return (process.ExitCode, output);
    }

    private static void TryDelete(string path)
    {
        try { File.Delete(path); } catch { }
    }
}
