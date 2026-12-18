//! Image underlays retain the original file. Preview resolution never changes model coordinates.
use super::original_bytes;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{io::Cursor, sync::Arc};

#[derive(Clone)]
pub struct RasterImage {
    pub source: Arc<Vec<u8>>,
    pub extension: &'static str,
    pub size_mm: [f64; 2],
    pub size: [u32; 2],
    pub rgba: Arc<Vec<u8>>,
}

impl RasterImage {
    pub fn decode(source: Arc<Vec<u8>>) -> Result<Self, String> {
        if source.len() > 64 * 1024 * 1024 {
            return Err("Изображение превышает 64 МиБ".into());
        }
        let (format, extension) = match image::guess_format(&source) {
            Ok(ImageFormat::Png) => (ImageFormat::Png, "png"),
            Ok(ImageFormat::Jpeg) => (ImageFormat::Jpeg, "jpg"),
            Ok(ImageFormat::Bmp) => (ImageFormat::Bmp, "bmp"),
            Ok(ImageFormat::Tiff) => (ImageFormat::Tiff, "tif"),
            _ => return Err("Выберите изображение PNG, JPEG, BMP или TIFF".into()),
        };
        let mut reader = ImageReader::with_format(Cursor::new(source.as_slice()), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(32_768);
        limits.max_image_height = Some(32_768);
        limits.max_alloc = Some(192 * 1024 * 1024);
        reader.limits(limits);
        let error = |e| format!("Не удалось прочитать изображение: {e}");
        let mut decoder = reader.into_decoder().map_err(error)?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 32 * 1024 * 1024
            || decoder.total_bytes() > 128 * 1024 * 1024
        {
            return Err("Недопустимый размер изображения. Уменьшите его до 33 554 432 пикселей и 128 МиБ после распаковки".into());
        }
        let orientation = decoder.orientation().map_err(error)?;
        let mut decoded = DynamicImage::from_decoder(decoder).map_err(error)?;
        decoded.apply_orientation(orientation);
        let size_mm = [decoded.width() as f64, decoded.height() as f64];
        if decoded.width().max(decoded.height()) > 4096 {
            decoded = decoded.thumbnail(4096, 4096);
        }
        Ok(Self {
            source,
            extension,
            size_mm,
            size: [decoded.width(), decoded.height()],
            rgba: Arc::new(decoded.into_rgba8().into_raw()),
        })
    }
}

impl Serialize for RasterImage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        original_bytes::serialize(&self.source, serializer)
    }
}

impl<'de> Deserialize<'de> for RasterImage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::decode(original_bytes::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}
