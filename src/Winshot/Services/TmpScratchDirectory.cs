namespace Winshot;

public static class TmpScratchDirectory
{
    public static string Url => AppPaths.Ensure(Path.Combine(AppPaths.TempDirectory, "winshot-share"));

    public static string MakeURL(string filename)
    {
        string safeName = FilenameSanitizer.Sanitize(filename);
        return Path.Combine(AppPaths.Ensure(Path.Combine(Url, Guid.NewGuid().ToString())),
            safeName.Length == 0 ? AppInfo.Name : safeName);
    }
}
