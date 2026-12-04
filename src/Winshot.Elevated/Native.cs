using System.Runtime.InteropServices;

namespace Winshot.Elevated;

/// <summary>Win32 calls with blittable signatures (NativeAOT) plus the process facts the helper checks.</summary>
internal static unsafe class Native
{
    public const uint WM_QUIT = 0x0012, WM_APP = 0x8000;
    public const uint PM_NOREMOVE = 0;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint INPUT_MOUSE = 0, INPUT_KEYBOARD = 1;
    public const uint MOUSEEVENTF_MOVE = 0x0001, MOUSEEVENTF_WHEEL = 0x0800, MOUSEEVENTF_HWHEEL = 0x1000;
    public const uint MOUSEEVENTF_VIRTUALDESK = 0x4000, MOUSEEVENTF_ABSOLUTE = 0x8000;
    public const int SM_XVIRTUALSCREEN = 76, SM_YVIRTUALSCREEN = 77, SM_CXVIRTUALSCREEN = 78, SM_CYVIRTUALSCREEN = 79;
    public const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
    public const uint TOKEN_QUERY = 0x0008;
    private const int TokenUser = 1, TokenIntegrityLevel = 25;
    public const uint LOAD_LIBRARY_SEARCH_SYSTEM32 = 0x0800;

    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MSG { public nint hwnd; public uint message; public nint wParam, lParam; public uint time; public POINT pt; public uint lPrivate; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public nint dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MSLLHOOKSTRUCT { public POINT pt; public uint mouseData, flags, time; public nint dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public nint dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public nint dwExtraInfo; }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUT
    {
        [FieldOffset(0)] public uint type;
        [FieldOffset(8)] public MOUSEINPUT mi;
        [FieldOffset(8)] public KEYBDINPUT ki;
    }

    [DllImport("kernel32.dll")] public static extern int SetDefaultDllDirectories(uint flags);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll")] public static extern uint GetCurrentProcessId();
    [DllImport("kernel32.dll")] public static extern nint GetCurrentProcess();
    [DllImport("kernel32.dll")] public static extern nint GetModuleHandleW(char* name);
    [DllImport("kernel32.dll")] public static extern nint OpenProcess(uint access, int inherit, uint pid);
    [DllImport("kernel32.dll")] public static extern int CloseHandle(nint handle);
    [DllImport("kernel32.dll")] public static extern int QueryFullProcessImageNameW(nint process, uint flags, char* name, uint* size);
    [DllImport("kernel32.dll")] public static extern int ProcessIdToSessionId(uint pid, uint* session);
    [DllImport("kernel32.dll")] public static extern int GetNamedPipeServerProcessId(nint pipe, uint* pid);
    [DllImport("kernel32.dll")] public static extern nint LocalFree(nint memory);

    [DllImport("advapi32.dll")] public static extern int OpenProcessToken(nint process, uint access, nint* token);
    [DllImport("advapi32.dll")] public static extern int GetTokenInformation(nint token, int cls, void* info, int length, int* returned);
    [DllImport("advapi32.dll")] public static extern byte* GetSidSubAuthorityCount(nint sid);
    [DllImport("advapi32.dll")] public static extern uint* GetSidSubAuthority(nint sid, uint index);
    [DllImport("advapi32.dll")] public static extern int ConvertSidToStringSidW(nint sid, char** text);

    [DllImport("user32.dll", SetLastError = true)] public static extern nint SetWindowsHookExW(int id, delegate* unmanaged<int, nint, nint, nint> proc, nint module, uint thread);
    [DllImport("user32.dll")] public static extern int UnhookWindowsHookEx(nint hook);
    [DllImport("user32.dll")] public static extern nint CallNextHookEx(nint hook, int code, nint wParam, nint lParam);
    [DllImport("user32.dll")] public static extern int GetMessageW(MSG* msg, nint hwnd, uint min, uint max);
    [DllImport("user32.dll")] public static extern int PeekMessageW(MSG* msg, nint hwnd, uint min, uint max, uint remove);
    [DllImport("user32.dll")] public static extern int TranslateMessage(MSG* msg);
    [DllImport("user32.dll")] public static extern nint DispatchMessageW(MSG* msg);
    [DllImport("user32.dll")] public static extern int PostThreadMessageW(uint thread, uint msg, nint wParam, nint lParam);
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vk);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, nint extra);
    [DllImport("user32.dll")] public static extern uint SendInput(uint count, INPUT* inputs, int size);
    [DllImport("user32.dll")] public static extern int GetCursorPos(POINT* point);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] public static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] public static extern nint WindowFromPoint(POINT point);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(nint hwnd, uint* pid);
    [DllImport("user32.dll")] public static extern int IsWindow(nint hwnd);
    [DllImport("user32.dll")] public static extern int SetForegroundWindow(nint hwnd);
    [DllImport("user32.dll")] public static extern int AttachThreadInput(uint attach, uint attachTo, int doAttach);
    [DllImport("user32.dll")] public static extern int BringWindowToTop(nint hwnd);

    public static bool KeyDown(int vk) => (GetAsyncKeyState(vk) & 0x8000) != 0;

    public static uint WindowProcess(nint hwnd)
    {
        uint pid = 0;
        if (hwnd != 0) GetWindowThreadProcessId(hwnd, &pid);
        return pid;
    }

    public static string? ProcessImagePath(uint pid)
    {
        nint process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if (process == 0) return null;
        try
        {
            char* buffer = stackalloc char[32768];
            uint size = 32768;
            return QueryFullProcessImageNameW(process, 0, buffer, &size) != 0 ? new string(buffer, 0, (int)size) : null;
        }
        finally { CloseHandle(process); }
    }

    public static uint PipeServerProcess(nint pipe)
    {
        uint pid = 0;
        return GetNamedPipeServerProcessId(pipe, &pid) != 0 ? pid : 0;
    }

    public static uint ProcessSession(uint pid)
    {
        uint session = uint.MaxValue;
        return ProcessIdToSessionId(pid, &session) != 0 ? session : uint.MaxValue;
    }

    /// <summary>The integrity level RID (0x2000 medium, 0x3000 high), or -1 when the process can't be inspected.</summary>
    public static int ProcessIntegrity(uint pid) => WithProcessToken(pid, token =>
    {
        byte* buffer = stackalloc byte[256];
        int returned;
        if (GetTokenInformation(token, TokenIntegrityLevel, buffer, 256, &returned) == 0) return -1;
        nint sid = *(nint*)buffer;
        byte count = *GetSidSubAuthorityCount(sid);
        return count == 0 ? -1 : (int)*GetSidSubAuthority(sid, (uint)(count - 1));
    }, -1);

    public static string? ProcessUserSid(uint pid) => WithProcessToken(pid, token =>
    {
        byte* buffer = stackalloc byte[512];
        int returned;
        if (GetTokenInformation(token, TokenUser, buffer, 512, &returned) == 0) return null;
        char* text;
        if (ConvertSidToStringSidW(*(nint*)buffer, &text) == 0) return null;
        try { return new string(text); }
        finally { LocalFree((nint)text); }
    }, null);

    private static T WithProcessToken<T>(uint pid, Func<nint, T> read, T fallback)
    {
        bool own = pid == GetCurrentProcessId();
        nint process = own ? GetCurrentProcess() : OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if (process == 0) return fallback;
        try
        {
            nint token;
            if (OpenProcessToken(process, TOKEN_QUERY, &token) == 0) return fallback;
            try { return read(token); }
            finally { CloseHandle(token); }
        }
        finally { if (!own) CloseHandle(process); }
    }
}
