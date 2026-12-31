use std::ffi::OsString;
use std::io::Cursor;
use std::path::PathBuf;
use upscale_compare::comparison_file::{
    load_comparison_file, save_comparison_file, ComparisonFile,
};
use upscale_compare::hdr::{
    bt2020_to_rec709, compress_negative_gamut, display_p3_to_rec709, f16_to_f32, hlg_to_nits_rgb,
    linear_to_srgb_u8, pq_to_nits, scrgb_to_srgb_u8, tonemap_hdr_linear_to_srgb_u8,
    SCRGB_WHITE_NITS, SDR_REFERENCE_WHITE_NITS,
};
use upscale_compare::loader::{
    apply_exif_orientation, decode_image_from_path, detect_image_format, parse_exif_orientation,
};
use upscale_compare::model::{ImageEntry, ImageFormatKind, ImageMetadata};
use upscale_compare::parse_cli_paths;
use upscale_compare::session::{load_session_from, save_session_to, SavedSession};
use upscale_compare::state::ComparisonState;

/// Exact SMPTE ST 2084 inverse EOTF (nits `[0, 10000]` -> PQ electrical `[0, 1]`) for test fixtures.
fn nits_to_pq(nits: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;

    let y = (nits / 10_000.0).clamp(0.0, 1.0);
    let ym = y.powf(M1);
    ((C1 + C2 * ym) / (1.0 + C3 * ym)).powf(M2)
}

/// Converts a finite `f32` into an IEEE 754 binary16 bit pattern for HDR JXR test fixtures.
fn f32_to_f16_bits(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let frac = bits & 0x007F_FFFF;

    if exp == 0xFF {
        return sign | 0x7C00 | if frac != 0 { 0x0200 } else { 0 };
    }
    let half_exp = exp - 127 + 15;
    if half_exp >= 31 {
        return sign | 0x7C00;
    }
    if half_exp <= 0 {
        if half_exp < -10 {
            return sign;
        }
        let mant = (frac | 0x0080_0000) >> (14 - half_exp);
        return sign | (mant as u16);
    }
    sign | ((half_exp as u16) << 10) | ((frac >> 13) as u16)
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("upscale-compare-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Builds a minimal little-endian TIFF/EXIF payload with a single Orientation (`0x0112`) tag.
fn build_minimal_exif_le(orientation: u16) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"II"); // little-endian
    buf.extend_from_slice(&42u16.to_le_bytes()); // TIFF magic
    buf.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset
    buf.extend_from_slice(&1u16.to_le_bytes()); // 1 entry
    buf.extend_from_slice(&0x0112u16.to_le_bytes()); // Tag::Orientation
    buf.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    buf.extend_from_slice(&1u32.to_le_bytes()); // count = 1
    buf.extend_from_slice(&orientation.to_le_bytes()); // value
    buf.extend_from_slice(&0u16.to_le_bytes()); // padding
    buf.extend_from_slice(&0u32.to_le_bytes()); // next IFD offset
    buf
}

/// Builds a minimal big-endian TIFF/EXIF payload with a single Orientation (`0x0112`) tag.
fn build_minimal_exif_be(orientation: u16) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"MM"); // big-endian
    buf.extend_from_slice(&42u16.to_be_bytes());
    buf.extend_from_slice(&8u32.to_be_bytes());
    buf.extend_from_slice(&1u16.to_be_bytes());
    buf.extend_from_slice(&0x0112u16.to_be_bytes());
    buf.extend_from_slice(&3u16.to_be_bytes());
    buf.extend_from_slice(&1u32.to_be_bytes());
    buf.extend_from_slice(&orientation.to_be_bytes());
    buf.extend_from_slice(&0u16.to_be_bytes());
    buf.extend_from_slice(&0u32.to_be_bytes());
    buf
}

#[test]
fn detects_avif_jxl_jxr_and_existing_formats_from_magic_bytes() {
    // AVIF: direct major brand `avif`, animated `avis`, and `mif1` with compatible brand `avif`.
    let avif_major = b"\x00\x00\x00\x18ftypavif\x00\x00\x00\x00mif1avif";
    let avif_compat = b"\x00\x00\x00\x1cftypmif1\x00\x00\x00\x00miafavif";
    let avif_seq = b"\x00\x00\x00\x14ftypavis\x00\x00\x00\x00avif";
    let mp4_isom = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isommp41";
    assert_eq!(detect_image_format(avif_major), Some(ImageFormatKind::Avif));
    assert_eq!(
        detect_image_format(avif_compat),
        Some(ImageFormatKind::Avif)
    );
    assert_eq!(detect_image_format(avif_seq), Some(ImageFormatKind::Avif));
    assert_eq!(detect_image_format(mp4_isom), None);

    // HEIC / HEIF ISOBMFF containers.
    let heic_major = b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic";
    let heic_heix = b"\x00\x00\x00\x18ftypheix\x00\x00\x00\x00mif1heix";
    let heic_compat = b"\x00\x00\x00\x1cftypmif1\x00\x00\x00\x00miafheic";
    let heif_mif1 = b"\x00\x00\x00\x18ftypmif1\x00\x00\x00\x00mif1miaf";
    let heif_msf1 = b"\x00\x00\x00\x18ftypmsf1\x00\x00\x00\x00msf1miaf";
    assert_eq!(detect_image_format(heic_major), Some(ImageFormatKind::Heic));
    assert_eq!(detect_image_format(heic_heix), Some(ImageFormatKind::Heic));
    assert_eq!(
        detect_image_format(heic_compat),
        Some(ImageFormatKind::Heic)
    );
    assert_eq!(detect_image_format(heif_mif1), Some(ImageFormatKind::Heif));
    assert_eq!(detect_image_format(heif_msf1), Some(ImageFormatKind::Heif));

    // TIFF: Classic little-endian / big-endian and BigTIFF little-endian / big-endian.
    assert_eq!(
        detect_image_format(&[0x49, 0x49, 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00]),
        Some(ImageFormatKind::Tiff)
    );
    assert_eq!(
        detect_image_format(&[0x4D, 0x4D, 0x00, 0x2A, 0x00, 0x00, 0x00, 0x08]),
        Some(ImageFormatKind::Tiff)
    );
    assert_eq!(
        detect_image_format(&[0x49, 0x49, 0x2B, 0x00, 0x08, 0x00, 0x00, 0x00]),
        Some(ImageFormatKind::Tiff)
    );
    assert_eq!(
        detect_image_format(&[0x4D, 0x4D, 0x00, 0x2B, 0x00, 0x08, 0x00, 0x00]),
        Some(ImageFormatKind::Tiff)
    );

    // JXL: naked codestream and ISOBMFF container.
    let jxl_naked = &[0xFF, 0x0A, 0x00, 0x00];
    let jxl_container = &[
        0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A, 0x00,
    ];
    assert_eq!(detect_image_format(jxl_naked), Some(ImageFormatKind::Jxl));
    assert_eq!(
        detect_image_format(jxl_container),
        Some(ImageFormatKind::Jxl)
    );

    // JXR: little-endian Annex-A, big-endian Annex-A, and raw T.832 codestream.
    assert_eq!(
        detect_image_format(&[0x49, 0x49, 0xBC, 0x01, 0x08, 0x00, 0x00, 0x00]),
        Some(ImageFormatKind::Jxr)
    );
    assert_eq!(
        detect_image_format(&[0x4D, 0x4D, 0x01, 0xBC, 0x00, 0x00, 0x00, 0x08]),
        Some(ImageFormatKind::Jxr)
    );
    assert_eq!(
        detect_image_format(b"WMPHOTO\0\x00\x01"),
        Some(ImageFormatKind::Jxr)
    );

    // Existing formats remain recognized.
    assert_eq!(
        detect_image_format(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        Some(ImageFormatKind::Png)
    );
    assert_eq!(
        detect_image_format(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]),
        Some(ImageFormatKind::Jpeg)
    );
    assert_eq!(
        detect_image_format(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
        Some(ImageFormatKind::WebP)
    );
    assert_eq!(
        detect_image_format(b"BM\x36\x00\x00\x00\x00\x00"),
        Some(ImageFormatKind::Bmp)
    );

    // Unsupported input fails cleanly.
    assert_eq!(detect_image_format(b"plain text file"), None);

    // Format badge strings.
    assert_eq!(ImageFormatKind::Avif.badge_name(), "AVIF");
    assert_eq!(ImageFormatKind::Heic.badge_name(), "HEIC");
    assert_eq!(ImageFormatKind::Heif.badge_name(), "HEIF");
    assert_eq!(ImageFormatKind::Tiff.badge_name(), "TIFF");
    assert_eq!(ImageFormatKind::Jxl.badge_name(), "JXL");
    assert_eq!(ImageFormatKind::Jxr.badge_name(), "JXR");
}

#[test]
fn hdr_math_and_tonemap_are_monotonic_stateless_and_safe() {
    // IEEE 754 binary16 conversion checks.
    assert_eq!(f16_to_f32(0x0000), 0.0);
    assert!((f16_to_f32(0x3C00) - 1.0).abs() < 1e-6);
    assert!((f16_to_f32(0xBC00) + 1.0).abs() < 1e-6);
    assert!((f16_to_f32(0x4A40) - 12.5).abs() < 1e-6); // 1000 nits in scRGB
    assert!((f16_to_f32(0x0001) - 5.9604645e-8).abs() < 1e-11); // smallest positive subnormal
    assert!(f16_to_f32(0x7C00).is_infinite());
    assert!(f16_to_f32(0x7E00).is_nan());

    // PQ EOTF reference points.
    assert_eq!(pq_to_nits(0.0), 0.0);
    assert!((pq_to_nits(1.0) - 10_000.0).abs() < 1.0);
    assert!((pq_to_nits(nits_to_pq(203.0)) - 203.0).abs() < 0.5);
    assert!((pq_to_nits(nits_to_pq(1000.0)) - 1000.0).abs() < 1.0);

    // HLG reference points (1000-nit BT.2100 display): 0 -> 0, 0.75 -> ~203 nits, 1.0 -> 1000 nits.
    assert_eq!(hlg_to_nits_rgb(0.0, 0.0, 0.0, true), [0.0, 0.0, 0.0]);
    let hlg_white = hlg_to_nits_rgb(0.75, 0.75, 0.75, true);
    assert!(
        (hlg_white[0] - 203.0).abs() < 5.0,
        "HLG 0.75 expected ~203 nits, got {}",
        hlg_white[0]
    );
    let hlg_peak = hlg_to_nits_rgb(1.0, 1.0, 1.0, true);
    assert!((hlg_peak[0] - 1000.0).abs() < 1.0);

    // Wide-gamut matrices preserve D65 neutral gray/white.
    let w2020 = bt2020_to_rec709(1.0, 1.0, 1.0);
    let wp3 = display_p3_to_rec709(1.0, 1.0, 1.0);
    for c in w2020.into_iter().chain(wp3) {
        assert!((c - 1.0).abs() < 1e-4, "white point drift: {c}");
    }

    // Pure BT.2020 green yields negative Rec.709 R/B which compress_negative_gamut brings in-gamut.
    let green2020 = bt2020_to_rec709(0.0, 1.0, 0.0);
    assert!(green2020[0] < 0.0 && green2020[2] < 0.0);
    let in_gamut = compress_negative_gamut(green2020[0], green2020[1], green2020[2]);
    assert!(in_gamut.iter().all(|&c| c.is_finite() && c >= 0.0));
    assert!(in_gamut[1] > in_gamut[0] && in_gamut[1] > in_gamut[2]);

    // Below shoulder (<= 0.8 linear), tone mapping is an exact 1:1 SDR identity.
    for lin in [0.0f32, 0.05, 0.18, 0.5, 0.79] {
        let mapped = tonemap_hdr_linear_to_srgb_u8(lin, lin, lin);
        let exact = linear_to_srgb_u8(lin);
        assert_eq!(mapped, [exact, exact, exact]);
    }

    // Strict monotonicity and highlight separation across 0..4000 nits in scRGB.
    let nit_levels = [
        0.0f32, 10.0, 40.0, 80.0, 150.0, 203.0, 500.0, 1000.0, 4000.0,
    ];
    let mut prev = 0u8;
    let mut mapped_levels = Vec::new();
    for (idx, nits) in nit_levels.iter().enumerate() {
        let scrgb = nits / SCRGB_WHITE_NITS;
        let out = scrgb_to_srgb_u8(scrgb, scrgb, scrgb);
        assert_eq!(out[0], out[1]);
        assert_eq!(out[1], out[2]);
        if idx > 0 {
            assert!(
                out[0] > prev,
                "expected strict highlight separation at {nits} nits: got {} <= {prev}",
                out[0]
            );
        }
        prev = out[0];
        mapped_levels.push(out[0]);
    }
    // 203 nits, 500 nits, and 1000 nits must NOT clip flat to 255.
    assert!(
        mapped_levels[5] < 250,
        "203 nits too bright: {}",
        mapped_levels[5]
    );
    assert!(
        mapped_levels[7] < 255,
        "1000 nits clipped flat: {}",
        mapped_levels[7]
    );

    // Stateless consistency: equivalent luminance produces identical sRGB via scRGB or direct linear.
    let via_scrgb = scrgb_to_srgb_u8(
        1000.0 / SCRGB_WHITE_NITS,
        200.0 / SCRGB_WHITE_NITS,
        50.0 / SCRGB_WHITE_NITS,
    );
    let via_linear = tonemap_hdr_linear_to_srgb_u8(
        1000.0 / SDR_REFERENCE_WHITE_NITS,
        200.0 / SDR_REFERENCE_WHITE_NITS,
        50.0 / SDR_REFERENCE_WHITE_NITS,
    );
    assert_eq!(via_scrgb, via_linear);

    // Non-finite and negative inputs never panic.
    let _ = scrgb_to_srgb_u8(f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
    let _ = tonemap_hdr_linear_to_srgb_u8(-5.0, f32::NAN, 1000.0);
}

#[test]
fn decodes_sdr_and_hdr_avif_without_altering_source_bytes() {
    let tmp_dir = unique_temp_dir("avif");

    // 1. 8-bit SDR RGBA AVIF
    let w = 16usize;
    let h = 16usize;
    let mut sdr_pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let r = if x < 8 { 220 } else { 30 };
            let g = if y < 8 { 40 } else { 200 };
            let b = 90;
            let a = if x < 8 && y < 8 { 128 } else { 255 };
            sdr_pixels.push(rgb::Rgba::new(r, g, b, a));
        }
    }
    let sdr_cfg = zenavif::EncoderConfig::new()
        .quality(95.0)
        .speed(10)
        .threads(Some(1));
    let sdr_encoded = zenavif::encode_rgba8(
        imgref::ImgRef::new(&sdr_pixels, w, h),
        &sdr_cfg,
        almost_enough::StopToken::new(almost_enough::Unstoppable),
    )
    .unwrap();
    let sdr_path = tmp_dir.join("sample_sdr.avif");
    std::fs::write(&sdr_path, &sdr_encoded.avif_file).unwrap();

    let decoded = decode_image_from_path(&sdr_path, None).unwrap();
    assert_eq!(decoded.entry.format, ImageFormatKind::Avif);
    assert_eq!(decoded.entry.width, 16);
    assert_eq!(decoded.entry.height, 16);
    assert_eq!(decoded.rgba.len(), 16 * 16 * 4);
    // Top-left quadrant: high R, low G, ~50% alpha.
    let tl = (2 * 16 + 2) * 4;
    assert!(decoded.rgba[tl] > 180 && decoded.rgba[tl + 1] < 80);
    assert!((decoded.rgba[tl + 3] as i32 - 128).abs() <= 16);
    // Bottom-right quadrant: low R, high G, opaque alpha.
    let br = (12 * 16 + 12) * 4;
    assert!(decoded.rgba[br] < 80 && decoded.rgba[br + 1] > 160);
    assert!(decoded.rgba[br + 3] > 240);
    assert_eq!(std::fs::read(&sdr_path).unwrap(), sdr_encoded.avif_file);

    // 2. 10-bit HDR PQ BT.2020 YCbCr AVIF (standard HDR10 AVIF representation)
    // Four vertical 8px-wide strips at 20, 203, 1000, and 4000 nits.
    let hw = 32usize;
    let hh = 16usize;
    let strip_nits = [20.0f32, 203.0, 1000.0, 4000.0];
    let mut hdr_pixels = Vec::with_capacity(hw * hh);
    for _y in 0..hh {
        for x in 0..hw {
            let nits = strip_nits[x / 8];
            let pq_u8 = (nits_to_pq(nits) * 255.0).round() as u8;
            hdr_pixels.push(rgb::Rgb::new(pq_u8, pq_u8, pq_u8));
        }
    }
    let hdr_cfg = zenavif::EncoderConfig::new()
        .quality(98.0)
        .speed(10)
        .bit_depth(zenavif::EncodeBitDepth::Ten)
        .color_model(zenavif::EncodeColorModel::YCbCr)
        .color_primaries(9) // BT.2020
        .transfer_characteristics(16) // SMPTE ST 2084 PQ
        .threads(Some(1));
    let hdr_encoded = zenavif::encode_rgb8(
        imgref::ImgRef::new(&hdr_pixels, hw, hh),
        &hdr_cfg,
        almost_enough::StopToken::new(almost_enough::Unstoppable),
    )
    .unwrap();
    let hdr_path = tmp_dir.join("sample_hdr_pq.avif");
    std::fs::write(&hdr_path, &hdr_encoded.avif_file).unwrap();

    let hdr_decoded = decode_image_from_path(&hdr_path, None).unwrap();
    assert_eq!(hdr_decoded.entry.format, ImageFormatKind::Avif);
    assert_eq!(hdr_decoded.entry.width, 32);
    assert_eq!(hdr_decoded.entry.height, 16);
    let sample_strip = |strip_idx: usize| -> u8 {
        let px = (8 * hw + strip_idx * 8 + 4) * 4;
        hdr_decoded.rgba[px]
    };
    let (v20, v203, v1000, v4000) = (
        sample_strip(0),
        sample_strip(1),
        sample_strip(2),
        sample_strip(3),
    );
    assert!(
        v20 < v203 && v203 < v1000 && v1000 < v4000,
        "HDR PQ AVIF strips must stay ordered and unclipped: 20n={v20}, 203n={v203}, 1000n={v1000}, 4000n={v4000}"
    );
    assert!(v203 < 250, "203-nit PQ diffuse white blew out: {v203}");
    assert!(v1000 < 255, "1000-nit PQ highlight clipped flat: {v1000}");

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn decodes_sdr_and_hdr_jxl_without_altering_source_bytes() {
    let tmp_dir = unique_temp_dir("jxl");

    // 1. Lossless 8-bit SDR RGBA JXL
    let w = 16u32;
    let h = 12u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = (x * 16) as u8;
            rgba[i + 1] = (y * 20) as u8;
            rgba[i + 2] = 128;
            rgba[i + 3] = if x < 4 { 180 } else { 255 };
        }
    }
    rgba[0..4].copy_from_slice(&[12, 34, 56, 180]);
    let last = ((h - 1) * w + (w - 1)) as usize * 4;
    rgba[last..last + 4].copy_from_slice(&[210, 180, 90, 255]);

    let sdr_jxl = jxl_encoder::LosslessConfig::new()
        .encode(&rgba, w, h, jxl_encoder::PixelLayout::Rgba8)
        .unwrap();
    let sdr_path = tmp_dir.join("sample_sdr.jxl");
    std::fs::write(&sdr_path, &sdr_jxl).unwrap();

    let decoded = decode_image_from_path(&sdr_path, None).unwrap();
    assert_eq!(decoded.entry.format, ImageFormatKind::Jxl);
    assert_eq!(decoded.entry.width, w);
    assert_eq!(decoded.entry.height, h);
    assert_eq!(&decoded.rgba[0..4], &[12, 34, 56, 180]);
    assert_eq!(&decoded.rgba[last..last + 4], &[210, 180, 90, 255]);
    assert_eq!(std::fs::read(&sdr_path).unwrap(), sdr_jxl);

    // 2. 16-bit HDR PQ BT.2100 JXL
    let hw = 32u32;
    let hh = 8u32;
    let strip_nits = [20.0f32, 203.0, 1000.0, 4000.0];
    let mut rgb16_bytes = Vec::with_capacity((hw * hh * 6) as usize);
    for _y in 0..hh {
        for x in 0..hw {
            let nits = strip_nits[(x / 8) as usize];
            let pq_u16 = (nits_to_pq(nits) * 65535.0).round() as u16;
            for _ in 0..3 {
                rgb16_bytes.extend_from_slice(&pq_u16.to_ne_bytes());
            }
        }
    }
    let hdr_jxl = jxl_encoder::LosslessConfig::new()
        .encode_request(hw, hh, jxl_encoder::PixelLayout::Rgb16)
        .with_color_encoding(jxl_encoder::ColorEncoding::bt2100_pq())
        .encode(&rgb16_bytes)
        .unwrap();
    let hdr_path = tmp_dir.join("sample_hdr_pq.jxl");
    std::fs::write(&hdr_path, &hdr_jxl).unwrap();

    let hdr_decoded = decode_image_from_path(&hdr_path, None).unwrap();
    assert_eq!(hdr_decoded.entry.format, ImageFormatKind::Jxl);
    assert_eq!(hdr_decoded.entry.width, hw);
    assert_eq!(hdr_decoded.entry.height, hh);
    let sample_strip = |strip_idx: usize| -> u8 {
        let px = ((4 * hw as usize) + strip_idx * 8 + 4) * 4;
        hdr_decoded.rgba[px]
    };
    let (v20, v203, v1000, v4000) = (
        sample_strip(0),
        sample_strip(1),
        sample_strip(2),
        sample_strip(3),
    );
    assert!(
        v20 < v203 && v203 < v1000 && v1000 < v4000,
        "HDR PQ JXL strips must stay ordered and unclipped: 20n={v20}, 203n={v203}, 1000n={v1000}, 4000n={v4000}"
    );
    assert!(v203 < 250, "203-nit JXL diffuse white blew out: {v203}");
    assert!(v1000 < 255, "1000-nit JXL highlight clipped flat: {v1000}");

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn decodes_sdr_and_hdr_scrgb_jxr_without_altering_source_bytes() {
    use jxr::{ChannelLayout, EncodeRequest, PixelFormat, SourceImage, SourceSamples};

    let tmp_dir = unique_temp_dir("jxr");

    // 1. Lossless 8-bit SDR RGBA JXR
    let w = 16u32;
    let h = 16u32;
    let mut sdr_rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            sdr_rgba[i] = (x * 16) as u8;
            sdr_rgba[i + 1] = (y * 16) as u8;
            sdr_rgba[i + 2] = 100;
            sdr_rgba[i + 3] = if x < 8 { 200 } else { 255 };
        }
    }
    sdr_rgba[0..4].copy_from_slice(&[15, 45, 95, 200]);
    let sdr_src = SourceImage::new(
        w,
        h,
        PixelFormat::U8(ChannelLayout::Rgba),
        SourceSamples::U8(&sdr_rgba),
    )
    .unwrap();
    let sdr_jxr = jxr::encode(&sdr_src, &EncodeRequest::lossless()).unwrap();
    let sdr_path = tmp_dir.join("sample_sdr.jxr");
    std::fs::write(&sdr_path, &sdr_jxr).unwrap();

    let sdr_decoded = decode_image_from_path(&sdr_path, None).unwrap();
    assert_eq!(sdr_decoded.entry.format, ImageFormatKind::Jxr);
    assert_eq!(sdr_decoded.entry.width, w);
    assert_eq!(sdr_decoded.entry.height, h);
    assert_eq!(&sdr_decoded.rgba[0..4], &[15, 45, 95, 200]);
    assert_eq!(std::fs::read(&sdr_path).unwrap(), sdr_jxr);

    // 2. Lossless 16-bit half-float scRGB RGBA JXR (64bppRGBAHalf Windows HDR game screenshot format)
    let hw = 32u32;
    let hh = 16u32;
    // 4 horizontal bands of luminance: 40 nits (0.5), 203 nits (2.5375), 1000 nits (12.5), 4000 nits (50.0)
    // plus a wide-gamut negative-channel pixel in the last row.
    let scrgb_bands = [0.5f32, 2.5375, 12.5, 50.0];
    let mut f16_rgba = Vec::with_capacity((hw * hh * 4) as usize);
    for y in 0..hh {
        for x in 0..hw {
            let (r, g, b, a) = if y == hh - 1 && x == 0 {
                // Wide-gamut saturated green with negative scRGB R/B channels.
                (-0.25f32, 2.5f32, -0.15f32, 1.0f32)
            } else {
                let v = scrgb_bands[(x / 8) as usize];
                (v, v, v, 1.0f32)
            };
            f16_rgba.push(f32_to_f16_bits(r));
            f16_rgba.push(f32_to_f16_bits(g));
            f16_rgba.push(f32_to_f16_bits(b));
            f16_rgba.push(f32_to_f16_bits(a));
        }
    }
    let hdr_f16_src = SourceImage::new(
        hw,
        hh,
        PixelFormat::F16(ChannelLayout::Rgba),
        SourceSamples::F16(&f16_rgba),
    )
    .unwrap();
    let hdr_f16_jxr = jxr::encode(&hdr_f16_src, &EncodeRequest::lossless()).unwrap();
    let hdr_f16_path = tmp_dir.join("game_hdr_scrgb_f16.jxr");
    std::fs::write(&hdr_f16_path, &hdr_f16_jxr).unwrap();

    let hdr_decoded = decode_image_from_path(&hdr_f16_path, None).unwrap();
    assert_eq!(hdr_decoded.entry.format, ImageFormatKind::Jxr);
    assert_eq!(hdr_decoded.entry.width, hw);
    assert_eq!(hdr_decoded.entry.height, hh);
    assert_eq!(hdr_decoded.rgba.len(), (hw * hh * 4) as usize);

    let sample_band = |band_idx: usize| -> [u8; 4] {
        let px = ((4 * hw as usize) + band_idx * 8 + 4) * 4;
        [
            hdr_decoded.rgba[px],
            hdr_decoded.rgba[px + 1],
            hdr_decoded.rgba[px + 2],
            hdr_decoded.rgba[px + 3],
        ]
    };
    let b40 = sample_band(0);
    let b203 = sample_band(1);
    let b1000 = sample_band(2);
    let b4000 = sample_band(3);
    assert_eq!(b40[3], 255);
    assert_eq!(b4000[3], 255);
    assert!(
        b40[0] < b203[0] && b203[0] < b1000[0] && b1000[0] < b4000[0],
        "HDR scRGB F16 JXR bands must be strictly ordered: 40n={b40:?}, 203n={b203:?}, 1000n={b1000:?}, 4000n={b4000:?}"
    );
    assert!(
        b203[0] < 250,
        "203-nit JXR diffuse white blew out: {b203:?}"
    );
    assert!(
        b1000[0] < 255,
        "1000-nit JXR highlight clipped flat: {b1000:?}"
    );

    // Wide-gamut negative-channel pixel decodes to valid saturated green without crashing or inverting.
    let wg_idx = ((hh - 1) * hw) as usize * 4;
    let wg = &hdr_decoded.rgba[wg_idx..wg_idx + 4];
    assert!(
        wg[1] > 180 && wg[1] > wg[0] && wg[1] > wg[2],
        "unexpected wide-gamut green: {wg:?}"
    );
    assert_eq!(std::fs::read(&hdr_f16_path).unwrap(), hdr_f16_jxr);

    // 3. Lossless 32-bit float scRGB RGB JXR (96bppRGBFloat)
    let mut f32_rgb = Vec::with_capacity((16 * 16 * 3) as usize);
    for _y in 0..16 {
        for x in 0..16 {
            let v = if x < 8 { 1.0f32 } else { 15.0f32 };
            f32_rgb.extend_from_slice(&[v, v, v]);
        }
    }
    let hdr_f32_src = SourceImage::new(
        16,
        16,
        PixelFormat::F32(ChannelLayout::Rgb),
        SourceSamples::F32(&f32_rgb),
    )
    .unwrap();
    let hdr_f32_jxr = jxr::encode(&hdr_f32_src, &EncodeRequest::lossless()).unwrap();
    let hdr_f32_path = tmp_dir.join("game_hdr_scrgb_f32.jxr");
    std::fs::write(&hdr_f32_path, &hdr_f32_jxr).unwrap();

    let f32_decoded = decode_image_from_path(&hdr_f32_path, None).unwrap();
    assert_eq!(f32_decoded.entry.format, ImageFormatKind::Jxr);
    assert_eq!(f32_decoded.entry.width, 16);
    assert_eq!(f32_decoded.entry.height, 16);
    let left = f32_decoded.rgba[(4 * 16 + 4) * 4];
    let right = f32_decoded.rgba[(4 * 16 + 12) * 4];
    assert!(
        left < right && right < 255,
        "F32 scRGB JXR highlight check failed: left={left}, right={right}"
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn exif_orientation_parser_and_transforms_cover_all_8_orientations() {
    // Little-endian & big-endian raw TIFF headers.
    for orientation in 1u16..=8 {
        let le = build_minimal_exif_le(orientation);
        let be = build_minimal_exif_be(orientation);
        assert_eq!(parse_exif_orientation(&le), Some(orientation));
        assert_eq!(parse_exif_orientation(&be), Some(orientation));

        // With `Exif\0\0` prefix.
        let mut with_prefix = b"Exif\0\0".to_vec();
        with_prefix.extend_from_slice(&le);
        assert_eq!(parse_exif_orientation(&with_prefix), Some(orientation));

        // With ISO/IEC 23008-12 4-byte `exif_tiff_header_offset` prefix.
        let mut with_heif_offset = 6u32.to_be_bytes().to_vec();
        with_heif_offset.extend_from_slice(b"Exif\0\0");
        with_heif_offset.extend_from_slice(&be);
        assert_eq!(parse_exif_orientation(&with_heif_offset), Some(orientation));
    }

    // Out-of-range and malformed EXIF inputs fail safely without panicking.
    assert_eq!(parse_exif_orientation(&build_minimal_exif_le(0)), None);
    assert_eq!(parse_exif_orientation(&build_minimal_exif_le(9)), None);
    assert_eq!(parse_exif_orientation(b""), None);
    assert_eq!(parse_exif_orientation(b"II\x2A\x00"), None);
    assert_eq!(parse_exif_orientation(b"not exif data"), None);

    // Asymmetric 3x2 image with uniquely tagged pixels: (x, y) -> [x, y, 100, 255].
    let src_w = 3u32;
    let src_h = 2u32;
    let mut src = Vec::with_capacity((src_w * src_h * 4) as usize);
    for y in 0..src_h {
        for x in 0..src_w {
            src.extend_from_slice(&[x as u8, y as u8, 100, 255]);
        }
    }
    let pixel_at = |w: u32, buf: &[u8], x: u32, y: u32| -> (u8, u8) {
        let i = ((y * w + x) * 4) as usize;
        (buf[i], buf[i + 1])
    };

    // 1: Normal -> (0,0) stays (0,0), (2,0) stays (2,0), (0,1) stays (0,1)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src.clone(), 1);
    assert_eq!((w, h), (3, 2));
    assert_eq!(pixel_at(w, &b, 0, 0), (0, 0));
    assert_eq!(pixel_at(w, &b, 2, 1), (2, 1));

    // 2: Flip horizontal -> top-left gets old top-right (2,0)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src.clone(), 2);
    assert_eq!((w, h), (3, 2));
    assert_eq!(pixel_at(w, &b, 0, 0), (2, 0));
    assert_eq!(pixel_at(w, &b, 2, 1), (0, 1));

    // 3: Rotate 180 -> top-left gets old bottom-right (2,1)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src.clone(), 3);
    assert_eq!((w, h), (3, 2));
    assert_eq!(pixel_at(w, &b, 0, 0), (2, 1));
    assert_eq!(pixel_at(w, &b, 2, 1), (0, 0));

    // 4: Flip vertical -> top-left gets old bottom-left (0,1)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src.clone(), 4);
    assert_eq!((w, h), (3, 2));
    assert_eq!(pixel_at(w, &b, 0, 0), (0, 1));
    assert_eq!(pixel_at(w, &b, 2, 1), (2, 0));

    // 5: Transpose -> swaps dimensions to 2x3; (x,y) -> (y,x)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src.clone(), 5);
    assert_eq!((w, h), (2, 3));
    assert_eq!(pixel_at(w, &b, 0, 0), (0, 0));
    assert_eq!(pixel_at(w, &b, 1, 2), (2, 1));

    // 6: Rotate 90 CW -> swaps dimensions to 2x3; old top-left (0,0) moves to top-right (1,0)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src.clone(), 6);
    assert_eq!((w, h), (2, 3));
    assert_eq!(pixel_at(w, &b, 1, 0), (0, 0));
    assert_eq!(pixel_at(w, &b, 0, 0), (0, 1));
    assert_eq!(pixel_at(w, &b, 1, 2), (2, 0));

    // 7: Transverse -> swaps dimensions to 2x3; old bottom-right (2,1) moves to top-left (0,0)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src.clone(), 7);
    assert_eq!((w, h), (2, 3));
    assert_eq!(pixel_at(w, &b, 0, 0), (2, 1));
    assert_eq!(pixel_at(w, &b, 1, 2), (0, 0));

    // 8: Rotate 90 CCW (270 CW) -> swaps dimensions to 2x3; old top-left (0,0) moves to bottom-left (0,2)
    let (w, h, b) = apply_exif_orientation(src_w, src_h, src, 8);
    assert_eq!((w, h), (2, 3));
    assert_eq!(pixel_at(w, &b, 0, 2), (0, 0));
    assert_eq!(pixel_at(w, &b, 0, 0), (2, 0));
    assert_eq!(pixel_at(w, &b, 1, 2), (0, 1));
}

#[test]
fn decodes_sdr_hdr_and_oriented_heic_and_heif_without_altering_source_bytes() {
    let tmp_dir = unique_temp_dir("heic-heif");

    // 1. 8-bit SDR RGBA HEIC with alpha auxiliary plane.
    let w = 16u32;
    let h = 16u32;
    let mut sdr_rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = if x < 8 { 220 } else { 30 };
            let g = if y < 8 { 40 } else { 200 };
            let b = 90;
            let a = if x < 8 && y < 8 { 128 } else { 255 };
            sdr_rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    let sdr_opts = heifer::EncodeOptions::new()
        .with_quality(95)
        .with_speed(heifer::EncodeSpeed::Fast)
        .with_max_threads(1);
    let sdr_bytes = heifer::encode_rgba8(w, h, &sdr_rgba, &sdr_opts).unwrap();
    let sdr_path = tmp_dir.join("phone_sdr.heic");
    std::fs::write(&sdr_path, &sdr_bytes).unwrap();

    let decoded_sdr = decode_image_from_path(&sdr_path, None).unwrap();
    assert_eq!(decoded_sdr.entry.format, ImageFormatKind::Heic);
    assert_eq!(decoded_sdr.entry.format.badge_name(), "HEIC");
    assert_eq!(decoded_sdr.entry.width, 16);
    assert_eq!(decoded_sdr.entry.height, 16);
    let tl = &decoded_sdr.rgba[((2 * 16 + 2) * 4)..((2 * 16 + 2) * 4 + 4)];
    let br = &decoded_sdr.rgba[((12 * 16 + 12) * 4)..((12 * 16 + 12) * 4 + 4)];
    assert!(tl[0] > 180 && tl[1] < 80, "top-left pixel mismatch: {tl:?}");
    assert!(
        (tl[3] as i16 - 128).abs() <= 16,
        "top-left alpha mismatch: {tl:?}"
    );
    assert!(
        br[0] < 70 && br[1] > 160 && br[3] >= 245,
        "bottom-right pixel mismatch: {br:?}"
    );
    assert_eq!(std::fs::read(&sdr_path).unwrap(), sdr_bytes);

    // 2. 10-bit HDR PQ BT.2020 HEIC (4 horizontal luminance bands: 20, 203, 1000, 4000 nits).
    let pq_w = 32u32;
    let pq_h = 32u32;
    let mut pq_data = Vec::with_capacity((pq_w * pq_h * 4) as usize);
    let band_nits = [20.0f32, 203.0, 1000.0, 4000.0];
    for y in 0..pq_h {
        let band = (y as usize / 8).min(3);
        let code = (nits_to_pq(band_nits[band]) * 1023.0).round() as u16;
        for _x in 0..pq_w {
            pq_data.extend_from_slice(&[code, code, code, 1023]);
        }
    }
    let pq_img = heifer::Image::new(pq_w, pq_h, 10, false, pq_data);
    let pq_opts = heifer::EncodeOptions::new()
        .with_hdr_pq()
        .with_quality(95)
        .with_speed(heifer::EncodeSpeed::Fast)
        .with_max_threads(1);
    let pq_bytes = heifer::encode(&pq_img, &pq_opts).unwrap();
    let pq_path = tmp_dir.join("hdr_pq.heic");
    std::fs::write(&pq_path, &pq_bytes).unwrap();

    let decoded_pq = decode_image_from_path(&pq_path, None).unwrap();
    assert_eq!(decoded_pq.entry.format, ImageFormatKind::Heic);
    assert_eq!(decoded_pq.entry.width, pq_w);
    assert_eq!(decoded_pq.entry.height, pq_h);
    let band_luma = |row: usize| -> u8 { decoded_pq.rgba[(row * pq_w as usize + 16) * 4] };
    let v20 = band_luma(4);
    let v203 = band_luma(12);
    let v1000 = band_luma(20);
    let v4000 = band_luma(28);
    assert!(
        v20 < v203 && v203 < v1000 && v1000 < v4000,
        "10-bit PQ HEIC bands must be strictly ordered: 20n={v20}, 203n={v203}, 1000n={v1000}, 4000n={v4000}"
    );
    assert!(v203 < 250, "203-nit PQ HEIC diffuse white blew out: {v203}");
    assert!(
        v1000 < 255,
        "1000-nit PQ HEIC highlight clipped flat: {v1000}"
    );
    assert_eq!(std::fs::read(&pq_path).unwrap(), pq_bytes);

    // 3. 10-bit HDR HLG BT.2020 HEIF (rewritten to `mif1`/`miaf` brands so it exercises `.heif`).
    let hlg_w = 32u32;
    let hlg_h = 24u32;
    let mut hlg_data = Vec::with_capacity((hlg_w * hlg_h * 4) as usize);
    let hlg_levels = [0.25f32, 0.75, 1.0];
    for y in 0..hlg_h {
        let band = (y as usize / 8).min(2);
        let code = (hlg_levels[band] * 1023.0).round() as u16;
        for _x in 0..hlg_w {
            hlg_data.extend_from_slice(&[code, code, code, 1023]);
        }
    }
    let hlg_img = heifer::Image::new(hlg_w, hlg_h, 10, false, hlg_data);
    let hlg_opts = heifer::EncodeOptions::new()
        .with_hdr_hlg()
        .with_quality(95)
        .with_speed(heifer::EncodeSpeed::Fast)
        .with_max_threads(1);
    let mut hlg_bytes = heifer::encode(&hlg_img, &hlg_opts).unwrap();
    // Rewrite `ftyp` box brands to generic HEIF (`mif1` + `miaf`) to verify `.heif` routing.
    let ftyp_size = u32::from_be_bytes(hlg_bytes[0..4].try_into().unwrap()) as usize;
    assert_eq!(&hlg_bytes[4..8], b"ftyp");
    hlg_bytes[8..12].copy_from_slice(b"mif1");
    let mut pos = 16;
    while pos + 4 <= ftyp_size {
        if &hlg_bytes[pos..pos + 4] == b"heic" || &hlg_bytes[pos..pos + 4] == b"heix" {
            hlg_bytes[pos..pos + 4].copy_from_slice(b"miaf");
        }
        pos += 4;
    }
    let hlg_path = tmp_dir.join("hdr_hlg.heif");
    std::fs::write(&hlg_path, &hlg_bytes).unwrap();

    let decoded_hlg = decode_image_from_path(&hlg_path, None).unwrap();
    assert_eq!(decoded_hlg.entry.format, ImageFormatKind::Heif);
    assert_eq!(decoded_hlg.entry.format.badge_name(), "HEIF");
    assert_eq!(decoded_hlg.entry.width, hlg_w);
    assert_eq!(decoded_hlg.entry.height, hlg_h);
    let hlg_luma = |row: usize| -> u8 { decoded_hlg.rgba[(row * hlg_w as usize + 16) * 4] };
    let h025 = hlg_luma(4);
    let h075 = hlg_luma(12);
    let h100 = hlg_luma(20);
    assert!(
        h025 < h075 && h075 < h100,
        "10-bit HLG HEIF bands must be strictly ordered: 0.25={h025}, 0.75={h075}, 1.0={h100}"
    );
    assert!(h075 < 250, "HLG 0.75 diffuse white blew out: {h075}");
    assert_eq!(std::fs::read(&hlg_path).unwrap(), hlg_bytes);

    // 4. EXIF-oriented HEIC (no container `irot`, EXIF Orientation = 6 => 90° CW).
    // Asymmetric 16x8 image with a bright red 6x6 marker at the top-left corner.
    let ow = 16u32;
    let oh = 8u32;
    let mut orient_data = Vec::with_capacity((ow * oh * 4) as usize);
    for y in 0..oh {
        for x in 0..ow {
            if x < 6 && y < 6 {
                orient_data.extend_from_slice(&[240u16, 20, 20, 255]);
            } else {
                orient_data.extend_from_slice(&[20u16, 40, 220, 255]);
            }
        }
    }
    let orient_img = heifer::Image::new(ow, oh, 8, false, orient_data);
    let mut metadata = heifer::Metadata::new();
    let exif_orig = build_minimal_exif_le(1);
    metadata.exif = Some(exif_orig.clone());
    let mut orient_bytes = heifer::encode_with_metadata(&orient_img, &metadata, &sdr_opts).unwrap();
    // Patch the embedded EXIF Orientation value (1 -> 6) inside the uncompressed `Exif` payload.
    let exif_pos = orient_bytes
        .windows(exif_orig.len())
        .position(|w| w == exif_orig.as_slice())
        .expect("embedded EXIF payload must exist in encoded HEIC");
    let exif_rot6 = build_minimal_exif_le(6);
    orient_bytes[exif_pos..exif_pos + exif_rot6.len()].copy_from_slice(&exif_rot6);
    let orient_path = tmp_dir.join("exif_rotated.heic");
    std::fs::write(&orient_path, &orient_bytes).unwrap();

    let decoded_orient = decode_image_from_path(&orient_path, None).unwrap();
    assert_eq!(decoded_orient.entry.width, 8);
    assert_eq!(decoded_orient.entry.height, 16);
    // After 90° CW rotation of 16x8 -> 8x16, old top-left (0..6, 0..6) moves to top-right (2..8, 0..6).
    let tr = &decoded_orient.rgba[((2 * 8 + 5) * 4)..((2 * 8 + 5) * 4 + 4)];
    let bl = &decoded_orient.rgba[((12 * 8 + 2) * 4)..((12 * 8 + 2) * 4 + 4)];
    assert!(
        tr[0] > 180 && tr[2] < 80,
        "rotated top-right marker should be red: {tr:?}"
    );
    assert!(
        bl[2] > 170 && bl[0] < 80,
        "rotated bottom-left background should be blue: {bl:?}"
    );
    assert_eq!(std::fs::read(&orient_path).unwrap(), orient_bytes);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn decodes_sdr_16bit_hdr_float_and_oriented_tiff_without_altering_source_bytes() {
    use tiff::encoder::{colortype, Compression, TiffEncoder};
    use tiff::tags::Tag;

    let tmp_dir = unique_temp_dir("tiff");

    // 1. LZW-compressed 8-bit SDR RGBA TIFF (lossless pixel-exact verification).
    let w = 16u32;
    let h = 12u32;
    let mut rgba8 = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba8.extend_from_slice(&[
                if x < 8 { 230 } else { 25 },
                if y < 6 { 50 } else { 210 },
                120,
                if x < 4 { 140 } else { 255 },
            ]);
        }
    }
    let mut tiff8_buf = Cursor::new(Vec::new());
    TiffEncoder::new(&mut tiff8_buf)
        .unwrap()
        .with_compression(Compression::Lzw)
        .write_image::<colortype::RGBA8>(w, h, &rgba8)
        .unwrap();
    let tiff8_bytes = tiff8_buf.into_inner();
    let tiff8_path = tmp_dir.join("lossless_rgba8.tiff");
    std::fs::write(&tiff8_path, &tiff8_bytes).unwrap();

    let dec8 = decode_image_from_path(&tiff8_path, None).unwrap();
    assert_eq!(dec8.entry.format, ImageFormatKind::Tiff);
    assert_eq!(dec8.entry.format.badge_name(), "TIFF");
    assert_eq!(dec8.entry.width, w);
    assert_eq!(dec8.entry.height, h);
    assert_eq!(dec8.rgba, rgba8);
    assert_eq!(std::fs::read(&tiff8_path).unwrap(), tiff8_bytes);

    // 2. Deflate-compressed 16-bit RGB TIFF (`.tif` extension).
    let mut rgb16 = Vec::with_capacity((8 * 8 * 3) as usize);
    for _ in 0..(8 * 8) {
        rgb16.extend_from_slice(&[65535u16, 32768u16, 0u16]);
    }
    let mut tiff16_buf = Cursor::new(Vec::new());
    TiffEncoder::new(&mut tiff16_buf)
        .unwrap()
        .with_compression(Compression::Deflate(tiff::encoder::DeflateLevel::Fast))
        .write_image::<colortype::RGB16>(8, 8, &rgb16)
        .unwrap();
    let tiff16_bytes = tiff16_buf.into_inner();
    let tiff16_path = tmp_dir.join("depth16.tif");
    std::fs::write(&tiff16_path, &tiff16_bytes).unwrap();

    let dec16 = decode_image_from_path(&tiff16_path, None).unwrap();
    assert_eq!(dec16.entry.format, ImageFormatKind::Tiff);
    assert_eq!(dec16.entry.width, 8);
    assert_eq!(dec16.entry.height, 8);
    assert_eq!(dec16.rgba[0], 255);
    assert!((dec16.rgba[1] as i16 - 128).abs() <= 1);
    assert_eq!(dec16.rgba[2], 0);
    assert_eq!(dec16.rgba[3], 255);
    assert_eq!(std::fs::read(&tiff16_path).unwrap(), tiff16_bytes);

    // 3. 32-bit float HDR linear RGB TIFF (strips at linear 0.1, 1.0, 5.0, 20.0).
    let hw = 16u32;
    let hh = 16u32;
    let mut hdr_f32 = Vec::with_capacity((hw * hh * 3) as usize);
    let levels = [0.1f32, 1.0, 5.0, 20.0];
    for y in 0..hh {
        let v = levels[(y as usize / 4).min(3)];
        for _x in 0..hw {
            hdr_f32.extend_from_slice(&[v, v, v]);
        }
    }
    let mut tiff_hdr_buf = Cursor::new(Vec::new());
    TiffEncoder::new(&mut tiff_hdr_buf)
        .unwrap()
        .write_image::<colortype::RGB32Float>(hw, hh, &hdr_f32)
        .unwrap();
    let tiff_hdr_bytes = tiff_hdr_buf.into_inner();
    let tiff_hdr_path = tmp_dir.join("hdr_linear_f32.tiff");
    std::fs::write(&tiff_hdr_path, &tiff_hdr_bytes).unwrap();

    let dec_hdr = decode_image_from_path(&tiff_hdr_path, None).unwrap();
    assert_eq!(dec_hdr.entry.format, ImageFormatKind::Tiff);
    let strip_val = |row: usize| -> u8 { dec_hdr.rgba[(row * hw as usize + 8) * 4] };
    let s01 = strip_val(2);
    let s10 = strip_val(6);
    let s50 = strip_val(10);
    let s200 = strip_val(14);
    assert!(
        s01 < s10 && s10 < s50 && s50 < s200,
        "HDR float TIFF bands must be strictly ordered: 0.1={s01}, 1.0={s10}, 5.0={s50}, 20.0={s200}"
    );
    assert!(s10 < 250, "1.0 linear TIFF diffuse white blew out: {s10}");
    assert!(s50 < 255, "5.0 linear TIFF highlight clipped flat: {s50}");
    assert_eq!(std::fs::read(&tiff_hdr_path).unwrap(), tiff_hdr_bytes);

    // 4. Oriented TIFF (Tag::Orientation = 6 => 90° CW) on asymmetric 12x6 image.
    let ow = 12u32;
    let oh = 6u32;
    let mut rgb_orient = vec![10u8; (ow * oh * 3) as usize];
    // Mark top-left pixel (0, 0) bright green.
    rgb_orient[0] = 20;
    rgb_orient[1] = 240;
    rgb_orient[2] = 30;
    let mut orient_buf = Cursor::new(Vec::new());
    {
        let mut enc = TiffEncoder::new(&mut orient_buf).unwrap();
        let mut img = enc.new_image::<colortype::RGB8>(ow, oh).unwrap();
        img.encoder().write_tag(Tag::Orientation, 6u16).unwrap();
        img.write_data(&rgb_orient).unwrap();
    }
    let orient_bytes = orient_buf.into_inner();
    let orient_path = tmp_dir.join("rotated_cw90.tif");
    std::fs::write(&orient_path, &orient_bytes).unwrap();

    let dec_orient = decode_image_from_path(&orient_path, None).unwrap();
    assert_eq!(dec_orient.entry.width, 6);
    assert_eq!(dec_orient.entry.height, 12);
    // Old (0, 0) moves to top-right (5, 0) in 6x12 output.
    let px = &dec_orient.rgba[(5 * 4)..(5 * 4 + 4)];
    assert_eq!(px, &[20, 240, 30, 255]);
    assert_eq!(std::fs::read(&orient_path).unwrap(), orient_bytes);

    // 5. Oversized TIFF header (> 16,384 px) is rejected cleanly before pixel allocation.
    let mut huge_tiff = Vec::new();
    huge_tiff.extend_from_slice(b"II");
    huge_tiff.extend_from_slice(&42u16.to_le_bytes());
    huge_tiff.extend_from_slice(&8u32.to_le_bytes());
    huge_tiff.extend_from_slice(&7u16.to_le_bytes()); // 7 IFD entries (sorted by tag ID)
    let write_ifd_u32 = |buf: &mut Vec<u8>, tag: u16, ty: u16, val: u32| {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&ty.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&val.to_le_bytes());
    };
    // ImageWidth (256) = 20000
    write_ifd_u32(&mut huge_tiff, 256, 4, 20_000);
    // ImageLength (257) = 16
    write_ifd_u32(&mut huge_tiff, 257, 4, 16);
    // BitsPerSample (258) = 8
    write_ifd_u32(&mut huge_tiff, 258, 3, 8);
    // PhotometricInterpretation (262) = 1 (BlackIsZero)
    write_ifd_u32(&mut huge_tiff, 262, 3, 1);
    // StripOffsets (273) = 128
    write_ifd_u32(&mut huge_tiff, 273, 4, 128);
    // SamplesPerPixel (277) = 1
    write_ifd_u32(&mut huge_tiff, 277, 3, 1);
    // StripByteCounts (279) = 16
    write_ifd_u32(&mut huge_tiff, 279, 4, 16);
    huge_tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0
    let huge_path = tmp_dir.join("too_wide.tiff");
    std::fs::write(&huge_path, &huge_tiff).unwrap();
    let huge_err = match decode_image_from_path(&huge_path, None) {
        Ok(_) => panic!("oversized TIFF header should be rejected"),
        Err(err) => err,
    };
    assert!(
        huge_err.contains("16384"),
        "expected dimension limit error, got: {huge_err}"
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn corrupted_avif_jxl_jxr_fail_gracefully_without_panicking() {
    let tmp_dir = unique_temp_dir("corrupt");

    let cases: [(&str, &[u8]); 6] = [
        (
            "broken.avif",
            b"\x00\x00\x00\x18ftypavif\x00\x00\x00\x00mif1avifGARBAGE",
        ),
        (
            "broken.heic",
            b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heicGARBAGE",
        ),
        (
            "broken.heif",
            b"\x00\x00\x00\x18ftypmif1\x00\x00\x00\x00mif1miafGARBAGE",
        ),
        (
            "broken.tiff",
            &[0x49, 0x49, 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00, 0xFF],
        ),
        ("broken.jxl", &[0xFF, 0x0A, 0xFF, 0xFF, 0xFF, 0x00, 0x01]),
        (
            "broken.jxr",
            &[0x49, 0x49, 0xBC, 0x01, 0x08, 0x00, 0x00, 0x00, 0xFF],
        ),
    ];
    for (name, bytes) in cases {
        let path = tmp_dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let res = decode_image_from_path(&path, None);
        assert!(
            res.is_err(),
            "{name} should return Err on truncated/corrupt input"
        );
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn session_and_cli_support_avif_jxl_jxr_entries() {
    use tiff::encoder::{colortype, TiffEncoder};

    let tmp_dir = unique_temp_dir("session-new-fmts");
    let session_file = tmp_dir.join("session.json");
    let comparison_json = tmp_dir.join("comparison.json");

    let cli_paths = parse_cli_paths(vec![
        OsString::from("upscale-compare.exe"),
        OsString::from("C:\\captures\\hdr_game.jxr"),
        OsString::from("C:\\captures\\shot.avif"),
        OsString::from("C:\\captures\\shot.jxl"),
        OsString::from("C:\\captures\\photo.heic"),
        OsString::from("C:\\captures\\photo.heif"),
        OsString::from("C:\\captures\\render.tiff"),
    ]);
    assert_eq!(cli_paths.len(), 6);

    // Create real tiny HEIC, HEIF, and TIFF files on disk for full comparison `.json` import round-trip.
    let opts = heifer::EncodeOptions::new()
        .with_quality(90)
        .with_speed(heifer::EncodeSpeed::Fast)
        .with_max_threads(1);
    let heic_bytes = heifer::encode_rgba8(8, 8, &vec![180u8; 8 * 8 * 4], &opts).unwrap();
    let heic_path = tmp_dir.join("sample.heic");
    std::fs::write(&heic_path, &heic_bytes).unwrap();

    let mut heif_bytes = heic_bytes.clone();
    let ftyp_size = u32::from_be_bytes(heif_bytes[0..4].try_into().unwrap()) as usize;
    heif_bytes[8..12].copy_from_slice(b"mif1");
    let mut pos = 16;
    while pos + 4 <= ftyp_size {
        if &heif_bytes[pos..pos + 4] == b"heic" || &heif_bytes[pos..pos + 4] == b"heix" {
            heif_bytes[pos..pos + 4].copy_from_slice(b"miaf");
        }
        pos += 4;
    }
    let heif_path = tmp_dir.join("sample.heif");
    std::fs::write(&heif_path, &heif_bytes).unwrap();

    let mut tiff_buf = Cursor::new(Vec::new());
    TiffEncoder::new(&mut tiff_buf)
        .unwrap()
        .write_image::<colortype::RGB8>(8, 8, &[90u8; 8 * 8 * 3])
        .unwrap();
    let tiff_path = tmp_dir.join("sample.tif");
    std::fs::write(&tiff_path, tiff_buf.into_inner()).unwrap();

    let make = |id: &str, name: &str, format: ImageFormatKind| ImageEntry {
        id: id.to_string(),
        path: PathBuf::from(format!("C:\\captures\\{name}")),
        name: name.to_string(),
        label: name.to_string(),
        width: 3840,
        height: 2160,
        file_size: 4_000_000,
        format,
        metadata: ImageMetadata::default(),
    };
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make("1", "hdr.jxr", ImageFormatKind::Jxr),
            make("2", "dlss.avif", ImageFormatKind::Avif),
            make("3", "native.jxl", ImageFormatKind::Jxl),
            decode_image_from_path(&heic_path, None).unwrap().entry,
            decode_image_from_path(&heif_path, None).unwrap().entry,
            decode_image_from_path(&tiff_path, None).unwrap().entry,
        ])
        .unwrap();

    let saved = SavedSession::new(
        state.images.clone(),
        state.config.clone(),
        state.metadata.clone(),
        state.alignment_choices.clone(),
    );
    save_session_to(&session_file, &saved).unwrap();

    let restored = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored.images[0].format, ImageFormatKind::Jxr);
    assert_eq!(restored.images[1].format, ImageFormatKind::Avif);
    assert_eq!(restored.images[2].format, ImageFormatKind::Jxl);
    assert_eq!(restored.images[3].format, ImageFormatKind::Heic);
    assert_eq!(restored.images[4].format, ImageFormatKind::Heif);
    assert_eq!(restored.images[5].format, ImageFormatKind::Tiff);

    // Export & import `.json` comparison containing HEIC, HEIF, and TIFF files.
    let mut export_state = ComparisonState::default();
    export_state
        .replace_all(vec![
            decode_image_from_path(&heic_path, None).unwrap().entry,
            decode_image_from_path(&heif_path, None).unwrap().entry,
            decode_image_from_path(&tiff_path, None).unwrap().entry,
        ])
        .unwrap();
    let exported = ComparisonFile::from_state(&export_state).unwrap();
    save_comparison_file(&comparison_json, &exported).unwrap();

    let imported = load_comparison_file(&comparison_json).unwrap();
    assert_eq!(imported.images.len(), 3);
    let redecoded: Vec<_> = imported
        .images
        .iter()
        .map(|img| decode_image_from_path(&img.path, None).unwrap().entry)
        .collect();
    assert_eq!(redecoded[0].format, ImageFormatKind::Heic);
    assert_eq!(redecoded[1].format, ImageFormatKind::Heif);
    assert_eq!(redecoded[2].format, ImageFormatKind::Tiff);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn wic_extension_discovery_deduplicates_and_excludes_builtin_extensions() {
    use upscale_compare::wic::{
        all_supported_image_extensions, is_builtin_image_extension, parse_wic_extension_list,
        BUILTIN_IMAGE_EXTENSIONS,
    };

    let raw_codec_lists = [
        ".PNG,.png, .JPG , *.jpeg ; .WebP",
        ".tif,.TIFF,.avif,.heic,.heif,.jxl,.jxr,.bmp",
        ".NEF,.nrw,.cr2,.CR3,.arw,.dng",
        ".dds, .gif, .ico, .nef, .bad-ext!, .toolongextensionname, ",
    ];
    let parsed = parse_wic_extension_list(&raw_codec_lists);
    assert_eq!(
        parsed,
        vec!["arw", "cr2", "cr3", "dds", "dng", "gif", "ico", "nef", "nrw"]
    );

    for ext in BUILTIN_IMAGE_EXTENSIONS {
        assert!(is_builtin_image_extension(ext));
        assert!(!parsed.iter().any(|p| p.eq_ignore_ascii_case(ext)));
    }
    assert!(!is_builtin_image_extension("nef"));
    assert!(!is_builtin_image_extension("dds"));

    let all = all_supported_image_extensions();
    for (idx, &builtin) in BUILTIN_IMAGE_EXTENSIONS.iter().enumerate() {
        assert_eq!(all[idx], builtin);
    }
}

#[test]
fn wic_routing_preserves_builtin_tiff_and_routes_tiff_raw_extensions_on_windows() {
    use std::path::Path;
    use upscale_compare::wic::should_route_tiff_header_to_wic_for_platform;

    // Built-in `.tif`/`.tiff` and extensionless TIFFs ALWAYS stay on the built-in TIFF decoder.
    assert!(!should_route_tiff_header_to_wic_for_platform(
        Path::new("photo.tif"),
        true
    ));
    assert!(!should_route_tiff_header_to_wic_for_platform(
        Path::new("photo.TIFF"),
        true
    ));
    assert!(!should_route_tiff_header_to_wic_for_platform(
        Path::new("no_extension"),
        true
    ));
    assert!(!should_route_tiff_header_to_wic_for_platform(
        Path::new("image.png"),
        true
    ));

    // TIFF-based camera RAW containers route to WIC on Windows, and never on non-Windows.
    for raw_name in ["DSC_0001.NEF", "IMG_0002.cr2", "shot.ARW", "raw.dng"] {
        assert!(should_route_tiff_header_to_wic_for_platform(
            Path::new(raw_name),
            true
        ));
        assert!(!should_route_tiff_header_to_wic_for_platform(
            Path::new(raw_name),
            false
        ));
    }
}

#[test]
fn wic_display_extension_filter_excludes_redundant_builtin_aliases() {
    use upscale_compare::wic::{
        filter_display_wic_extensions, is_redundant_builtin_alias, parse_wic_extension_list,
        REDUNDANT_BUILTIN_ALIAS_EXTENSIONS,
    };

    for alias in REDUNDANT_BUILTIN_ALIAS_EXTENSIONS {
        assert!(
            is_redundant_builtin_alias(alias),
            "expected {alias} to be treated as redundant built-in alias"
        );
        assert!(is_redundant_builtin_alias(&format!(
            ".{}",
            alias.to_ascii_uppercase()
        )));
    }
    for extra in [
        "nef", "dng", "cr2", "cr3", "arw", "raf", "dds", "gif", "ico",
    ] {
        assert!(!is_redundant_builtin_alias(extra));
    }

    // `parse_wic_extension_list` keeps openable aliases like `.jfif`, `.dib`, `.wdp`, `.hif`...
    let raw = [
        ".PNG,.JPG,.JFIF,.JPE,.EXIF,.DIB,.RLE,.WDP,.HDP",
        ".AVCI,.AVCS,.AVIFS,.HEICS,.HEIFS,.HIF,.HEIX,.HEVC,.HEVX",
        ".NEF,.DNG,.CR2,.CR3,.ARW,.RAF,.DDS,.GIF,.ICO,.nef",
    ];
    let discovered = parse_wic_extension_list(&raw);
    assert!(discovered.iter().any(|e| e == "jfif"));
    assert!(discovered.iter().any(|e| e == "dib"));
    assert!(discovered.iter().any(|e| e == "wdp"));
    assert!(discovered.iter().any(|e| e == "hif"));

    // ...while `filter_display_wic_extensions` hides redundant aliases from the modal UI.
    let displayed = filter_display_wic_extensions(&discovered);
    assert_eq!(
        displayed,
        vec!["arw", "cr2", "cr3", "dds", "dng", "gif", "ico", "nef", "raf"]
    );
}

#[test]
fn wic_format_badge_name_and_lossless_export_copy_only() {
    use upscale_compare::embedded_metadata::{
        export_screenshots_to_folder, format_supports_lossless_metadata,
    };
    use upscale_compare::model::{ComparisonMetadata, ImageEntry, ImageMetadata};

    assert!(!format_supports_lossless_metadata(ImageFormatKind::Wic));

    let make_entry = |path: &str, name: &str, format: ImageFormatKind| ImageEntry {
        id: "img-wic-1".to_string(),
        path: PathBuf::from(path),
        name: name.to_string(),
        label: "Nikon Raw Shot".to_string(),
        width: 4000,
        height: 3000,
        file_size: 1234,
        format,
        metadata: ImageMetadata::default(),
    };

    assert_eq!(
        make_entry("DSC_0001.nef", "DSC_0001.nef", ImageFormatKind::Wic).format_badge_name(),
        "NEF"
    );
    assert_eq!(
        make_entry("DSC_7537.dng", "DSC_7537.dng", ImageFormatKind::Wic).format_badge_name(),
        "DNG"
    );
    assert_eq!(
        make_entry("IMG_0002.CR3", "IMG_0002.CR3", ImageFormatKind::Wic).format_badge_name(),
        "CR3"
    );
    assert_eq!(
        make_entry("tex.dds", "tex.dds", ImageFormatKind::Wic).format_badge_name(),
        "DDS"
    );
    assert_eq!(
        make_entry("no_ext", "no_ext", ImageFormatKind::Wic).format_badge_name(),
        "WIC"
    );
    assert_eq!(
        make_entry("shot.png", "shot.png", ImageFormatKind::Png).format_badge_name(),
        "PNG"
    );

    // Export copies WIC files byte-for-byte untouched (renamed only, preserving `.nef` extension).
    let tmp_dir = unique_temp_dir("wic-export-copy");
    let src_path = tmp_dir.join("DSC_0001.NEF");
    let dest_dir = tmp_dir.join("out");
    std::fs::create_dir_all(&dest_dir).unwrap();
    let original_bytes = b"II\x2A\x00\x08\x00\x00\x00mock-raw-payload-bytes".to_vec();
    std::fs::write(&src_path, &original_bytes).unwrap();

    let entry = make_entry(
        src_path.to_str().unwrap(),
        "DSC_0001.NEF",
        ImageFormatKind::Wic,
    );
    let report =
        export_screenshots_to_folder(&dest_dir, &[entry], &ComparisonMetadata::default()).unwrap();
    assert_eq!(report.saved_with_metadata, 0);
    assert_eq!(report.saved_renamed_only, 1);
    assert_eq!(report.written_paths.len(), 1);
    assert_eq!(
        report.written_paths[0].file_name().and_then(|n| n.to_str()),
        Some("Nikon Raw Shot.NEF")
    );
    assert_eq!(
        std::fs::read(&report.written_paths[0]).unwrap(),
        original_bytes
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn wic_float_rgba_converter_handles_linear_sdr_and_hdr_scrgb_and_raw_errors() {
    use std::path::Path;
    use upscale_compare::wic::{convert_wic_rgba_f32_to_srgb_u8, unsupported_format_error};

    // Linear SDR `[0.0, 0.5, 1.0, 0.5]` encodes cleanly to sRGB8.
    let sdr = convert_wic_rgba_f32_to_srgb_u8(&[0.0, 0.5, 1.0, 0.5]);
    assert_eq!(sdr.len(), 4);
    assert_eq!(sdr[0], 0);
    assert!(
        (185..=190).contains(&sdr[1]),
        "expected ~188, got {}",
        sdr[1]
    );
    assert_eq!(sdr[2], 255);
    assert!((127..=128).contains(&sdr[3]));

    // HDR scRGB `[2.5, 1.0, 0.0, 1.0]` routes through BT.2408 tone mapping cleanly.
    let hdr = convert_wic_rgba_f32_to_srgb_u8(&[2.5, 1.0, 0.0, 1.0]);
    let expected_hdr = upscale_compare::hdr::scrgb_to_srgb_u8(2.5, 1.0, 0.0);
    assert_eq!(hdr.len(), 4);
    assert_eq!(&hdr[..3], &expected_hdr);
    assert!(hdr[0] > hdr[1] && hdr[1] > hdr[2]);
    assert_eq!(hdr[3], 255);

    let err = unsupported_format_error("DSC_0001.NEF", Path::new("DSC_0001.NEF"));
    assert!(err.contains("DSC_0001.NEF"));
    assert!(err.contains(".NEF"));
}

#[cfg(windows)]
#[test]
fn windows_wic_discovers_system_codecs_and_decodes_gif_fallback_without_touching_builtins() {
    use upscale_compare::wic::{
        discovered_wic_extensions, display_wic_extensions, is_supported_image_extension,
    };

    // Standard Windows ships built-in WIC decoders for GIF and ICO (outside our built-in list).
    let exts = discovered_wic_extensions();
    assert!(
        exts.iter().any(|e| e == "gif"),
        "expected Windows WIC to discover .gif codec, got: {exts:?}"
    );
    assert!(is_supported_image_extension("gif"));
    assert!(!exts.iter().any(|e| e == "png" || e == "jpg" || e == "tif"));

    let displayed = display_wic_extensions();
    assert!(displayed.iter().any(|e| e == "gif"));
    assert!(!displayed
        .iter()
        .any(|e| matches!(e.as_str(), "jfif" | "jpe" | "dib" | "wdp" | "hif")));

    // Minimal valid 2x2 GIF89a (red/green/blue/white) decoded strictly via WIC fallback.
    #[rustfmt::skip]
    let gif_bytes: &[u8] = &[
        b'G', b'I', b'F', b'8', b'9', b'a',
        0x02, 0x00, 0x02, 0x00, // 2x2
        0x91, 0x00, 0x00,       // GCT flag, 4 colors
        0xFF, 0x00, 0x00,       // 0: red
        0x00, 0xFF, 0x00,       // 1: green
        0x00, 0x00, 0xFF,       // 2: blue
        0xFF, 0xFF, 0xFF,       // 3: white
        0x2C, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x02, 0x00, 0x00,
        0x02, 0x02, 0x44, 0x01, 0x00, // LZW data
        0x3B,
    ];

    let tmp_dir = unique_temp_dir("wic-gif-decode");
    let gif_path = tmp_dir.join("sample.gif");
    std::fs::write(&gif_path, gif_bytes).unwrap();

    let decoded = decode_image_from_path(&gif_path, None).expect("WIC should decode GIF");
    assert_eq!(decoded.entry.format, ImageFormatKind::Wic);
    assert_eq!(decoded.entry.format_badge_name(), "GIF");
    assert_eq!(decoded.entry.width, 2);
    assert_eq!(decoded.entry.height, 2);
    assert_eq!(decoded.rgba.len(), 2 * 2 * 4);
    assert_eq!(std::fs::read(&gif_path).unwrap(), gif_bytes);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
