use crate::hdr::{linear_sdr_to_srgb_u8, sanitize_f32, scrgb_to_srgb_u8};
use std::collections::BTreeSet;
use std::path::Path;

/// Built-in image extensions handled by Upscale Compare's deterministic bundled decoders.
/// These always take priority over Windows WIC system codecs.
pub const BUILTIN_IMAGE_EXTENSIONS: [&str; 12] = [
    "png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "avif", "heic", "heif", "jxl", "jxr",
];

/// Alternate file extensions registered by Windows WIC decoders that are redundant aliases of
/// formats already handled by Upscale Compare's built-in decoders (JPEG, BMP, JXR, AVIF, HEIC/HEIF).
/// These are hidden from the `Supported formats` modal's WIC list to keep the UI uncluttered, while
/// still remaining openable if encountered on disk.
pub const REDUNDANT_BUILTIN_ALIAS_EXTENSIONS: [&str; 18] = [
    "jfif", "jpe", "jif", "jfi", "exif", // JPEG aliases
    "dib", "rle", // BMP aliases
    "wdp", "hdp", // JPEG XR (JXR) aliases
    "avci", "avcs", "avifs", // AVIF / HEIF AVC aliases
    "heics", "heifs", "hif", "heix", "hevc", "hevx", // HEIC / HEIF aliases
];

/// Common camera RAW extensions used to provide helpful guidance when no Windows WIC codec is
/// installed for a file the user attempts to open.
const CAMERA_RAW_EXTENSIONS: [&str; 18] = [
    "nef", "nrw", "cr2", "cr3", "crw", "arw", "srf", "sr2", "dng", "raf", "orf", "rw2", "pef",
    "srw", "3fr", "iiq", "rwl", "x3f",
];

/// Returns `true` if `ext` (case-insensitive, with or without leading `.`) is handled by a
/// built-in bundled decoder.
pub fn is_builtin_image_extension(ext: &str) -> bool {
    let trimmed = ext.trim().trim_start_matches('.');
    BUILTIN_IMAGE_EXTENSIONS
        .iter()
        .any(|&builtin| trimmed.eq_ignore_ascii_case(builtin))
}

/// Returns `true` if `ext` is a redundant alias of a format already supported by built-in decoders.
pub fn is_redundant_builtin_alias(ext: &str) -> bool {
    let trimmed = ext.trim().trim_start_matches('.');
    REDUNDANT_BUILTIN_ALIAS_EXTENSIONS
        .iter()
        .any(|&alias| trimmed.eq_ignore_ascii_case(alias))
}

/// Filters a list of discovered WIC extensions for display in the `Supported formats` modal,
/// removing built-in extensions and redundant aliases of built-in formats while keeping order,
/// normalization, and deduplication clean.
pub fn filter_display_wic_extensions<S: AsRef<str>>(exts: &[S]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for raw in exts {
        let cleaned = raw
            .as_ref()
            .trim()
            .trim_start_matches('*')
            .trim_start_matches('.');
        if cleaned.is_empty()
            || cleaned.len() > 12
            || !cleaned.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        if !is_builtin_image_extension(&lower) && !is_redundant_builtin_alias(&lower) {
            set.insert(lower);
        }
    }
    set.into_iter().collect()
}

/// Returns `true` if `ext` (case-insensitive, with or without leading `.`) is `.tif` or `.tiff`.
pub fn is_tiff_extension(ext: &str) -> bool {
    let trimmed = ext.trim().trim_start_matches('.');
    trimmed.eq_ignore_ascii_case("tif") || trimmed.eq_ignore_ascii_case("tiff")
}

/// Returns `true` if `ext` is a well-known camera RAW file extension.
pub fn is_likely_camera_raw_extension(ext: &str) -> bool {
    let trimmed = ext.trim().trim_start_matches('.');
    CAMERA_RAW_EXTENSIONS
        .iter()
        .any(|&raw| trimmed.eq_ignore_ascii_case(raw))
}

/// Parses comma/semicolon-separated extension strings returned by Windows WIC
/// (`IWICBitmapCodecInfo::GetFileExtensions`), normalizing to lowercase without leading dots,
/// deduplicating, sorting alphabetically, and excluding all built-in bundled extensions.
pub fn parse_wic_extension_list<S: AsRef<str>>(raw_lists: &[S]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for raw in raw_lists {
        for token in raw.as_ref().split([',', ';']) {
            let cleaned = token.trim().trim_start_matches('*').trim_start_matches('.');
            if cleaned.is_empty()
                || cleaned.len() > 12
                || !cleaned.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                continue;
            }
            let lower = cleaned.to_ascii_lowercase();
            if !is_builtin_image_extension(&lower) {
                set.insert(lower);
            }
        }
    }
    set.into_iter().collect()
}

/// Decides whether a file whose leading bytes match the Classic/BigTIFF magic header (`II*\0` or
/// `MM\0*`) should be routed to the Windows WIC fallback instead of the built-in `tiff` decoder.
///
/// Built-in `.tif`/`.tiff` files (and extensionless TIFFs) ALWAYS stay on the built-in decoder.
/// TIFF-based camera RAW containers (such as `.NEF`, `.CR2`, `.ARW`, `.DNG`, `.PEF`, `.NRW`)
/// share the TIFF magic header, so routing non-TIFF extensions to WIC on Windows prevents the
/// built-in `tiff` crate from failing or decoding a tiny embedded IFD0 preview thumbnail.
pub fn should_route_tiff_header_to_wic_for_platform(path: &Path, is_windows: bool) -> bool {
    if !is_windows {
        return false;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let trimmed = ext.trim().trim_start_matches('.');
    !(trimmed.is_empty() || is_builtin_image_extension(trimmed))
}

/// Convenience wrapper using the current compilation target (`cfg!(windows)`).
pub fn should_route_tiff_header_to_wic(path: &Path) -> bool {
    should_route_tiff_header_to_wic_for_platform(path, cfg!(windows))
}

/// Returns the sorted, deduplicated list of extra image extensions provided by installed Windows
/// WIC system codecs (excluding all built-in extensions). Always empty on non-Windows platforms.
#[cfg(windows)]
pub fn discovered_wic_extensions() -> &'static [String] {
    use std::sync::OnceLock;
    static EXTENSIONS: OnceLock<Vec<String>> = OnceLock::new();
    EXTENSIONS.get_or_init(win_impl::enumerate_wic_decoder_extensions)
}

#[cfg(not(windows))]
pub fn discovered_wic_extensions() -> &'static [String] {
    &[]
}

/// Returns the curated, sorted list of extra Windows WIC extensions for UI display in
/// `Supported formats`, with redundant aliases of built-in formats removed.
pub fn display_wic_extensions() -> Vec<String> {
    filter_display_wic_extensions(discovered_wic_extensions())
}

/// Returns `true` if `ext` is provided by a discovered Windows WIC system codec.
pub fn is_discovered_wic_extension(ext: &str) -> bool {
    let trimmed = ext.trim().trim_start_matches('.');
    discovered_wic_extensions()
        .iter()
        .any(|wic_ext| trimmed.eq_ignore_ascii_case(wic_ext))
}

/// Returns `true` if `ext` is supported either by a built-in decoder or by an installed Windows
/// WIC system codec.
pub fn is_supported_image_extension(ext: &str) -> bool {
    is_builtin_image_extension(ext) || is_discovered_wic_extension(ext)
}

/// Returns all supported image extensions in deterministic order: built-in extensions first,
/// followed by any extra Windows WIC system-codec extensions.
pub fn all_supported_image_extensions() -> Vec<String> {
    let mut out: Vec<String> = BUILTIN_IMAGE_EXTENSIONS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    out.extend(discovered_wic_extensions().iter().cloned());
    out
}

/// Formats a clear, actionable unsupported-format error message, giving extra guidance when the
/// user attempts to open a camera RAW file whose Windows WIC codec is not installed.
pub fn unsupported_format_error(file_name: &str, path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.trim().trim_start_matches('.'))
        .unwrap_or("");
    if is_likely_camera_raw_extension(ext) {
        let upper = ext.to_ascii_uppercase();
        if cfg!(windows) {
            return format!(
                "{file_name}: no Windows codec is installed for .{upper} files. Install the camera maker's WIC codec or Microsoft Raw Image Extension from Microsoft Store to open .{upper} images."
            );
        }
        return format!(
            "{file_name}: .{upper} camera RAW files are not supported on this platform. Choose PNG, JPEG, WebP, BMP, TIFF, AVIF, HEIC, HEIF, JXL, or JXR images."
        );
    }
    if cfg!(windows) && !discovered_wic_extensions().is_empty() {
        format!(
            "{file_name}: unsupported format. Choose PNG, JPEG, WebP, BMP, TIFF, AVIF, HEIC, HEIF, JXL, JXR, or an image supported by an installed Windows codec."
        )
    } else {
        format!(
            "{file_name}: unsupported format. Choose PNG, JPEG, WebP, BMP, TIFF, AVIF, HEIC, HEIF, JXL, or JXR images."
        )
    }
}

/// Converts a linear-light `RGBA32F` buffer (4 `f32` channels per pixel) into 8-bit sRGB `RGBA8`,
/// routing out-of-range/HDR scRGB values through the deterministic BT.2408 (`203 nits`) tone curve
/// and linear SDR values through exact sRGB encoding.
pub fn convert_wic_rgba_f32_to_srgb_u8(floats: &[f32]) -> Vec<u8> {
    let pixels = floats.as_chunks::<4>().0;
    let mut is_hdr = false;
    for chunk in pixels {
        let r = sanitize_f32(chunk[0]);
        let g = sanitize_f32(chunk[1]);
        let b = sanitize_f32(chunk[2]);
        if r > 1.001 || g > 1.001 || b > 1.001 || r < -0.001 || g < -0.001 || b < -0.001 {
            is_hdr = true;
            break;
        }
    }

    let mut rgba = Vec::with_capacity(pixels.len().saturating_mul(4));
    for chunk in pixels {
        let r = sanitize_f32(chunk[0]);
        let g = sanitize_f32(chunk[1]);
        let b = sanitize_f32(chunk[2]);
        let a = sanitize_f32(chunk[3]).clamp(0.0, 1.0);
        let [sr, sg, sb] = if is_hdr {
            scrgb_to_srgb_u8(r, g, b)
        } else {
            linear_sdr_to_srgb_u8(r, g, b)
        };
        rgba.push(sr);
        rgba.push(sg);
        rgba.push(sb);
        rgba.push((a * 255.0).round() as u8);
    }
    rgba
}

/// Decodes an image read-only via installed Windows Imaging Component (WIC) system codecs.
#[cfg(windows)]
pub fn decode_wic_image(path: &Path, file_name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    win_impl::decode_wic_image(path, file_name)
}

#[cfg(windows)]
mod win_impl {
    use super::{
        convert_wic_rgba_f32_to_srgb_u8, parse_wic_extension_list, unsupported_format_error,
    };
    use crate::loader::{apply_exif_orientation, validate_dimensions};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::{Interface, GUID, PCWSTR, PROPVARIANT};
    use windows::Win32::Foundation::{
        GENERIC_READ, RPC_E_CHANGED_MODE, S_FALSE, S_OK, WINCODEC_ERR_COMPONENTNOTFOUND,
    };
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat128bppPRGBAFloat,
        GUID_WICPixelFormat128bppRGBAFloat, GUID_WICPixelFormat128bppRGBFixedPoint,
        GUID_WICPixelFormat128bppRGBFloat, GUID_WICPixelFormat16bppGrayHalf,
        GUID_WICPixelFormat32bppGrayFloat, GUID_WICPixelFormat32bppRGBA,
        GUID_WICPixelFormat48bppRGBFixedPoint, GUID_WICPixelFormat48bppRGBHalf,
        GUID_WICPixelFormat64bppPRGBAHalf, GUID_WICPixelFormat64bppRGBAFixedPoint,
        GUID_WICPixelFormat64bppRGBAHalf, GUID_WICPixelFormat64bppRGBFixedPoint,
        GUID_WICPixelFormat64bppRGBHalf, GUID_WICPixelFormat96bppRGBFixedPoint,
        GUID_WICPixelFormat96bppRGBFloat, IWICBitmapCodecInfo, IWICImagingFactory, IWICPalette,
        WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICComponentEnumerateDefault,
        WICDecodeMetadataCacheOnDemand, WICDecoder,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantToUInt16;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init() -> Result<Self, String> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self {
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(format!("COM initialization failed (0x{:08X})", hr.0 as u32))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn create_factory() -> Result<IWICImagingFactory, String> {
        unsafe {
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| format!("Windows Imaging Component unavailable ({err})"))
        }
    }

    fn is_linear_or_hdr_wic_format(fmt: &GUID) -> bool {
        *fmt == GUID_WICPixelFormat128bppRGBAFloat
            || *fmt == GUID_WICPixelFormat128bppRGBFloat
            || *fmt == GUID_WICPixelFormat128bppPRGBAFloat
            || *fmt == GUID_WICPixelFormat64bppRGBAHalf
            || *fmt == GUID_WICPixelFormat64bppRGBHalf
            || *fmt == GUID_WICPixelFormat64bppPRGBAHalf
            || *fmt == GUID_WICPixelFormat96bppRGBFloat
            || *fmt == GUID_WICPixelFormat48bppRGBHalf
            || *fmt == GUID_WICPixelFormat32bppGrayFloat
            || *fmt == GUID_WICPixelFormat16bppGrayHalf
            || *fmt == GUID_WICPixelFormat64bppRGBAFixedPoint
            || *fmt == GUID_WICPixelFormat64bppRGBFixedPoint
            || *fmt == GUID_WICPixelFormat48bppRGBFixedPoint
            || *fmt == GUID_WICPixelFormat128bppRGBFixedPoint
            || *fmt == GUID_WICPixelFormat96bppRGBFixedPoint
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_wic_orientation(
        frame: &windows::Win32::Graphics::Imaging::IWICBitmapFrameDecode,
    ) -> u16 {
        let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
            return 1;
        };
        const QUERIES: [&str; 4] = [
            "/app1/ifd/{ushort=274}",
            "/ifd/{ushort=274}",
            "/xmp/tiff:Orientation",
            "System.Photo.Orientation",
        ];
        for query in QUERIES {
            let wide = to_wide_nul(query);
            let mut prop = PROPVARIANT::default();
            if unsafe { reader.GetMetadataByName(PCWSTR(wide.as_ptr()), &mut prop) }.is_ok() {
                if let Ok(val) = unsafe { PropVariantToUInt16(&prop) } {
                    if (1..=8).contains(&val) {
                        return val;
                    }
                }
            }
        }
        1
    }

    pub(super) fn enumerate_wic_decoder_extensions() -> Vec<String> {
        let Ok(_com) = ComGuard::init() else {
            return Vec::new();
        };
        let Ok(factory) = create_factory() else {
            return Vec::new();
        };
        let Ok(enumerator) = (unsafe {
            factory.CreateComponentEnumerator(
                WICDecoder.0 as u32,
                WICComponentEnumerateDefault.0 as u32,
            )
        }) else {
            return Vec::new();
        };

        let mut raw_lists = Vec::new();
        loop {
            let mut batch: [Option<windows::core::IUnknown>; 16] = Default::default();
            let mut fetched = 0u32;
            let hr = unsafe { enumerator.Next(&mut batch, Some(&mut fetched)) };
            if hr.is_err() || fetched == 0 {
                break;
            }
            for item in batch.into_iter().take(fetched as usize).flatten() {
                let Ok(codec_info) = item.cast::<IWICBitmapCodecInfo>() else {
                    continue;
                };
                let mut cch = 0u32;
                let _ = unsafe { codec_info.GetFileExtensions(&mut [], &mut cch) };
                if cch == 0 || cch > 16_384 {
                    continue;
                }
                let mut buf = vec![0u16; cch as usize];
                let mut actual = 0u32;
                if unsafe { codec_info.GetFileExtensions(&mut buf, &mut actual) }.is_ok() {
                    let len = (actual as usize).min(buf.len());
                    let trimmed_len = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
                    let text = String::from_utf16_lossy(&buf[..trimmed_len]);
                    if !text.trim().is_empty() {
                        raw_lists.push(text);
                    }
                }
            }
            if hr == S_FALSE {
                break;
            }
        }

        parse_wic_extension_list(&raw_lists)
    }

    pub(super) fn decode_wic_image(
        path: &Path,
        file_name: &str,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let _com = ComGuard::init()
            .map_err(|err| format!("{file_name}: could not initialize Windows codec ({err})."))?;
        let factory = create_factory().map_err(|err| format!("{file_name}: {err}."))?;

        let wide_path: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let decoder = unsafe {
            factory.CreateDecoderFromFilename(
                PCWSTR(wide_path.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }
        .map_err(|err| {
            if err.code() == WINCODEC_ERR_COMPONENTNOTFOUND {
                unsupported_format_error(file_name, path)
            } else {
                format!("{file_name}: Windows codec could not open image ({err}).")
            }
        })?;

        let frame = unsafe { decoder.GetFrame(0) }.map_err(|err| {
            format!("{file_name}: Windows codec could not read image frame ({err}).")
        })?;

        let mut width = 0u32;
        let mut height = 0u32;
        unsafe { frame.GetSize(&mut width, &mut height) }.map_err(|err| {
            format!("{file_name}: Windows codec could not read image dimensions ({err}).")
        })?;
        // Enforce 64 MP / 16,384 px limits BEFORE allocating any pixel buffer.
        validate_dimensions(file_name, width, height)?;

        let orientation = read_wic_orientation(&frame);
        let src_format = unsafe { frame.GetPixelFormat() }.unwrap_or(GUID_WICPixelFormat32bppRGBA);

        let converter = unsafe { factory.CreateFormatConverter() }.map_err(|err| {
            format!("{file_name}: Windows codec format converter unavailable ({err}).")
        })?;

        let rgba = if is_linear_or_hdr_wic_format(&src_format) {
            unsafe {
                converter.Initialize(
                    &frame,
                    &GUID_WICPixelFormat128bppRGBAFloat,
                    WICBitmapDitherTypeNone,
                    None::<&IWICPalette>,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
            }
            .map_err(|err| {
                format!("{file_name}: Windows codec could not convert HDR pixel format ({err}).")
            })?;

            let stride = width
                .checked_mul(16)
                .ok_or_else(|| format!("{file_name}: image stride overflow."))?;
            let byte_len = (stride as usize)
                .checked_mul(height as usize)
                .ok_or_else(|| format!("{file_name}: image buffer size overflow."))?;
            let mut raw = vec![0u8; byte_len];
            unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut raw) }.map_err(|err| {
                format!("{file_name}: Windows codec failed to decode pixels ({err}).")
            })?;

            let mut floats = Vec::with_capacity(byte_len / 4);
            for chunk in raw.chunks_exact(4) {
                floats.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            drop(raw);
            convert_wic_rgba_f32_to_srgb_u8(&floats)
        } else {
            unsafe {
                converter.Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppRGBA,
                    WICBitmapDitherTypeNone,
                    None::<&IWICPalette>,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
            }
            .map_err(|err| {
                format!("{file_name}: Windows codec could not convert pixel format ({err}).")
            })?;

            let stride = width
                .checked_mul(4)
                .ok_or_else(|| format!("{file_name}: image stride overflow."))?;
            let byte_len = (stride as usize)
                .checked_mul(height as usize)
                .ok_or_else(|| format!("{file_name}: image buffer size overflow."))?;
            let mut buf = vec![0u8; byte_len];
            unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut buf) }.map_err(|err| {
                format!("{file_name}: Windows codec failed to decode pixels ({err}).")
            })?;
            buf
        };

        let (final_w, final_h, final_rgba) =
            apply_exif_orientation(width, height, rgba, orientation);
        validate_dimensions(file_name, final_w, final_h)?;
        Ok((final_w, final_h, final_rgba))
    }
}
