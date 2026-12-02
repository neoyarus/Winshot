namespace Winshot;

public static class TmpScratchDirectory
{
    public static string Url => AppPaths.Ensure(Path.Combine(AppPaths.TempDirectory, "winshot-share"));

    public static string MakeURL(string filename)
    {
        string extension = Path.GetExtension(filename);
        string safeName = FilenameSanitizer.Sanitize(Path.GetFileNameWithoutExtension(filename));
        if (safeName.Length != 0) safeName += FilenameSanitizer.Sanitize(extension, 15);
        return Path.Combine(AppPaths.Ensure(Path.Combine(Url, Guid.NewGuid().ToString())),
            safeName.Length == 0 ? AppInfo.Name : safeName);
    }
}
