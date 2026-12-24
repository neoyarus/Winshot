use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const LIMIT: u64 = 4 * 1024 * 1024;

struct FileLog {
    directory: PathBuf,
    lock: Mutex<()>,
}

impl log::Log for FileLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target() == "winshot_diagnostics"
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let _guard = self.lock.lock().unwrap_or_else(|error| error.into_inner());
            let _ = write(&self.directory, record.level(), *record.args());
        }
    }

    fn flush(&self) {}
}

fn write(directory: &Path, level: log::Level, message: std::fmt::Arguments<'_>) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let path = directory.join("winshot.log");
    if path.metadata().is_ok_and(|file| file.len() > LIMIT) {
        fs::copy(&path, directory.join("winshot.log.1"))?;
        fs::remove_file(&path)?;
    }
    let now = chrono::Local::now();
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    write!(
        file,
        "{} [{level}] {message}\r\n",
        now.format("%Y-%m-%d %H:%M:%S%.3f")
    )
}

pub fn init(data: &Path) {
    static LOGGER: OnceLock<FileLog> = OnceLock::new();
    let logger = LOGGER.get_or_init(|| FileLog {
        directory: data.join("Logs"),
        lock: Mutex::new(()),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
        panic::set_hook(Box::new(move |info| {
            if let Some(at) = info.location() {
                log::error!(target: "winshot_diagnostics", "Unhandled panic at {}:{}", at.file(), at.line());
            } else {
                log::error!(target: "winshot_diagnostics", "Unhandled panic");
            }
        }));
    }
}

// Error messages can contain document text, URLs with credentials, or a title
// embedded in a file name. Log the caller and machine-readable causes only.
#[track_caller]
pub fn error(message: &str, error: &anyhow::Error) {
    report(log::Level::Error, message, error);
}

#[track_caller]
pub fn report(level: log::Level, message: &str, error: &anyhow::Error) {
    let at = panic::Location::caller();
    let codes = error_codes(error);
    log::log!(target: "winshot_diagnostics", level, "{message} at {}:{} {codes:?}", at.file(), at.line());
}

fn error_codes(error: &anyhow::Error) -> Vec<String> {
    error
        .chain()
        .filter_map(|cause| {
            if let Some(error) = cause.downcast_ref::<io::Error>() {
                Some(format!("{:?} ({:?})", error.kind(), error.raw_os_error()))
            } else if let Some(error) = cause.downcast_ref::<windows::core::Error>() {
                Some(format!("HRESULT {:#010x}", error.code().0))
            } else {
                cause.downcast_ref::<serde_json::Error>().map(|error| {
                    format!(
                        "JSON {:?} at {}:{}",
                        error.classify(),
                        error.line(),
                        error.column()
                    )
                })
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_original_format_and_rotates_one_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("winshot.log");
        write(dir.path(), log::Level::Info, format_args!("Startup")).unwrap();
        let line = fs::read_to_string(&path).unwrap();
        assert_eq!(&line[23..], " [INFO] Startup\r\n");
        assert!(
            chrono::NaiveDateTime::parse_from_str(&line[..23], "%Y-%m-%d %H:%M:%S%.3f").is_ok()
        );
        let backup = dir.path().join("winshot.log.1");
        fs::write(&backup, b"old").unwrap();
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(LIMIT + 1)
            .unwrap();
        write(dir.path(), log::Level::Error, format_args!("Failure")).unwrap();
        assert_eq!(backup.metadata().unwrap().len(), LIMIT + 1);
        assert!(
            fs::read_to_string(path)
                .unwrap()
                .ends_with(" [ERROR] Failure\r\n")
        );
    }

    #[test]
    fn diagnostic_causes_omit_context_and_payload() {
        let error = anyhow::Error::new(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "private payload",
        ))
        .context("private path, title, or URL");
        assert_eq!(error_codes(&error), ["PermissionDenied (None)"]);
    }
}
