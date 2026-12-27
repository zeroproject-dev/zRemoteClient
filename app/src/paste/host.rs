//! Platform clipboard adapters. Image conversion and file enumeration never run on Iced's thread.
use super::{
    Channel, Format,
    files::{Staged, Upload},
};
#[cfg(not(test))]
use arboard::Clipboard;
use arboard::ImageData;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, RgbaImage,
    codecs::{bmp::BmpDecoder, png::PngDecoder},
};
use std::{
    borrow::Cow,
    io::Cursor,
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

pub const MAX_IMAGE: usize = 64 * 1024 * 1024;
pub const BAD_IMAGE: &str = "Imagen no válida o demasiado grande";
const BUSY: &str = "Portapapeles no disponible";
type Result<T> = std::result::Result<T, &'static str>;
pub enum Payload {
    Text(Zeroizing<Vec<u8>>),
    Image { png: Vec<u8>, dib: Vec<u8> },
    Files(Upload),
}
impl Payload {
    pub fn lifetime(&self) -> Duration {
        if matches!(self, Self::Files(_)) {
            Duration::from_secs(300)
        } else {
            super::LIFETIME
        }
    }
    pub fn data(&self, id: u32) -> Option<Cow<'_, [u8]>> {
        match self {
            Self::Text(text) if id == 13 => Some(Cow::Borrowed(text.as_slice())),
            Self::Image { png, .. } if id == super::PNG || id == super::PNG_MIME => {
                Some(Cow::Borrowed(png))
            }
            Self::Image { dib, .. } if id == 8 => Some(Cow::Borrowed(dib)),
            Self::Files(up) if id == super::FILES => Some(
                ironrdp_cliprdr::pdu::FormatDataResponse::new_file_list(&up.list)
                    .ok()?
                    .into_data(),
            ),
            Self::Files(_) if id == super::DROP_EFFECT => {
                Some(Cow::Owned(1u32.to_le_bytes().to_vec()))
            }
            _ => None,
        }
    }
}
pub enum Media {
    Image(Format, Vec<u8>),
    Files(Staged),
}
pub type Loaded = Result<Option<Arc<Payload>>>;
pub type Retained = Arc<Mutex<Option<tempfile::TempDir>>>;

fn dimensions(w: usize, h: usize) -> Result<()> {
    if w == 0 || h == 0 || w > 16384 || h > 16384 || w * h > MAX_IMAGE / 4 {
        return Err(BAD_IMAGE);
    }
    Ok(())
}

pub(super) fn image_offer(data: ImageData<'_>) -> Result<Payload> {
    let (w, h) = (data.width, data.height);
    dimensions(w, h)?;
    let img = RgbaImage::from_raw(w as u32, h as u32, data.bytes.into_owned()).ok_or(BAD_IMAGE)?;
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png)
        .map_err(|_| BAD_IMAGE)?;
    // CF_DIB is a bottom-up, DWORD-aligned BGR bitmap without a file header.
    // Flatten transparency on white for editors that only support 24-bit BMP.
    let stride = (w * 3).next_multiple_of(4);
    // xrdp 0.9.21 prepends a 14-byte BMP header but publishes the original
    // allocation length to X11. Leave four zero DWORDs after the raster, so
    // that even this shortened selection contains every pixel. biSizeImage
    // remains the exact raster length, without the allocation padding.
    let mut dib = vec![0; 40 + stride * h + 16];
    for (i, v) in [
        (0, 40u32),
        (4, w as u32),
        (8, h as u32),
        (12, (24 << 16) | 1),
        (20, (stride * h) as u32),
    ] {
        dib[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (y, row) in img.rows().enumerate() {
        let start = 40 + (h - 1 - y) * stride;
        for (pixel, dst) in row.zip(dib[start..start + w * 3].as_chunks_mut::<3>().0) {
            let a = u16::from(pixel[3]);
            for i in 0..3 {
                dst[i] = ((u16::from(pixel[2 - i]) * a + 255 * (255 - a) + 127) / 255) as u8;
            }
        }
    }
    let png = png.into_inner();
    if png.len() > MAX_IMAGE {
        return Err(BAD_IMAGE);
    }
    Ok(Payload::Image { png, dib })
}
pub(super) fn image_data(format: Format, bytes: &[u8]) -> Result<ImageData<'static>> {
    fn decode(dec: impl ImageDecoder) -> Result<ImageData<'static>> {
        let (w, h) = dec.dimensions();
        dimensions(w as usize, h as usize)?;
        if dec.total_bytes() > MAX_IMAGE as u64 {
            return Err(BAD_IMAGE);
        }
        let rgba = DynamicImage::from_decoder(dec)
            .map_err(|_| BAD_IMAGE)?
            .into_rgba8();
        Ok(ImageData {
            width: w as usize,
            height: h as usize,
            bytes: Cow::Owned(rgba.into_raw()),
        })
    }
    if bytes.len() > MAX_IMAGE {
        return Err(BAD_IMAGE);
    }
    match format {
        Format::Png(_) => decode(PngDecoder::new(Cursor::new(bytes)).map_err(|_| BAD_IMAGE)?),
        Format::Dib(_) => {
            decode(BmpDecoder::new_without_file_header(Cursor::new(bytes)).map_err(|_| BAD_IMAGE)?)
        }
        _ => Err(BAD_IMAGE),
    }
}

#[derive(Clone)]
enum Source {
    Paths(Vec<std::path::PathBuf>),
    Image(ImageData<'static>),
    Text,
}

// Keep the selection owner alive on X11 and Wayland and serialize OpenClipboard.
#[cfg(not(test))]
fn access(write: Option<Source>) -> Result<Source> {
    static DEVICE: Mutex<Option<Clipboard>> = Mutex::new(None);
    let mut slot = DEVICE.lock().map_err(|_| BUSY)?;
    if slot.is_none() {
        *slot = Some(Clipboard::new().map_err(|_| BUSY)?)
    }
    let clip = slot.as_mut().ok_or(BUSY)?;
    match write {
        Some(Source::Image(img)) => clip.set_image(img).map_err(|_| BUSY)?,
        Some(Source::Paths(paths)) => clip.set().file_list(&paths).map_err(|_| BUSY)?,
        _ => {
            if let Ok(paths) = clip.get().file_list()
                && !paths.is_empty()
            {
                return Ok(Source::Paths(paths));
            }
            if let Ok(img) = clip.get_image() {
                return Ok(Source::Image(img));
            }
        }
    }
    Ok(Source::Text)
}
#[cfg(test)]
fn access(write: Option<Source>) -> Result<Source> {
    static DEVICE: Mutex<Source> = Mutex::new(Source::Text);
    let mut slot = DEVICE.lock().unwrap();
    if let Some(src) = write {
        *slot = src;
        return Ok(Source::Text);
    }
    Ok(slot.clone())
}
pub async fn read(channel: Channel, generation: u64) -> Loaded {
    tokio::task::spawn_blocking(move || {
        if !channel.may_read(generation) {
            return Ok(None);
        }
        let source = access(None).unwrap_or(Source::Text);
        if !channel.may_read(generation) {
            return Ok(None);
        }
        Ok(Some(Arc::new(match source {
            Source::Paths(paths) => {
                if !channel.files_enabled() {
                    return Err(super::NO_FILES);
                }
                Payload::Files(Upload::from_paths(&paths)?)
            }
            Source::Image(img) => image_offer(img)?,
            Source::Text => return Ok(None),
        })))
    })
    .await
    .map_err(|_| BUSY)?
}

pub async fn publish(channel: Channel, ticket: u64, media: Media, retained: Retained) {
    let control = channel.clone();
    let result = tokio::task::spawn_blocking(move || {
        let (source, root) = match media {
            Media::Files(staged) => (Source::Paths(staged.paths), Some(staged.root)),
            Media::Image(fmt, bytes) => (Source::Image(image_data(fmt, &bytes)?), None),
        };
        let mut slot = retained.lock().unwrap();
        let mut s = channel.0.lock().unwrap();
        if !s.allowed(ticket) {
            return Ok(());
        }
        access(Some(source))?;
        s.remote_copy = true;
        s.warning = None;
        s.progress = Some("Listo para pegar");
        s.completed = Some(std::time::Instant::now());
        let old = std::mem::replace(&mut *slot, root);
        drop(s);
        drop(slot);
        drop(old);
        Ok(())
    })
    .await
    .unwrap_or(Err(BUSY));
    if let Err(msg) = result {
        let mut s = control.0.lock().unwrap();
        if s.allowed(ticket) {
            s.fail(msg)
        }
    }
    crate::wake();
}
