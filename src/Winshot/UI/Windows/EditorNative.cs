using System.Runtime.InteropServices;
using IDataObject = System.Runtime.InteropServices.ComTypes.IDataObject;

namespace Winshot;

internal static class EditorNative
{
    public static void AddRecentDocument(string path) => SHAddToRecentDocs(3, path);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern void SHAddToRecentDocs(uint flags, string path);

    public static void OpenWith(IntPtr owner, string path)
    {
        var info = new OpenAsInfo { File = path, Flags = 4 };
        int result = SHOpenWithDialog(owner, ref info);
        if (result < 0 && result != unchecked((int)0x800704C7))
            Log.Warn($"Open With failed (0x{result:X8})");
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct OpenAsInfo
    {
        [MarshalAs(UnmanagedType.LPWStr)] public string File;
        [MarshalAs(UnmanagedType.LPWStr)] public string? ClassName;
        public uint Flags;
    }

    [DllImport("shell32.dll", ExactSpelling = true)]
    private static extern int SHOpenWithDialog(IntPtr owner, ref OpenAsInfo info);

    public static void SetDragImage(DataObject data, BitmapSource source)
    {
        var preview = EditorDragHandleView.PreviewSize(BitmapUtil.PointSize(source));
        var bitmap = BitmapUtil.Resize(source, (int)preview.Width, (int)preview.Height, 96);
        var handle = HBitmapFactory.CreateDib(bitmap, PixelFormats.Bgra32);
        if (handle == IntPtr.Zero) return;
        object? helper = null;
        bool transferred = false;
        try
        {
            helper = Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("4657278A-411B-11D2-839A-00C04FD918D0"), true)!);
            var dragImage = new DragImage
            {
                Width = bitmap.PixelWidth, Height = bitmap.PixelHeight,
                CursorX = bitmap.PixelWidth / 2, CursorY = bitmap.PixelHeight / 2,
                Bitmap = handle, ColorKey = 0xFFFFFFFF
            };
            if (helper is DragSourceHelper sourceHelper)
                transferred = sourceHelper.InitializeFromBitmap(ref dragImage, (IDataObject)data) == 0;
        }
        catch (Exception ex) when (ex is COMException or InvalidCastException or NotSupportedException)
        {
            Log.Debug($"Shell drag preview unavailable: {ex.Message}");
        }
        finally
        {
            if (!transferred) Native.DeleteObject(handle);
            if (helper != null && Marshal.IsComObject(helper)) Marshal.ReleaseComObject(helper);
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct DragImage
    {
        public int Width, Height, CursorX, CursorY;
        public IntPtr Bitmap;
        public uint ColorKey;
    }

    [ComImport, Guid("DE5BF786-477A-11D2-839D-00C04FD918D0"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface DragSourceHelper
    {
        [PreserveSig] int InitializeFromBitmap(ref DragImage image, IDataObject data);
        [PreserveSig] int InitializeFromWindow(IntPtr window, IntPtr point, IDataObject data);
    }
}
