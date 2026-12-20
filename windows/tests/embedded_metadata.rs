use image::{ImageFormat, Rgba, RgbaImage};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use upscale_compare::embedded_metadata::{
    embed_metadata_bytes, export_screenshots_to_folder, export_screenshots_to_folder_with_options,
    extract_metadata_from_bytes, format_supports_lossless_metadata,
    maybe_populate_session_metadata, resolve_unique_export_path, sanitize_export_filename_stem,
    sanitize_export_folder_name, EmbeddedImageMetadata, EmbeddedSessionMetadata,
    ScreenshotExportOptions, EMBEDDED_METADATA_FORMAT, EMBEDDED_METADATA_VERSION,
};
use upscale_compare::loader::decode_image_from_path;
use upscale_compare::model::{ComparisonMetadata, ImageEntry, ImageFormatKind, ImageMetadata};
use upscale_compare::state::ComparisonState;

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "upscale_compare_{prefix}_{}_{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn make_test_rgba_image(width: u32, height: u32, with_alpha: bool) -> RgbaImage {
    let mut img = RgbaImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let r = ((x * 31 + y * 17) % 256) as u8;
            let g = ((x * 13 + y * 43 + 80) % 256) as u8;
            let b = ((x * 7 + y * 29 + 160) % 256) as u8;
            let a = if with_alpha && (x + y) % 3 == 0 {
                180
            } else {
                255
            };
            img.put_pixel(x, y, Rgba([r, g, b, a]));
        }
    }
    img
}

fn save_test_image(path: &Path, img: &RgbaImage, format: ImageFormat) {
    match format {
        ImageFormat::Jpeg => {
            let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            rgb.save_with_format(path, format)
                .expect("save jpeg test image");
        }
        _ => {
            img.save_with_format(path, format).expect("save test image");
        }
    }
}

fn make_entry(
    id: &str,
    path: &Path,
    format: ImageFormatKind,
    label: &str,
    meta: ImageMetadata,
) -> ImageEntry {
    ImageEntry {
        id: id.to_string(),
        path: path.to_path_buf(),
        name: path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("img")
            .to_string(),
        label: label.to_string(),
        width: 16,
        height: 12,
        file_size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        format,
        metadata: meta,
    }
}

fn sample_image_meta() -> ImageMetadata {
    ImageMetadata {
        game: "The Witcher 3: Wild Hunt".to_string(),
        technology: "DLSS (Preset K)".to_string(),
        input: "DLSS".to_string(),
        preset: "Quality".to_string(),
        rendering_resolution: "1920x1080".to_string(),
    }
}

fn sample_comparison_meta() -> ComparisonMetadata {
    ComparisonMetadata {
        game: "The Witcher 3: Wild Hunt".to_string(),
        gpu: "NVIDIA GeForce RTX 5060 Ti".to_string(),
        ..Default::default()
    }
}

#[test]
fn format_support_matrix_matches_lossless_container_formats() {
    assert!(format_supports_lossless_metadata(ImageFormatKind::Png));
    assert!(format_supports_lossless_metadata(ImageFormatKind::Jpeg));
    assert!(format_supports_lossless_metadata(ImageFormatKind::WebP));

    assert!(!format_supports_lossless_metadata(ImageFormatKind::Bmp));
    assert!(!format_supports_lossless_metadata(ImageFormatKind::Avif));
    assert!(!format_supports_lossless_metadata(ImageFormatKind::Jxl));
    assert!(!format_supports_lossless_metadata(ImageFormatKind::Jxr));
    assert!(!format_supports_lossless_metadata(ImageFormatKind::Heic));
    assert!(!format_supports_lossless_metadata(ImageFormatKind::Heif));
    assert!(!format_supports_lossless_metadata(ImageFormatKind::Tiff));
}

#[test]
fn png_lossless_metadata_round_trip_and_replacement() {
    let dir = unique_temp_dir("png_roundtrip");
    let src_dir = dir.join("src");
    let out_dir = dir.join("out");
    let out_dir_2 = dir.join("out2");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&out_dir).unwrap();
    fs::create_dir_all(&out_dir_2).unwrap();

    let src_path = src_dir.join("raw_capture.png");
    let rgba_img = make_test_rgba_image(16, 12, true);
    save_test_image(&src_path, &rgba_img, ImageFormat::Png);

    let orig_bytes = fs::read(&src_path).unwrap();
    let orig_decoded = decode_image_from_path(&src_path, None).expect("decode original png");
    assert!(orig_decoded.embedded_session_meta.is_none());

    let label = "DLSS K · Quality · 960p → 1440p";
    let entry = make_entry(
        "img-1",
        &src_path,
        ImageFormatKind::Png,
        label,
        sample_image_meta(),
    );
    let comp_meta = sample_comparison_meta();

    let report = export_screenshots_to_folder(&out_dir, &[entry], &comp_meta).unwrap();
    assert_eq!(report.saved_with_metadata, 1);
    assert_eq!(report.saved_renamed_only, 0);
    assert_eq!(
        report.format_toast_message(),
        "Saved 1 screenshot with embedded metadata to out"
    );

    // Original file on disk must never be modified.
    assert_eq!(fs::read(&src_path).unwrap(), orig_bytes);

    let exported_path = out_dir.join("DLSS K · Quality · 960p → 1440p.png");
    assert!(
        exported_path.exists(),
        "expected {exported_path:?} to exist"
    );

    // Re-opening automatically restores label, per-image metadata, session metadata, and bit-identical pixels.
    let reloaded = decode_image_from_path(&exported_path, None).expect("decode exported png");
    assert_eq!(reloaded.rgba, orig_decoded.rgba);
    assert_eq!(reloaded.entry.label, label);
    assert_eq!(reloaded.entry.metadata, sample_image_meta());
    assert_eq!(
        reloaded.embedded_session_meta,
        Some(EmbeddedSessionMetadata {
            game: comp_meta.game.clone(),
            gpu: comp_meta.gpu.clone(),
        })
    );

    // Re-exporting an already-embedded PNG must replace the chunk cleanly (no duplicate chunks).
    let mut updated_entry = reloaded.entry.clone();
    updated_entry.label = "DLSS M · Performance · 720p → 1440p".to_string();
    updated_entry.metadata.technology = "DLSS (Preset M)".to_string();
    updated_entry.metadata.preset = "Performance".to_string();
    updated_entry.metadata.rendering_resolution = "1280x720".to_string();

    let report2 = export_screenshots_to_folder(&out_dir_2, &[updated_entry], &comp_meta).unwrap();
    assert_eq!(report2.saved_with_metadata, 1);

    let exported_path_2 = out_dir_2.join("DLSS M · Performance · 720p → 1440p.png");
    let exported_bytes_2 = fs::read(&exported_path_2).unwrap();
    let keyword_hits = exported_bytes_2
        .windows(b"UpscaleCompare\0".len())
        .filter(|w| *w == b"UpscaleCompare\0")
        .count();
    assert_eq!(
        keyword_hits, 1,
        "re-export must replace prior UpscaleCompare iTXt chunk instead of duplicating it"
    );

    let reloaded2 = decode_image_from_path(&exported_path_2, None).expect("decode re-exported png");
    assert_eq!(reloaded2.rgba, orig_decoded.rgba);
    assert_eq!(reloaded2.entry.label, "DLSS M · Performance · 720p → 1440p");
    assert_eq!(reloaded2.entry.metadata.technology, "DLSS (Preset M)");
    assert_eq!(reloaded2.entry.metadata.preset, "Performance");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn jpeg_lossless_metadata_preserves_scan_bitstream_and_pixels() {
    let dir = unique_temp_dir("jpeg_roundtrip");
    let src_dir = dir.join("src");
    let out_dir = dir.join("out");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&out_dir).unwrap();

    let src_path = src_dir.join("shot_01.jpg");
    let rgba_img = make_test_rgba_image(16, 12, false);
    save_test_image(&src_path, &rgba_img, ImageFormat::Jpeg);

    let orig_bytes = fs::read(&src_path).unwrap();
    let orig_sos = orig_bytes
        .windows(2)
        .position(|w| w == [0xFF, 0xDA])
        .expect("original jpeg has SOS marker");
    let orig_scan_data = &orig_bytes[orig_sos..];

    let orig_decoded = decode_image_from_path(&src_path, None).expect("decode original jpeg");

    let label = "XeSS 2.0.2 · Quality · 960p → 1440p";
    let meta = ImageMetadata {
        game: "The Witcher 3: Wild Hunt".to_string(),
        technology: "XeSS 2.0.2".to_string(),
        input: "DLSS".to_string(),
        preset: "Quality".to_string(),
        rendering_resolution: "1706x960".to_string(),
    };
    let entry = make_entry(
        "img-jpg",
        &src_path,
        ImageFormatKind::Jpeg,
        label,
        meta.clone(),
    );
    let comp_meta = sample_comparison_meta();

    let report = export_screenshots_to_folder(&out_dir, &[entry], &comp_meta).unwrap();
    assert_eq!(report.saved_with_metadata, 1);
    assert_eq!(report.saved_renamed_only, 0);

    // Original file bytes untouched.
    assert_eq!(fs::read(&src_path).unwrap(), orig_bytes);

    let exported_path = out_dir.join("XeSS 2.0.2 · Quality · 960p → 1440p.jpg");
    let exported_bytes = fs::read(&exported_path).unwrap();
    let exported_sos = exported_bytes
        .windows(2)
        .position(|w| w == [0xFF, 0xDA])
        .expect("exported jpeg has SOS marker");
    // Entropy-coded scan data must be byte-for-byte identical (zero recompression!).
    assert_eq!(&exported_bytes[exported_sos..], orig_scan_data);

    let reloaded = decode_image_from_path(&exported_path, None).expect("decode exported jpeg");
    assert_eq!(reloaded.rgba, orig_decoded.rgba);
    assert_eq!(reloaded.entry.label, label);
    assert_eq!(reloaded.entry.metadata, meta);
    assert_eq!(
        reloaded.embedded_session_meta,
        Some(EmbeddedSessionMetadata {
            game: comp_meta.game.clone(),
            gpu: comp_meta.gpu.clone(),
        })
    );

    // Re-embedding on already-embedded JPEG replaces the APP1 segment cleanly.
    let updated_payload = EmbeddedImageMetadata {
        format: EMBEDDED_METADATA_FORMAT.to_string(),
        version: EMBEDDED_METADATA_VERSION,
        label: "FSR 3.1 · Balanced".to_string(),
        technology: "FSR 3.1".to_string(),
        input: "DLSS".to_string(),
        preset: "Balanced".to_string(),
        rendering_resolution: "1480x832".to_string(),
        game: "Cyberpunk 2077".to_string(),
        gpu: "RTX 5060 Ti".to_string(),
    };
    let re_embedded =
        embed_metadata_bytes(ImageFormatKind::Jpeg, &exported_bytes, &updated_payload)
            .unwrap()
            .expect("jpeg supports lossless metadata");
    let marker_hits = re_embedded
        .windows(b"UpscaleCompare\0".len())
        .filter(|w| *w == b"UpscaleCompare\0")
        .count();
    assert_eq!(marker_hits, 1);
    let parsed = extract_metadata_from_bytes(ImageFormatKind::Jpeg, &re_embedded)
        .expect("extract re-embedded jpeg metadata");
    assert_eq!(parsed, updated_payload);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn webp_lossless_metadata_round_trip_and_replacement() {
    let dir = unique_temp_dir("webp_roundtrip");
    let src_dir = dir.join("src");
    let out_dir = dir.join("out");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&out_dir).unwrap();

    let src_path = src_dir.join("capture.webp");
    let rgba_img = make_test_rgba_image(16, 12, true);
    save_test_image(&src_path, &rgba_img, ImageFormat::WebP);

    let orig_bytes = fs::read(&src_path).unwrap();
    let orig_decoded = decode_image_from_path(&src_path, None).expect("decode original webp");

    let label = "FSR 4 · Quality · 960p → 1440p";
    let meta = ImageMetadata {
        game: "The Witcher 3: Wild Hunt".to_string(),
        technology: "FSR 4".to_string(),
        input: "FSR 3.1".to_string(),
        preset: "Quality".to_string(),
        rendering_resolution: "1706x960".to_string(),
    };
    let entry = make_entry(
        "img-webp",
        &src_path,
        ImageFormatKind::WebP,
        label,
        meta.clone(),
    );
    let comp_meta = sample_comparison_meta();

    let report = export_screenshots_to_folder(&out_dir, &[entry], &comp_meta).unwrap();
    assert_eq!(report.saved_with_metadata, 1);
    assert_eq!(report.saved_renamed_only, 0);

    // Original file bytes untouched.
    assert_eq!(fs::read(&src_path).unwrap(), orig_bytes);

    let exported_path = out_dir.join("FSR 4 · Quality · 960p → 1440p.webp");
    let exported_bytes = fs::read(&exported_path).unwrap();

    let reloaded = decode_image_from_path(&exported_path, None).expect("decode exported webp");
    assert_eq!(reloaded.rgba, orig_decoded.rgba);
    assert_eq!(reloaded.entry.label, label);
    assert_eq!(reloaded.entry.metadata, meta);
    assert_eq!(
        reloaded.embedded_session_meta,
        Some(EmbeddedSessionMetadata {
            game: comp_meta.game.clone(),
            gpu: comp_meta.gpu.clone(),
        })
    );

    // Re-embedding on already-extended VP8X WebP replaces the USCM chunk cleanly.
    let updated_payload = EmbeddedImageMetadata {
        format: EMBEDDED_METADATA_FORMAT.to_string(),
        version: EMBEDDED_METADATA_VERSION,
        label: "FSR 4 · Native AA".to_string(),
        technology: "FSR 4".to_string(),
        input: "FSR 3.1".to_string(),
        preset: "Native AA".to_string(),
        rendering_resolution: "2560x1440".to_string(),
        game: comp_meta.game.clone(),
        gpu: comp_meta.gpu.clone(),
    };
    let re_embedded =
        embed_metadata_bytes(ImageFormatKind::WebP, &exported_bytes, &updated_payload)
            .unwrap()
            .expect("webp supports lossless metadata");
    let chunk_hits = re_embedded.windows(4).filter(|w| *w == b"USCM").count();
    assert_eq!(chunk_hits, 1);
    let parsed = extract_metadata_from_bytes(ImageFormatKind::WebP, &re_embedded)
        .expect("extract re-embedded webp metadata");
    assert_eq!(parsed, updated_payload);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn non_embedded_formats_are_copied_byte_for_byte_and_reported_accurately() {
    let dir = unique_temp_dir("mixed_formats");
    let src_dir = dir.join("src");
    let out_dir = dir.join("out");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&out_dir).unwrap();

    let rgba_img = make_test_rgba_image(12, 10, false);
    let png_path = src_dir.join("a.png");
    let bmp_path = src_dir.join("b.bmp");
    let jxr_path = src_dir.join("c.jxr");
    save_test_image(&png_path, &rgba_img, ImageFormat::Png);
    save_test_image(&bmp_path, &rgba_img, ImageFormat::Bmp);
    let orig_jxr = b"II\xBC\x01\x08\x00\x00\x00RAW_HDR_JXR_PAYLOAD_BYTES".to_vec();
    fs::write(&jxr_path, &orig_jxr).unwrap();

    let orig_bmp = fs::read(&bmp_path).unwrap();

    let entries = vec![
        make_entry(
            "1",
            &png_path,
            ImageFormatKind::Png,
            "Shot PNG",
            sample_image_meta(),
        ),
        make_entry(
            "2",
            &bmp_path,
            ImageFormatKind::Bmp,
            "Shot BMP",
            sample_image_meta(),
        ),
        make_entry(
            "3",
            &jxr_path,
            ImageFormatKind::Jxr,
            "Shot JXR",
            sample_image_meta(),
        ),
    ];

    let report =
        export_screenshots_to_folder(&out_dir, &entries, &sample_comparison_meta()).unwrap();
    assert_eq!(report.saved_with_metadata, 1);
    assert_eq!(report.saved_renamed_only, 2);
    assert_eq!(report.total_saved(), 3);
    assert_eq!(
        report.format_toast_message(),
        "Saved 1 with embedded metadata and 2 renamed only to out"
    );

    // BMP and JXR must be byte-for-byte identical copies.
    assert_eq!(fs::read(out_dir.join("Shot BMP.bmp")).unwrap(), orig_bmp);
    assert_eq!(fs::read(out_dir.join("Shot JXR.jxr")).unwrap(), orig_jxr);

    // PNG has embedded metadata.
    let reloaded_png = decode_image_from_path(&out_dir.join("Shot PNG.png"), None).unwrap();
    assert_eq!(reloaded_png.entry.label, "Shot PNG");
    assert_eq!(reloaded_png.entry.metadata, sample_image_meta());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn filename_sanitization_and_case_insensitive_collision_resolution() {
    assert_eq!(
        sanitize_export_filename_stem("DLSS K · Quality · 960p → 1440p", "fallback"),
        "DLSS K · Quality · 960p → 1440p"
    );
    assert_eq!(
        sanitize_export_filename_stem("bad:name<with>/chars*?\"|", "fallback"),
        "bad name with chars"
    );
    assert_eq!(
        sanitize_export_filename_stem("trailing dots and spaces...   ", "fallback"),
        "trailing dots and spaces"
    );
    assert_eq!(sanitize_export_filename_stem("CON", "fallback"), "CON_");
    assert_eq!(sanitize_export_filename_stem("nul", "fallback"), "nul_");
    assert_eq!(
        sanitize_export_filename_stem("   ...   ", "raw_shot"),
        "raw_shot"
    );

    let dir = unique_temp_dir("collisions");
    // Pre-existing file on disk
    fs::write(dir.join("DLSS Quality.png"), b"existing").unwrap();

    let mut reserved = HashSet::new();
    let p1 = resolve_unique_export_path(&dir, "DLSS Quality", "png", &mut reserved);
    let p2 = resolve_unique_export_path(&dir, "dlss quality", "png", &mut reserved);
    let p3 = resolve_unique_export_path(&dir, "DLSS QUALITY", "png", &mut reserved);

    assert_eq!(
        p1.file_name().and_then(|n| n.to_str()),
        Some("DLSS Quality (2).png")
    );
    assert_eq!(
        p2.file_name().and_then(|n| n.to_str()),
        Some("dlss quality (3).png")
    );
    assert_eq!(
        p3.file_name().and_then(|n| n.to_str()),
        Some("DLSS QUALITY (4).png")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn session_metadata_auto_populates_empty_fields_without_overwriting_manual_values() {
    // Unambiguous single-game batch populates both game and gpu.
    let mut meta = ComparisonMetadata::default();
    let single_game = vec![
        EmbeddedSessionMetadata {
            game: "The Witcher 3".to_string(),
            gpu: "".to_string(),
        },
        EmbeddedSessionMetadata {
            game: "The Witcher 3".to_string(),
            gpu: "RTX 5060 Ti".to_string(),
        },
    ];
    assert!(maybe_populate_session_metadata(&mut meta, &single_game));
    assert_eq!(meta.game, "The Witcher 3");
    assert_eq!(meta.gpu, "RTX 5060 Ti");

    // Ambiguous multi-game batch leaves session game empty while still populating GPU.
    let mut multi_meta = ComparisonMetadata::default();
    let multi_game = vec![
        EmbeddedSessionMetadata {
            game: "The Witcher 3".to_string(),
            gpu: "RTX 5060 Ti".to_string(),
        },
        EmbeddedSessionMetadata {
            game: "Cyberpunk 2077".to_string(),
            gpu: "RTX 5060 Ti".to_string(),
        },
    ];
    assert!(maybe_populate_session_metadata(
        &mut multi_meta,
        &multi_game
    ));
    assert_eq!(multi_meta.game, "");
    assert_eq!(multi_meta.gpu, "RTX 5060 Ti");

    // Manual values must never be overwritten.
    let mut manual = ComparisonMetadata {
        game: "My Custom Title".to_string(),
        gpu: "My Custom GPU".to_string(),
        ..Default::default()
    };
    assert!(!maybe_populate_session_metadata(&mut manual, &single_game));
    assert_eq!(manual.game, "My Custom Title");
    assert_eq!(manual.gpu, "My Custom GPU");
}

#[test]
fn json_import_preserved_record_takes_precedence_over_embedded_image_metadata() {
    let dir = unique_temp_dir("json_precedence");
    let src_dir = dir.join("src");
    let out_dir = dir.join("out");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&out_dir).unwrap();

    let src_path = src_dir.join("base.png");
    let rgba_img = make_test_rgba_image(10, 10, false);
    save_test_image(&src_path, &rgba_img, ImageFormat::Png);

    let entry = make_entry(
        "img-1",
        &src_path,
        ImageFormatKind::Png,
        "Embedded Label",
        sample_image_meta(),
    );
    export_screenshots_to_folder(&out_dir, &[entry], &sample_comparison_meta()).unwrap();
    let exported_path = out_dir.join("Embedded Label.png");

    // Simulate .json comparison import passing a preserved ImageEntry with explicit values.
    let json_record = make_entry(
        "json-id-1",
        &exported_path,
        ImageFormatKind::Png,
        "JSON Override Label",
        ImageMetadata {
            game: "JSON Game".to_string(),
            technology: "JSON Tech".to_string(),
            input: "XeSS".to_string(),
            preset: "Ultra Quality".to_string(),
            rendering_resolution: "2560x1440".to_string(),
        },
    );

    let decoded = decode_image_from_path(&exported_path, Some(&json_record)).unwrap();
    assert_eq!(decoded.entry.id, "json-id-1");
    assert_eq!(decoded.entry.label, "JSON Override Label");
    assert_eq!(decoded.entry.metadata, json_record.metadata);
    assert!(
        decoded.embedded_session_meta.is_none(),
        "JSON import / session restore should not inject embedded session metadata"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_screenshots_organizes_into_per_game_subfolders_and_reloads_cleanly() {
    assert_eq!(
        sanitize_export_folder_name("The Witcher 3: Wild Hunt"),
        Some("The Witcher 3 Wild Hunt".to_string())
    );
    assert_eq!(sanitize_export_folder_name("   "), None);

    let dir = unique_temp_dir("per_game_subfolders");
    let src_dir = dir.join("src");
    let out_dir = dir.join("out");
    let out_root_fallback = dir.join("out_root_fallback");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&out_dir).unwrap();
    fs::create_dir_all(&out_root_fallback).unwrap();

    let rgba_img = make_test_rgba_image(12, 10, false);
    let p1 = src_dir.join("s1.png");
    let p2 = src_dir.join("s2.png");
    let p3 = src_dir.join("s3.png");
    let p4 = src_dir.join("s4.png");
    save_test_image(&p1, &rgba_img, ImageFormat::Png);
    save_test_image(&p2, &rgba_img, ImageFormat::Png);
    save_test_image(&p3, &rgba_img, ImageFormat::Png);
    save_test_image(&p4, &rgba_img, ImageFormat::Png);

    // Two different games with the exact same label ("DLSS Quality") should not collide across
    // subfolders, while a duplicate label inside the same game subfolder gets ` (2)`.
    let e1 = make_entry(
        "1",
        &p1,
        ImageFormatKind::Png,
        "DLSS Quality",
        ImageMetadata {
            game: "Cyberpunk 2077".to_string(),
            technology: "DLSS (Preset K)".to_string(),
            ..Default::default()
        },
    );
    let e2 = make_entry(
        "2",
        &p2,
        ImageFormatKind::Png,
        "DLSS Quality",
        ImageMetadata {
            game: "The Witcher 3: Wild Hunt".to_string(),
            technology: "DLSS (Preset M)".to_string(),
            ..Default::default()
        },
    );
    let e3 = make_entry(
        "3",
        &p3,
        ImageFormatKind::Png,
        "DLSS Quality",
        ImageMetadata {
            game: "Cyberpunk 2077".to_string(),
            technology: "FSR 3.1".to_string(),
            ..Default::default()
        },
    );
    // Entry with empty per-image game falls back to session `game`.
    let e4 = make_entry(
        "4",
        &p4,
        ImageFormatKind::Png,
        "Session Fallback",
        ImageMetadata::default(),
    );

    let session_meta = ComparisonMetadata {
        game: "Control".to_string(),
        gpu: "RTX 5060 Ti".to_string(),
        ..Default::default()
    };

    let report = export_screenshots_to_folder_with_options(
        &out_dir,
        &[e1, e2, e3, e4.clone()],
        &session_meta,
        ScreenshotExportOptions {
            organize_by_game: true,
        },
    )
    .unwrap();
    assert_eq!(report.saved_with_metadata, 4);

    let cp_first = out_dir.join("Cyberpunk 2077").join("DLSS Quality.png");
    let cp_second = out_dir.join("Cyberpunk 2077").join("DLSS Quality (2).png");
    let w3_first = out_dir
        .join("The Witcher 3 Wild Hunt")
        .join("DLSS Quality.png");
    let ctrl_fallback = out_dir.join("Control").join("Session Fallback.png");

    assert!(cp_first.exists());
    assert!(cp_second.exists());
    assert!(w3_first.exists());
    assert!(ctrl_fallback.exists());

    // Reloading restores each image's exact embedded game title.
    let d_cp = decode_image_from_path(&cp_first, None).unwrap();
    let d_w3 = decode_image_from_path(&w3_first, None).unwrap();
    let d_ctrl = decode_image_from_path(&ctrl_fallback, None).unwrap();
    assert_eq!(d_cp.entry.metadata.game, "Cyberpunk 2077");
    assert_eq!(d_w3.entry.metadata.game, "The Witcher 3: Wild Hunt");
    assert_eq!(d_ctrl.entry.metadata.game, "Control");

    // When neither per-image nor session game is set, save directly in destination root.
    let empty_meta = ComparisonMetadata::default();
    export_screenshots_to_folder_with_options(
        &out_root_fallback,
        &[e4],
        &empty_meta,
        ScreenshotExportOptions {
            organize_by_game: true,
        },
    )
    .unwrap();
    assert!(out_root_fallback.join("Session Fallback.png").exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn apply_comparison_details_handles_single_game_and_multi_game_sessions() {
    let dir = unique_temp_dir("details_game_sync");
    let p1 = dir.join("a.png");
    let p2 = dir.join("b.png");
    let rgba_img = make_test_rgba_image(8, 8, false);
    save_test_image(&p1, &rgba_img, ImageFormat::Png);
    save_test_image(&p2, &rgba_img, ImageFormat::Png);

    let e1 = make_entry(
        "id-1",
        &p1,
        ImageFormatKind::Png,
        "A",
        ImageMetadata {
            game: "The Witcher 3".to_string(),
            ..Default::default()
        },
    );
    let e2 = make_entry(
        "id-2",
        &p2,
        ImageFormatKind::Png,
        "B",
        ImageMetadata {
            game: "The Witcher 3".to_string(),
            ..Default::default()
        },
    );

    let mut state = ComparisonState::default();
    state.replace_all(vec![e1, e2]).unwrap();
    assert!(state.maybe_sync_session_game_from_images());
    assert_eq!(state.metadata.game, "The Witcher 3");
    assert!(!state.has_mixed_image_games());

    // Single-game session: editing the top Game title propagates cleanly to both images.
    let updates: Vec<(String, ImageMetadata)> = state
        .images
        .iter()
        .map(|img| (img.id.clone(), img.metadata.clone()))
        .collect();
    state.apply_comparison_details(
        ComparisonMetadata {
            game: "The Witcher 3: Next-Gen".to_string(),
            ..state.metadata.clone()
        },
        &updates,
    );
    assert_eq!(state.metadata.game, "The Witcher 3: Next-Gen");
    assert_eq!(state.images[0].metadata.game, "The Witcher 3: Next-Gen");
    assert_eq!(state.images[1].metadata.game, "The Witcher 3: Next-Gen");

    // Multi-game session: editing individual image game keeps both distinct.
    let mut multi_updates: Vec<(String, ImageMetadata)> = state
        .images
        .iter()
        .map(|img| (img.id.clone(), img.metadata.clone()))
        .collect();
    multi_updates[1].1.game = "Cyberpunk 2077".to_string();
    state.apply_comparison_details(state.metadata.clone(), &multi_updates);
    assert!(state.has_mixed_image_games());
    assert_eq!(state.images[0].metadata.game, "The Witcher 3: Next-Gen");
    assert_eq!(state.images[1].metadata.game, "Cyberpunk 2077");

    let _ = fs::remove_dir_all(&dir);
}
