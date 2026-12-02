using System.Runtime.InteropServices;
using System.Windows.Interop;
using Windows.ApplicationModel.DataTransfer;
using Windows.Foundation;
using Windows.Storage;
using WinRT;

namespace Winshot;

public static class ShareService
{
    public static async Task Share(BitmapSource image, IntPtr ownerHwnd)
    {
        var snapshot = new HistoryImageSnapshot.Image(image);
        var path = await Task.Run(() =>
        {
            string filename = FilenameFormatter.DefaultImageFilename(fileExtension: "png");
            string destination = TmpScratchDirectory.MakeURL(filename);
            snapshot.WritePNG(destination);
            return destination;
        });
        await Share(path, ownerHwnd);
    }

    public static async Task Share(string filePath, IntPtr ownerHwnd)
    {
        if (ownerHwnd == IntPtr.Zero) throw new ArgumentException("Sharing requires the owning window.", nameof(ownerHwnd));
        string path = Path.GetFullPath(filePath);
        StorageFile storageItem = await StorageFile.GetFileFromPathAsync(path);
        var dispatcher = Application.Current?.Dispatcher ?? HwndSource.FromHwnd(ownerHwnd)?.Dispatcher;
        if (dispatcher is not null && !dispatcher.CheckAccess())
            await dispatcher.InvokeAsync(() => ShowShareUI(storageItem, ownerHwnd));
        else ShowShareUI(storageItem, ownerHwnd);
    }

    private static void ShowShareUI(StorageFile file, IntPtr ownerHwnd)
    {
        var interop = DataTransferManager.As<ServicesNative.IDataTransferManagerInterop>();
        Guid iid = new("a5caee9b-8708-49d1-8d36-67d25a8da00c");
        IntPtr pointer = interop.GetForWindow(ownerHwnd, ref iid);
        DataTransferManager manager;
        try { manager = MarshalInterface<DataTransferManager>.FromAbi(pointer); }
        finally { Marshal.Release(pointer); }

        var source = HwndSource.FromHwnd(ownerHwnd);
        TypedEventHandler<DataTransferManager, DataRequestedEventArgs>? requested = null;
        void Detach()
        {
            if (requested is not { } handler) return;
            requested = null;
            manager.DataRequested -= handler;
            if (source is not null) source.Disposed -= OwnerDisposed;
        }

        void OwnerDisposed(object? sender, EventArgs args) => Detach();
        requested = (_, args) =>
        {
            Detach();
            args.Request.Data.Properties.Title = file.Name;
            args.Request.Data.SetStorageItems([file], readOnly: true);
        };
        manager.DataRequested += requested;
        if (source is not null) source.Disposed += OwnerDisposed;
        try { interop.ShowShareUIForWindow(ownerHwnd); }
        catch { Detach(); throw; }
    }
}

internal static partial class ServicesNative
{
    [ComImport, Guid("3a3dcd6c-3eab-43dc-bcde-45671ce800c8")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    internal interface IDataTransferManagerInterop
    {
        IntPtr GetForWindow(IntPtr appWindow, ref Guid riid);
        void ShowShareUIForWindow(IntPtr appWindow);
    }
}
