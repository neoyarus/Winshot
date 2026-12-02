using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>
/// NSAlert equivalent built on the native Windows Task Dialog (comctl32 v6).
/// Buttons are listed in NSAlert order (first = default). Returns the index of the clicked button
/// (NSApplication.ModalResponse.alertFirstButtonReturn = 0), or -1 when dismissed.
/// </summary>
public sealed class Alert
{
    public enum Style { Informational, Warning, Critical }

    public string MessageText { get; set; } = "";
    public string InformativeText { get; set; } = "";
    public Style AlertStyle { get; set; } = Style.Warning;
    public List<string> Buttons { get; } = new();
    /// <summary>Optional checkbox (NSAlert.showsSuppressionButton / suppressionButton.title).</summary>
    public string? SuppressionButtonTitle { get; set; }
    public bool SuppressionButtonChecked { get; private set; }

    public void AddButton(string title) => Buttons.Add(title);

    /// <summary>Shows modally over <paramref name="owner"/> (or the foreground window).</summary>
    public int RunModal(Window? owner = null)
    {
        var buttons = Buttons.Count > 0 ? Buttons : [L("OK")];
        var hwndOwner = owner != null ? owner.Handle : IntPtr.Zero;
        var nativeButtons = new TASKDIALOG_BUTTON[buttons.Count];
        var allocated = new List<IntPtr>();
        try
        {
            int size = Marshal.SizeOf<TASKDIALOG_BUTTON>();
            IntPtr buttonArray = Marshal.AllocHGlobal(size * buttons.Count);
            allocated.Add(buttonArray);
            for (int i = 0; i < buttons.Count; i++)
            {
                var text = Marshal.StringToHGlobalUni(buttons[i]);
                allocated.Add(text);
                nativeButtons[i] = new TASKDIALOG_BUTTON { nButtonID = 100 + i, pszButtonText = text };
                Marshal.StructureToPtr(nativeButtons[i], buttonArray + i * size, false);
            }
            var config = new TASKDIALOGCONFIG
            {
                cbSize = (uint)Marshal.SizeOf<TASKDIALOGCONFIG>(),
                hwndParent = hwndOwner,
                dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW | TDF_SIZE_TO_CONTENT,
                pszWindowTitle = PlatformText.AppName,
                pszMainInstruction = MessageText,
                pszContent = string.IsNullOrEmpty(InformativeText) ? null : InformativeText,
                cButtons = (uint)buttons.Count,
                pButtons = buttonArray,
                nDefaultButton = 100,
                pszVerificationText = SuppressionButtonTitle,
                hMainIcon = AlertStyle switch
                {
                    Style.Critical => TD_ERROR_ICON,
                    Style.Warning => TD_WARNING_ICON,
                    _ => TD_INFORMATION_ICON,
                },
            };
            int hr = TaskDialogIndirect(ref config, out int pressed, out _, out bool verification);
            SuppressionButtonChecked = verification;
            if (hr != 0) return FallbackMessageBox(buttons);
            return pressed >= 100 ? pressed - 100 : -1;
        }
        catch (Exception ex)
        {
            Log.Error("TaskDialog failed", ex);
            return FallbackMessageBox(buttons);
        }
        finally
        {
            foreach (var p in allocated) Marshal.FreeHGlobal(p);
        }
    }

    private int FallbackMessageBox(List<string> buttons)
    {
        var text = string.IsNullOrEmpty(InformativeText) ? MessageText : MessageText + "\n\n" + InformativeText;
        if (buttons.Count <= 1) { MessageBox.Show(text, PlatformText.AppName); return 0; }
        return MessageBox.Show(text, PlatformText.AppName, MessageBoxButton.OKCancel) == MessageBoxResult.OK ? 0 : 1;
    }

    /// <summary>Convenience: one-button informational/critical alert.</summary>
    public static void Show(string message, string informative = "", Style style = Style.Warning, Window? owner = null)
    {
        var a = new Alert { MessageText = message, InformativeText = informative, AlertStyle = style };
        a.AddButton(L("OK"));
        a.RunModal(owner);
    }

    // MARK: - Interop

    private const int TDF_ALLOW_DIALOG_CANCELLATION = 0x0008, TDF_POSITION_RELATIVE_TO_WINDOW = 0x1000, TDF_SIZE_TO_CONTENT = 0x01000000;
    // MAKEINTRESOURCEW(-1/-2/-3) truncates the id to a WORD: 0xFFFF, not a sign-extended -1. comctl32 reads a
    // value above 0xFFFF as a string pointer, so new IntPtr(-1) crashed every alert (TaskDialog with an icon).
    internal static readonly IntPtr TD_WARNING_ICON = new(0xFFFF), TD_ERROR_ICON = new(0xFFFE), TD_INFORMATION_ICON = new(0xFFFD);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode, Pack = 1)]
    private struct TASKDIALOG_BUTTON { public int nButtonID; public IntPtr pszButtonText; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode, Pack = 1)]
    private struct TASKDIALOGCONFIG
    {
        public uint cbSize;
        public IntPtr hwndParent;
        public IntPtr hInstance;
        public int dwFlags;
        public int dwCommonButtons;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszWindowTitle;
        public IntPtr hMainIcon;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszMainInstruction;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszContent;
        public uint cButtons;
        public IntPtr pButtons;
        public int nDefaultButton;
        public uint cRadioButtons;
        public IntPtr pRadioButtons;
        public int nDefaultRadioButton;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszVerificationText;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszExpandedInformation;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszExpandedControlText;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszCollapsedControlText;
        public IntPtr hFooterIcon;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszFooter;
        public IntPtr pfCallback;
        public IntPtr lpCallbackData;
        public uint cxWidth;
    }

    [DllImport("comctl32.dll", CharSet = CharSet.Unicode, EntryPoint = "TaskDialogIndirect")]
    private static extern int TaskDialogIndirect(ref TASKDIALOGCONFIG pTaskConfig, out int pnButton, out int pnRadioButton, out bool pfVerificationFlagChecked);
}
