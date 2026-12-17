// SPDX-License-Identifier: MIT
//! Pictures inserted this session (Insert > Picture, paste, drop): the image kind and natural size
//! read from the file header, and where the picture lands on the slide.
//!
//! The engine never decodes pixels. It reads the format and size from the header so there is one
//! source of truth for both the inserted box and the saved media part. Pixels stay the browser's.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A refusal with a stable code the host can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureError {
    pub code: &'static str,
    pub message: String,
}

impl PictureError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for PictureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// Image kinds a slide can embed. SVG is not here: PowerPoint stores it with a PNG fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Bmp,
}

impl ImageFormat {
    /// Extension of the media part (`ppt/media/imageN.<ext>`), as PowerPoint names it.
    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
        }
    }
}

/// Format and natural size (pixels) of an image file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageInfo {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
}

/// An image embedded in a picture element. The bytes are base64 in an undo snapshot, so a large
/// photo does not become a JSON array of numbers on every edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureData {
    pub format: ImageFormat,
    /// The raster image. For an SVG picture it is the PNG copy PowerPoint keeps beside the SVG; empty when the SVG
    /// came without one, and the picture is saved SVG-only.
    #[serde(with = "b64")]
    pub bytes: Vec<u8>,
    /// An SVG picture's own markup (Insert > Icons, an SVG file), saved as `ppt/media/imageN.svg` and named by
    /// `asvg:svgBlip` under the blip, as PowerPoint saves one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// Insert > Video / Audio (#1434): the picture is the poster of this media file. The file's bytes are kept in
    /// [`crate::edit::host::PptxHost::media_store`] under `key`, outside undo snapshots, so a large video is not
    /// copied on every edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaRef>,
}

/// Whether an inserted media file is a video or a sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Video,
    Audio,
}

/// A media file inserted this session (#1434): its bytes are in the host's media store under `key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRef {
    pub kind: MediaKind,
    pub key: String,
    /// File extension of the saved part (`mp4`, `mp3` ...).
    pub ext: String,
    pub content_type: String,
}

/// What a media file is, read from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaInfo {
    pub kind: MediaKind,
    pub ext: &'static str,
    pub content_type: &'static str,
}

/// Read a video or sound file's kind from its header: MP4 / M4V / MOV video, MP3, M4A and WAV sound, the kinds both
/// PowerPoint and browsers play. Anything else is refused with `media_format_unsupported`.
pub fn sniff_media(bytes: &[u8]) -> Result<MediaInfo, PictureError> {
    let info = |kind, ext, content_type| {
        Ok(MediaInfo {
            kind,
            ext,
            content_type,
        })
    };
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        return match brand {
            b"M4A " | b"M4B " => info(MediaKind::Audio, "m4a", "audio/mp4"),
            b"qt  " => info(MediaKind::Video, "mov", "video/quicktime"),
            b"M4V " | b"M4VH" | b"M4VP" => info(MediaKind::Video, "m4v", "video/mp4"),
            _ => info(MediaKind::Video, "mp4", "video/mp4"),
        };
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return info(MediaKind::Audio, "wav", "audio/wav");
    }
    if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
    {
        return info(MediaKind::Audio, "mp3", "audio/mpeg");
    }
    Err(PictureError::new(
        "media_format_unsupported",
        "the file is not an MP4, M4V or MOV video, or an MP3, M4A or WAV sound",
    ))
}

mod b64 {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::presentation::base64_encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        decode_base64(&text).map_err(|e| serde::de::Error::custom(e.message))
    }
}

/// Standard base64 with padding: how a host hands image bytes to `insert.picture`.
pub fn encode_base64(bytes: &[u8]) -> String {
    crate::presentation::base64_encode(bytes)
}

/// Strict standard base64 (with padding, no whitespace).
pub fn decode_base64(text: &str) -> Result<Vec<u8>, PictureError> {
    let bad = || PictureError::new("picture_data_invalid", "the image data is not valid base64");
    let raw = text.as_bytes();
    if !raw.len().is_multiple_of(4) {
        return Err(bad());
    }
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(raw.len() / 4 * 3);
    let last = raw.len() / 4;
    for (i, quad) in raw.as_chunks::<4>().0.iter().enumerate() {
        let pad = quad.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && i + 1 != last) {
            return Err(bad());
        }
        let mut n = 0u32;
        for (k, &c) in quad.iter().enumerate() {
            let v = if k >= 4 - pad {
                0
            } else {
                val(c).ok_or_else(bad)?
            };
            n = (n << 6) | v;
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn le16(b: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn corrupt(kind: &str) -> PictureError {
    PictureError::new(
        "picture_corrupt",
        format!("this {kind} image is damaged or cut short, so its size cannot be read"),
    )
}

fn sized(
    format: ImageFormat,
    width: u32,
    height: u32,
    kind: &str,
) -> Result<ImageInfo, PictureError> {
    if width == 0 || height == 0 {
        return Err(corrupt(kind));
    }
    Ok(ImageInfo {
        format,
        width,
        height,
    })
}

/// Read the kind and natural size from the file header. Refuses anything that is not a PNG, JPEG,
/// GIF or BMP, and a header that is cut short or reports a zero size.
pub fn sniff(bytes: &[u8]) -> Result<ImageInfo, PictureError> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        // 8 signature + 4 length + "IHDR" + width + height.
        if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
            return Err(corrupt("PNG"));
        }
        return sized(ImageFormat::Png, be32(bytes, 16), be32(bytes, 20), "PNG");
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return sniff_jpeg(bytes);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        if bytes.len() < 10 {
            return Err(corrupt("GIF"));
        }
        return sized(ImageFormat::Gif, le16(bytes, 6), le16(bytes, 8), "GIF");
    }
    if bytes.starts_with(b"BM") {
        return sniff_bmp(bytes);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    if head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg")) {
        return Err(PictureError::new(
            "picture_svg_unsupported",
            "an SVG goes in with Insert > Pictures or Icons; this takes a PNG, JPEG, GIF or BMP",
        ));
    }
    Err(PictureError::new(
        "picture_unsupported",
        "this file is not a picture Nitro can insert; use a PNG, JPEG, GIF or BMP",
    ))
}

fn sniff_jpeg(b: &[u8]) -> Result<ImageInfo, PictureError> {
    let mut i = 2;
    loop {
        // Skip to the next marker (`FF` then a non-`FF`, non-zero byte).
        while i < b.len() && b[i] != 0xFF {
            i += 1;
        }
        while i < b.len() && b[i] == 0xFF {
            i += 1;
        }
        let Some(&marker) = b.get(i) else {
            return Err(corrupt("JPEG"));
        };
        i += 1;
        match marker {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            // End of image or start of scan before any frame header.
            0xD9 | 0xDA => return Err(corrupt("JPEG")),
            _ => {}
        }
        if i + 2 > b.len() {
            return Err(corrupt("JPEG"));
        }
        let len = usize::from(u16::from_be_bytes([b[i], b[i + 1]]));
        let is_frame = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_frame {
            // length(2) precision(1) height(2) width(2)
            if len < 7 || i + 7 > b.len() {
                return Err(corrupt("JPEG"));
            }
            let height = u32::from(u16::from_be_bytes([b[i + 3], b[i + 4]]));
            let width = u32::from(u16::from_be_bytes([b[i + 5], b[i + 6]]));
            return sized(ImageFormat::Jpeg, width, height, "JPEG");
        }
        if len < 2 {
            return Err(corrupt("JPEG"));
        }
        i += len;
    }
}

fn sniff_bmp(b: &[u8]) -> Result<ImageInfo, PictureError> {
    if b.len() < 18 {
        return Err(corrupt("BMP"));
    }
    match le32(b, 14) {
        12 => {
            if b.len() < 22 {
                return Err(corrupt("BMP"));
            }
            sized(ImageFormat::Bmp, le16(b, 18), le16(b, 20), "BMP")
        }
        n if n >= 40 => {
            if b.len() < 26 {
                return Err(corrupt("BMP"));
            }
            // A negative height is a top-down bitmap.
            let width = le32(b, 18) as i32;
            let height = le32(b, 22) as i32;
            if width < 0 {
                return Err(corrupt("BMP"));
            }
            sized(
                ImageFormat::Bmp,
                width.unsigned_abs(),
                height.unsigned_abs(),
                "BMP",
            )
        }
        _ => Err(corrupt("BMP")),
    }
}

/// The box `(x, y, width, height)` in slide pixels for a picture of `image` pixels on a slide of
/// `slide` pixels: natural size at 96 dpi (one pixel is 9525 EMU), scaled down (aspect kept) to fit
/// inside the slide, and centred on `centre` (the slide's centre when `None`), clamped so the
/// picture stays on the slide.
pub fn placement(
    image: (u32, u32),
    slide: (f64, f64),
    centre: Option<(f64, f64)>,
) -> Result<(f64, f64, f64, f64), PictureError> {
    let (sw, sh) = slide;
    if !(sw > 0.0 && sh > 0.0) {
        return Err(PictureError::new(
            "picture_slide_size",
            "the slide size is unknown, so the picture cannot be placed",
        ));
    }
    let (iw, ih) = (f64::from(image.0), f64::from(image.1));
    let scale = (sw / iw).min(sh / ih).min(1.0);
    let (w, h) = (iw * scale, ih * scale);
    let (cx, cy) = centre.unwrap_or((sw / 2.0, sh / 2.0));
    let x = (cx - w / 2.0).clamp(0.0, sw - w);
    let y = (cy - h / 2.0).clamp(0.0, sh - h);
    Ok((x, y, w, h))
}

/// The natural size of an SVG in pixels: its `width` and `height` (px, pt, in, cm, mm or unitless), else its
/// `viewBox`, else 96 x 96 (PowerPoint's one-inch icon). Refuses text that has no `<svg` root.
pub fn svg_size(svg: &str) -> Result<(f64, f64), PictureError> {
    let head = svg.trim_start_matches('\u{feff}').trim_start();
    let Some(start) = head.find("<svg") else {
        return Err(PictureError::new(
            "picture_svg_invalid",
            "the SVG has no <svg> element",
        ));
    };
    if !(head.starts_with("<svg") || head.starts_with("<?xml") || head.starts_with("<!")) {
        return Err(PictureError::new(
            "picture_svg_invalid",
            "the SVG has no <svg> element",
        ));
    }
    let rest = &head[start..];
    let tag = &rest[..rest.find('>').unwrap_or(rest.len())];
    let attr = |name: &str| -> Option<&str> {
        let mut from = 0;
        while let Some(i) = tag[from..].find(name) {
            let at = from + i;
            let before = tag[..at].chars().last();
            let after = tag[at + name.len()..].trim_start();
            if before.is_some_and(char::is_whitespace) && after.starts_with('=') {
                let after = after[1..].trim_start();
                let quote = after.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let body = &after[1..];
                    return body.find(quote).map(|end| &body[..end]);
                }
            }
            from = at + name.len();
        }
        None
    };
    let length = |v: &str| -> Option<f64> {
        let v = v.trim();
        let (num, unit) = v.split_at(
            v.find(|c: char| c.is_ascii_alphabetic() || c == '%')
                .unwrap_or(v.len()),
        );
        let n: f64 = num.trim().parse().ok()?;
        let px = match unit.trim() {
            "" | "px" => n,
            "pt" => n * 96.0 / 72.0,
            "in" => n * 96.0,
            "cm" => n * 96.0 / 2.54,
            "mm" => n * 96.0 / 25.4,
            _ => return None,
        };
        (px.is_finite() && px > 0.0).then_some(px)
    };
    let view = attr("viewBox").and_then(|v| {
        let n: Vec<f64> = v
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse().ok())
            .collect();
        (n.len() == 4 && n[2] > 0.0 && n[3] > 0.0).then(|| (n[2], n[3]))
    });
    let (w, h) = (
        attr("width").and_then(length),
        attr("height").and_then(length),
    );
    Ok(match (w, h, view) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (None, None, Some((vw, vh))) => (vw, vh),
        _ => (96.0, 96.0),
    })
}

/// SVG text from file bytes: UTF-8 whose root is `<svg`.
pub fn svg_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let head = text.trim_start_matches('\u{feff}').trim_start();
    (head.starts_with("<svg")
        || ((head.starts_with("<?xml") || head.starts_with("<!")) && head.contains("<svg")))
    .then_some(text)
}

/// A 1×1 PNG for tests that need valid image bytes.
#[doc(hidden)]
pub const INSERTED_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0xC9, 0xFE, 0x92, 0xEF, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = INSERTED_PNG.to_vec();
        b[16..20].copy_from_slice(&w.to_be_bytes());
        b[20..24].copy_from_slice(&h.to_be_bytes());
        b
    }

    #[test]
    fn catches_png_size_read_from_the_wrong_chunk_bytes() {
        // Catches: a PNG's width and height swapped or read at the wrong offset, so every inserted picture is the wrong shape.
        let info = sniff(&png(640, 480)).expect("png");
        assert_eq!(
            (info.format, info.width, info.height),
            (ImageFormat::Png, 640, 480)
        );
    }

    #[test]
    fn catches_jpeg_size_taken_from_a_thumbnail_or_the_wrong_marker() {
        // Catches: a JPEG's size read from the first marker with a length (an APP0/EXIF segment) instead of the SOF frame header.
        let mut j = vec![0xFF, 0xD8];
        j.extend([0xFF, 0xE0, 0x00, 0x0A, 1, 2, 3, 4, 5, 6, 7, 8]);
        j.extend([0xFF, 0xDB, 0x00, 0x04, 0, 0]);
        // Progressive SOF2: precision 8, height 300, width 500.
        j.extend([
            0xFF, 0xC2, 0x00, 0x11, 8, 0x01, 0x2C, 0x01, 0xF4, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11,
            1,
        ]);
        let info = sniff(&j).expect("jpeg");
        assert_eq!(
            (info.format, info.width, info.height),
            (ImageFormat::Jpeg, 500, 300)
        );
    }

    #[test]
    fn catches_gif_and_bmp_sizes_read_big_endian_or_top_down_bmp_negative() {
        // Catches: GIF/BMP little-endian sizes read big-endian, or a top-down BMP's negative height becoming a huge picture.
        let mut g = b"GIF89a".to_vec();
        g.extend([0x20, 0x01, 0x10, 0x00, 0, 0, 0]); // 288 x 16
        let info = sniff(&g).expect("gif");
        assert_eq!(
            (info.format, info.width, info.height),
            (ImageFormat::Gif, 288, 16)
        );
        let mut b = vec![0u8; 30];
        b[..2].copy_from_slice(b"BM");
        b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&100i32.to_le_bytes());
        b[22..26].copy_from_slice(&(-50i32).to_le_bytes());
        let info = sniff(&b).expect("bmp");
        assert_eq!(
            (info.format, info.width, info.height),
            (ImageFormat::Bmp, 100, 50)
        );
    }

    #[test]
    fn catches_non_images_and_truncated_headers_being_accepted() {
        // Catches: text, SVG or a header cut short being embedded as a picture, so the saved deck holds a broken image.
        for (bytes, code) in [
            (
                b"hello world, not a picture".to_vec(),
                "picture_unsupported",
            ),
            (
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec(),
                "picture_svg_unsupported",
            ),
            (INSERTED_PNG[..20].to_vec(), "picture_corrupt"),
            (
                vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 1, 2],
                "picture_corrupt",
            ),
            (png(0, 10), "picture_corrupt"),
            (Vec::new(), "picture_unsupported"),
        ] {
            let err = sniff(&bytes).expect_err("must refuse");
            assert_eq!(err.code, code, "{bytes:?}");
        }
    }

    #[test]
    fn catches_oversized_picture_overflowing_the_slide_or_distorting() {
        // Catches: a large photo inserted at natural size past the slide edge, or scaled with a different factor per axis.
        let slide = (960.0, 540.0);
        let (x, y, w, h) = placement((4000, 1000), slide, None).expect("fit");
        assert_eq!((w, h), (960.0, 240.0));
        assert_eq!((x, y), (0.0, 150.0));
        // A small picture keeps its natural size and is centred.
        let (x, y, w, h) = placement((200, 100), slide, None).expect("small");
        assert_eq!((x, y, w, h), (380.0, 220.0, 200.0, 100.0));
        // A drop near the corner is clamped onto the slide.
        let (x, y, ..) = placement((200, 100), slide, Some((5.0, 5000.0))).expect("drop");
        assert_eq!((x, y), (0.0, 440.0));
    }

    #[test]
    fn catches_base64_decoding_accepting_garbage() {
        // Catches: malformed host image data decoding to something instead of a refusal.
        assert_eq!(decode_base64("aGk=").expect("ok"), b"hi");
        assert_eq!(decode_base64("aGVsbG8=").expect("ok"), b"hello");
        for bad in ["aGk", "a$k=", "aG==aGk=", "aGk=\n"] {
            assert!(decode_base64(bad).is_err(), "{bad}");
        }
    }

    // Catches: an SVG's size read from the wrong attribute (`stroke-width` for `width`), units ignored, a lone side
    // not following the viewBox's proportions, or a file with no <svg> taken as one.
    #[test]
    fn svg_size_reads_width_height_units_and_view_box() {
        let svg = |a: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {a}><g/></svg>"#);
        assert_eq!(
            svg_size(&svg(r#"stroke-width="2" width="48" height="24""#)).unwrap(),
            (48.0, 24.0)
        );
        assert_eq!(
            svg_size(&svg(r#"width="1in" height="72pt""#)).unwrap(),
            (96.0, 96.0)
        );
        assert_eq!(
            svg_size(&svg(r#"width="200" viewBox="0 0 100 50""#)).unwrap(),
            (200.0, 100.0)
        );
        assert_eq!(
            svg_size(&svg(r#"viewBox="0,0,24,12""#)).unwrap(),
            (24.0, 12.0)
        );
        assert_eq!(svg_size(&svg(r#"width="100%""#)).unwrap(), (96.0, 96.0));
        assert!(svg_size("<html/>").is_err());
        assert!(svg_text(b"<?xml version=\"1.0\"?><svg/>").is_some());
        assert!(svg_text(b"\x89PNG").is_none());
    }
}
