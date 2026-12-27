use crate::model::{
    sanitize_text, ComparisonMetadata, ImageEntry, ImageFormatKind, ImageMetadata, MAX_LABEL_CHARS,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const EMBEDDED_METADATA_FORMAT: &str = "upscale-compare-image-metadata";
pub const EMBEDDED_METADATA_VERSION: u32 = 1;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const PNG_ITXT_KEYWORD: &[u8] = b"UpscaleCompare";
const JPEG_APP1_PREFIX: &[u8] = b"UpscaleCompare\0";
const WEBP_CHUNK_FOURCC: [u8; 4] = *b"USCM";
const MAX_EMBEDDED_JSON_BYTES: usize = 60_000;
const MAX_EXPORT_STEM_CHARS: usize = 120;

/// Versioned Upscale Compare metadata embedded losslessly inside PNG (`iTXt`), JPEG (`APP1`),
/// and WebP (`VP8X` + `USCM` RIFF chunk) containers without re-encoding image pixels.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EmbeddedImageMetadata {
    pub format: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub technology: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub input: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preset: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rendering_resolution: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub game: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gpu: String,
}

/// Session-level fields (`Game title`, `GPU / hardware`) extracted from an image's embedded
/// Upscale Compare metadata on open.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EmbeddedSessionMetadata {
    pub game: String,
    pub gpu: String,
}

impl EmbeddedSessionMetadata {
    pub fn is_empty(&self) -> bool {
        self.game.is_empty() && self.gpu.is_empty()
    }
}

/// Resolves the effective game title for an image: prefers the per-image `metadata.game` and
/// falls back to the session-level `comparison.game`.
pub fn effective_game_title(entry: &ImageEntry, comparison: &ComparisonMetadata) -> String {
    let per_image = sanitize_text(&entry.metadata.game, 120);
    if !per_image.is_empty() {
        per_image
    } else {
        sanitize_text(&comparison.game, 120)
    }
}

impl EmbeddedImageMetadata {
    pub fn from_entry(entry: &ImageEntry, comparison: &ComparisonMetadata) -> Self {
        Self {
            format: EMBEDDED_METADATA_FORMAT.to_string(),
            version: EMBEDDED_METADATA_VERSION,
            label: sanitize_text(entry.display_label(), MAX_LABEL_CHARS),
            technology: sanitize_text(&entry.metadata.technology, 80),
            input: sanitize_text(&entry.metadata.input, 80),
            preset: sanitize_text(&entry.metadata.preset, 80),
            rendering_resolution: sanitize_text(&entry.metadata.rendering_resolution, 80),
            game: effective_game_title(entry, comparison),
            gpu: sanitize_text(&comparison.gpu, 160),
        }
    }

    pub fn sanitized(self) -> Self {
        Self {
            format: EMBEDDED_METADATA_FORMAT.to_string(),
            version: EMBEDDED_METADATA_VERSION,
            label: sanitize_text(&self.label, MAX_LABEL_CHARS),
            technology: sanitize_text(&self.technology, 80),
            input: sanitize_text(&self.input, 80),
            preset: sanitize_text(&self.preset, 80),
            rendering_resolution: sanitize_text(&self.rendering_resolution, 80),
            game: sanitize_text(&self.game, 120),
            gpu: sanitize_text(&self.gpu, 160),
        }
    }

    pub fn to_image_metadata(&self) -> ImageMetadata {
        ImageMetadata {
            game: sanitize_text(&self.game, 120),
            technology: sanitize_text(&self.technology, 80),
            input: sanitize_text(&self.input, 80),
            preset: sanitize_text(&self.preset, 80),
            rendering_resolution: sanitize_text(&self.rendering_resolution, 80),
        }
    }

    pub fn to_session_metadata(&self) -> Option<EmbeddedSessionMetadata> {
        let session = EmbeddedSessionMetadata {
            game: sanitize_text(&self.game, 120),
            gpu: sanitize_text(&self.gpu, 160),
        };
        if session.is_empty() {
            None
        } else {
            Some(session)
        }
    }
}

/// Returns `true` for container formats where Upscale Compare can inject/replace its metadata
/// chunk losslessly without re-encoding or altering pixel data.
pub fn format_supports_lossless_metadata(format: ImageFormatKind) -> bool {
    matches!(
        format,
        ImageFormatKind::Png | ImageFormatKind::Jpeg | ImageFormatKind::WebP
    )
}

/// Populates empty session-level `Game title` (when all non-empty embedded games in the batch
/// agree unambiguously) and `GPU / hardware` fields from loaded images' embedded metadata without
/// overwriting values already filled by the user.
pub fn maybe_populate_session_metadata(
    target: &mut ComparisonMetadata,
    embedded: &[EmbeddedSessionMetadata],
) -> bool {
    let mut changed = false;

    if target.game.trim().is_empty() {
        let mut unique_game: Option<String> = None;
        let mut ambiguous = false;
        for item in embedded {
            let g = sanitize_text(&item.game, 120);
            if g.is_empty() {
                continue;
            }
            match &unique_game {
                None => unique_game = Some(g),
                Some(existing) if existing.eq_ignore_ascii_case(&g) => {}
                Some(_) => {
                    ambiguous = true;
                    break;
                }
            }
        }
        if !ambiguous {
            if let Some(game) = unique_game {
                target.game = game;
                changed = true;
            }
        }
    }

    if target.gpu.trim().is_empty() {
        for item in embedded {
            let gpu = sanitize_text(&item.gpu, 160);
            if !gpu.is_empty() {
                target.gpu = gpu;
                changed = true;
                break;
            }
        }
    }

    changed
}

/// Losslessly embeds `meta` into `original_bytes` without re-encoding pixel data.
/// Returns `Ok(Some(bytes))` for PNG, JPEG, and WebP, or `Ok(None)` for formats without safe
/// lossless metadata injection.
pub fn embed_metadata_bytes(
    format: ImageFormatKind,
    original_bytes: &[u8],
    meta: &EmbeddedImageMetadata,
) -> Result<Option<Vec<u8>>, String> {
    if !format_supports_lossless_metadata(format) {
        return Ok(None);
    }
    let clean = meta.clone().sanitized();
    let payload = serde_json::to_vec(&clean)
        .map_err(|err| format!("Failed to serialize embedded metadata: {err}"))?;
    if payload.len() > MAX_EMBEDDED_JSON_BYTES {
        return Err("Embedded metadata payload exceeds maximum chunk size.".to_string());
    }

    let out = match format {
        ImageFormatKind::Png => embed_png_itxt(original_bytes, &payload)?,
        ImageFormatKind::Jpeg => embed_jpeg_app1(original_bytes, &payload)?,
        ImageFormatKind::WebP => embed_webp_chunk(original_bytes, &payload)?,
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// Extracts Upscale Compare metadata from raw container bytes if present and valid.
pub fn extract_metadata_from_bytes(
    format: ImageFormatKind,
    bytes: &[u8],
) -> Option<EmbeddedImageMetadata> {
    let json_bytes = match format {
        ImageFormatKind::Png => extract_png_itxt(bytes)?,
        ImageFormatKind::Jpeg => extract_jpeg_app1(bytes)?,
        ImageFormatKind::WebP => extract_webp_chunk(bytes)?,
        _ => return None,
    };
    parse_payload_json(json_bytes)
}

/// Read-only helper that extracts Upscale Compare metadata directly from `path` for supported
/// formats (`PNG`, `JPEG`, `WebP`). Returns `None` for other formats or if no metadata is present.
pub fn extract_metadata_from_path(
    path: &Path,
    format: ImageFormatKind,
) -> Option<EmbeddedImageMetadata> {
    if !format_supports_lossless_metadata(format) {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    extract_metadata_from_bytes(format, &bytes)
}

fn parse_payload_json(json_bytes: &[u8]) -> Option<EmbeddedImageMetadata> {
    if json_bytes.is_empty() || json_bytes.len() > MAX_EMBEDDED_JSON_BYTES {
        return None;
    }
    let parsed: EmbeddedImageMetadata = serde_json::from_slice(json_bytes).ok()?;
    if parsed.format != EMBEDDED_METADATA_FORMAT || parsed.version != EMBEDDED_METADATA_VERSION {
        return None;
    }
    Some(parsed.sanitized())
}

// ---------------------------------------------------------------------------
// PNG (`iTXt` chunk with keyword `"UpscaleCompare"`, UTF-8 uncompressed)
// ---------------------------------------------------------------------------

fn crc32_ieee(parts: &[&[u8]]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for part in parts {
        for &byte in *part {
            crc ^= byte as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
    }
    !crc
}

fn is_our_png_itxt(chunk_type: &[u8], data: &[u8]) -> bool {
    chunk_type == b"iTXt"
        && data.len() > PNG_ITXT_KEYWORD.len()
        && &data[..PNG_ITXT_KEYWORD.len()] == PNG_ITXT_KEYWORD
        && data[PNG_ITXT_KEYWORD.len()] == 0
}

fn build_png_itxt_chunk(json_payload: &[u8]) -> Vec<u8> {
    // iTXt layout:
    //   keyword ("UpscaleCompare") + NUL + compression_flag (0) + compression_method (0)
    //   + language_tag ("") + NUL + translated_keyword ("") + NUL + text (UTF-8 JSON)
    let data_len = PNG_ITXT_KEYWORD.len() + 1 + 1 + 1 + 1 + 1 + json_payload.len();
    let mut chunk_data = Vec::with_capacity(data_len);
    chunk_data.extend_from_slice(PNG_ITXT_KEYWORD);
    chunk_data.push(0); // NUL after keyword
    chunk_data.push(0); // compression flag: uncompressed
    chunk_data.push(0); // compression method: 0
    chunk_data.push(0); // empty language tag NUL
    chunk_data.push(0); // empty translated keyword NUL
    chunk_data.extend_from_slice(json_payload);

    let chunk_type = b"iTXt";
    let crc = crc32_ieee(&[chunk_type, &chunk_data]);

    let mut out = Vec::with_capacity(12 + chunk_data.len());
    out.extend_from_slice(&(chunk_data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(&chunk_data);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

fn embed_png_itxt(original: &[u8], json_payload: &[u8]) -> Result<Vec<u8>, String> {
    if original.len() < PNG_SIGNATURE.len() || original[..8] != PNG_SIGNATURE {
        return Err("Invalid PNG header.".to_string());
    }
    let itxt_chunk = build_png_itxt_chunk(json_payload);
    let mut out = Vec::with_capacity(original.len() + itxt_chunk.len());
    out.extend_from_slice(&PNG_SIGNATURE);

    let mut pos = 8usize;
    let mut inserted = false;
    while pos + 12 <= original.len() {
        let len = u32::from_be_bytes([
            original[pos],
            original[pos + 1],
            original[pos + 2],
            original[pos + 3],
        ]) as usize;
        let chunk_end = pos
            .checked_add(12)
            .and_then(|v| v.checked_add(len))
            .ok_or_else(|| "Corrupted PNG chunk length.".to_string())?;
        if chunk_end > original.len() {
            return Err("Truncated PNG chunk.".to_string());
        }
        let chunk_type = &original[pos + 4..pos + 8];
        let chunk_data = &original[pos + 8..pos + 8 + len];

        // Replace any previously embedded UpscaleCompare iTXt chunk cleanly.
        if is_our_png_itxt(chunk_type, chunk_data) {
            pos = chunk_end;
            continue;
        }
        if chunk_type == b"IEND" && !inserted {
            out.extend_from_slice(&itxt_chunk);
            inserted = true;
        }
        out.extend_from_slice(&original[pos..chunk_end]);
        pos = chunk_end;
        if chunk_type == b"IEND" {
            // Preserve any trailing bytes after IEND if present.
            if pos < original.len() {
                out.extend_from_slice(&original[pos..]);
            }
            break;
        }
    }

    if !inserted {
        return Err("PNG file is missing an IEND chunk.".to_string());
    }
    Ok(out)
}

fn extract_png_itxt(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < PNG_SIGNATURE.len() || bytes[..8] != PNG_SIGNATURE {
        return None;
    }
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let chunk_end = pos.checked_add(12)?.checked_add(len)?;
        if chunk_end > bytes.len() {
            return None;
        }
        let chunk_type = &bytes[pos + 4..pos + 8];
        let chunk_data = &bytes[pos + 8..pos + 8 + len];
        if is_our_png_itxt(chunk_type, chunk_data) {
            let after_kw = &chunk_data[PNG_ITXT_KEYWORD.len() + 1..];
            if after_kw.len() < 4 || after_kw[0] != 0 || after_kw[1] != 0 {
                return None;
            }
            let after_comp = &after_kw[2..];
            let lang_nul = after_comp.iter().position(|&b| b == 0)?;
            let after_lang = &after_comp[lang_nul + 1..];
            let trans_nul = after_lang.iter().position(|&b| b == 0)?;
            return Some(&after_lang[trans_nul + 1..]);
        }
        pos = chunk_end;
        if chunk_type == b"IEND" {
            break;
        }
    }
    None
}

// ---------------------------------------------------------------------------
// JPEG (`APP1` 0xFFE1 marker segment with `"UpscaleCompare\0"` prefix)
// ---------------------------------------------------------------------------

fn build_jpeg_app1_segment(json_payload: &[u8]) -> Result<Vec<u8>, String> {
    let seg_len = 2 + JPEG_APP1_PREFIX.len() + json_payload.len();
    if seg_len > u16::MAX as usize {
        return Err("Embedded metadata exceeds JPEG APP1 segment limit.".to_string());
    }
    let mut seg = Vec::with_capacity(2 + seg_len);
    seg.extend_from_slice(&[0xFF, 0xE1]);
    seg.extend_from_slice(&(seg_len as u16).to_be_bytes());
    seg.extend_from_slice(JPEG_APP1_PREFIX);
    seg.extend_from_slice(json_payload);
    Ok(seg)
}

fn embed_jpeg_app1(original: &[u8], json_payload: &[u8]) -> Result<Vec<u8>, String> {
    if original.len() < 4 || original[0] != 0xFF || original[1] != 0xD8 {
        return Err("Invalid JPEG header.".to_string());
    }
    let app1_seg = build_jpeg_app1_segment(json_payload)?;
    let mut out = Vec::with_capacity(original.len() + app1_seg.len());
    out.extend_from_slice(&original[..2]); // SOI

    let mut pos = 2usize;
    let mut inserted = false;

    while pos + 2 <= original.len() {
        if original[pos] != 0xFF {
            if !inserted {
                out.extend_from_slice(&app1_seg);
            }
            out.extend_from_slice(&original[pos..]);
            return Ok(out);
        }
        let marker_start = pos;
        while pos < original.len() && original[pos] == 0xFF {
            pos += 1;
        }
        if pos >= original.len() {
            if !inserted {
                out.extend_from_slice(&app1_seg);
            }
            out.extend_from_slice(&original[marker_start..]);
            return Ok(out);
        }
        let marker = original[pos];
        pos += 1;

        // Start of Scan (0xDA) or End of Image (0xD9): insert before SOS/EOI and copy remaining
        // entropy-coded bitstream untouched.
        if marker == 0xDA || marker == 0xD9 {
            if !inserted {
                out.extend_from_slice(&app1_seg);
            }
            out.extend_from_slice(&original[marker_start..]);
            return Ok(out);
        }

        // Standalone markers without length (RST0..RST7, TEM, SOI).
        if matches!(marker, 0xD0..=0xD8 | 0x01) {
            out.extend_from_slice(&original[marker_start..pos]);
            continue;
        }

        if pos + 2 > original.len() {
            return Err("Truncated JPEG marker length.".to_string());
        }
        let seg_len = u16::from_be_bytes([original[pos], original[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > original.len() {
            return Err("Invalid JPEG marker segment length.".to_string());
        }
        let payload = &original[pos + 2..pos + seg_len];
        let seg_end = pos + seg_len;

        // Strip any previous UpscaleCompare APP1 segment so re-exports stay clean.
        if marker == 0xE1 && payload.starts_with(JPEG_APP1_PREFIX) {
            pos = seg_end;
            continue;
        }

        // Keep APP0 (JFIF) and existing APP1 (EXIF/XMP) before our segment, then insert right
        // before the first non-APP0/APP1 marker (such as DQT/SOF).
        let is_early_app = marker == 0xE0 || marker == 0xE1;
        if !is_early_app && !inserted {
            out.extend_from_slice(&app1_seg);
            inserted = true;
        }
        out.extend_from_slice(&original[marker_start..seg_end]);
        pos = seg_end;
    }

    if !inserted {
        out.extend_from_slice(&app1_seg);
    }
    Ok(out)
}

fn extract_jpeg_app1(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 2 <= bytes.len() {
        if bytes[pos] != 0xFF {
            return None;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            return None;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        if matches!(marker, 0xD0..=0xD8 | 0x01) {
            continue;
        }
        if pos + 2 > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            return None;
        }
        let payload = &bytes[pos + 2..pos + seg_len];
        if marker == 0xE1 && payload.starts_with(JPEG_APP1_PREFIX) {
            return Some(&payload[JPEG_APP1_PREFIX.len()..]);
        }
        pos += seg_len;
    }
    None
}

// ---------------------------------------------------------------------------
// WebP (RIFF `VP8X` extended container + custom `USCM` chunk, zero pixel re-encoding)
// ---------------------------------------------------------------------------

fn parse_vp8_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    // Lossy VP8 keyframe header: 3-byte frame tag, then 0x9D 0x01 0x2A, then LE u16 w/h.
    if data.len() < 10 {
        return None;
    }
    if data[3] != 0x9D || data[4] != 0x01 || data[5] != 0x2A {
        return None;
    }
    let w = (u16::from_le_bytes([data[6], data[7]]) & 0x3FFF) as u32;
    let h = (u16::from_le_bytes([data[8], data[9]]) & 0x3FFF) as u32;
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

fn parse_vp8l_dimensions_and_alpha(data: &[u8]) -> Option<(u32, u32, bool)> {
    // Lossless VP8L header: signature 0x2F, followed by 32-bit LE packed fields:
    // bits 0..14 = width - 1, bits 14..28 = height - 1, bit 28 = alpha_is_used.
    if data.len() < 5 || data[0] != 0x2F {
        return None;
    }
    let bits = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
    let w = (bits & 0x3FFF) + 1;
    let h = ((bits >> 14) & 0x3FFF) + 1;
    let alpha = ((bits >> 28) & 1) != 0;
    Some((w, h, alpha))
}

fn build_vp8x_chunk(width: u32, height: u32, has_alpha: bool) -> Result<[u8; 18], String> {
    if width == 0 || height == 0 || width > (1 << 24) || height > (1 << 24) {
        return Err("WebP dimensions out of VP8X range.".to_string());
    }
    let w_minus_1 = width - 1;
    let h_minus_1 = height - 1;
    let flags: u32 = if has_alpha { 0x10 } else { 0x00 };
    let mut chunk = [0u8; 18];
    chunk[0..4].copy_from_slice(b"VP8X");
    chunk[4..8].copy_from_slice(&10u32.to_le_bytes());
    chunk[8..12].copy_from_slice(&flags.to_le_bytes());
    chunk[12] = (w_minus_1 & 0xFF) as u8;
    chunk[13] = ((w_minus_1 >> 8) & 0xFF) as u8;
    chunk[14] = ((w_minus_1 >> 16) & 0xFF) as u8;
    chunk[15] = (h_minus_1 & 0xFF) as u8;
    chunk[16] = ((h_minus_1 >> 8) & 0xFF) as u8;
    chunk[17] = ((h_minus_1 >> 16) & 0xFF) as u8;
    Ok(chunk)
}

fn embed_webp_chunk(original: &[u8], json_payload: &[u8]) -> Result<Vec<u8>, String> {
    if original.len() < 12 || &original[0..4] != b"RIFF" || &original[8..12] != b"WEBP" {
        return Err("Invalid WebP RIFF header.".to_string());
    }
    let riff_size =
        u32::from_le_bytes([original[4], original[5], original[6], original[7]]) as usize;
    let riff_end = riff_size
        .checked_add(8)
        .ok_or_else(|| "Corrupted WebP RIFF size.".to_string())?
        .min(original.len());

    let mut chunks: Vec<([u8; 4], &[u8])> = Vec::new();
    let mut pos = 12usize;
    while pos + 8 <= riff_end {
        let fourcc: [u8; 4] = original[pos..pos + 4]
            .try_into()
            .map_err(|_| "Invalid WebP chunk header.".to_string())?;
        let len = u32::from_le_bytes([
            original[pos + 4],
            original[pos + 5],
            original[pos + 6],
            original[pos + 7],
        ]) as usize;
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(len)
            .ok_or_else(|| "Corrupted WebP chunk length.".to_string())?;
        if data_end > riff_end {
            return Err("Truncated WebP chunk.".to_string());
        }
        // Skip any existing UpscaleCompare chunk so re-exports replace cleanly.
        if fourcc != WEBP_CHUNK_FOURCC {
            chunks.push((fourcc, &original[data_start..data_end]));
        }
        pos = data_end + (len & 1); // RIFF chunks are padded to even byte boundaries.
    }

    if chunks.is_empty() {
        return Err("WebP file contains no image chunks.".to_string());
    }

    let has_vp8x = chunks.first().is_some_and(|(fourcc, _)| fourcc == b"VP8X");
    let synth_vp8x = if has_vp8x {
        None
    } else {
        let (fourcc, data) = chunks[0];
        let (w, h, has_alpha) = if &fourcc == b"VP8 " {
            let (w, h) = parse_vp8_dimensions(data)
                .ok_or_else(|| "Invalid VP8 bitstream header.".to_string())?;
            (w, h, false)
        } else if &fourcc == b"VP8L" {
            parse_vp8l_dimensions_and_alpha(data)
                .ok_or_else(|| "Invalid VP8L bitstream header.".to_string())?
        } else {
            return Err("Unsupported WebP chunk layout.".to_string());
        };
        Some(build_vp8x_chunk(w, h, has_alpha)?)
    };

    let mut out = Vec::with_capacity(original.len() + 32 + json_payload.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&[0u8; 4]); // placeholder for RIFF payload size
    out.extend_from_slice(b"WEBP");

    if let Some(vp8x) = synth_vp8x {
        out.extend_from_slice(&vp8x);
    }
    for (fourcc, data) in chunks {
        out.extend_from_slice(&fourcc);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() & 1 == 1 {
            out.push(0);
        }
    }

    // Append our custom `USCM` chunk (skipped cleanly by all spec-compliant WebP decoders).
    out.extend_from_slice(&WEBP_CHUNK_FOURCC);
    out.extend_from_slice(&(json_payload.len() as u32).to_le_bytes());
    out.extend_from_slice(json_payload);
    if json_payload.len() & 1 == 1 {
        out.push(0);
    }

    let total_riff_payload = u32::try_from(out.len().saturating_sub(8))
        .map_err(|_| "WebP output exceeds RIFF 4 GiB limit.".to_string())?;
    out[4..8].copy_from_slice(&total_riff_payload.to_le_bytes());
    Ok(out)
}

fn extract_webp_chunk(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    let riff_end = riff_size.checked_add(8)?.min(bytes.len());
    let mut pos = 12usize;
    while pos + 8 <= riff_end {
        let fourcc = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let data_start = pos + 8;
        let data_end = data_start.checked_add(len)?;
        if data_end > riff_end {
            return None;
        }
        if fourcc == WEBP_CHUNK_FOURCC {
            return Some(&bytes[data_start..data_end]);
        }
        pos = data_end + (len & 1);
    }
    None
}

// ---------------------------------------------------------------------------
// Filename sanitization, collision resolution & batch screenshot export
// ---------------------------------------------------------------------------

fn is_windows_reserved_stem(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Converts a display label into a clean Windows-safe filename stem (preserving readable Unicode
/// such as `→` and `·` while replacing Windows-forbidden characters, stripping trailing dots/spaces,
/// and avoiding reserved device names).
pub fn sanitize_export_filename_stem(label: &str, fallback_stem: &str) -> String {
    let clean_one = |raw: &str| -> String {
        let mut out = String::with_capacity(raw.len());
        let mut prev_space = false;
        for ch in raw.chars() {
            let mapped = if ch.is_control()
                || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                ' '
            } else {
                ch
            };
            if mapped.is_whitespace() {
                if !prev_space && !out.is_empty() {
                    out.push(' ');
                    prev_space = true;
                }
            } else {
                out.push(mapped);
                prev_space = false;
            }
            if out.chars().count() >= MAX_EXPORT_STEM_CHARS {
                break;
            }
        }
        let trimmed = out.trim_matches(|c: char| c.is_whitespace() || c == '.');
        if trimmed.is_empty() {
            String::new()
        } else if is_windows_reserved_stem(trimmed) {
            format!("{trimmed}_")
        } else {
            trimmed.to_string()
        }
    };

    let primary = clean_one(label);
    if !primary.is_empty() {
        return primary;
    }
    let fallback = clean_one(fallback_stem);
    if !fallback.is_empty() {
        return fallback;
    }
    "screenshot".to_string()
}

fn canonical_extension(format: ImageFormatKind) -> &'static str {
    match format {
        ImageFormatKind::Png => "png",
        ImageFormatKind::Jpeg => "jpg",
        ImageFormatKind::WebP => "webp",
        ImageFormatKind::Bmp => "bmp",
        ImageFormatKind::Avif => "avif",
        ImageFormatKind::Jxl => "jxl",
        ImageFormatKind::Jxr => "jxr",
        ImageFormatKind::Heic => "heic",
        ImageFormatKind::Heif => "heif",
        ImageFormatKind::Tiff => "tiff",
        ImageFormatKind::Wic => "img",
    }
}

fn dir_contains_name_case_insensitive(dest_dir: &Path, target_lower: &str) -> bool {
    let Ok(read_dir) = std::fs::read_dir(dest_dir) else {
        return false;
    };
    read_dir
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .any(|name| name.to_ascii_lowercase() == target_lower)
}

/// Resolves a unique file path inside `dest_dir` for `<stem>.<ext>`, appending ` (2)`, ` (3)`, ...
/// if the filename already exists on disk or was already reserved in the current export batch
/// (case-insensitive to match Windows NTFS semantics).
pub fn resolve_unique_export_path(
    dest_dir: &Path,
    stem: &str,
    ext: &str,
    reserved_lower: &mut HashSet<String>,
) -> PathBuf {
    let ext_clean = ext.trim_start_matches('.');
    for n in 1usize..=9999 {
        let filename = if n == 1 {
            format!("{stem}.{ext_clean}")
        } else {
            format!("{stem} ({n}).{ext_clean}")
        };
        let lower = filename.to_ascii_lowercase();
        if reserved_lower.contains(&lower) {
            continue;
        }
        let candidate = dest_dir.join(&filename);
        if candidate.exists() || dir_contains_name_case_insensitive(dest_dir, &lower) {
            reserved_lower.insert(lower);
            continue;
        }
        reserved_lower.insert(lower);
        return candidate;
    }
    let fallback = format!("{stem}_{}.{ext_clean}", std::process::id());
    reserved_lower.insert(fallback.to_ascii_lowercase());
    dest_dir.join(fallback)
}

/// Summary returned after saving renamed screenshot copies to a destination folder.
#[derive(Debug, Clone, Default)]
pub struct ScreenshotExportReport {
    pub destination: PathBuf,
    pub saved_with_metadata: usize,
    pub saved_renamed_only: usize,
    pub written_paths: Vec<PathBuf>,
    pub failed: Vec<(String, String)>,
}

impl ScreenshotExportReport {
    pub fn total_saved(&self) -> usize {
        self.saved_with_metadata + self.saved_renamed_only
    }

    /// Concise status toast message summarizing how many files were saved with embedded metadata
    /// vs. renamed only (without pixel recompression).
    pub fn format_toast_message(&self) -> String {
        let folder_name = self
            .destination
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| self.destination.display().to_string());

        let base = match (self.saved_with_metadata, self.saved_renamed_only) {
            (m, 0) if m > 0 => {
                let noun = if m == 1 { "screenshot" } else { "screenshots" };
                format!("Saved {m} {noun} with embedded metadata to {folder_name}")
            }
            (0, r) if r > 0 => {
                let noun = if r == 1 { "copy" } else { "copies" };
                format!(
                    "Saved {r} renamed {noun} to {folder_name} (metadata not supported for these formats)"
                )
            }
            (m, r) if m > 0 && r > 0 => {
                format!("Saved {m} with embedded metadata and {r} renamed only to {folder_name}")
            }
            _ => format!("No screenshots were saved to {folder_name}"),
        };

        if self.failed.is_empty() {
            base
        } else {
            format!("{base} ({} failed)", self.failed.len())
        }
    }
}

/// Options controlling how renamed screenshot copies are organized on export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenshotExportOptions {
    /// When `true`, save each screenshot into a sanitized `<Game title>` subfolder under the
    /// destination folder (falling back to the session `Game title`, or the destination root when
    /// neither is set).
    pub organize_by_game: bool,
}

impl Default for ScreenshotExportOptions {
    fn default() -> Self {
        Self {
            organize_by_game: true,
        }
    }
}

/// Sanitizes a game title into a Windows-safe single subfolder name, or returns `None` if empty.
pub fn sanitize_export_folder_name(game: &str) -> Option<String> {
    let trimmed = game.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = sanitize_export_filename_stem(trimmed, "");
    if cleaned.is_empty() || cleaned == "screenshot" && !trimmed.eq_ignore_ascii_case("screenshot")
    {
        None
    } else {
        Some(cleaned)
    }
}

/// Saves renamed copies of `entries` directly into `dest_dir` without ever modifying the original
/// files. PNG, JPEG, and WebP copies receive lossless embedded Upscale Compare metadata; all other
/// formats are copied byte-for-byte untouched.
pub fn export_screenshots_to_folder(
    dest_dir: &Path,
    entries: &[ImageEntry],
    comparison_meta: &ComparisonMetadata,
) -> Result<ScreenshotExportReport, String> {
    export_screenshots_to_folder_with_options(
        dest_dir,
        entries,
        comparison_meta,
        ScreenshotExportOptions {
            organize_by_game: false,
        },
    )
}

/// Saves renamed copies of `entries` into `dest_dir` (or sanitized `<Game title>` subfolders when
/// `options.organize_by_game` is enabled) without ever modifying the original files.
pub fn export_screenshots_to_folder_with_options(
    dest_dir: &Path,
    entries: &[ImageEntry],
    comparison_meta: &ComparisonMetadata,
    options: ScreenshotExportOptions,
) -> Result<ScreenshotExportReport, String> {
    if entries.is_empty() {
        return Err("Select at least one screenshot to save.".to_string());
    }
    let meta = std::fs::metadata(dest_dir)
        .map_err(|err| format!("Cannot access destination folder: {err}"))?;
    if !meta.is_dir() {
        return Err("Destination path is not a folder.".to_string());
    }

    let mut report = ScreenshotExportReport {
        destination: dest_dir.to_path_buf(),
        ..Default::default()
    };
    let mut reserved_by_dir: std::collections::HashMap<PathBuf, HashSet<String>> =
        std::collections::HashMap::new();

    for entry in entries {
        let fallback_stem = entry
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("screenshot");
        let stem = sanitize_export_filename_stem(entry.display_label(), fallback_stem);
        let ext = entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| canonical_extension(entry.format));

        let label = entry.display_label().to_string();

        let target_dir = if options.organize_by_game {
            let game = effective_game_title(entry, comparison_meta);
            if let Some(folder_name) = sanitize_export_folder_name(&game) {
                let sub = dest_dir.join(folder_name);
                if let Err(err) = std::fs::create_dir_all(&sub) {
                    report
                        .failed
                        .push((label, format!("could not create game folder ({err})")));
                    continue;
                }
                sub
            } else {
                dest_dir.to_path_buf()
            }
        } else {
            dest_dir.to_path_buf()
        };

        let reserved_lower = reserved_by_dir.entry(target_dir.clone()).or_default();
        let dest_path = resolve_unique_export_path(&target_dir, &stem, ext, reserved_lower);

        if format_supports_lossless_metadata(entry.format) {
            let orig_bytes = match std::fs::read(&entry.path) {
                Ok(b) => b,
                Err(err) => {
                    report
                        .failed
                        .push((label, format!("could not read source ({err})")));
                    continue;
                }
            };
            let embedded = EmbeddedImageMetadata::from_entry(entry, comparison_meta);
            match embed_metadata_bytes(entry.format, &orig_bytes, &embedded) {
                Ok(Some(out_bytes)) => match std::fs::write(&dest_path, &out_bytes) {
                    Ok(()) => {
                        report.saved_with_metadata += 1;
                        report.written_paths.push(dest_path);
                    }
                    Err(err) => {
                        report
                            .failed
                            .push((label, format!("could not write copy ({err})")));
                    }
                },
                Ok(None) => match std::fs::write(&dest_path, &orig_bytes) {
                    Ok(()) => {
                        report.saved_renamed_only += 1;
                        report.written_paths.push(dest_path);
                    }
                    Err(err) => {
                        report
                            .failed
                            .push((label, format!("could not write copy ({err})")));
                    }
                },
                Err(err) => {
                    // Graceful fallback: never lose the user's screenshot if a malformed container
                    // chunk can't be patched; write an exact byte copy instead.
                    match std::fs::write(&dest_path, &orig_bytes) {
                        Ok(()) => {
                            report.saved_renamed_only += 1;
                            report.written_paths.push(dest_path);
                        }
                        Err(write_err) => {
                            report
                                .failed
                                .push((label, format!("{err}; copy failed ({write_err})")));
                        }
                    }
                }
            }
        } else {
            match std::fs::copy(&entry.path, &dest_path) {
                Ok(_) => {
                    report.saved_renamed_only += 1;
                    report.written_paths.push(dest_path);
                }
                Err(err) => {
                    report
                        .failed
                        .push((label, format!("could not copy source ({err})")));
                }
            }
        }
    }

    if report.total_saved() == 0 && !report.failed.is_empty() {
        let first = &report.failed[0];
        return Err(format!(
            "Could not save screenshots: {} ({}).",
            first.0, first.1
        ));
    }

    Ok(report)
}
