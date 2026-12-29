//! Clipboard pictures: any decodable image to PNG for storage, and PNG back
//! to a DIB for apps that only paste bitmaps; and what is known of a picture
//! once it was looked at (`Look`).

use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppPBGRA, IWICBitmapFrameDecode,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapPaletteTypeMedianCut,
    WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::core::{Interface, Result};

use crate::clipboard::reader::SMALL_PX;
use crate::clipboard::watch::dib_from_bgra;
use crate::render::picture;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&PNG_SIGNATURE)
}

/// PNG bytes for an encoded image (returned as-is when already PNG).
pub fn to_png(bytes: &[u8]) -> Result<Vec<u8>> {
    if is_png(bytes) {
        return Ok(bytes.to_vec());
    }
    unsafe {
        let (wic, frame) = decode(bytes)?;
        let stream = CreateStreamOnHGlobal(Default::default(), true)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut out_frame = None;
        encoder.CreateNewFrame(&mut out_frame, std::ptr::null_mut())?;
        let out_frame = out_frame.ok_or_else(windows::core::Error::empty)?;
        out_frame.Initialize(None)?;
        out_frame.WriteSource(&frame, std::ptr::null())?;
        out_frame.Commit()?;
        encoder.Commit()?;
        let g = GetHGlobalFromStream(&stream)?;
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        let out = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
        let _ = GlobalUnlock(g);
        // The HGLOBAL can be larger than what was written; PNG ends at IEND.
        Ok(trim_png(out))
    }
}

/// Cuts anything after the PNG's IEND chunk (stream memory is rounded up).
fn trim_png(mut b: Vec<u8>) -> Vec<u8> {
    const IEND: &[u8] = b"IEND";
    if let Some(at) = b.windows(4).rposition(|w| w == IEND) {
        b.truncate(at + 4 + 4); // chunk type + CRC
    }
    b
}

unsafe fn decode(bytes: &[u8]) -> Result<(IWICImagingFactory, IWICBitmapFrameDecode)> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        Ok((wic, frame))
    }
}

/// Premultiplied BGRA: width, height and the pixels, from the top row down.
pub type Pixels = (u32, u32, Vec<u8>);

/// The longer side of a screenshot that waits on the island, drawn large.
const LARGE_PX: u32 = 760;
/// Rows read at a time: a whole picture of a large screen is 30 MB and more.
const STRIP: u32 = 64;

/// What is known of a picture once it was looked at.
pub struct Look {
    pub size: (u32, u32),
    /// The same for the same pixels, whatever they are packed in.
    pub hash: u64,
    /// For its card, and to hang on the pointer while it is dragged.
    pub small: Pixels,
    /// For a screenshot that waits on the island.
    pub large: Option<Pixels>,
}

impl Look {
    /// Looks at an encoded picture (PNG, JPEG…).
    pub fn at(bytes: &[u8], large: bool) -> Result<Look> {
        let (size, hash) = identity(bytes)?;
        let (small, large) = views(bytes, large)?;
        Ok(Look { size, hash, small, large })
    }

    /// The same for pixels that were just read from the screen.
    pub fn of(w: u32, h: u32, px: &[u8]) -> Result<Look> {
        let wic = picture::factory()?;
        let all = unsafe { wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, w * 4, px)? }.cast()?;
        let large = picture::pixels(&wic, &all, LARGE_PX)?;
        Ok(Look { size: (w, h), hash: hash_of(w, h, px), small: smaller(&large)?, large: Some(large) })
    }
}

fn views(bytes: &[u8], large: bool) -> Result<(Pixels, Option<Pixels>)> {
    let read = |most| crate::render::image::decode_pixels(bytes, most);
    if !large {
        return Ok((read(SMALL_PX)?, None));
    }
    let large = read(LARGE_PX)?;
    Ok((smaller(&large)?, Some(large)))
}

/// The small picture of one that isn't large either.
fn smaller((w, h, px): &Pixels) -> Result<Pixels> {
    let wic = picture::factory()?;
    let all = unsafe { wic.CreateBitmapFromMemory(*w, *h, &GUID_WICPixelFormat32bppPBGRA, w * 4, px)? }.cast()?;
    picture::pixels(&wic, &all, SMALL_PX)
}

/// How large a picture is, and the number of its pixels.
fn identity(bytes: &[u8]) -> Result<((u32, u32), u64)> {
    unsafe {
        let (wic, frame) = decode(bytes)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let mut strip = vec![0u8; w as usize * 4 * STRIP.min(h) as usize];
        let (mut hash, mut y) = (begin(w, h), 0);
        while y < h {
            let rows = STRIP.min(h - y);
            let part = &mut strip[..w as usize * 4 * rows as usize];
            conv.CopyPixels(&WICRect { X: 0, Y: y as i32, Width: w as i32, Height: rows as i32 }, w * 4, part)?;
            hash = go_on(hash, part);
            y += rows;
        }
        Ok(((w, h), hash))
    }
}

fn begin(w: u32, h: u32) -> u64 {
    u64::from(w) * 31 + u64::from(h)
}

/// Eight bytes at a time. A strip has a whole number of them, but for the last.
fn go_on(hash: u64, px: &[u8]) -> u64 {
    px.chunks(8).fold(hash, |h, c| {
        let mut eight = [0; 8];
        eight[..c.len()].copy_from_slice(c);
        (h.rotate_left(5) ^ u64::from_le_bytes(eight)).wrapping_mul(0x517c_c1b7_2722_0a95)
    })
}

fn hash_of(w: u32, h: u32, px: &[u8]) -> u64 {
    go_on(begin(w, h), px)
}

/// Premultiplied BGRA laid on white paper, still with a fourth byte. Programs
/// that know nothing of see-through parts would paste them black.
fn on_white(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        let rest = 255 - p[3];
        p[..3].iter_mut().for_each(|c| *c = c.saturating_add(rest));
        p[3] = 0xFF;
    }
}

/// A 32-bit `CF_DIB` of premultiplied BGRA.
pub fn dib_on_white(w: u32, h: u32, px: &[u8]) -> Vec<u8> {
    // Most pictures are solid: those need no copy of all their pixels.
    if px.chunks_exact(4).all(|p| p[3] == 0xFF) {
        return dib_from_bgra(w, h, px);
    }
    let mut paper = px.to_vec();
    on_white(&mut paper);
    dib_from_bgra(w, h, &paper)
}

/// A 32-bit `CF_DIB` of a PNG.
pub fn png_to_dib(png: &[u8]) -> Result<Vec<u8>> {
    unsafe {
        let (wic, frame) = decode(png)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let mut px = vec![0u8; w as usize * h as usize * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        Ok(dib_on_white(w, h, &px))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::watch::{bmp_from_dib, dib_from_bgra};

    fn com() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
    }

    #[test]
    fn bmp_round_trips_through_png() {
        com();
        // 2x1: red then green, opaque (BGRA).
        let px = [0, 0, 255, 255, 0, 255, 0, 255];
        let bmp = bmp_from_dib(&dib_from_bgra(2, 1, &px)).unwrap();
        let png = to_png(&bmp).unwrap();
        assert!(is_png(&png));
        let dib = png_to_dib(&png).unwrap();
        assert_eq!(dib, dib_from_bgra(2, 1, &px));
    }

    #[test]
    fn png_input_is_kept_as_is() {
        com();
        let png = to_png(&bmp_from_dib(&dib_from_bgra(1, 1, &[9, 8, 7, 255])).unwrap()).unwrap();
        assert_eq!(to_png(&png).unwrap(), png);
    }

    #[test]
    fn garbage_is_an_error() {
        com();
        assert!(to_png(b"not an image").is_err());
        assert!(Look::at(b"not an image", true).is_err());
    }

    #[test]
    fn transparent_pictures_lie_on_white() {
        com();
        // Clear, half red (premultiplied), solid blue.
        let px = [0, 0, 0, 0, 0, 0, 128, 128, 255, 0, 0, 255];
        let png = picture::encode(&picture::factory().unwrap(), 3, 1, &px, picture::Format::Png).unwrap();
        let dib = png_to_dib(&png).unwrap();
        let row = &dib[40..];
        assert_eq!((&row[..4], &row[8..12]), (&[255, 255, 255, 255][..], &[255, 0, 0, 255][..]));
        // Rounded once more on its way through the PNG.
        assert!(row[4].abs_diff(127) <= 1 && row[6] >= 254 && row[7] == 255, "{:?}", &row[4..8]);
    }

    #[test]
    fn the_same_pixels_have_the_same_number_however_they_come() {
        com();
        // More rows than one strip, and an odd width.
        let (w, h) = (3u32, STRIP * 2 + 5);
        let px: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, (i / 3) as u8, (i * 7) as u8, 255]).collect();
        let bmp = bmp_from_dib(&dib_from_bgra(w, h, &px)).unwrap();
        let from_screen = Look::of(w, h, &px).unwrap();
        for bytes in [to_png(&bmp).unwrap(), bmp] {
            let l = Look::at(&bytes, false).unwrap();
            assert_eq!((l.size, l.hash), ((w, h), from_screen.hash));
        }
        let mut other = px.clone();
        other[(w * h * 4 - 2) as usize] ^= 1;
        assert_ne!(hash_of(w, h, &other), from_screen.hash, "the last pixel counts too");
        assert_ne!(hash_of(h, w, &px), from_screen.hash);
    }
}
