//! The Windows share sheet, for files and freshly rendered images.
//!
//! Call these on the STA thread that owns `hwnd` and pumps its messages. The
//! sheet asks for its content after the call returns, so keep the [`Share`]
//! until the owner window closes or the next share from that window begins.

use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use tempfile::TempDir;
use windows::ApplicationModel::DataTransfer::{
    DataRequestedEventArgs, DataTransferManager, TargetApplicationChosenEventArgs,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile};
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows_collections::IIterable;
use windows_core::{AgileReference, HSTRING, Interface, Ref};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
use winshot_storage::{Export, Format, NameContext};

/// Share targets may read a file well after the sheet and its owner are gone.
const SCRATCH_AGE: Duration = Duration::from_secs(60 * 60);
const CLIPBOARD_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const SHARE_PREFIX: &str = "share-";
const RECORDING_PREFIX: &str = "recording-";

/// Keeps one share request alive. Dropping it detaches from the window and
/// deletes the temporary image, unless a target was chosen and may still be
/// reading it. A later call to [`image()`] removes those files.
#[must_use = "dropping the share withdraws its content"]
pub struct Share {
    manager: DataTransferManager,
    requested: Option<i64>,
    chosen: Option<i64>,
    delivered: Arc<AtomicBool>,
    scratch: Option<TempDir>,
    /// The manager belongs to the window's thread.
    _thread: PhantomData<Rc<()>>,
}

impl Drop for Share {
    fn drop(&mut self) {
        if let Some(token) = self.requested.take() {
            let _ = self.manager.RemoveDataRequested(token);
        }
        if let Some(token) = self.chosen.take() {
            let _ = self.manager.RemoveTargetApplicationChosen(token);
        }
        if let Some(scratch) = self.scratch.take() {
            release(scratch, self.delivered.load(Ordering::Acquire));
        }
    }
}

/// Open the share sheet for an existing file.
pub fn file(path: &Path, hwnd: HWND) -> Result<Share> {
    start(path, hwnd, None)
}

pub fn image(image: &RgbaImage, options: Export, template: &str, hwnd: HWND) -> Result<Share> {
    check_owner(hwnd)?;
    let root = scratch_root();
    sweep(&root, SHARE_PREFIX, SCRATCH_AGE);
    let (scratch, path) = write_scratch(&root, image, options, template)?;
    start(&path, hwnd, Some(scratch))
}

fn check_owner(hwnd: HWND) -> Result<()> {
    ensure!(
        !hwnd.is_null() && unsafe { IsWindow(hwnd) } != 0,
        "Sharing requires the owning window"
    );
    Ok(())
}

fn start(path: &Path, hwnd: HWND, scratch: Option<TempDir>) -> Result<Share> {
    check_owner(hwnd)?;
    let file = storage_file(path)?;
    let interop = windows_core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let owner = windows::Win32::Foundation::HWND(hwnd);
    let manager: DataTransferManager = unsafe { interop.GetForWindow(owner) }
        .context("Windows sharing is unavailable for this window")?;

    let delivered = Arc::new(AtomicBool::new(false));
    let mut share = Share {
        manager,
        requested: None,
        chosen: None,
        delivered: delivered.clone(),
        scratch,
        _thread: PhantomData,
    };
    // One request per sheet. An older share must not answer for a newer one.
    let answered = AtomicBool::new(false);
    let requested = TypedEventHandler::new(
        move |_: Ref<DataTransferManager>, args: Ref<DataRequestedEventArgs>| {
            if answered.swap(true, Ordering::AcqRel) {
                return Ok(());
            }
            let request = args.ok()?.Request()?;
            let fill = || {
                let file = file.resolve()?;
                let data = request.Data()?;
                data.Properties()?.SetTitle(&file.Name()?)?;
                let items: IIterable<IStorageItem> =
                    vec![Some(file.cast::<IStorageItem>()?)].into();
                data.SetStorageItems(&items, true)
            };
            fill().or_else(|e: windows_core::Error| {
                request.FailWithDisplayText(&HSTRING::from(e.message()))
            })
        },
    );
    share.requested = Some(share.manager.DataRequested(&requested)?);
    let chosen = TypedEventHandler::new(
        move |_: Ref<DataTransferManager>, _: Ref<TargetApplicationChosenEventArgs>| {
            delivered.store(true, Ordering::Release);
            Ok(())
        },
    );
    share.chosen = Some(share.manager.TargetApplicationChosen(&chosen)?);
    unsafe { interop.ShowShareUIForWindow(owner) }.context("Windows Share could not open")?;
    Ok(share)
}

/// Resolve on a worker so that the wait cannot stall this apartment's COM calls.
fn storage_file(path: &Path) -> Result<AgileReference<StorageFile>> {
    let path = super::clipboard::shell_path(path)?;
    ensure!(path.is_file(), "The file no longer exists");
    let name = HSTRING::from(path.as_path());
    let worker = std::thread::spawn(move || {
        let file = StorageFile::GetFileFromPathAsync(&name)?.join()?;
        AgileReference::new(&file)
    });
    match worker.join() {
        Ok(file) => file.context("Windows could not open the file for sharing"),
        Err(_) => bail!("Windows could not open the file for sharing"),
    }
}

/// The folder Winshot already clears at launch.
fn scratch_root() -> PathBuf {
    std::env::temp_dir().join("Winshot").join("winshot-share")
}

/// A file-drop clipboard entry must stay readable after the recording UI
/// closes. Keep only successfully published GIFs until a later launch.
pub(crate) fn recording_scratch() -> std::io::Result<TempDir> {
    scratch_folder(&scratch_root(), RECORDING_PREFIX)
}

fn scratch_folder(root: &Path, prefix: &str) -> std::io::Result<TempDir> {
    std::fs::create_dir_all(root)?;
    tempfile::Builder::new().prefix(prefix).tempdir_in(root)
}

pub(crate) fn clean_scratch(winshot: &Path) {
    let root = winshot.join("winshot-share");
    sweep(&root, SHARE_PREFIX, SCRATCH_AGE);
    sweep(&root, RECORDING_PREFIX, CLIPBOARD_AGE);
}

fn write_scratch(
    root: &Path,
    image: &RgbaImage,
    mut options: Export,
    template: &str,
) -> Result<(TempDir, PathBuf)> {
    let folder = scratch_folder(root, SHARE_PREFIX)?;
    if !options.format.available() {
        options.format = Format::Png;
    }
    let name = NameContext::default().filename(template);
    let path = folder
        .path()
        .join(format!("{name}.{}", options.format.extension()));
    winshot_storage::save_image(&path, image, &options)?;
    Ok((folder, path))
}

fn release(scratch: TempDir, delivered: bool) {
    if delivered {
        let _ = scratch.keep();
    }
}

fn sweep(root: &Path, prefix: &str, age: Duration) {
    if !std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        // Directory entries do not follow links, so a planted junction is skipped.
        let stale = entry.file_name().to_string_lossy().starts_with(prefix)
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && entry
                .metadata()
                .and_then(|data| data.modified())
                .is_ok_and(|time| {
                    SystemTime::now()
                        .duration_since(time)
                        .is_ok_and(|elapsed| elapsed >= age)
                });
        if stale {
            for file in std::fs::read_dir(entry.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = file.path();
                let owned_format = if prefix == RECORDING_PREFIX {
                    path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
                } else {
                    Format::from_path(&path).is_some()
                };
                if owned_format && file.file_type().is_ok_and(|kind| kind.is_file()) {
                    let _ = std::fs::remove_file(path);
                }
            }
            let _ = std::fs::remove_dir(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    #[test]
    fn requires_an_owner_window() {
        let pixels = RgbaImage::new(1, 1);
        assert!(file(Path::new("missing.png"), null_mut()).is_err());
        assert!(image(&pixels, Export::default(), "Capture", null_mut()).is_err());
    }

    #[test]
    fn scratch_image_uses_the_requested_format_and_follows_the_share() {
        let root = tempfile::tempdir().unwrap();
        let pixels = RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 40]));

        let full_size = Export {
            source_scale: 1.5,
            ..Default::default()
        };
        let (unused, path) = write_scratch(root.path(), &pixels, full_size, "Capture").unwrap();
        assert_eq!(path.file_name().unwrap(), "Capture.png");
        let (actual, density) = winshot_storage::load_image_with_scale(&path).unwrap();
        assert_eq!(actual, pixels);
        assert!((density - 1.5).abs() < 0.001);
        release(unused, false);
        assert!(!path.exists());

        let webp = Export {
            format: Format::Webp,
            ..full_size
        };
        let (sent, path) = write_scratch(root.path(), &pixels, webp, "Another Capture").unwrap();
        assert_eq!(path.file_name().unwrap(), "Another Capture.webp");
        assert_eq!(
            winshot_storage::load_image(&path).unwrap().dimensions(),
            (3, 2)
        );
        let unrelated = root.path().join("other");
        std::fs::create_dir(&unrelated).unwrap();
        release(sent, true);
        assert!(path.exists());
        sweep(root.path(), SHARE_PREFIX, Duration::from_secs(3600));
        assert!(path.exists());
        sweep(root.path(), SHARE_PREFIX, Duration::ZERO);
        assert!(!path.exists());
        assert!(unrelated.exists());
        assert!(root.path().exists());
    }

    #[test]
    fn launch_cleanup_separates_clipboard_recordings_from_shared_images() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("winshot-share");
        let folder = scratch_folder(&root, RECORDING_PREFIX).unwrap().keep();
        let recording = folder.join("Capture.GIF");
        let unrelated = folder.join("other.txt");
        std::fs::write(&recording, b"GIF89a").unwrap();
        std::fs::write(&unrelated, b"keep").unwrap();
        let (image, png) =
            write_scratch(&root, &RgbaImage::new(1, 1), Export::default(), "Capture").unwrap();
        release(image, true);
        clean_scratch(temp.path());
        assert!(recording.is_file() && png.is_file());
        sweep(&root, SHARE_PREFIX, Duration::ZERO);
        assert!(recording.is_file() && !png.exists());
        sweep(&root, RECORDING_PREFIX, Duration::ZERO);
        assert!(!recording.exists() && unrelated.is_file());
        assert!(CLIPBOARD_AGE > SCRATCH_AGE);
    }

    #[test]
    fn resolves_files_for_windows() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Capture é.txt");
        assert!(storage_file(&path).is_err());
        std::fs::write(&path, b"test").unwrap();
        let file = storage_file(&path.canonicalize().unwrap()).unwrap();
        let file = file.resolve().unwrap();
        assert_eq!(file.Name().unwrap().to_string(), "Capture é.txt");
    }
}
