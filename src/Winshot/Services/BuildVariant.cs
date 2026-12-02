namespace Winshot;

public static class BuildVariant
{
#if OFFLINE
    public const bool IsOffline = true;
    public static string DisplayName => L("macshot Offline");
#else
    public const bool IsOffline = false;
    public static string DisplayName => AppInfo.Name;
#endif
}
