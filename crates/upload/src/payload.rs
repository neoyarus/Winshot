use std::fs::{File, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::cancel::{Reporter, Scope};
use crate::encode::hex;
use crate::{Error, Result};

const CHUNK: usize = 1 << 20;
const MAX_NAME_BYTES: usize = 255;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_DELETE: u32 = 4;

#[derive(Clone)]
pub enum Payload {
    Bytes(Arc<[u8]>),
    /// Copied when the upload starts, so the original may change or disappear afterwards.
    File(PathBuf),
}

/// One file to upload.
#[derive(Clone)]
pub struct Upload {
    pub payload: Payload,
    pub filename: String,
    pub mime_type: String,
}

impl Upload {
    /// An encoded image or any other bytes. Accepts `Vec<u8>`, `&[u8]` or `Arc<[u8]>`.
    pub fn bytes(
        data: impl Into<Arc<[u8]>>,
        filename: impl Into<String>,
        mime_type: impl Into<String>,
    ) -> Self {
        Self {
            payload: Payload::Bytes(data.into()),
            filename: filename.into(),
            mime_type: mime_type.into(),
        }
    }

    /// A file on disk, uploaded under its own name with a MIME type chosen by its extension.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self {
            filename: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            mime_type: mime_type_for(&path).into(),
            payload: Payload::File(path),
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        validate_filename(&self.filename)?;
        validate_mime_type(&self.mime_type)
    }
}

pub fn mime_type_for(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// Rejects names that are empty, longer than 255 UTF-8 bytes, or hold a path or control characters.
pub fn validate_filename(name: &str) -> Result<()> {
    let problem = if name.trim().is_empty() {
        "The file has no name"
    } else if name.len() > MAX_NAME_BYTES {
        "The file name is too long"
    } else if name == "."
        || name == ".."
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        "The file name is not valid"
    } else {
        return Ok(());
    };
    Err(Error::InvalidFile(problem.into()))
}

fn validate_mime_type(value: &str) -> Result<()> {
    let essence = value.split(';').next().unwrap_or_default().trim();
    let valid = value.bytes().all(|byte| (b' '..=b'~').contains(&byte))
        && value.trim() == value
        && essence.split('/').count() == 2
        && essence
            .split('/')
            .all(|part| !part.is_empty() && !part.contains(' '));
    if valid {
        Ok(())
    } else {
        Err(Error::InvalidFile("The MIME type is not valid".into()))
    }
}

enum Source {
    Memory(Arc<[u8]>),
    Temp(NamedTempFile),
}

/// The exact bytes of a request, unchanged for every attempt. Its temporary file goes away with it.
#[derive(Clone)]
pub(crate) struct Body {
    prefix: Arc<[u8]>,
    source: Arc<Source>,
    suffix: Arc<[u8]>,
    length: u64,
}

impl Body {
    pub fn prepare(payload: &Payload, temp_dir: &Path, scope: &Scope) -> Result<Self> {
        let (source, length) = match payload {
            Payload::Bytes(data) => (Source::Memory(data.clone()), data.len() as u64),
            Payload::File(path) => {
                // Refuse a file that is still being written.
                let mut input = OpenOptions::new()
                    .read(true)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
                    .open(path)
                    .map_err(Error::File)?;
                std::fs::create_dir_all(temp_dir).map_err(Error::System)?;
                let mut copy = tempfile::Builder::new()
                    .prefix("winshot_upload_")
                    .suffix(".tmp")
                    .tempfile_in(temp_dir)
                    .map_err(Error::System)?;
                let mut length = 0;
                for_each_chunk(&mut input, |chunk| {
                    scope.check()?;
                    length += chunk.len() as u64;
                    copy.write_all(chunk).map_err(Error::System)
                })?;
                (Source::Temp(copy), length)
            }
        };
        if length == 0 {
            return Err(Error::InvalidFile("The file is empty".into()));
        }
        Ok(Self {
            prefix: Arc::default(),
            source: Arc::new(source),
            suffix: Arc::default(),
            length,
        })
    }

    pub fn from_text(text: String) -> Self {
        Self {
            length: text.len() as u64,
            prefix: Arc::default(),
            source: Arc::new(Source::Memory(text.into_bytes().into())),
            suffix: Arc::default(),
        }
    }

    /// Google Drive's multipart/related upload: JSON metadata, then the file.
    pub fn related(self, metadata: &str, mime_type: &str, boundary: &str) -> Self {
        self.wrap(
            format!(
                "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{boundary}\r\nContent-Type: {mime_type}\r\n\r\n"
            ),
            boundary,
        )
    }

    /// imgbb's multipart/form-data upload with one `image` field.
    pub fn form_image(self, filename: &str, mime_type: &str, boundary: &str) -> Self {
        self.wrap(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{filename}\"\r\nContent-Type: {mime_type}\r\n\r\n"
            ),
            boundary,
        )
    }

    fn wrap(mut self, prefix: String, boundary: &str) -> Self {
        let suffix = format!("\r\n--{boundary}--\r\n");
        self.length += (prefix.len() + suffix.len()) as u64;
        self.prefix = prefix.into_bytes().into();
        self.suffix = suffix.into_bytes().into();
        self
    }

    pub fn length(&self) -> u64 {
        self.length
    }

    pub fn sha256(&self, scope: &Scope) -> Result<String> {
        let mut digest = Sha256::new();
        for_each_chunk(&mut self.open().map_err(Error::System)?, |chunk| {
            scope.check()?;
            digest.update(chunk);
            Ok(())
        })?;
        Ok(hex(&digest.finalize()))
    }

    pub fn open(&self) -> io::Result<Box<dyn Read + Send>> {
        let source: Box<dyn Read + Send> = match &*self.source {
            Source::Memory(data) => Box::new(Cursor::new(data.clone())),
            Source::Temp(file) => Box::new(TempReader {
                file: file.reopen()?,
                _owner: self.source.clone(),
            }),
        };
        Ok(Box::new(
            Cursor::new(self.prefix.clone())
                .chain(source)
                .chain(Cursor::new(self.suffix.clone())),
        ))
    }

    pub fn reader(&self, scope: &Scope, report: Option<Reporter>) -> Result<BodyReader> {
        Ok(BodyReader {
            inner: self.open().map_err(Error::System)?,
            total: self.length,
            sent: 0,
            reported: 0,
            scope: scope.clone(),
            report,
        })
    }
}

struct TempReader {
    file: File,
    _owner: Arc<Source>,
}

impl Read for TempReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.file.read(buffer)
    }
}

fn for_each_chunk(
    input: &mut dyn Read,
    mut consume: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let mut buffer = vec![0; CHUNK];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => consume(&buffer[..count])?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Error::File(error)),
        }
    }
}

/// Reads a body for one attempt, reporting progress and stopping once the operation is cancelled.
pub(crate) struct BodyReader {
    inner: Box<dyn Read + Send>,
    total: u64,
    sent: u64,
    reported: u64,
    scope: Scope,
    report: Option<Reporter>,
}

impl Read for BodyReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.scope.check().map_err(io::Error::other)?;
        let count = self.inner.read(buffer)?;
        self.sent += count as u64;
        let step = (self.total / 100).max(64 * 1024);
        if let Some(report) = &self.report
            && count > 0
            && (self.sent == self.total || self.sent - self.reported >= step)
        {
            self.reported = self.sent;
            report(self.sent as f64 / self.total as f64);
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn read(body: &Body) -> Vec<u8> {
        let mut bytes = Vec::new();
        body.open().unwrap().read_to_end(&mut bytes).unwrap();
        bytes
    }

    fn sample(length: usize) -> Vec<u8> {
        (0..length).map(|index| (index * 31 % 251) as u8).collect()
    }

    fn prepare(payload: Payload, directory: &Path) -> Result<Body> {
        Body::prepare(&payload, directory, &Scope::default())
    }

    #[test]
    fn bytes_and_files_give_the_same_body_and_digest() {
        let scratch = tempfile::tempdir().unwrap();
        let bytes = sample(3 * CHUNK + 19);
        let path = scratch.path().join("capture.mp4");
        std::fs::write(&path, &bytes).unwrap();
        for payload in [
            Payload::Bytes(bytes.clone().into()),
            Payload::File(path.clone()),
        ] {
            let body = prepare(payload, scratch.path()).unwrap();
            assert_eq!(body.length(), bytes.len() as u64);
            assert!(read(&body) == bytes);
            assert_eq!(
                body.sha256(&Scope::default()).unwrap(),
                hex(&Sha256::digest(&bytes))
            );
        }
    }

    #[test]
    fn prepared_file_survives_source_changes_and_removes_its_copy() {
        let scratch = tempfile::tempdir().unwrap();
        let temp = scratch.path().join("created on demand");
        let path = scratch.path().join("source.mp4");
        let bytes = sample(CHUNK + 5);
        std::fs::write(&path, &bytes).unwrap();
        let body = prepare(Payload::File(path.clone()), &temp).unwrap();
        std::fs::write(&path, "replacement").unwrap();
        std::fs::remove_file(&path).unwrap();
        let names: Vec<_> = std::fs::read_dir(&temp)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(names[0].starts_with("winshot_upload_") && names[0].ends_with(".tmp"));
        assert!(read(&body) == bytes);
        assert!(read(&body) == bytes, "a second attempt starts over");
        drop(body);
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
    }

    #[test]
    fn missing_empty_and_unfinished_files_are_rejected() {
        let scratch = tempfile::tempdir().unwrap();
        let missing = Payload::File(scratch.path().join("missing"));
        assert!(matches!(
            prepare(missing, scratch.path()),
            Err(Error::File(_))
        ));
        assert!(matches!(
            prepare(Payload::Bytes(Arc::default()), scratch.path()),
            Err(Error::InvalidFile(_))
        ));
        let path = scratch.path().join("recording.mp4");
        let mut writer = File::create(&path).unwrap();
        writer.write_all(b"partial").unwrap();
        assert!(matches!(
            prepare(Payload::File(path), scratch.path()),
            Err(Error::File(_))
        ));
    }

    #[test]
    fn cancelling_a_copy_leaves_no_temporary_file() {
        let scratch = tempfile::tempdir().unwrap();
        let temp = scratch.path().join("temp");
        let path = scratch.path().join("source.mp4");
        std::fs::write(&path, "video").unwrap();
        let scope = Scope::default();
        scope.user.cancel();
        assert!(matches!(
            Body::prepare(&Payload::File(path), &temp, &scope),
            Err(Error::Cancelled)
        ));
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
    }

    #[test]
    fn multipart_wire_format_is_exact() {
        let scratch = tempfile::tempdir().unwrap();
        let data: Arc<[u8]> = Arc::from([0, 1, 2, 3, 255]);
        let body = prepare(Payload::Bytes(data.clone()), scratch.path()).unwrap();
        let related = body
            .clone()
            .related(r#"{"name":"clip.mp4"}"#, "video/mp4", "fixture");
        let mut expected = b"--fixture\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{\"name\":\"clip.mp4\"}\r\n--fixture\r\nContent-Type: video/mp4\r\n\r\n".to_vec();
        expected.extend_from_slice(&data);
        expected.extend_from_slice(b"\r\n--fixture--\r\n");
        assert_eq!(read(&related), expected);
        assert_eq!(related.length(), expected.len() as u64);

        let form = body.form_image("Screenshot.png", "image/png", "fixture");
        let mut expected = b"--fixture\r\nContent-Disposition: form-data; name=\"image\"; filename=\"Screenshot.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
        expected.extend_from_slice(&data);
        expected.extend_from_slice(b"\r\n--fixture--\r\n");
        assert_eq!(read(&form), expected);
        assert_eq!(form.length(), expected.len() as u64);
    }

    #[test]
    fn progress_rises_to_one_and_cancelling_stops_the_reader() {
        let scratch = tempfile::tempdir().unwrap();
        let body = prepare(Payload::Bytes(sample(2 * CHUNK + 1).into()), scratch.path()).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let scope = Scope::default();
        let mut reader = body
            .reader(
                &scope,
                Some(Arc::new(move |value| sink.lock().unwrap().push(value))),
            )
            .unwrap();
        io::copy(&mut reader, &mut io::sink()).unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen.len() > 2 && seen.len() <= 101);
        assert!(seen.is_sorted());
        assert_eq!(seen.last(), Some(&1.0));

        let mut reader = body.reader(&scope, None).unwrap();
        let mut buffer = [0; 16];
        assert_eq!(reader.read(&mut buffer).unwrap(), 16);
        scope.user.cancel();
        assert!(reader.read(&mut buffer).is_err());
    }

    #[test]
    fn filenames_are_checked() {
        for valid in ["a+b%?.mp4", "Screenshot 1.png", ".hidden", &"é".repeat(127)] {
            assert!(validate_filename(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "",
            "  ",
            ".",
            "..",
            "a/b.png",
            "a\\b.png",
            "a\r\nb.png",
            "nul\0.png",
            &"é".repeat(128),
        ] {
            assert!(
                matches!(validate_filename(invalid), Err(Error::InvalidFile(_))),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn mime_types_are_checked_and_guessed() {
        for valid in ["image/png", "video/mp4;charset=utf-8", "text/plain; a=b"] {
            assert!(validate_mime_type(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "",
            "png",
            "image/",
            "/png",
            "a/b/c",
            "image/png\r\nX: y",
            " image/png",
            "imagé/png",
        ] {
            assert!(validate_mime_type(invalid).is_err(), "{invalid:?}");
        }
        for (name, expected) in [
            ("a.GIF", "image/gif"),
            ("a.mp4", "video/mp4"),
            ("a.mov", "video/quicktime"),
            ("a.webm", "video/webm"),
            ("a.jpeg", "image/jpeg"),
            ("a", "application/octet-stream"),
        ] {
            assert_eq!(mime_type_for(Path::new(name)), expected);
        }
        let upload = Upload::file(r"C:\captures\clip one.mp4");
        assert_eq!(upload.filename, "clip one.mp4");
        assert_eq!(upload.mime_type, "video/mp4");
    }
}
