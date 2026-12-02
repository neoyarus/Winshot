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
        string path = await PrepareImageFile(image, FilenameFormatter.DefaultImageFilename(fileExtension: "png"));
        await Share(path, ownerHwnd);
    }

    public static async Task Share(string filePath, IntPtr ownerHwnd)
        => await StartShare(filePath, ownerHwnd, waitForChoice: false);

    public static async Task<bool> ShowShareUI(Window owner, BitmapSource image, string filename)
    {
        try
        {
            IntPtr hwnd = new WindowInteropHelper(owner).EnsureHandle();
            string path = await PrepareImageFile(image, Path.ChangeExtension(filename, ".png"));
            return await StartShare(path, hwnd, waitForChoice: true);
        }
        catch (Exception ex)
        {
            Log.Error("Windows Share could not open", ex);
            return false;
        }
    }

    private static Task<string> PrepareImageFile(BitmapSource image, string filename)
    {
        var snapshot = new HistoryImageSnapshot.Image(image);
        return Task.Run(() =>
        {
            string path = TmpScratchDirectory.MakeURL(filename);
            snapshot.WritePNG(path);
            return path;
        });
    }

    private static async Task<bool> StartShare(string filePath, IntPtr ownerHwnd, bool waitForChoice)
    {
        if (ownerHwnd == IntPtr.Zero) throw new ArgumentException("Sharing requires the owning window.", nameof(ownerHwnd));
        var dispatcher = Application.Current?.Dispatcher ?? HwndSource.FromHwnd(ownerHwnd)?.Dispatcher
            ?? Dispatcher.CurrentDispatcher;
        string path = Path.GetFullPath(filePath);
        StorageFile storageItem = await StorageFile.GetFileFromPathAsync(path);
        if (!dispatcher.CheckAccess())
            return await dispatcher.InvokeAsync(() => ShowShareUI(storageItem, ownerHwnd, waitForChoice)).Task.Unwrap();
        return await ShowShareUI(storageItem, ownerHwnd, waitForChoice);
    }

    private static async Task<bool> ShowShareUI(StorageFile file, IntPtr ownerHwnd, bool waitForChoice)
    {
        var interop = DataTransferManager.As<ServicesNative.IDataTransferManagerInterop>();
        Guid iid = new("a5caee9b-8708-49d1-8d36-67d25a8da00c");
        IntPtr pointer = interop.GetForWindow(ownerHwnd, ref iid);
        DataTransferManager manager;
        try { manager = MarshalInterface<DataTransferManager>.FromAbi(pointer); }
        finally { Marshal.Release(pointer); }

        var source = HwndSource.FromHwnd(ownerHwnd);
        DataPackage? package = null;
        var finished = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var dispatcher = Dispatcher.CurrentDispatcher;
        var timeout = new DispatcherTimer { Interval = TimeSpan.FromMinutes(5) };

        void Requested(DataTransferManager sender, DataRequestedEventArgs args)
        {
            manager.DataRequested -= Requested;
            try
            {
                package = args.Request.Data;
                package.Properties.Title = file.Name;
                package.SetStorageItems([file], readOnly: true);
                if (waitForChoice)
                {
                    package.ShareCanceled += Cancelled;
                    package.ShareCompleted += Completed;
                }
                else finished.TrySetResult(true);
            }
            catch (Exception ex) { finished.TrySetException(ex); }
        }

        void Chosen(DataTransferManager sender, TargetApplicationChosenEventArgs args) => finished.TrySetResult(true);
        void Completed(DataPackage sender, ShareCompletedEventArgs args) => finished.TrySetResult(true);
        void Cancelled(DataPackage sender, object args) => finished.TrySetResult(false);
        void OwnerDisposed(object? sender, EventArgs args) => finished.TrySetResult(false);
        void TimedOut(object? sender, EventArgs args) => finished.TrySetResult(false);

        manager.DataRequested += Requested;
        if (waitForChoice) manager.TargetApplicationChosen += Chosen;
        if (source is not null) source.Disposed += OwnerDisposed;
        timeout.Tick += TimedOut;
        timeout.Start();
        try
        {
            interop.ShowShareUIForWindow(ownerHwnd);
            return await finished.Task;
        }
        finally
        {
            if (dispatcher.CheckAccess()) Detach();
            else await dispatcher.InvokeAsync(Detach);
        }

        void Detach()
        {
            timeout.Stop();
            manager.DataRequested -= Requested;
            if (waitForChoice) manager.TargetApplicationChosen -= Chosen;
            if (source is not null) source.Disposed -= OwnerDisposed;
            if (package is not null && waitForChoice)
            {
                package.ShareCanceled -= Cancelled;
                package.ShareCompleted -= Completed;
            }
        }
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
