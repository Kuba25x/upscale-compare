use crate::embedded_metadata::{extract_metadata_from_path, EmbeddedSessionMetadata};
use crate::hdr::{
    bt2020_to_rec709, display_p3_to_rec709, f16_to_f32, hlg_to_nits_rgb, linear_sdr_to_srgb_u8,
    pq_to_nits, sanitize_f32, scrgb_to_srgb_u8, srgb_f32_to_u8, srgb_to_linear,
    tonemap_hdr_linear_to_srgb_u8, unpremultiply_rgb, SDR_REFERENCE_WHITE_NITS,
};
use crate::model::{
    default_label_from_name, ImageEntry, ImageFormatKind, MAX_DIMENSION, MAX_FILE_BYTES, MAX_PIXELS,
};
use image::{ImageFormat, ImageReader};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

/// Ensures future `generate_image_id()` calls strictly exceed any `"img-<N>"` ID already present
/// in a restored session so newly added/replaced images can never overwrite an existing GPU texture.
pub fn advance_image_id_past(id: &str) {
    if let Some(num_str) = id.strip_prefix("img-") {
        if let Ok(n) = num_str.parse::<u64>() {
            NEXT_IMAGE_ID.fetch_max(n.saturating_add(1), Ordering::Relaxed);
        }
    }
}

pub fn generate_image_id() -> String {
    let n = NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed);
    format!("img-{n:06}")
}

/// Generates a fresh image ID guaranteed not to collide with any ID in `existing`.
pub fn generate_unique_image_id<'a>(existing: impl IntoIterator<Item = &'a str>) -> String {
    let used: std::collections::HashSet<&str> = existing.into_iter().collect();
    for &id in &used {
        advance_image_id_past(id);
    }
    loop {
        let candidate = generate_image_id();
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThumbnailData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Decoded image ready for a single direct GPU upload.
/// `rgba` is dropped immediately after `queue.write_texture` completes,
/// keeping CPU RAM free of full-resolution pixel buffers.
pub struct DecodedImage {
    pub entry: ImageEntry,
    pub rgba: Vec<u8>,
    pub thumbnail: ThumbnailData,
    /// Optional session-level `Game title` / `GPU / hardware` read from embedded Upscale Compare
    /// image metadata on fresh loads (`preserved == None`).
    pub embedded_session_meta: Option<EmbeddedSessionMetadata>,
}

#[derive(Debug, Clone)]
pub enum LoadAction {
    ReplaceAll,
    Add,
    WatchAdd,
    ReplaceOne(usize),
    RestoreSession(Vec<ImageEntry>),
    ImportComparison(Vec<ImageEntry>),
    ReloadTexture(ImageEntry),
}

pub struct LoadRequest {
    pub batch_id: u64,
    pub action: LoadAction,
    pub paths: Vec<PathBuf>,
}

pub enum LoadEvent {
    ImageDecoded {
        batch_id: u64,
        image: DecodedImage,
    },
    ImageSkipped {
        batch_id: u64,
        path: PathBuf,
        error: String,
    },
    BatchFinished {
        batch_id: u64,
        action: LoadAction,
        result: Result<(), String>,
    },
}

pub fn supported_format(format: ImageFormat) -> Option<ImageFormatKind> {
    match format {
        ImageFormat::Png => Some(ImageFormatKind::Png),
        ImageFormat::Jpeg => Some(ImageFormatKind::Jpeg),
        ImageFormat::WebP => Some(ImageFormatKind::WebP),
        ImageFormat::Bmp => Some(ImageFormatKind::Bmp),
        ImageFormat::Avif => Some(ImageFormatKind::Avif),
        _ => None,
    }
}

/// Detects a supported image format strictly from file header magic bytes.
pub fn detect_image_format(header: &[u8]) -> Option<ImageFormatKind> {
    // JXL naked codestream (0xFF 0x0A) or ISOBMFF container signature.
    if header.starts_with(&[0xFF, 0x0A])
        || header.starts_with(&[
            0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
        ])
    {
        return Some(ImageFormatKind::Jxl);
    }

    // JXR Annex-A TIFF container ("II\xBC\x01" / "MM\x01\xBC") or raw T.832 codestream ("WMPHOTO\0").
    if header.starts_with(&[0x49, 0x49, 0xBC, 0x01])
        || header.starts_with(&[0x4D, 0x4D, 0x01, 0xBC])
        || header.starts_with(b"WMPHOTO\0")
    {
        return Some(ImageFormatKind::Jxr);
    }

    // Classic TIFF ("II\x2A\x00" / "MM\x00\x2A") and BigTIFF ("II\x2B\x00" / "MM\x00\x2B").
    if header.starts_with(&[0x49, 0x49, 0x2A, 0x00])
        || header.starts_with(&[0x4D, 0x4D, 0x00, 0x2A])
        || header.starts_with(&[0x49, 0x49, 0x2B, 0x00])
        || header.starts_with(&[0x4D, 0x4D, 0x00, 0x2B])
    {
        return Some(ImageFormatKind::Tiff);
    }

    // ISO-BMFF `ftyp` box: AVIF (`avif`/`avis`), HEIC (`heic`/`heix`/...), or HEIF (`mif1`/`msf1`).
    if let Some(iso_fmt) = detect_isobmff_image_format(header) {
        return Some(iso_fmt);
    }

    image::guess_format(header).ok().and_then(supported_format)
}

fn detect_isobmff_image_format(header: &[u8]) -> Option<ImageFormatKind> {
    if header.len() < 12 || &header[4..8] != b"ftyp" {
        return None;
    }
    let box_size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let end = if box_size >= 12 {
        box_size.min(header.len())
    } else {
        header.len()
    };

    let mut has_avif = false;
    let mut has_heic = false;
    let mut has_heif = false;

    let mut classify = |brand: &[u8]| match brand {
        b"avif" | b"avis" => has_avif = true,
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs" => {
            has_heic = true
        }
        b"mif1" | b"msf1" => has_heif = true,
        _ => {}
    };

    classify(&header[8..12]);
    let mut offset = 16;
    while offset + 4 <= end {
        classify(&header[offset..offset + 4]);
        offset += 4;
    }

    if has_avif {
        Some(ImageFormatKind::Avif)
    } else if has_heic {
        Some(ImageFormatKind::Heic)
    } else if has_heif {
        Some(ImageFormatKind::Heif)
    } else {
        None
    }
}

pub(crate) fn validate_dimensions(file_name: &str, width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(format!("{file_name}: invalid zero image dimensions."));
    }
    let pixels = (width as u64) * (height as u64);
    if width > MAX_DIMENSION || height > MAX_DIMENSION || pixels > MAX_PIXELS {
        return Err(format!(
            "{file_name}: images must be at most {} megapixels and {} pixels per side.",
            MAX_PIXELS / 1_000_000,
            MAX_DIMENSION
        ));
    }
    Ok(())
}

pub fn decode_image_from_path(
    path: &Path,
    preserved: Option<&ImageEntry>,
) -> Result<DecodedImage, String> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Screenshot")
        .to_string();

    let meta = std::fs::metadata(path)
        .map_err(|err| format!("{file_name}: could not read file ({err})."))?;
    if !meta.is_file() {
        return Err(format!("{file_name}: not a readable file."));
    }
    let file_size = meta.len();
    if file_size == 0 {
        return Err(format!("{file_name}: file is empty."));
    }
    if file_size > MAX_FILE_BYTES {
        return Err(format!(
            "{file_name}: exceeds the {} MiB file size limit.",
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }

    // Read only the leading header bytes first for format sniffing.
    let mut header = [0u8; 64];
    let header_len = {
        let mut f = std::fs::File::open(path)
            .map_err(|err| format!("{file_name}: could not open file ({err})."))?;
        let mut total = 0usize;
        while total < header.len() {
            let n = f
                .read(&mut header[total..])
                .map_err(|err| format!("{file_name}: could not read file header ({err})."))?;
            if n == 0 {
                break;
            }
            total += n;
        }
        total
    };

    // Built-in deterministic decoders ALWAYS take priority. The only exception is TIFF-based
    // camera RAW containers (e.g. `.NEF`, `.CR2`, `.ARW`, `.DNG`) which share the TIFF magic
    // header: on Windows, route those non-TIFF extensions to the WIC system-codec fallback while
    // keeping `.tif`/`.tiff` strictly on the built-in TIFF decoder.
    let detected = detect_image_format(&header[..header_len]);
    let builtin_format = match detected {
        Some(ImageFormatKind::Tiff) if crate::wic::should_route_tiff_header_to_wic(path) => None,
        other => other,
    };

    let (format, dec_w, dec_h, rgba) = if let Some(fmt) = builtin_format {
        let (w, h, pixels) = match fmt {
            ImageFormatKind::Png
            | ImageFormatKind::Jpeg
            | ImageFormatKind::WebP
            | ImageFormatKind::Bmp => decode_standard_image(path, &file_name)?,
            ImageFormatKind::Avif => decode_avif_image(path, &file_name)?,
            ImageFormatKind::Jxl => decode_jxl_image(path, &file_name)?,
            ImageFormatKind::Jxr => decode_jxr_image(path, &file_name)?,
            ImageFormatKind::Heic | ImageFormatKind::Heif => decode_heic_image(path, &file_name)?,
            ImageFormatKind::Tiff => decode_tiff_image(path, &file_name)?,
            ImageFormatKind::Wic => unreachable!("detect_image_format never returns Wic"),
        };
        (fmt, w, h, pixels)
    } else {
        #[cfg(windows)]
        {
            let (w, h, pixels) = crate::wic::decode_wic_image(path, &file_name)?;
            (ImageFormatKind::Wic, w, h, pixels)
        }
        #[cfg(not(windows))]
        {
            return Err(crate::wic::unsupported_format_error(&file_name, path));
        }
    };

    let thumbnail = build_thumbnail(&rgba, dec_w, dec_h, 120, 72);

    let (entry, embedded_session_meta) = if let Some(prev) = preserved {
        let id = if prev.id.trim().is_empty() {
            generate_image_id()
        } else {
            advance_image_id_past(&prev.id);
            prev.id.clone()
        };
        (
            ImageEntry {
                id,
                path: path.to_path_buf(),
                name: file_name,
                label: prev.label.clone(),
                width: dec_w,
                height: dec_h,
                file_size,
                format,
                metadata: prev.metadata.clone(),
            },
            None,
        )
    } else {
        let embedded = extract_metadata_from_path(path, format);
        let label = embedded
            .as_ref()
            .filter(|m| !m.label.is_empty())
            .map(|m| m.label.clone())
            .unwrap_or_else(|| default_label_from_name(&file_name));
        let metadata = embedded
            .as_ref()
            .map(|m| m.to_image_metadata())
            .unwrap_or_default();
        let session_meta = embedded.as_ref().and_then(|m| m.to_session_metadata());
        (
            ImageEntry {
                id: generate_image_id(),
                path: path.to_path_buf(),
                name: file_name,
                label,
                width: dec_w,
                height: dec_h,
                file_size,
                format,
                metadata,
            },
            session_meta,
        )
    };

    Ok(DecodedImage {
        entry,
        rgba,
        thumbnail,
        embedded_session_meta,
    })
}

fn decode_standard_image(path: &Path, file_name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let reader = ImageReader::open(path)
        .map_err(|err| format!("{file_name}: could not open file ({err})."))?
        .with_guessed_format()
        .map_err(|err| format!("{file_name}: could not detect image format ({err})."))?;

    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| format!("{file_name}: could not read image dimensions."))?;
    validate_dimensions(file_name, width, height)?;

    // Re-open for single-pass decoding after header validation.
    let decoded = ImageReader::open(path)
        .map_err(|err| format!("{file_name}: could not open file ({err})."))?
        .with_guessed_format()
        .map_err(|err| format!("{file_name}: could not detect image format ({err})."))?
        .decode()
        .map_err(|_| format!("{file_name}: could not be decoded as a supported image."))?;

    let rgba_img = decoded.into_rgba8();
    let (dec_w, dec_h) = rgba_img.dimensions();
    validate_dimensions(file_name, dec_w, dec_h)?;
    Ok((dec_w, dec_h, rgba_img.into_raw()))
}

fn decode_avif_image(path: &Path, file_name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    use zenavif::{
        ColorPrimaries, DecoderConfig, ManagedAvifDecoder, TransferCharacteristics, Unstoppable,
    };

    let bytes = std::fs::read(path)
        .map_err(|err| format!("{file_name}: could not read AVIF file ({err})."))?;

    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get() as u32)
        .min(8);
    let config = DecoderConfig::new()
        .threads(threads)
        .frame_size_limit(MAX_PIXELS as u32);

    let mut decoder = ManagedAvifDecoder::new(&bytes, &config)
        .map_err(|err| format!("{file_name}: could not parse AVIF header ({err})."))?;
    let probe = decoder
        .probe_info()
        .map_err(|err| format!("{file_name}: could not inspect AVIF dimensions ({err})."))?;
    validate_dimensions(file_name, probe.width, probe.height)?;

    let (pixels, info) = decoder
        .decode_full(&Unstoppable)
        .map_err(|err| format!("{file_name}: could not decode AVIF image ({err})."))?;
    // Drop compressed bytes as soon as decode finishes.
    drop(decoder);
    drop(bytes);

    let width = pixels.width();
    let height = pixels.height();
    validate_dimensions(file_name, width, height)?;

    let slice = pixels.as_slice();
    let desc = slice.descriptor();
    let layout = desc.layout();
    let ch_type = desc.channel_type();
    let channels = layout.channels();
    let bpp = channels * ch_type.byte_size();
    let expected_row_bytes = (width as usize) * bpp;

    let tc = info.transfer_characteristics;
    let cp = info.color_primaries;
    let is_pq = tc == TransferCharacteristics::SMPTE2084;
    let is_hlg = tc == TransferCharacteristics::HLG;
    let is_linear = tc == TransferCharacteristics::LINEAR;
    let is_bt2020 = cp == ColorPrimaries::BT2020;
    let is_p3 = cp == ColorPrimaries::SMPTE432 || cp == ColorPrimaries::SMPTE431;
    let needs_primaries = is_bt2020 || is_p3;
    let is_hdr = is_pq || is_hlg || is_linear;

    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];

    // Fast path: 8-bit SDR sRGB/BT.709 with standard layout and no premultiplied alpha.
    if ch_type.is_u8() && !is_hdr && !needs_primaries && !info.premultiplied_alpha {
        for y in 0..height {
            let src = slice.row(y);
            if src.len() < expected_row_bytes {
                return Err(format!("{file_name}: truncated AVIF pixel row."));
            }
            let dst_row = &mut rgba
                [(y as usize * width as usize * 4)..((y as usize + 1) * width as usize * 4)];
            match channels {
                4 => {
                    let is_bgra = format!("{layout:?}") == "Bgra";
                    if is_bgra {
                        for x in 0..width as usize {
                            let s = x * 4;
                            dst_row[s] = src[s + 2];
                            dst_row[s + 1] = src[s + 1];
                            dst_row[s + 2] = src[s];
                            dst_row[s + 3] = src[s + 3];
                        }
                    } else {
                        dst_row.copy_from_slice(&src[..expected_row_bytes]);
                    }
                }
                3 => {
                    for x in 0..width as usize {
                        let s = x * 3;
                        let d = x * 4;
                        dst_row[d] = src[s];
                        dst_row[d + 1] = src[s + 1];
                        dst_row[d + 2] = src[s + 2];
                        dst_row[d + 3] = 255;
                    }
                }
                2 => {
                    for x in 0..width as usize {
                        let s = x * 2;
                        let d = x * 4;
                        let g = src[s];
                        dst_row[d] = g;
                        dst_row[d + 1] = g;
                        dst_row[d + 2] = g;
                        dst_row[d + 3] = src[s + 1];
                    }
                }
                1 => {
                    for x in 0..width as usize {
                        let d = x * 4;
                        let g = src[x];
                        dst_row[d] = g;
                        dst_row[d + 1] = g;
                        dst_row[d + 2] = g;
                        dst_row[d + 3] = 255;
                    }
                }
                _ => {
                    return Err(format!(
                        "{file_name}: unsupported AVIF channel layout ({channels} channels)."
                    ));
                }
            }
        }
        return Ok((width, height, rgba));
    }

    let is_bgra = format!("{layout:?}") == "Bgra";
    let read_sample = |row: &[u8], idx: usize| -> f32 {
        if ch_type.is_u8() {
            row[idx] as f32 / 255.0
        } else if ch_type.is_u16() {
            let b = idx * 2;
            u16::from_ne_bytes([row[b], row[b + 1]]) as f32 / 65535.0
        } else if ch_type.is_f32() {
            let b = idx * 4;
            sanitize_f32(f32::from_ne_bytes([
                row[b],
                row[b + 1],
                row[b + 2],
                row[b + 3],
            ]))
        } else if ch_type.is_f16() {
            let b = idx * 2;
            sanitize_f32(f16_to_f32(u16::from_ne_bytes([row[b], row[b + 1]])))
        } else {
            0.0
        }
    };

    for y in 0..height {
        let src = slice.row(y);
        if src.len() < expected_row_bytes {
            return Err(format!("{file_name}: truncated AVIF pixel row."));
        }
        let dst_row =
            &mut rgba[(y as usize * width as usize * 4)..((y as usize + 1) * width as usize * 4)];
        for x in 0..width as usize {
            let base = x * channels;
            let (mut r, mut g, mut b, a) = match channels {
                4 if is_bgra => (
                    read_sample(src, base + 2),
                    read_sample(src, base + 1),
                    read_sample(src, base),
                    read_sample(src, base + 3),
                ),
                4 => (
                    read_sample(src, base),
                    read_sample(src, base + 1),
                    read_sample(src, base + 2),
                    read_sample(src, base + 3),
                ),
                3 => (
                    read_sample(src, base),
                    read_sample(src, base + 1),
                    read_sample(src, base + 2),
                    1.0,
                ),
                2 => {
                    let gray = read_sample(src, base);
                    (gray, gray, gray, read_sample(src, base + 1))
                }
                1 => {
                    let gray = read_sample(src, base);
                    (gray, gray, gray, 1.0)
                }
                _ => {
                    return Err(format!(
                        "{file_name}: unsupported AVIF channel layout ({channels} channels)."
                    ));
                }
            };

            if info.premultiplied_alpha {
                let u = unpremultiply_rgb([r, g, b], a);
                r = u[0];
                g = u[1];
                b = u[2];
            }

            let out_rgb = if is_pq {
                let mut lin = [pq_to_nits(r), pq_to_nits(g), pq_to_nits(b)];
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                tonemap_hdr_linear_to_srgb_u8(
                    lin[0] / SDR_REFERENCE_WHITE_NITS,
                    lin[1] / SDR_REFERENCE_WHITE_NITS,
                    lin[2] / SDR_REFERENCE_WHITE_NITS,
                )
            } else if is_hlg {
                let mut lin = hlg_to_nits_rgb(r, g, b, is_bt2020);
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                tonemap_hdr_linear_to_srgb_u8(
                    lin[0] / SDR_REFERENCE_WHITE_NITS,
                    lin[1] / SDR_REFERENCE_WHITE_NITS,
                    lin[2] / SDR_REFERENCE_WHITE_NITS,
                )
            } else if is_linear {
                let mut lin = [r, g, b];
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                if lin[0].max(lin[1]).max(lin[2]) > 1.01 {
                    tonemap_hdr_linear_to_srgb_u8(lin[0], lin[1], lin[2])
                } else {
                    linear_sdr_to_srgb_u8(lin[0], lin[1], lin[2])
                }
            } else if needs_primaries {
                let mut lin = [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b)];
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                linear_sdr_to_srgb_u8(lin[0], lin[1], lin[2])
            } else {
                [srgb_f32_to_u8(r), srgb_f32_to_u8(g), srgb_f32_to_u8(b)]
            };

            let d = x * 4;
            dst_row[d] = out_rgb[0];
            dst_row[d + 1] = out_rgb[1];
            dst_row[d + 2] = out_rgb[2];
            dst_row[d + 3] = srgb_f32_to_u8(a);
        }
    }

    Ok((width, height, rgba))
}

fn decode_jxl_image(path: &Path, file_name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    use jxl_oxide::color::{
        ColourEncoding, EnumColourEncoding, Primaries, RenderingIntent, TransferFunction,
    };
    use jxl_oxide::{JxlImage, Moxcms};

    #[derive(Clone, Copy)]
    enum JxlColorPipeline {
        SdrSrgb,
        HdrPq {
            primaries: Primaries,
        },
        HdrHlg {
            primaries: Primaries,
        },
        HdrLinear {
            primaries: Primaries,
            intensity_target: f32,
        },
        IccHdrToneMappedSrgb,
    }

    let mut image = JxlImage::builder()
        .open(path)
        .map_err(|err| format!("{file_name}: could not parse JXL header ({err})."))?;

    let width = image.width();
    let height = image.height();
    validate_dimensions(file_name, width, height)?;

    image.set_cms(Moxcms);

    let header = image.image_header();
    let intensity_target = header.metadata.tone_mapping.intensity_target;
    let alpha_info = header
        .metadata
        .ec_info
        .iter()
        .enumerate()
        .find(|(_, ec)| ec.is_alpha())
        .map(|(idx, ec)| (idx, ec.alpha_associated()));

    // For enumerated HDR JXL (PQ, HLG, or high-intensity Linear), request the image's native
    // color encoding so `jxl-color` neither runs its own per-image tone mapper nor clips
    // highlights above `intensity_target`, then apply our unified stateless BT.2408 pipeline.
    let pipeline = match &header.metadata.colour_encoding {
        ColourEncoding::Enum(enc) if enc.tf == TransferFunction::Pq => {
            let primaries = enc.primaries;
            image.request_color_encoding(enc.clone());
            JxlColorPipeline::HdrPq { primaries }
        }
        ColourEncoding::Enum(enc) if enc.tf == TransferFunction::Hlg => {
            let primaries = enc.primaries;
            image.request_color_encoding(enc.clone());
            JxlColorPipeline::HdrHlg { primaries }
        }
        ColourEncoding::Enum(enc)
            if enc.tf == TransferFunction::Linear && intensity_target > 300.0 =>
        {
            let primaries = enc.primaries;
            image.request_color_encoding(enc.clone());
            JxlColorPipeline::HdrLinear {
                primaries,
                intensity_target,
            }
        }
        ColourEncoding::IccProfile(_) if intensity_target > 300.0 => {
            image.request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative));
            JxlColorPipeline::IccHdrToneMappedSrgb
        }
        _ => {
            image.request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative));
            JxlColorPipeline::SdrSrgb
        }
    };

    let render = image
        .render_frame(0)
        .map_err(|err| format!("{file_name}: could not decode JXL frame ({err})."))?;
    let fb = render.image_all_channels();
    let dec_w = fb.width() as u32;
    let dec_h = fb.height() as u32;
    validate_dimensions(file_name, dec_w, dec_h)?;

    let channels = fb.channels();
    let color_channels = render.color_channels().len();
    let alpha_channel_idx = alpha_info.map(|(idx, _)| color_channels + idx);
    let alpha_premultiplied = alpha_info.and_then(|(_, assoc)| assoc).unwrap_or(false);
    let buf = fb.buf();
    let pixel_count = (dec_w as usize) * (dec_h as usize);
    if buf.len() < pixel_count * channels {
        return Err(format!("{file_name}: decoded JXL buffer was truncated."));
    }

    // For SDR-tagged JXLs, detect extended-range (>1.01) values so untagged HDR floats
    // still receive smooth highlight rolloff instead of flat clipping.
    let sdr_has_hdr_headroom = if matches!(pipeline, JxlColorPipeline::SdrSrgb) {
        let mut over = false;
        for i in 0..pixel_count {
            let base = i * channels;
            let peak = if color_channels >= 3 {
                buf[base].max(buf[base + 1]).max(buf[base + 2])
            } else {
                buf[base]
            };
            if peak.is_finite() && peak > 1.01 {
                over = true;
                break;
            }
        }
        over
    } else {
        false
    };

    let map_primaries = |lin: [f32; 3], primaries: Primaries| -> [f32; 3] {
        match primaries {
            Primaries::Bt2100 => bt2020_to_rec709(lin[0], lin[1], lin[2]),
            Primaries::P3 => display_p3_to_rec709(lin[0], lin[1], lin[2]),
            _ => lin,
        }
    };

    let mut rgba = vec![0u8; pixel_count * 4];
    for i in 0..pixel_count {
        let base = i * channels;
        let (mut r, mut g, mut b) = if color_channels >= 3 {
            (buf[base], buf[base + 1], buf[base + 2])
        } else {
            let gray = buf[base];
            (gray, gray, gray)
        };
        let a = alpha_channel_idx
            .filter(|&idx| idx < channels)
            .map_or(1.0, |idx| buf[base + idx]);

        if alpha_premultiplied {
            let u = unpremultiply_rgb([r, g, b], a);
            r = u[0];
            g = u[1];
            b = u[2];
        }

        let out_rgb = match pipeline {
            JxlColorPipeline::HdrPq { primaries } => {
                let lin = map_primaries([pq_to_nits(r), pq_to_nits(g), pq_to_nits(b)], primaries);
                tonemap_hdr_linear_to_srgb_u8(
                    lin[0] / SDR_REFERENCE_WHITE_NITS,
                    lin[1] / SDR_REFERENCE_WHITE_NITS,
                    lin[2] / SDR_REFERENCE_WHITE_NITS,
                )
            }
            JxlColorPipeline::HdrHlg { primaries } => {
                let lin = map_primaries(
                    hlg_to_nits_rgb(r, g, b, primaries == Primaries::Bt2100),
                    primaries,
                );
                tonemap_hdr_linear_to_srgb_u8(
                    lin[0] / SDR_REFERENCE_WHITE_NITS,
                    lin[1] / SDR_REFERENCE_WHITE_NITS,
                    lin[2] / SDR_REFERENCE_WHITE_NITS,
                )
            }
            JxlColorPipeline::HdrLinear {
                primaries,
                intensity_target,
            } => {
                let scale = if intensity_target.is_finite() && intensity_target > 0.0 {
                    intensity_target / SDR_REFERENCE_WHITE_NITS
                } else {
                    1.0
                };
                let lin = map_primaries([r * scale, g * scale, b * scale], primaries);
                tonemap_hdr_linear_to_srgb_u8(lin[0], lin[1], lin[2])
            }
            JxlColorPipeline::IccHdrToneMappedSrgb => {
                [srgb_f32_to_u8(r), srgb_f32_to_u8(g), srgb_f32_to_u8(b)]
            }
            JxlColorPipeline::SdrSrgb if sdr_has_hdr_headroom => {
                let lin = [
                    if r >= 0.0 {
                        if r <= 0.04045 {
                            r / 12.92
                        } else {
                            ((r + 0.055) / 1.055).powf(2.4)
                        }
                    } else {
                        0.0
                    },
                    if g >= 0.0 {
                        if g <= 0.04045 {
                            g / 12.92
                        } else {
                            ((g + 0.055) / 1.055).powf(2.4)
                        }
                    } else {
                        0.0
                    },
                    if b >= 0.0 {
                        if b <= 0.04045 {
                            b / 12.92
                        } else {
                            ((b + 0.055) / 1.055).powf(2.4)
                        }
                    } else {
                        0.0
                    },
                ];
                tonemap_hdr_linear_to_srgb_u8(lin[0], lin[1], lin[2])
            }
            JxlColorPipeline::SdrSrgb => [srgb_f32_to_u8(r), srgb_f32_to_u8(g), srgb_f32_to_u8(b)],
        };

        let d = i * 4;
        rgba[d] = out_rgb[0];
        rgba[d + 1] = out_rgb[1];
        rgba[d + 2] = out_rgb[2];
        rgba[d + 3] = srgb_f32_to_u8(a);
    }

    Ok((dec_w, dec_h, rgba))
}

fn decode_jxr_image(path: &Path, file_name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    use jxr::{
        AlphaHandling, AlphaMode, ChannelLayout, ColorFormat, DecodeLimits, DecodeRequest,
        DecodedSamples, JxrView, PixelFormat, SampleFormat,
    };

    let bytes = std::fs::read(path)
        .map_err(|err| format!("{file_name}: could not read JXR file ({err})."))?;

    let view = JxrView::parse(&bytes)
        .map_err(|err| format!("{file_name}: could not parse JXR header ({err})."))?;
    let info = view.info().clone();
    validate_dimensions(file_name, info.width, info.height)?;

    let has_alpha = info.alpha_mode != AlphaMode::None;
    let output_format = match info.primary.color_format {
        ColorFormat::Rgbe => PixelFormat::Rgbe,
        ColorFormat::Luma => {
            let layout = if has_alpha {
                ChannelLayout::LumaAlpha
            } else {
                ChannelLayout::Luma
            };
            jxr_pixel_format_for_sample(info.primary.sample_format, layout, file_name)?
        }
        ColorFormat::Rgb | ColorFormat::Yuv(_) => {
            if !has_alpha
                && matches!(
                    info.primary.sample_format,
                    SampleFormat::Unsigned { bits: 10 }
                )
            {
                PixelFormat::Rgb101010
            } else {
                let layout = if has_alpha {
                    ChannelLayout::Rgba
                } else {
                    ChannelLayout::Rgb
                };
                jxr_pixel_format_for_sample(info.primary.sample_format, layout, file_name)?
            }
        }
        other => {
            return Err(format!(
                "{file_name}: unsupported JXR color format ({other:?})."
            ));
        }
    };

    let mut request = DecodeRequest::new(output_format);
    request.alpha = if has_alpha {
        AlphaHandling::Preserve
    } else {
        AlphaHandling::Drop
    };
    request.limits = DecodeLimits {
        max_width: MAX_DIMENSION,
        max_height: MAX_DIMENSION,
        max_pixels: MAX_PIXELS,
        max_compressed_bytes: MAX_FILE_BYTES,
        ..DecodeLimits::default()
    };

    let decoded = view
        .decoder()
        .decode(&request)
        .map_err(|err| format!("{file_name}: could not decode JXR image ({err})."))?;
    // Release compressed input immediately after decoding.
    drop(view);
    drop(bytes);

    let dec_w = decoded.decoded_region.w;
    let dec_h = decoded.decoded_region.h;
    validate_dimensions(file_name, dec_w, dec_h)?;

    let pixel_count = (dec_w as usize) * (dec_h as usize);
    let premultiplied = info.premultiplied_alpha;
    let sample_format = info.primary.sample_format;
    let layout = decoded.format.channel_layout();
    let channels = decoded.format.channel_count() as usize;

    let mut rgba = vec![0u8; pixel_count * 4];

    match &decoded.samples {
        DecodedSamples::U8(samples) => {
            let Some(layout) = layout else {
                return Err(format!("{file_name}: unexpected packed U8 JXR layout."));
            };
            if samples.len() < pixel_count * channels {
                return Err(format!("{file_name}: truncated JXR U8 pixel buffer."));
            }
            for i in 0..pixel_count {
                let base = i * channels;
                let (r, g, b, a) = read_u8_layout(samples, base, layout);
                let (r, g, b) = if premultiplied && a > 0 && a < 255 {
                    let af = a as f32 / 255.0;
                    let u = unpremultiply_rgb(
                        [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0],
                        af,
                    );
                    (
                        srgb_f32_to_u8(u[0]),
                        srgb_f32_to_u8(u[1]),
                        srgb_f32_to_u8(u[2]),
                    )
                } else {
                    (r, g, b)
                };
                let d = i * 4;
                rgba[d] = r;
                rgba[d + 1] = g;
                rgba[d + 2] = b;
                rgba[d + 3] = a;
            }
        }
        DecodedSamples::U16(samples) => {
            let Some(layout) = layout else {
                return Err(format!("{file_name}: unexpected packed U16 JXR layout."));
            };
            if samples.len() < pixel_count * channels {
                return Err(format!("{file_name}: truncated JXR U16 pixel buffer."));
            }
            let max_val = match sample_format {
                SampleFormat::Unsigned { bits } if bits > 0 && bits < 16 => {
                    ((1u32 << bits) - 1) as f32
                }
                _ => 65535.0,
            };
            for i in 0..pixel_count {
                let base = i * channels;
                let (mut r, mut g, mut b, a) =
                    read_layout_f32(layout, |off| samples[base + off] as f32 / max_val);
                if premultiplied {
                    let u = unpremultiply_rgb([r, g, b], a);
                    r = u[0];
                    g = u[1];
                    b = u[2];
                }
                let d = i * 4;
                rgba[d] = srgb_f32_to_u8(r);
                rgba[d + 1] = srgb_f32_to_u8(g);
                rgba[d + 2] = srgb_f32_to_u8(b);
                rgba[d + 3] = srgb_f32_to_u8(a);
            }
        }
        DecodedSamples::F16(samples) => {
            let Some(layout) = layout else {
                return Err(format!("{file_name}: unexpected packed F16 JXR layout."));
            };
            if samples.len() < pixel_count * channels {
                return Err(format!("{file_name}: truncated JXR F16 pixel buffer."));
            }
            // Windows / WIC 48bppRGBHalf & 64bppRGBAHalf JXR images are linear scRGB (1.0 = 80 nits).
            for i in 0..pixel_count {
                let base = i * channels;
                let (mut r, mut g, mut b, a) =
                    read_layout_f32(layout, |off| f16_to_f32(samples[base + off]));
                if premultiplied {
                    let u = unpremultiply_rgb([r, g, b], a);
                    r = u[0];
                    g = u[1];
                    b = u[2];
                }
                let out = scrgb_to_srgb_u8(r, g, b);
                let d = i * 4;
                rgba[d] = out[0];
                rgba[d + 1] = out[1];
                rgba[d + 2] = out[2];
                rgba[d + 3] = srgb_f32_to_u8(a);
            }
        }
        DecodedSamples::F32(samples) => {
            let Some(layout) = layout else {
                return Err(format!("{file_name}: unexpected packed F32 JXR layout."));
            };
            if samples.len() < pixel_count * channels {
                return Err(format!("{file_name}: truncated JXR F32 pixel buffer."));
            }
            // Windows / WIC 96bppRGBFloat & 128bppRGBAFloat JXR images are linear scRGB (1.0 = 80 nits).
            for i in 0..pixel_count {
                let base = i * channels;
                let (mut r, mut g, mut b, a) =
                    read_layout_f32(layout, |off| sanitize_f32(samples[base + off]));
                if premultiplied {
                    let u = unpremultiply_rgb([r, g, b], a);
                    r = u[0];
                    g = u[1];
                    b = u[2];
                }
                let out = scrgb_to_srgb_u8(r, g, b);
                let d = i * 4;
                rgba[d] = out[0];
                rgba[d + 1] = out[1];
                rgba[d + 2] = out[2];
                rgba[d + 3] = srgb_f32_to_u8(a);
            }
        }
        DecodedSamples::I16(samples) => {
            let Some(layout) = layout else {
                return Err(format!("{file_name}: unexpected packed I16 JXR layout."));
            };
            if samples.len() < pixel_count * channels {
                return Err(format!("{file_name}: truncated JXR I16 pixel buffer."));
            }
            // WIC 48bppRGBFixedPoint / 64bppRGBAFixedPoint uses s2.13 fixed-point linear scRGB.
            let frac_bits = match sample_format {
                SampleFormat::FixedPoint {
                    fractional_bits, ..
                } if fractional_bits > 0 => fractional_bits,
                _ => 13,
            };
            let inv_scale = 1.0 / ((1u32 << frac_bits) as f32);
            for i in 0..pixel_count {
                let base = i * channels;
                let (mut r, mut g, mut b, a) =
                    read_layout_f32(layout, |off| samples[base + off] as f32 * inv_scale);
                if premultiplied {
                    let u = unpremultiply_rgb([r, g, b], a);
                    r = u[0];
                    g = u[1];
                    b = u[2];
                }
                let out = scrgb_to_srgb_u8(r, g, b);
                let d = i * 4;
                rgba[d] = out[0];
                rgba[d + 1] = out[1];
                rgba[d + 2] = out[2];
                rgba[d + 3] = srgb_f32_to_u8(a);
            }
        }
        DecodedSamples::I32(samples) => {
            let Some(layout) = layout else {
                return Err(format!("{file_name}: unexpected packed I32 JXR layout."));
            };
            if samples.len() < pixel_count * channels {
                return Err(format!("{file_name}: truncated JXR I32 pixel buffer."));
            }
            // WIC 96bppRGBFixedPoint / 128bppRGBAFixedPoint uses s7.24 fixed-point linear scRGB.
            let frac_bits = match sample_format {
                SampleFormat::FixedPoint {
                    fractional_bits, ..
                } if fractional_bits > 0 => fractional_bits,
                _ => 24,
            };
            let inv_scale = 1.0 / ((1u64 << frac_bits) as f32);
            for i in 0..pixel_count {
                let base = i * channels;
                let (mut r, mut g, mut b, a) =
                    read_layout_f32(layout, |off| samples[base + off] as f32 * inv_scale);
                if premultiplied {
                    let u = unpremultiply_rgb([r, g, b], a);
                    r = u[0];
                    g = u[1];
                    b = u[2];
                }
                let out = scrgb_to_srgb_u8(r, g, b);
                let d = i * 4;
                rgba[d] = out[0];
                rgba[d + 1] = out[1];
                rgba[d + 2] = out[2];
                rgba[d + 3] = srgb_f32_to_u8(a);
            }
        }
        DecodedSamples::Rgb101010(samples) => {
            if samples.len() < pixel_count {
                return Err(format!(
                    "{file_name}: truncated JXR RGB101010 pixel buffer."
                ));
            }
            for i in 0..pixel_count {
                let word = samples[i];
                let r = ((word >> 20) & 0x3FF) as f32 / 1023.0;
                let g = ((word >> 10) & 0x3FF) as f32 / 1023.0;
                let b = (word & 0x3FF) as f32 / 1023.0;
                let d = i * 4;
                rgba[d] = srgb_f32_to_u8(r);
                rgba[d + 1] = srgb_f32_to_u8(g);
                rgba[d + 2] = srgb_f32_to_u8(b);
                rgba[d + 3] = 255;
            }
        }
        DecodedSamples::Rgbe(samples) => {
            if samples.len() < pixel_count {
                return Err(format!("{file_name}: truncated JXR RGBE pixel buffer."));
            }
            for i in 0..pixel_count {
                let word = samples[i];
                let r_m = (word & 0xFF) as f32;
                let g_m = ((word >> 8) & 0xFF) as f32;
                let b_m = ((word >> 16) & 0xFF) as f32;
                let exp = ((word >> 24) & 0xFF) as i32;
                let (r, g, b) = if exp == 0 {
                    (0.0, 0.0, 0.0)
                } else {
                    let scale = 2.0f32.powi(exp - 128 - 8);
                    (r_m * scale, g_m * scale, b_m * scale)
                };
                let out = scrgb_to_srgb_u8(r, g, b);
                let d = i * 4;
                rgba[d] = out[0];
                rgba[d + 1] = out[1];
                rgba[d + 2] = out[2];
                rgba[d + 3] = 255;
            }
        }
        _ => {
            return Err(format!(
                "{file_name}: unsupported JXR sample representation ({:?}).",
                decoded.format
            ));
        }
    }

    Ok((dec_w, dec_h, rgba))
}

fn jxr_pixel_format_for_sample(
    sample: jxr::SampleFormat,
    layout: jxr::ChannelLayout,
    file_name: &str,
) -> Result<jxr::PixelFormat, String> {
    use jxr::{PixelFormat, SampleFormat};
    match sample {
        SampleFormat::Unsigned { bits: 1..=8 } => Ok(PixelFormat::U8(layout)),
        SampleFormat::Unsigned { bits: 9..=16 } => Ok(PixelFormat::U16(layout)),
        SampleFormat::Signed { bits: 16 } | SampleFormat::FixedPoint { bits: 16, .. } => {
            Ok(PixelFormat::I16(layout))
        }
        SampleFormat::Signed { bits: 32 } | SampleFormat::FixedPoint { bits: 32, .. } => {
            Ok(PixelFormat::I32(layout))
        }
        SampleFormat::Float16 => Ok(PixelFormat::F16(layout)),
        SampleFormat::Float32 => Ok(PixelFormat::F32(layout)),
        other => Err(format!(
            "{file_name}: unsupported JXR sample format ({other:?})."
        )),
    }
}

#[inline]
fn read_u8_layout(samples: &[u8], base: usize, layout: jxr::ChannelLayout) -> (u8, u8, u8, u8) {
    use jxr::ChannelLayout;
    match layout {
        ChannelLayout::Rgb => (samples[base], samples[base + 1], samples[base + 2], 255),
        ChannelLayout::Rgbx => (samples[base], samples[base + 1], samples[base + 2], 255),
        ChannelLayout::Rgba => (
            samples[base],
            samples[base + 1],
            samples[base + 2],
            samples[base + 3],
        ),
        ChannelLayout::Bgr | ChannelLayout::Bgrx => {
            (samples[base + 2], samples[base + 1], samples[base], 255)
        }
        ChannelLayout::Bgra => (
            samples[base + 2],
            samples[base + 1],
            samples[base],
            samples[base + 3],
        ),
        ChannelLayout::Luma => {
            let g = samples[base];
            (g, g, g, 255)
        }
        ChannelLayout::LumaAlpha => {
            let g = samples[base];
            (g, g, g, samples[base + 1])
        }
        _ => (samples[base], samples[base], samples[base], 255),
    }
}

#[inline]
fn read_layout_f32(layout: jxr::ChannelLayout, get: impl Fn(usize) -> f32) -> (f32, f32, f32, f32) {
    use jxr::ChannelLayout;
    match layout {
        ChannelLayout::Rgb | ChannelLayout::Rgbx => (get(0), get(1), get(2), 1.0),
        ChannelLayout::Rgba => (get(0), get(1), get(2), get(3)),
        ChannelLayout::Bgr | ChannelLayout::Bgrx => (get(2), get(1), get(0), 1.0),
        ChannelLayout::Bgra => (get(2), get(1), get(0), get(3)),
        ChannelLayout::Luma => {
            let g = get(0);
            (g, g, g, 1.0)
        }
        ChannelLayout::LumaAlpha => {
            let g = get(0);
            (g, g, g, get(1))
        }
        _ => {
            let g = get(0);
            (g, g, g, 1.0)
        }
    }
}

/// Extracts the TIFF IFD0 `Orientation` tag (`0x0112`, values `1..=8`) from raw EXIF TIFF bytes.
/// Accepts bare TIFF bytes (`II\x2A\x00` / `MM\x00\x2A`), bytes prefixed with `"Exif\0\0"`, or
/// ISO/IEC 23008-12 HEIF EXIF blocks starting with a 4-byte big-endian `exif_tiff_header_offset`.
pub fn parse_exif_orientation(raw_exif: &[u8]) -> Option<u16> {
    let is_tiff_header = |s: &[u8]| {
        s.len() >= 8
            && matches!(
                &s[0..4],
                [0x49, 0x49, 0x2A, 0x00] | [0x4D, 0x4D, 0x00, 0x2A]
            )
    };
    let data = if is_tiff_header(raw_exif) {
        raw_exif
    } else if let Some(rest) = raw_exif.strip_prefix(b"Exif\0\0") {
        rest
    } else if raw_exif.len() >= 12 {
        let offset =
            u32::from_be_bytes([raw_exif[0], raw_exif[1], raw_exif[2], raw_exif[3]]) as usize;
        let start = 4usize.checked_add(offset)?;
        raw_exif.get(start..)?
    } else {
        return None;
    };
    if data.len() < 8 {
        return None;
    }
    let little_endian = match &data[0..4] {
        [0x49, 0x49, 0x2A, 0x00] => true,
        [0x4D, 0x4D, 0x00, 0x2A] => false,
        _ => return None,
    };
    let read_u16 = |offset: usize| -> Option<u16> {
        let bytes: [u8; 2] = data.get(offset..offset + 2)?.try_into().ok()?;
        Some(if little_endian {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let read_u32 = |offset: usize| -> Option<u32> {
        let bytes: [u8; 4] = data.get(offset..offset + 4)?.try_into().ok()?;
        Some(if little_endian {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    };

    let ifd0 = read_u32(4)? as usize;
    let count = read_u16(ifd0)? as usize;
    let entries_start = ifd0.checked_add(2)?;
    for idx in 0..count {
        let entry = entries_start.checked_add(idx.checked_mul(12)?)?;
        if entry.checked_add(12)? > data.len() {
            break;
        }
        let tag = read_u16(entry)?;
        if tag == 0x0112 {
            let field_type = read_u16(entry + 2)?;
            let value_count = read_u32(entry + 4)?;
            // TIFF SHORT (type 3) with count >= 1 stores its value inline at entry + 8.
            if field_type == 3 && value_count >= 1 {
                let orientation = read_u16(entry + 8)?;
                if (1..=8).contains(&orientation) {
                    return Some(orientation);
                }
            }
            return None;
        }
    }
    None
}

/// Applies an EXIF/TIFF orientation (`1..=8`) to an interleaved `RGBA8` buffer.
/// Orientation `1` (or any unrecognized value) is a zero-copy no-op.
pub fn apply_exif_orientation(
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    orientation: u16,
) -> (u32, u32, Vec<u8>) {
    if orientation <= 1 || orientation > 8 || width == 0 || height == 0 {
        return (width, height, rgba);
    }
    let w = width as usize;
    let h = height as usize;
    if rgba.len() < w.saturating_mul(h).saturating_mul(4) {
        return (width, height, rgba);
    }
    let (dst_w, dst_h) = if matches!(orientation, 5..=8) {
        (h, w)
    } else {
        (w, h)
    };
    let mut out = vec![0u8; dst_w * dst_h * 4];

    for dy in 0..dst_h {
        for dx in 0..dst_w {
            let (sx, sy) = match orientation {
                2 => (w - 1 - dx, dy),
                3 => (w - 1 - dx, h - 1 - dy),
                4 => (dx, h - 1 - dy),
                5 => (dy, dx),
                6 => (dy, h - 1 - dx),
                7 => (w - 1 - dy, h - 1 - dx),
                8 => (w - 1 - dy, dx),
                _ => (dx, dy),
            };
            let src_idx = (sy * w + sx) * 4;
            let dst_idx = (dy * dst_w + dx) * 4;
            out[dst_idx..dst_idx + 4].copy_from_slice(&rgba[src_idx..src_idx + 4]);
        }
    }
    (dst_w as u32, dst_h as u32, out)
}

fn decode_heic_image(path: &Path, file_name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    use heic::{DecoderConfig, ImageInfo, Limits, PixelLayout};

    let bytes = std::fs::read(path)
        .map_err(|err| format!("{file_name}: could not read HEIC/HEIF file ({err})."))?;

    let info = ImageInfo::from_bytes(&bytes)
        .map_err(|err| format!("{file_name}: could not parse HEIC/HEIF header ({err})."))?;
    validate_dimensions(file_name, info.width, info.height)?;

    // Per ISO/IEC 23008-12 §6.5.10, container `irot`/`imir` properties are authoritative and
    // applied natively by `heic`. Only fall back to EXIF Orientation if the container defines no
    // rotation/mirror transforms of its own, preventing double-rotation on phone photos.
    let has_orient_transform = |item: &heic::heif::Item| {
        item.transforms.iter().any(|t| {
            matches!(
                t,
                heic::heif::Transform::Rotation(_) | heic::heif::Transform::Mirror(_)
            )
        })
    };
    let has_container_orientation = heic::heif::parse(&bytes, &heic::Unstoppable)
        .ok()
        .is_some_and(|c| {
            c.primary_item().is_some_and(|primary| {
                if has_orient_transform(&primary) {
                    return true;
                }
                if primary.item_type == heic::heif::ItemType::Tmap {
                    let refs = c.get_item_references(primary.id, heic::heif::FourCC::DIMG);
                    return refs
                        .first()
                        .and_then(|&id| c.get_item(id))
                        .is_some_and(|base| has_orient_transform(&base));
                }
                false
            })
        });
    let fallback_exif_orientation = if has_container_orientation {
        1
    } else {
        info.exif
            .as_deref()
            .and_then(parse_exif_orientation)
            .unwrap_or(1)
    };

    let mut limits = Limits::default();
    limits.max_width = Some(u64::from(MAX_DIMENSION));
    limits.max_height = Some(u64::from(MAX_DIMENSION));
    limits.max_pixels = Some(MAX_PIXELS);
    limits.max_memory_bytes = Some(2 * 1024 * 1024 * 1024);

    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);

    let info_cp = info.color_primaries;
    let info_tc = info.transfer_characteristics;
    let info_is_hdr = matches!(info_tc, 8 | 16 | 18);
    let info_needs_primaries = matches!(info_cp, 9 | 11 | 12);
    let needs_high_precision = info.bit_depth > 8 || info_is_hdr || info_needs_primaries;

    let (width, height, rgba) = if !needs_high_precision {
        let output = DecoderConfig::new()
            .decode_request(&bytes)
            .with_output_layout(PixelLayout::Rgba8)
            .with_limits(&limits)
            .with_max_threads(threads)
            .with_apply_orientation(true)
            .decode()
            .map_err(|err| format!("{file_name}: could not decode HEIC/HEIF image ({err})."))?;
        drop(bytes);
        validate_dimensions(file_name, output.width, output.height)?;
        (output.width, output.height, output.data)
    } else {
        let frame = DecoderConfig::new()
            .decode_request(&bytes)
            .with_limits(&limits)
            .with_max_threads(threads)
            .with_apply_orientation(true)
            .decode_yuv()
            .map_err(|err| format!("{file_name}: could not decode HEIC/HEIF image ({err})."))?;
        drop(bytes);

        let width = frame.cropped_width();
        let height = frame.cropped_height();
        validate_dimensions(file_name, width, height)?;

        // Container `colr nclx` takes precedence over codec VUI when specified (not 0 or 2).
        let cp = if info_cp != 0 && info_cp != 2 {
            info_cp
        } else {
            u16::from(frame.color_primaries)
        };
        let tc = if info_tc != 0 && info_tc != 2 {
            info_tc
        } else {
            u16::from(frame.transfer_characteristics)
        };

        let is_pq = tc == 16;
        let is_hlg = tc == 18;
        let is_linear = tc == 8;
        let is_bt2020 = cp == 9;
        let is_p3 = cp == 11 || cp == 12;
        let needs_primaries = is_bt2020 || is_p3;

        let rgba16 = frame
            .to_rgba16()
            .map_err(|err| format!("{file_name}: could not convert HEIC/HEIF frame ({err})."))?;
        drop(frame);

        let pixel_count = (width as usize) * (height as usize);
        if rgba16.len() < pixel_count * 4 {
            return Err(format!("{file_name}: truncated HEIC/HEIF pixel buffer."));
        }

        let mut rgba = vec![0u8; pixel_count * 4];
        const INV_U16: f32 = 1.0 / 65535.0;
        for (px_idx, dst) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let base = px_idx * 4;
            let r = rgba16[base] as f32 * INV_U16;
            let g = rgba16[base + 1] as f32 * INV_U16;
            let b = rgba16[base + 2] as f32 * INV_U16;
            let a = rgba16[base + 3] as f32 * INV_U16;

            let out_rgb = if is_pq {
                let mut lin = [pq_to_nits(r), pq_to_nits(g), pq_to_nits(b)];
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                tonemap_hdr_linear_to_srgb_u8(
                    lin[0] / SDR_REFERENCE_WHITE_NITS,
                    lin[1] / SDR_REFERENCE_WHITE_NITS,
                    lin[2] / SDR_REFERENCE_WHITE_NITS,
                )
            } else if is_hlg {
                let mut lin = hlg_to_nits_rgb(r, g, b, is_bt2020);
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                tonemap_hdr_linear_to_srgb_u8(
                    lin[0] / SDR_REFERENCE_WHITE_NITS,
                    lin[1] / SDR_REFERENCE_WHITE_NITS,
                    lin[2] / SDR_REFERENCE_WHITE_NITS,
                )
            } else if is_linear {
                let mut lin = [r, g, b];
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                if lin[0].max(lin[1]).max(lin[2]) > 1.01 {
                    tonemap_hdr_linear_to_srgb_u8(lin[0], lin[1], lin[2])
                } else {
                    linear_sdr_to_srgb_u8(lin[0], lin[1], lin[2])
                }
            } else if needs_primaries {
                let mut lin = [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b)];
                if is_bt2020 {
                    lin = bt2020_to_rec709(lin[0], lin[1], lin[2]);
                } else if is_p3 {
                    lin = display_p3_to_rec709(lin[0], lin[1], lin[2]);
                }
                linear_sdr_to_srgb_u8(lin[0], lin[1], lin[2])
            } else {
                [srgb_f32_to_u8(r), srgb_f32_to_u8(g), srgb_f32_to_u8(b)]
            };

            dst[0] = out_rgb[0];
            dst[1] = out_rgb[1];
            dst[2] = out_rgb[2];
            dst[3] = srgb_f32_to_u8(a);
        }
        (width, height, rgba)
    };

    let (final_w, final_h, final_rgba) =
        apply_exif_orientation(width, height, rgba, fallback_exif_orientation);
    validate_dimensions(file_name, final_w, final_h)?;
    Ok((final_w, final_h, final_rgba))
}

fn decode_tiff_image(path: &Path, file_name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    use std::io::BufReader;
    use tiff::decoder::{Decoder, DecodingResult, Limits};
    use tiff::tags::Tag;
    use tiff::ColorType;

    let file = std::fs::File::open(path)
        .map_err(|err| format!("{file_name}: could not open TIFF file ({err})."))?;
    let mut limits = Limits::default();
    limits.decoding_buffer_size = (MAX_PIXELS as usize).saturating_mul(4 * 8);
    limits.ifd_value_size = 16 * 1024 * 1024;
    limits.intermediate_buffer_size = 512 * 1024 * 1024;

    let mut decoder = Decoder::new(BufReader::new(file))
        .map_err(|err| format!("{file_name}: could not parse TIFF header ({err})."))?
        .with_limits(limits);

    let (width, height) = decoder
        .dimensions()
        .map_err(|err| format!("{file_name}: could not read TIFF dimensions ({err})."))?;
    validate_dimensions(file_name, width, height)?;

    let color_type = decoder
        .colortype()
        .map_err(|err| format!("{file_name}: unsupported TIFF color format ({err})."))?;

    let orientation = decoder
        .get_tag_u32(Tag::Orientation)
        .ok()
        .and_then(|v| u16::try_from(v).ok())
        .filter(|&v| (1..=8).contains(&v))
        .unwrap_or(1);

    // TIFF 6.0 ExtraSamples: 1 = Associated (premultiplied) alpha, 2 = Unassociated alpha.
    let premultiplied_alpha = decoder
        .get_tag_u32_vec(Tag::ExtraSamples)
        .ok()
        .and_then(|v| v.first().copied())
        == Some(1);

    let color_map = if matches!(color_type, ColorType::Palette(_)) {
        Some(
            decoder
                .get_tag_u16_vec(Tag::ColorMap)
                .map_err(|err| format!("{file_name}: missing TIFF palette ColorMap ({err})."))?,
        )
    } else {
        None
    };

    let decoded = decoder
        .read_image()
        .map_err(|err| format!("{file_name}: could not decode TIFF image ({err})."))?;

    let pixel_count = (width as usize) * (height as usize);
    let mut rgba = vec![0u8; pixel_count * 4];

    if let Some(cmap) = color_map {
        let entries = cmap.len() / 3;
        if entries == 0 {
            return Err(format!("{file_name}: empty TIFF palette ColorMap."));
        }
        let lookup = |idx: usize| -> [u8; 4] {
            let i = idx.min(entries - 1);
            let r = ((u32::from(cmap[i]) * 255 + 32767) / 65535) as u8;
            let g = ((u32::from(cmap[entries + i]) * 255 + 32767) / 65535) as u8;
            let b = ((u32::from(cmap[entries * 2 + i]) * 255 + 32767) / 65535) as u8;
            [r, g, b, 255]
        };
        match decoded {
            DecodingResult::U8(buf) => {
                if buf.len() < pixel_count {
                    return Err(format!("{file_name}: truncated TIFF palette pixel buffer."));
                }
                for (px, dst) in buf[..pixel_count]
                    .iter()
                    .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
                {
                    *dst = lookup(usize::from(*px));
                }
            }
            DecodingResult::U16(buf) => {
                if buf.len() < pixel_count {
                    return Err(format!("{file_name}: truncated TIFF palette pixel buffer."));
                }
                for (px, dst) in buf[..pixel_count]
                    .iter()
                    .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
                {
                    *dst = lookup(usize::from(*px));
                }
            }
            _ => {
                return Err(format!(
                    "{file_name}: unsupported TIFF palette sample type."
                ));
            }
        }
        let (final_w, final_h, final_rgba) =
            apply_exif_orientation(width, height, rgba, orientation);
        validate_dimensions(file_name, final_w, final_h)?;
        return Ok((final_w, final_h, final_rgba));
    }

    let channels = color_type.num_samples() as usize;
    if channels == 0 {
        return Err(format!("{file_name}: TIFF image has zero channels."));
    }
    let expected_samples = pixel_count
        .checked_mul(channels)
        .ok_or_else(|| format!("{file_name}: TIFF sample count overflow."))?;

    let is_float = matches!(
        decoded,
        DecodingResult::F16(_) | DecodingResult::F32(_) | DecodingResult::F64(_)
    );

    let read_tiff_pixel = |get: &dyn Fn(usize) -> f32| -> (f32, f32, f32, f32) {
        match color_type {
            ColorType::Gray(_) => {
                let g = get(0);
                (g, g, g, 1.0)
            }
            ColorType::GrayA(_) => {
                let g = get(0);
                (g, g, g, get(1))
            }
            ColorType::RGB(_) => (get(0), get(1), get(2), 1.0),
            ColorType::RGBA(_) => (get(0), get(1), get(2), get(3)),
            ColorType::CMYK(_) => {
                let c = get(0).clamp(0.0, 1.0);
                let m = get(1).clamp(0.0, 1.0);
                let y = get(2).clamp(0.0, 1.0);
                let k = get(3).clamp(0.0, 1.0);
                let inv_k = 1.0 - k;
                ((1.0 - c) * inv_k, (1.0 - m) * inv_k, (1.0 - y) * inv_k, 1.0)
            }
            ColorType::CMYKA(_) => {
                let c = get(0).clamp(0.0, 1.0);
                let m = get(1).clamp(0.0, 1.0);
                let y = get(2).clamp(0.0, 1.0);
                let k = get(3).clamp(0.0, 1.0);
                let a = get(4);
                let inv_k = 1.0 - k;
                ((1.0 - c) * inv_k, (1.0 - m) * inv_k, (1.0 - y) * inv_k, a)
            }
            ColorType::YCbCr(_) => {
                let y = get(0);
                let cb = get(1) - 0.5;
                let cr = get(2) - 0.5;
                let r = y + 1.402 * cr;
                let g = y - 0.344_136 * cb - 0.714_136 * cr;
                let b = y + 1.772 * cb;
                (r, g, b, 1.0)
            }
            ColorType::Multiband { num_samples, .. } => match num_samples {
                1 => {
                    let g = get(0);
                    (g, g, g, 1.0)
                }
                2 => {
                    let g = get(0);
                    (g, g, g, get(1))
                }
                3 => (get(0), get(1), get(2), 1.0),
                _ => (get(0), get(1), get(2), get(3)),
            },
            _ => (get(0), get(0), get(0), 1.0),
        }
    };

    if matches!(color_type, ColorType::Lab(_)) {
        return Err(format!(
            "{file_name}: CIE L*a*b* TIFF color space is not supported."
        ));
    }

    // Fast path for standard 8-bit SDR RGB/RGBA/Gray/GrayA without associated alpha.
    if let DecodingResult::U8(ref buf) = decoded {
        let bit_depth = color_type.bit_depth();
        if buf.len() < expected_samples {
            return Err(format!("{file_name}: truncated TIFF U8 pixel buffer."));
        }
        if bit_depth == 8 && !premultiplied_alpha {
            match color_type {
                ColorType::RGBA(8) => {
                    rgba.copy_from_slice(&buf[..pixel_count * 4]);
                    let (fw, fh, fr) = apply_exif_orientation(width, height, rgba, orientation);
                    validate_dimensions(file_name, fw, fh)?;
                    return Ok((fw, fh, fr));
                }
                ColorType::RGB(8) => {
                    for (src, dst) in buf[..pixel_count * 3]
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
                    {
                        *dst = [src[0], src[1], src[2], 255];
                    }
                    let (fw, fh, fr) = apply_exif_orientation(width, height, rgba, orientation);
                    validate_dimensions(file_name, fw, fh)?;
                    return Ok((fw, fh, fr));
                }
                ColorType::Gray(8) => {
                    for (&g, dst) in buf[..pixel_count]
                        .iter()
                        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
                    {
                        *dst = [g, g, g, 255];
                    }
                    let (fw, fh, fr) = apply_exif_orientation(width, height, rgba, orientation);
                    validate_dimensions(file_name, fw, fh)?;
                    return Ok((fw, fh, fr));
                }
                ColorType::GrayA(8) => {
                    for (src, dst) in buf[..pixel_count * 2]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
                    {
                        *dst = [src[0], src[0], src[0], src[1]];
                    }
                    let (fw, fh, fr) = apply_exif_orientation(width, height, rgba, orientation);
                    validate_dimensions(file_name, fw, fh)?;
                    return Ok((fw, fh, fr));
                }
                _ => {}
            }
        }
    }

    let sample_at: Box<dyn Fn(usize) -> f32> = match decoded {
        DecodingResult::U8(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF U8 pixel buffer."));
            }
            let bits = color_type.bit_depth().clamp(1, 8);
            let inv = 1.0 / (((1u32 << bits) - 1) as f32);
            Box::new(move |idx| buf[idx] as f32 * inv)
        }
        DecodingResult::U16(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF U16 pixel buffer."));
            }
            let bits = color_type.bit_depth().clamp(1, 16);
            let inv = 1.0 / (((1u32 << bits) - 1) as f32);
            Box::new(move |idx| buf[idx] as f32 * inv)
        }
        DecodingResult::U32(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF U32 pixel buffer."));
            }
            let inv = 1.0 / (u32::MAX as f64);
            Box::new(move |idx| (buf[idx] as f64 * inv) as f32)
        }
        DecodingResult::U64(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF U64 pixel buffer."));
            }
            let inv = 1.0 / (u64::MAX as f64);
            Box::new(move |idx| (buf[idx] as f64 * inv) as f32)
        }
        DecodingResult::I8(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF I8 pixel buffer."));
            }
            Box::new(move |idx| (buf[idx].max(0) as f32) / (i8::MAX as f32))
        }
        DecodingResult::I16(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF I16 pixel buffer."));
            }
            Box::new(move |idx| (buf[idx].max(0) as f32) / (i16::MAX as f32))
        }
        DecodingResult::I32(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF I32 pixel buffer."));
            }
            Box::new(move |idx| (buf[idx].max(0) as f64 / i32::MAX as f64) as f32)
        }
        DecodingResult::I64(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF I64 pixel buffer."));
            }
            Box::new(move |idx| (buf[idx].max(0) as f64 / i64::MAX as f64) as f32)
        }
        DecodingResult::F16(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF F16 pixel buffer."));
            }
            Box::new(move |idx| sanitize_f32(buf[idx].to_f32()))
        }
        DecodingResult::F32(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF F32 pixel buffer."));
            }
            Box::new(move |idx| sanitize_f32(buf[idx]))
        }
        DecodingResult::F64(buf) => {
            if buf.len() < expected_samples {
                return Err(format!("{file_name}: truncated TIFF F64 pixel buffer."));
            }
            Box::new(move |idx| sanitize_f32(buf[idx] as f32))
        }
    };

    // Detect whether a floating-point TIFF contains HDR highlights (> 1.01 linear).
    let float_is_hdr = if is_float {
        let mut has_hdr = false;
        for px in 0..pixel_count {
            let base = px * channels;
            let (mut r, mut g, mut b, a) = read_tiff_pixel(&|c| sample_at(base + c));
            if premultiplied_alpha {
                let u = unpremultiply_rgb([r, g, b], a);
                r = u[0];
                g = u[1];
                b = u[2];
            }
            if r.max(g).max(b) > 1.01 {
                has_hdr = true;
                break;
            }
        }
        has_hdr
    } else {
        false
    };

    for (px, dst) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let base = px * channels;
        let (mut r, mut g, mut b, a) = read_tiff_pixel(&|c| sample_at(base + c));
        if premultiplied_alpha {
            let u = unpremultiply_rgb([r, g, b], a);
            r = u[0];
            g = u[1];
            b = u[2];
        }
        let out_rgb = if is_float {
            if float_is_hdr {
                tonemap_hdr_linear_to_srgb_u8(r, g, b)
            } else {
                linear_sdr_to_srgb_u8(r, g, b)
            }
        } else {
            [srgb_f32_to_u8(r), srgb_f32_to_u8(g), srgb_f32_to_u8(b)]
        };
        dst[0] = out_rgb[0];
        dst[1] = out_rgb[1];
        dst[2] = out_rgb[2];
        dst[3] = srgb_f32_to_u8(a);
    }

    let (final_w, final_h, final_rgba) = apply_exif_orientation(width, height, rgba, orientation);
    validate_dimensions(file_name, final_w, final_h)?;
    Ok((final_w, final_h, final_rgba))
}

/// Fast box-sampled thumbnail generator directly from the decoded RGBA buffer
/// without duplicating the full-resolution image.
pub fn build_thumbnail(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    max_w: u32,
    max_h: u32,
) -> ThumbnailData {
    let scale = (max_w as f64 / src_w.max(1) as f64)
        .min(max_h as f64 / src_h.max(1) as f64)
        .min(1.0);
    let dst_w = ((src_w as f64 * scale).round() as u32).max(1);
    let dst_h = ((src_h as f64 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];

    for dy in 0..dst_h {
        let sy0 = ((dy as u64 * src_h as u64) / dst_h as u64) as u32;
        let sy1 = ((((dy + 1) as u64 * src_h as u64) / dst_h as u64) as u32)
            .max(sy0 + 1)
            .min(src_h);
        // Cap samples per axis to 4 so even 8K thumbnails build in <1ms.
        let y_step = ((sy1 - sy0) / 4).max(1);
        for dx in 0..dst_w {
            let sx0 = ((dx as u64 * src_w as u64) / dst_w as u64) as u32;
            let sx1 = ((((dx + 1) as u64 * src_w as u64) / dst_w as u64) as u32)
                .max(sx0 + 1)
                .min(src_w);
            let x_step = ((sx1 - sx0) / 4).max(1);

            let (mut r, mut g, mut b, mut a, mut count) = (0u64, 0u64, 0u64, 0u64, 0u64);
            let mut sy = sy0;
            while sy < sy1 {
                let mut sx = sx0;
                while sx < sx1 {
                    let idx = ((sy as usize * src_w as usize + sx as usize) * 4) as usize;
                    r += src_rgba[idx] as u64;
                    g += src_rgba[idx + 1] as u64;
                    b += src_rgba[idx + 2] as u64;
                    a += src_rgba[idx + 3] as u64;
                    count += 1;
                    sx += x_step;
                }
                sy += y_step;
            }
            let dst_idx = ((dy * dst_w + dx) * 4) as usize;
            let div = count.max(1);
            out[dst_idx] = (r / div) as u8;
            out[dst_idx + 1] = (g / div) as u8;
            out[dst_idx + 2] = (b / div) as u8;
            out[dst_idx + 3] = (a / div) as u8;
        }
    }

    ThumbnailData {
        width: dst_w,
        height: dst_h,
        rgba: out,
    }
}

/// Spawns a single persistent background worker thread for non-blocking image decoding.
/// Decoded images stream back through a bounded channel (`cap = 2`) so loading up to 20 large
/// screenshots never accumulates 20 uncompressed full-resolution RGBA buffers in CPU RAM at once.
pub struct BackgroundLoader {
    tx: Sender<LoadRequest>,
    rx: Receiver<LoadEvent>,
}

impl BackgroundLoader {
    pub fn spawn(repaint: impl Fn() + Send + 'static) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<LoadRequest>();
        let (res_tx, res_rx) = mpsc::sync_channel::<LoadEvent>(2);

        std::thread::Builder::new()
            .name("image-decoder".to_string())
            .spawn(move || {
                while let Ok(req) = req_rx.recv() {
                    let batch_id = req.batch_id;
                    let mut receiver_closed = false;

                    let result = match &req.action {
                        LoadAction::RestoreSession(entries) => {
                            for entry in entries {
                                if let Ok(img) = decode_image_from_path(&entry.path, Some(entry)) {
                                    if res_tx
                                        .send(LoadEvent::ImageDecoded {
                                            batch_id,
                                            image: img,
                                        })
                                        .is_err()
                                    {
                                        receiver_closed = true;
                                        break;
                                    }
                                    repaint();
                                }
                            }
                            Ok(())
                        }
                        LoadAction::ImportComparison(entries) => {
                            for entry in entries {
                                match decode_image_from_path(&entry.path, Some(entry)) {
                                    Ok(img) => {
                                        if res_tx
                                            .send(LoadEvent::ImageDecoded {
                                                batch_id,
                                                image: img,
                                            })
                                            .is_err()
                                        {
                                            receiver_closed = true;
                                            break;
                                        }
                                        repaint();
                                    }
                                    Err(error) => {
                                        if res_tx
                                            .send(LoadEvent::ImageSkipped {
                                                batch_id,
                                                path: entry.path.clone(),
                                                error,
                                            })
                                            .is_err()
                                        {
                                            receiver_closed = true;
                                            break;
                                        }
                                        repaint();
                                    }
                                }
                            }
                            Ok(())
                        }
                        LoadAction::ReloadTexture(entry) => {
                            match decode_image_from_path(&entry.path, Some(entry)) {
                                Ok(img) => {
                                    if res_tx
                                        .send(LoadEvent::ImageDecoded {
                                            batch_id,
                                            image: img,
                                        })
                                        .is_err()
                                    {
                                        receiver_closed = true;
                                    } else {
                                        repaint();
                                    }
                                    Ok(())
                                }
                                Err(err) => Err(err),
                            }
                        }
                        _ => {
                            let mut first_err: Option<String> = None;
                            for path in &req.paths {
                                match decode_image_from_path(path, None) {
                                    Ok(img) => {
                                        if res_tx
                                            .send(LoadEvent::ImageDecoded {
                                                batch_id,
                                                image: img,
                                            })
                                            .is_err()
                                        {
                                            receiver_closed = true;
                                            break;
                                        }
                                        repaint();
                                    }
                                    Err(err) => {
                                        first_err = Some(err);
                                        break;
                                    }
                                }
                            }
                            match first_err {
                                Some(err) => Err(err),
                                None => Ok(()),
                            }
                        }
                    };

                    if receiver_closed {
                        break;
                    }
                    if res_tx
                        .send(LoadEvent::BatchFinished {
                            batch_id,
                            action: req.action,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                    repaint();
                }
            })
            .expect("failed to spawn image decoder thread");

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn submit(&self, request: LoadRequest) {
        let _ = self.tx.send(request);
    }

    pub fn poll(&self) -> Option<LoadEvent> {
        self.rx.try_recv().ok()
    }
}

/// Programmatically rasterizes the Upscale Compare brand icon (matching `public/favicon.svg`)
/// into a 64x64 RGBA buffer for the native Windows window & taskbar icon.
pub fn generate_brand_icon_rgba() -> (Vec<u8>, u32, u32) {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let bg = [0x10u8, 0x11, 0x14, 0xff];
    let accent = [0xa8u8, 0xdf, 0x82, 0xff];

    let radius = 16.0f32;
    let half = size as f32 / 2.0;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            // Rounded square SDF
            let qx = (px - half).abs() - (half - radius);
            let qy = (py - half).abs() - (half - radius);
            let outside = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - radius;
            if outside > 0.5 {
                continue;
            }
            let alpha = (0.5 - outside).clamp(0.0, 1.0);
            let idx = ((y * size + x) * 4) as usize;

            // Map to 0..40 SVG viewBox coordinates
            let vx = px * 40.0 / size as f32;
            let vy = py * 40.0 / size as f32;

            // Outer frame stroke: rect (10,10)-(30,30) stroke-width 2
            let on_h_edge =
                (vx >= 9.0 && vx <= 31.0) && ((vy - 10.0).abs() <= 1.1 || (vy - 30.0).abs() <= 1.1);
            let on_v_edge =
                (vy >= 9.0 && vy <= 31.0) && ((vx - 10.0).abs() <= 1.1 || (vx - 30.0).abs() <= 1.1);
            // Center vertical divider: x=20, y=7..33, stroke-width 2
            let on_divider = (vx - 20.0).abs() <= 1.1 && (vy >= 7.0 && vy <= 33.0);

            let color = if on_h_edge || on_v_edge || on_divider {
                accent
            } else {
                bg
            };
            rgba[idx] = color[0];
            rgba[idx + 1] = color[1];
            rgba[idx + 2] = color[2];
            rgba[idx + 3] = (color[3] as f32 * alpha).round() as u8;
        }
    }
    (rgba, size, size)
}
