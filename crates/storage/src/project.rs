//! v1 .winshot archives. The same sidecar codec is used for history revisions.

use crate::{
    bounded_json, files,
    imaging::{MAX_BYTES, MAX_PIXELS, decode_png, decode_png_bounded, encode_png},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{SecondsFormat, Utc};
use image::RgbaImage;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, Write};
use std::path::Path;
use zip::{
    CompressionMethod, ZipReadOptions, ZipWriter, read::ZipFileEntry, unstable::read::ZipIterable,
    write::SimpleFileOptions,
};

const FORMAT_ID: &str = "com.sw33tlie.winshot.project";
const MAX_ARCHIVE: u64 = 1024 * 1024 * 1024;
const MAX_MANIFEST: u64 = 1024 * 1024;
const MAX_TEXT: usize = 4 * 1024 * 1024;

/// An editable capture. As in Winshot's canvas and on-disk format, annotation
/// coordinates are display points. Never share the raw image
/// or the project itself when the intention is a redacted, flattened export.
#[derive(Clone, Debug)]
pub struct Project {
    /// Original pixels under the annotations.
    pub image: RgbaImage,
    /// Last rendered image, including annotations and effects.
    pub flattened: Option<RgbaImage>,
    /// Array of Winshot annotations.
    pub annotations: Value,
    /// CaptureEditState object or null.
    pub edit: Value,
    /// Physical pixels per display point.
    pub scale: f32,
}

impl Project {
    pub fn new(image: RgbaImage) -> Self {
        Self {
            image,
            flattened: None,
            annotations: json!([]),
            edit: Value::Null,
            scale: 1.,
        }
    }

    pub fn has_edits(&self) -> bool {
        has_annotations(&self.annotations) || !self.edit.is_null()
    }

    /// Last rendered pixels. When building a project with edits, supply a new
    /// flattened image, or render with the canvas before exporting.
    pub fn composite(&self) -> &RgbaImage {
        self.flattened.as_ref().unwrap_or(&self.image)
    }

    /// Open a project. A broken annotation or effect sidecar falls back to
    /// the flattened image. If unavailable, no raw pixels are returned.
    /// Editors should use [`Self::open_with_recovery`] to protect the original.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_recovery(path).map(|(project, _)| project)
    }

    /// Returns the project and whether it was recovered from flattened pixels.
    /// Open recovered pixels as a new document so Save cannot overwrite the
    /// source archive and its potentially recoverable layers.
    pub fn open_with_recovery(path: impl AsRef<Path>) -> Result<(Self, bool)> {
        let file = File::open(path)?;
        ensure!(
            file.metadata()?.len() <= MAX_ARCHIVE,
            "The project file is too large to open."
        );
        Self::read(BufReader::new(file))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() as u64 <= MAX_ARCHIVE,
            "The project file is too large to open."
        );
        Self::read(Cursor::new(bytes)).map(|(project, _)| project)
    }

    fn read(mut reader: impl Read + Seek) -> Result<(Self, bool)> {
        let mut entries = project_entries(&mut reader).context("This is not a Winshot project.")?;
        let mut entry = |name: &str, limit| -> Result<Option<Vec<u8>>> {
            let Some(component) = entries.remove(name) else {
                return Ok(None);
            };
            let component = component.context("Duplicate project component.")?;
            let size = component.size();
            ensure!(size <= limit, "Oversized project component.");
            let options = ZipReadOptions::default().enforce_header_consistency(true);
            let file = component.with_reader(&mut reader, options)?;
            Ok(Some(files::bounded(file, size, limit)?))
        };
        let manifest = bounded_json::parse(
            &entry("manifest.json", MAX_MANIFEST)?.context("Missing project manifest.")?,
        )?;
        ensure!(manifest["format"] == FORMAT_ID, "Unknown project format.");
        let (image, _) =
            decode_png(&entry("image.png", MAX_BYTES)?.context("Missing project image.")?)
                .context("The project's image could not be read.")?;
        let scale = point_scale(&image, &manifest);
        let flattened = entry("flattened.png", MAX_BYTES)
            .ok()
            .flatten()
            .and_then(|v| decode_png(&v).ok())
            .map(|(pixels, _)| pixels);
        let edits = (|| -> Result<_> {
            let annotations = entry("annotations.json", MAX_BYTES)?;
            let edit = entry("edit.json", MAX_BYTES)?;
            // Optional flags in newer saves distinguish a missing sidecar
            // from a project which never had any edits.
            ensure!(
                annotations.is_some() || manifest["hasAnnotations"] != true,
                "Missing annotation data."
            );
            ensure!(
                edit.is_some() || manifest["hasEditState"] != true,
                "Missing edit data."
            );
            let (annotations, edit) = read_edits(annotations.as_deref(), edit.as_deref())?;
            ensure!(
                has_annotations(&annotations) || manifest["hasAnnotations"] != true,
                "Missing annotations."
            );
            Ok((annotations, edit))
        })();
        match edits {
            Ok((annotations, edit)) => Ok((
                Self {
                    image,
                    flattened,
                    annotations,
                    edit,
                    scale,
                },
                false,
            )),
            Err(cause) => match flattened {
                Some(image) => Ok((
                    Self {
                        scale,
                        ..Self::new(image)
                    },
                    true,
                )),
                None => Err(cause.context("Damaged edits and no flattened fallback.")),
            },
        }
    }

    /// Atomically save to the selected destination.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        files::replace(path.as_ref(), |file| self.write(file))
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        self.write(&mut bytes)?;
        Ok(bytes.into_inner())
    }

    fn write(&self, writer: impl Write + Seek) -> Result<()> {
        let edits = self.sidecars()?;
        let scale = f64::from(self.scale);
        let manifest = json!({
            "format": FORMAT_ID,
            "version": 1,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "savedAt": Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true),
            "imagePointWidth": f64::from(self.image.width()) / scale,
            "imagePointHeight": f64::from(self.image.height()) / scale,
            "hasAnnotations": edits.annotations.is_some(),
            "hasEditState": edits.edit.is_some(),
        });
        let mut archive = ZipWriter::new(writer);
        let mut put = |name: &str, bytes: &[u8]| -> Result<()> {
            ensure!(
                bytes.len() as u64 <= MAX_BYTES,
                "Project component {name} is too large."
            );
            let method = if name.ends_with(".png") {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            archive.start_file(
                name,
                SimpleFileOptions::default().compression_method(method),
            )?;
            archive.write_all(bytes)?;
            Ok(())
        };
        put("manifest.json", &serde_json::to_vec(&manifest)?)?;
        put("image.png", &encode_png(&self.image, self.scale, None)?)?;
        if let Some(pixels) = &self.flattened {
            put("flattened.png", &encode_png(pixels, self.scale, None)?)?;
        }
        if let Some(data) = edits.annotations {
            put("annotations.json", &data)?;
        }
        if let Some(data) = edits.edit {
            put("edit.json", &data)?;
        }
        archive.finish()?;
        Ok(())
    }

    pub(crate) fn sidecars(&self) -> Result<Sidecars> {
        ensure!(
            (0.25..=8.).contains(&self.scale),
            "Invalid project DPI scale."
        );
        let mut pixels = MAX_PIXELS;
        let mut serialize = |value: &Value, annotation: bool| -> Result<Vec<u8>> {
            bounded_json::check(value)?;
            validate(value, annotation, &mut pixels)?;
            let bytes = serde_json::to_vec(value)?;
            ensure!(
                bytes.len() as u64 <= MAX_BYTES,
                "Edit sidecar is too large."
            );
            Ok(bytes)
        };
        Ok(Sidecars {
            annotations: has_annotations(&self.annotations)
                .then(|| serialize(&self.annotations, true))
                .transpose()?,
            edit: (!self.edit.is_null())
                .then(|| serialize(&self.edit, false))
                .transpose()?,
        })
    }
}

pub(crate) struct Sidecars {
    pub annotations: Option<Vec<u8>>,
    pub edit: Option<Vec<u8>>,
}

fn has_annotations(value: &Value) -> bool {
    !value.is_null() && !value.as_array().is_some_and(Vec::is_empty)
}

fn point_scale(image: &RgbaImage, manifest: &Value) -> f32 {
    let sx = f64::from(image.width()) / manifest["imagePointWidth"].as_f64().unwrap_or(0.);
    let sy = f64::from(image.height()) / manifest["imagePointHeight"].as_f64().unwrap_or(0.);
    if (0.25..=8.).contains(&sx) && (0.25..=8.).contains(&sy) && (sx - sy).abs() < 0.05 * sx {
        sx as f32
    } else {
        1.
    }
}

// Scan once without allocating an index for every untrusted directory entry.
// As in WPF, duplicates invalidate just that component. In particular, a bad
// preview need not prevent editing, and a bad sidecar may still be recovered.
fn project_entries(
    reader: &mut (impl Read + Seek),
) -> Result<HashMap<String, Option<ZipFileEntry<'static>>>> {
    let mut zip = ZipIterable::try_new(reader, Default::default())?;
    ensure!(zip.len() <= 1024, "Too many project components.");
    let mut entries = HashMap::new();
    for item in zip.files()? {
        let item = item?;
        let name = item.name()?;
        if matches!(
            name.as_ref(),
            "manifest.json" | "image.png" | "flattened.png" | "annotations.json" | "edit.json"
        ) {
            entries
                .entry(name.into_owned())
                .and_modify(|v| *v = None)
                .or_insert(Some(item));
        }
    }
    Ok(entries)
}

pub(crate) fn read_edits(
    annotations: Option<&[u8]>,
    edit: Option<&[u8]>,
) -> Result<(Value, Value)> {
    let mut pixels = MAX_PIXELS;
    let mut parse = |bytes: &[u8], annotation| -> Result<Value> {
        let value = bounded_json::parse(bytes)?;
        validate(&value, annotation, &mut pixels)?;
        Ok(value)
    };
    Ok((
        annotations
            .map(|bytes| parse(bytes, true))
            .transpose()?
            .unwrap_or_else(|| json!([])),
        edit.map(|bytes| parse(bytes, false))
            .transpose()?
            .unwrap_or(Value::Null),
    ))
}

fn validate(value: &Value, annotation: bool, pixels: &mut u64) -> Result<()> {
    let payload = |v: &Value, limit: usize| -> Result<Vec<u8>> {
        let data = v.as_str().context("Invalid embedded payload.")?;
        ensure!(
            data.len() <= limit.div_ceil(3) * 4,
            "Oversized embedded payload."
        );
        Ok(STANDARD.decode(data)?)
    };
    // The canvas retains decoded stamps, baked censors and backgrounds at
    // once. Check the shared budget before allocating each additional image.
    let mut picture = |v: &Value| -> Result<()> {
        let (image, _) = decode_png_bounded(&payload(v, MAX_BYTES as usize)?, *pixels)?;
        *pixels -= u64::from(image.width()) * u64::from(image.height());
        Ok(())
    };
    if !annotation {
        let object = value.as_object().context("Invalid edit sidecar.")?;
        for (key, entry) in object {
            if key.eq_ignore_ascii_case("customBeautifyBackgroundPNG") && !entry.is_null() {
                // The WPF converter and editor only restore this exact key.
                ensure!(
                    key == "customBeautifyBackgroundPNG",
                    "Ambiguous background field."
                );
                picture(entry)?;
            }
        }
        return Ok(());
    }
    for a in value.as_array().context("Expected an annotation array.")? {
        let tool = a["tool"].as_u64().context("Invalid annotation tool.")?;
        ensure!(tool <= 18, "Unsupported annotation tool.");
        for key in ["startX", "startY", "endX", "endY"] {
            if let Some(v) = a.get(key) {
                ensure!(
                    v.as_f64().is_some_and(|n| n.abs() <= 1_000_000.),
                    "Invalid annotation coordinate."
                );
            } else {
                ensure!(!matches!(tool, 4 | 9 | 10), "Missing redaction coordinate.");
            }
        }
        ensure!(
            a["text"].as_str().is_none_or(|s| s.len() <= MAX_TEXT),
            "Too much annotation text."
        );
        for key in ["textImagePNG", "stampImagePNG", "bakedBlurPNG"] {
            if !a[key].is_null() {
                picture(&a[key])?;
            }
        }
        if !a["attributedTextRTF"].is_null() {
            let rtf = payload(&a["attributedTextRTF"], MAX_TEXT)?;
            ensure!(
                rtf.len() <= MAX_TEXT && rtf.starts_with(b"{\\rtf"),
                "Invalid rich text payload."
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_and_backgrounds_share_one_decoded_pixel_limit() -> Result<()> {
        let data = STANDARD.encode(encode_png(&RgbaImage::new(2, 2), 1., None)?);
        let layers = json!([{"tool": 1, "stampImagePNG": data, "textImagePNG": data}]);
        let effects = json!({"customBeautifyBackgroundPNG": data});
        let mut pixels = 11;
        validate(&layers, true, &mut pixels)?;
        assert_eq!(pixels, 3);
        assert!(validate(&effects, false, &mut pixels).is_err());
        pixels = 12;
        validate(&layers, true, &mut pixels)?;
        validate(&effects, false, &mut pixels)?;
        assert_eq!(pixels, 0);
        Ok(())
    }
}
