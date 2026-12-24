//! Windows HEIF and JPEG XR codecs. Keep the COM apartment and all its objects on
//! the calling thread. Nothing is installed or downloaded by the probe.

use crate::{Format, imaging::check_dimensions};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use std::ptr::null;
use windows::Win32::{
    Foundation::{HGLOBAL, RPC_E_CHANGED_MODE},
    Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_ContainerFormatHeif, GUID_WICPixelFormat32bppRGBA,
        IWICImagingFactory, WICBitmapEncoderNoCache, WICConvertBitmapSource,
        WICDecodeMetadataCacheOnDemand,
    },
    System::{
        Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, STREAM_SEEK_END, STREAM_SEEK_SET,
            StructuredStorage::{CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2},
        },
        Variant::VARIANT,
    },
};
use windows::core::PWSTR;

struct Apartment(bool);

impl Apartment {
    fn enter() -> Result<Self> {
        // SAFETY: no reserved argument. An existing STA can use WIC too.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr != RPC_E_CHANGED_MODE {
            hr.ok()?;
        }
        Ok(Self(hr.is_ok()))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balance both S_OK and S_FALSE on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn set_property(bag: &IPropertyBag2, name: &str, value: VARIANT) -> Result<()> {
    let mut name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let property = PROPBAG2 {
        pstrName: PWSTR(name.as_mut_ptr()),
        vt: value.vt(),
        ..Default::default()
    };
    // SAFETY: both one-element lists and the NUL-terminated name outlive Write.
    unsafe { bag.Write(1, &property, &value)? };
    Ok(())
}

pub(super) fn encode(
    image: &RgbaImage,
    format: Format,
    quality: u8,
    profile: Option<&[u8]>,
    dpi: f64,
) -> Result<Vec<u8>> {
    let (width, height) = image.dimensions();
    check_dimensions(width, height)?;
    let _apartment = Apartment::enter()?;
    // SAFETY: the validated dimensions fit WIC's byte counts and strides. Both
    // buffers outlive all WIC objects. The in-memory stream owns its allocation.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatHeif, null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut bag) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut bag)?;
        let frame = frame.context("Missing HEIF frame.")?;
        let bag = bag.context("Missing HEIF encoder settings.")?;
        let method = if format == Format::Avif { 3u8 } else { 2u8 };
        set_property(&bag, "HeifCompressionMethod", VARIANT::from(method))?;
        set_property(
            &bag,
            "ImageQuality",
            VARIANT::from(f32::from(quality) / 100.),
        )?;
        frame.Initialize(&bag)?;
        frame.SetSize(width, height)?;
        frame.SetResolution(dpi, dpi)?;
        if let Some(profile) = profile {
            let context = factory.CreateColorContext()?;
            context.InitializeFromMemory(profile)?;
            frame.SetColorContexts(&[Some(context)])?;
        }
        let source = factory.CreateBitmapFromMemory(
            width,
            height,
            &GUID_WICPixelFormat32bppRGBA,
            width * 4,
            image,
        )?;
        frame.WriteSource(&source, null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut len = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        ensure!(
            (16..=512 * 1024 * 1024).contains(&len),
            "Invalid HEIF size."
        );
        let mut bytes = vec![0u8; len as usize];
        let mut read = 0;
        stream
            .Read(bytes.as_mut_ptr().cast(), len as u32, Some(&mut read))
            .ok()?;
        ensure!(
            u64::from(read) == len && &bytes[4..8] == b"ftyp",
            "Incomplete HEIF stream."
        );
        let brand_len = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
        ensure!(
            (16..=bytes.len()).contains(&brand_len),
            "Invalid HEIF brand."
        );
        let avif = bytes[8..brand_len].as_chunks::<4>().0.contains(b"avif");
        ensure!(
            avif == (format == Format::Avif),
            "The codec substituted another format."
        );
        Ok(bytes)
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<(RgbaImage, f32)> {
    let _apartment = Apartment::enter()?;
    // SAFETY: Write and CopyPixels receive valid buffers of the given sizes.
    // Dimensions are checked before allocating or converting the first frame.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let mut written = 0;
        stream
            .Write(
                bytes.as_ptr().cast(),
                u32::try_from(bytes.len())?,
                Some(&mut written),
            )
            .ok()?;
        ensure!(written as usize == bytes.len(), "Incomplete image input.");
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let decoder =
            factory.CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        check_dimensions(width, height)?;
        let (mut x, mut y) = (0., 0.);
        let scale = frame
            .GetResolution(&mut x, &mut y)
            .ok()
            .and_then(|()| crate::imaging::dpi_scale(x))
            .unwrap_or(1.);
        let converted = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &frame)?;
        let mut output = RgbaImage::new(width, height);
        converted.CopyPixels(null(), width * 4, &mut output)?;
        Ok((output, scale))
    }
}
