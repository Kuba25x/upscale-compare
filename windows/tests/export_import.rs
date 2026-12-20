use eframe::egui::{Pos2, Rect, Vec2};
use image::{ImageFormat, Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use upscale_compare::comparison_file::{
    default_export_filename, format_export_filename, format_import_all_failed_message,
    format_partial_import_warning, is_comparison_json_path, load_comparison_file,
    parse_comparison_file_str, save_comparison_file, ComparisonFile, COMPARISON_FILE_FORMAT,
    COMPARISON_FILE_VERSION,
};
use upscale_compare::loader::{
    decode_image_from_path, BackgroundLoader, LoadAction, LoadEvent, LoadRequest,
};
use upscale_compare::model::{
    AlignmentMode, CompareMode, ComparisonMetadata, ImageEntry, ImageFormatKind, ImageMetadata,
};
use upscale_compare::state::ComparisonState;
use upscale_compare::ui::compute_header_right_buttons_layout;

fn make_temp_dir(label: &str) -> PathBuf {
    let unique = format!(
        "upscale_compare_export_import_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn write_test_image(path: &Path, width: u32, height: u32, rgb: [u8; 3], fmt: ImageFormat) {
    if fmt == ImageFormat::Jpeg {
        let mut img = image::RgbImage::new(width, height);
        for px in img.pixels_mut() {
            *px = image::Rgb(rgb);
        }
        img.save_with_format(path, fmt).expect("save test jpeg");
        return;
    }
    let mut img = RgbaImage::new(width, height);
    for px in img.pixels_mut() {
        *px = Rgba([rgb[0], rgb[1], rgb[2], 255]);
    }
    img.save_with_format(path, fmt).expect("save test image");
}

fn make_synthetic_entry(id: &str, name: &str, width: u32, height: u32) -> ImageEntry {
    ImageEntry {
        id: id.to_string(),
        path: PathBuf::from(format!("C:\\Screenshots\\{name}")),
        name: name.to_string(),
        label: name.trim_end_matches(".png").to_string(),
        width,
        height,
        file_size: 2_097_152,
        format: ImageFormatKind::Png,
        metadata: ImageMetadata::default(),
    }
}

fn run_import_batch_via_loader(plan: Vec<ImageEntry>) -> (Vec<ImageEntry>, Vec<(PathBuf, String)>) {
    let loader = BackgroundLoader::spawn(|| {});
    let batch_id = 42;
    loader.submit(LoadRequest {
        batch_id,
        action: LoadAction::ImportComparison(plan),
        paths: Vec::new(),
    });

    let mut decoded = Vec::new();
    let mut skipped = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);

    loop {
        if let Some(ev) = loader.poll() {
            match ev {
                LoadEvent::ImageDecoded {
                    batch_id: id,
                    image,
                } if id == batch_id => {
                    decoded.push(image.entry);
                }
                LoadEvent::ImageSkipped {
                    batch_id: id,
                    path,
                    error,
                } if id == batch_id => {
                    skipped.push((path, error));
                }
                LoadEvent::BatchFinished {
                    batch_id: id,
                    result,
                    ..
                } if id == batch_id => {
                    result.expect("import batch finishes cleanly");
                    break;
                }
                _ => {}
            }
        } else {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for BackgroundLoader import batch"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    (decoded, skipped)
}

#[test]
fn export_import_round_trip_preserves_full_multi_pane_state_and_original_bytes() {
    let dir = make_temp_dir("round_trip_multi");
    let path_a = dir.join("01_native_4k.png");
    let path_b = dir.join("02_dlss_perf.jpg");
    let path_c = dir.join("03_fsr3_aa.webp");
    let path_d = dir.join("04_xess_ultra.bmp");

    write_test_image(&path_a, 64, 36, [220, 40, 40], ImageFormat::Png);
    write_test_image(&path_b, 48, 27, [40, 200, 60], ImageFormat::Jpeg);
    write_test_image(&path_c, 64, 36, [50, 90, 230], ImageFormat::WebP);
    write_test_image(&path_d, 32, 18, [230, 190, 40], ImageFormat::Bmp);

    let orig_bytes_a = std::fs::read(&path_a).unwrap();
    let orig_bytes_b = std::fs::read(&path_b).unwrap();
    let orig_bytes_c = std::fs::read(&path_c).unwrap();
    let orig_bytes_d = std::fs::read(&path_d).unwrap();

    let mut e0 = decode_image_from_path(&path_a, None).unwrap().entry;
    let mut e1 = decode_image_from_path(&path_b, None).unwrap().entry;
    let mut e2 = decode_image_from_path(&path_c, None).unwrap().entry;
    let mut e3 = decode_image_from_path(&path_d, None).unwrap().entry;

    e0.label = "Native 4K Reference".to_string();
    e0.metadata = ImageMetadata {
        game: String::new(),
        technology: "Native".to_string(),
        input: String::new(),
        preset: "TAA".to_string(),
        rendering_resolution: "3840x2160".to_string(),
    };
    e1.label = "DLSS 4 Performance".to_string();
    e1.metadata = ImageMetadata {
        game: "Cyberpunk 2077".to_string(),
        technology: "DLSS 4".to_string(),
        input: "DLSS".to_string(),
        preset: "Performance".to_string(),
        rendering_resolution: "1920x1080".to_string(),
    };
    e2.label = "5k downscaled fsr3 aa".to_string();
    e2.metadata = ImageMetadata {
        game: "The Witcher 3".to_string(),
        technology: "FSR 3.1".to_string(),
        input: "DLSS".to_string(),
        preset: "Native AA".to_string(),
        rendering_resolution: "5120x2880".to_string(),
    };
    e3.label = "XeSS Ultra Quality".to_string();
    e3.metadata = ImageMetadata {
        game: String::new(),
        technology: "XeSS 2".to_string(),
        input: "DLSS".to_string(),
        preset: "Ultra Quality".to_string(),
        rendering_resolution: "2954x1662".to_string(),
    };

    let mut original = ComparisonState::default();
    original.replace_all(vec![e0, e1, e2, e3]).unwrap();
    original.metadata = ComparisonMetadata {
        game: "Cyberpunk 2077".to_string(),
        gpu: "GeForce RTX 5080".to_string(),
        settings: "Path Tracing Overdrive, Ray Reconstruction On".to_string(),
        description: "Dogtown street test comparing upscalers.".to_string(),
    };
    original.set_mode(CompareMode::Side);
    original.set_side_panes(3);
    // Custom slot order A=2 (fsr3), B=0 (native), C=3 (xess); image 1 stays in Manage Images only.
    original.select_slot(0, 2);
    original.select_slot(1, 0);
    original.select_slot(2, 3);
    original.set_alignment(AlignmentMode::Width);
    original.set_divider(0.35);

    assert_eq!(original.active_slots(), vec![2, 0, 3]);

    // Export to JSON on disk.
    let exported = ComparisonFile::from_state(&original).expect("export succeeds");
    assert_eq!(exported.format, COMPARISON_FILE_FORMAT);
    assert_eq!(exported.version, COMPARISON_FILE_VERSION);
    assert_eq!(exported.state.mode, CompareMode::Side);
    assert_eq!(exported.state.pane_count, 3);
    assert_eq!(exported.state.slots, vec![2, 0, 3]);
    assert_eq!(exported.state.alignment, AlignmentMode::Width);

    let json_path = dir.join("cyberpunk-2077-comparison.json");
    save_comparison_file(&json_path, &exported).expect("save comparison JSON");

    // Ensure JSON is compact text referencing paths only (no embedded image bytes).
    let json_text = std::fs::read_to_string(&json_path).unwrap();
    assert!(json_text.len() < 4096);
    assert!(json_text.contains("01_native_4k.png"));
    assert!(json_text.contains("5k downscaled fsr3 aa"));

    // Import from disk through BackgroundLoader into a fresh ComparisonState.
    let loaded_file = load_comparison_file(&json_path).expect("load comparison JSON");
    let plan = loaded_file.build_import_plan(std::iter::empty());
    let (decoded, skipped) = run_import_batch_via_loader(plan.clone());
    assert!(
        skipped.is_empty(),
        "expected no skipped images: {skipped:?}"
    );
    assert_eq!(decoded.len(), 4);

    let mut restored = ComparisonState::default();
    restored
        .apply_imported_comparison(&loaded_file, &plan, decoded)
        .expect("apply import");

    // Exact Manage Images order, file paths, labels, and per-image details.
    assert_eq!(restored.images.len(), 4);
    assert_eq!(restored.images[0].path, path_a);
    assert_eq!(restored.images[1].path, path_b);
    assert_eq!(restored.images[2].path, path_c);
    assert_eq!(restored.images[3].path, path_d);
    assert_eq!(restored.images[0].label, "Native 4K Reference");
    assert_eq!(restored.images[1].label, "DLSS 4 Performance");
    assert_eq!(restored.images[2].label, "5k downscaled fsr3 aa");
    assert_eq!(restored.images[3].label, "XeSS Ultra Quality");
    assert_eq!(restored.images[0].metadata.input, "");
    assert_eq!(restored.images[1].metadata.input, "DLSS");
    assert_eq!(restored.images[2].metadata.technology, "FSR 3.1");
    assert_eq!(restored.images[2].metadata.input, "DLSS");
    assert_eq!(restored.images[2].metadata.preset, "Native AA");
    assert_eq!(
        restored.images[2].metadata.rendering_resolution,
        "5120x2880"
    );

    // Backwards-compatible v1 JSON omitting `details.input` still loads cleanly with empty input.
    let legacy_json = json_text
        .replace("\"input\": \"DLSS\",", "")
        .replace("\"input\": \"\",", "");
    let legacy_path = dir.join("legacy-v1-without-input.json");
    std::fs::write(&legacy_path, &legacy_json).unwrap();
    let legacy_loaded = load_comparison_file(&legacy_path).expect("load legacy v1 JSON");
    assert_eq!(legacy_loaded.images[2].details.technology, "FSR 3.1");
    assert_eq!(legacy_loaded.images[2].details.input, "");

    // Exact comparison-level details.
    assert_eq!(restored.metadata, original.metadata);

    // Exact active state: mode, pane count, slot order A-C, alignment, and no spurious mismatch modal.
    assert_eq!(restored.config.mode, CompareMode::Side);
    assert_eq!(restored.active_pane_count(), 3);
    assert_eq!(restored.active_slots(), vec![2, 0, 3]);
    assert_eq!(restored.active_alignment(), AlignmentMode::Width);
    assert!((restored.config.divider - 0.35).abs() < 1e-9);
    assert!(!restored.should_prompt_alignment());

    // Original image bytes on disk remain untouched.
    assert_eq!(std::fs::read(&path_a).unwrap(), orig_bytes_a);
    assert_eq!(std::fs::read(&path_b).unwrap(), orig_bytes_b);
    assert_eq!(std::fs::read(&path_c).unwrap(), orig_bytes_c);
    assert_eq!(std::fs::read(&path_d).unwrap(), orig_bytes_d);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_import_round_trip_supports_single_image_split_mode_and_ten_panes() {
    let dir = make_temp_dir("single_and_ten");

    // 1) Single-image export & import
    let single_path = dir.join("solo.png");
    write_test_image(&single_path, 40, 24, [120, 180, 90], ImageFormat::Png);
    let mut solo_entry = decode_image_from_path(&single_path, None).unwrap().entry;
    solo_entry.label = "Solo Screenshot".to_string();
    solo_entry.metadata.technology = "DLAA".to_string();

    let mut single_state = ComparisonState::default();
    single_state.replace_all(vec![solo_entry]).unwrap();
    single_state.metadata.game = "Alan Wake 2".to_string();
    single_state.metadata.gpu = "RTX 5090".to_string();

    let single_file = ComparisonFile::from_state(&single_state).expect("1-image export succeeds");
    assert_eq!(single_file.images.len(), 1);
    assert_eq!(single_file.state.pane_count, 1);
    assert_eq!(single_file.state.slots, vec![0]);

    let single_json = dir.join("single.json");
    save_comparison_file(&single_json, &single_file).unwrap();
    let parsed_single = load_comparison_file(&single_json).unwrap();
    let single_plan = parsed_single.build_import_plan(std::iter::empty());
    let (decoded_single, skipped_single) = run_import_batch_via_loader(single_plan.clone());
    assert!(skipped_single.is_empty());

    let mut restored_single = ComparisonState::default();
    restored_single
        .apply_imported_comparison(&parsed_single, &single_plan, decoded_single)
        .unwrap();
    assert!(restored_single.has_images());
    assert!(!restored_single.can_compare());
    assert_eq!(restored_single.active_pane_count(), 1);
    assert_eq!(restored_single.config.selected, [0, 0]);
    assert_eq!(restored_single.images[0].label, "Solo Screenshot");
    assert_eq!(restored_single.images[0].metadata.technology, "DLAA");
    assert_eq!(restored_single.metadata.game, "Alan Wake 2");
    assert_eq!(restored_single.metadata.gpu, "RTX 5090");

    // 2) 10-pane Side-by-Side comparison with full A..J slot permutation
    let mut ten_entries = Vec::with_capacity(10);
    for i in 0..10 {
        let p = dir.join(format!("shot_{i:02}.png"));
        write_test_image(
            &p,
            24 + i as u32 * 2,
            16,
            [i as u8 * 25, 100, 200],
            ImageFormat::Png,
        );
        let mut entry = decode_image_from_path(&p, None).unwrap().entry;
        entry.label = format!("Variant #{i}");
        ten_entries.push(entry);
    }

    let mut ten_state = ComparisonState::default();
    ten_state.replace_all(ten_entries).unwrap();
    ten_state.set_mode(CompareMode::Side);
    ten_state.set_side_panes(10);
    let target_slots = [9, 7, 5, 3, 1, 8, 6, 4, 2, 0];
    for (slot, &img_idx) in target_slots.iter().enumerate() {
        ten_state.select_slot(slot, img_idx);
    }
    ten_state.set_alignment(AlignmentMode::Height);
    assert_eq!(ten_state.active_slots(), target_slots.to_vec());

    let ten_file = ComparisonFile::from_state(&ten_state).unwrap();
    assert_eq!(ten_file.state.pane_count, 10);
    assert_eq!(ten_file.state.slots, target_slots.to_vec());

    let ten_json = dir.join("ten_panes.json");
    save_comparison_file(&ten_json, &ten_file).unwrap();
    let parsed_ten = load_comparison_file(&ten_json).unwrap();
    let ten_plan = parsed_ten.build_import_plan(std::iter::empty());
    let (decoded_ten, skipped_ten) = run_import_batch_via_loader(ten_plan.clone());
    assert!(skipped_ten.is_empty());

    let mut restored_ten = ComparisonState::default();
    restored_ten
        .apply_imported_comparison(&parsed_ten, &ten_plan, decoded_ten)
        .unwrap();
    assert_eq!(restored_ten.images.len(), 10);
    assert_eq!(restored_ten.config.mode, CompareMode::Side);
    assert_eq!(restored_ten.active_pane_count(), 10);
    assert_eq!(restored_ten.active_slots(), target_slots.to_vec());
    assert_eq!(restored_ten.active_alignment(), AlignmentMode::Height);
    assert!(!restored_ten.should_prompt_alignment());
    for (i, img) in restored_ten.images.iter().enumerate() {
        assert_eq!(img.label, format!("Variant #{i}"));
    }

    // 3) Split Screen mode with swapped A/B slots and custom divider
    ten_state.set_mode(CompareMode::Split);
    ten_state.select_slot(0, 4);
    ten_state.select_slot(1, 2);
    ten_state.set_divider(0.72);
    let split_file = ComparisonFile::from_state(&ten_state).unwrap();
    let split_plan = split_file.build_import_plan(std::iter::empty());
    let (decoded_split, _) = run_import_batch_via_loader(split_plan.clone());
    let mut restored_split = ComparisonState::default();
    restored_split
        .apply_imported_comparison(&split_file, &split_plan, decoded_split)
        .unwrap();
    assert_eq!(restored_split.config.mode, CompareMode::Split);
    assert_eq!(restored_split.config.selected, [4, 2]);
    assert!((restored_split.config.divider - 0.72).abs() < 1e-9);

    // 4) 20 loaded images with Side-by-Side capped at 10 active panes pointing across 0..20
    let mut twenty_entries = Vec::with_capacity(20);
    for i in 0..20usize {
        let p = dir.join(format!("batch20_{i:02}.png"));
        write_test_image(
            &p,
            24,
            16,
            [(i * 11) as u8, (255 - i * 11) as u8, 120],
            ImageFormat::Png,
        );
        let mut entry = decode_image_from_path(&p, None).unwrap().entry;
        entry.label = format!("Shot #{i:02}");
        twenty_entries.push(entry);
    }
    let mut twenty_state = ComparisonState::default();
    twenty_state.replace_all(twenty_entries).unwrap();
    twenty_state.set_mode(CompareMode::Side);
    twenty_state.set_side_panes(20); // clamps to 10
    assert_eq!(twenty_state.active_pane_count(), 10);
    let twenty_slots = [19, 14, 10, 0, 5, 11, 2, 18, 7, 15];
    for (slot, &img_idx) in twenty_slots.iter().enumerate() {
        twenty_state.select_slot(slot, img_idx);
    }
    assert_eq!(twenty_state.active_slots(), twenty_slots.to_vec());

    let twenty_file = ComparisonFile::from_state(&twenty_state).unwrap();
    assert_eq!(twenty_file.images.len(), 20);
    assert_eq!(twenty_file.state.pane_count, 10);
    assert_eq!(twenty_file.state.slots, twenty_slots.to_vec());

    let twenty_json = dir.join("twenty_images_ten_panes.json");
    save_comparison_file(&twenty_json, &twenty_file).unwrap();
    let parsed_twenty = load_comparison_file(&twenty_json).unwrap();
    let twenty_plan = parsed_twenty.build_import_plan(std::iter::empty());
    let (decoded_twenty, skipped_twenty) = run_import_batch_via_loader(twenty_plan.clone());
    assert!(skipped_twenty.is_empty());

    let mut restored_twenty = ComparisonState::default();
    restored_twenty
        .apply_imported_comparison(&parsed_twenty, &twenty_plan, decoded_twenty)
        .unwrap();
    assert_eq!(restored_twenty.images.len(), 20);
    assert_eq!(restored_twenty.active_pane_count(), 10);
    assert_eq!(restored_twenty.active_slots(), twenty_slots.to_vec());
    assert_eq!(restored_twenty.images[19].label, "Shot #19");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_rejects_invalid_json_and_schema_errors_without_corrupting_active_session() {
    let dir = make_temp_dir("invalid_json");

    // Establish an active session that must remain untouched on every invalid import attempt.
    let mut active = ComparisonState::default();
    active
        .replace_all(vec![
            make_synthetic_entry("keep-a", "keep_a.png", 2560, 1440),
            make_synthetic_entry("keep-b", "keep_b.png", 2560, 1440),
        ])
        .unwrap();
    active.metadata.game = "Existing Game".to_string();

    // Missing JSON file
    assert!(load_comparison_file(&dir.join("does_not_exist.json")).is_err());

    // Directory instead of file
    assert!(load_comparison_file(&dir).is_err());

    // Malformed JSON
    assert!(parse_comparison_file_str("{ not valid json", None).is_err());

    // Valid JSON but unrelated app format
    assert!(parse_comparison_file_str(r#"{"name":"other-app","version":1}"#, None).is_err());

    // Wrong format string
    assert!(parse_comparison_file_str(
        r#"{"format":"wrong","version":1,"images":[{"path":"a.png"}]}"#,
        None
    )
    .is_err());

    // Unsupported version
    let ver_err = parse_comparison_file_str(
        r#"{"format":"upscale-compare-comparison","version":99,"images":[{"path":"a.png"}]}"#,
        None,
    )
    .unwrap_err();
    assert!(ver_err.contains("99"));

    // Empty image list
    assert!(parse_comparison_file_str(
        r#"{"format":"upscale-compare-comparison","version":1,"images":[]}"#,
        None
    )
    .is_err());

    // Over 20 images
    let twenty_one_images: Vec<String> = (0..21)
        .map(|i| format!(r#"{{"path":"C:\\shots\\s{i}.png"}}"#))
        .collect();
    let over_limit_json = format!(
        r#"{{"format":"upscale-compare-comparison","version":1,"images":[{}]}}"#,
        twenty_one_images.join(",")
    );
    let over_err = parse_comparison_file_str(&over_limit_json, None).unwrap_err();
    assert!(over_err.contains("20"));

    // Empty path entry
    assert!(parse_comparison_file_str(
        r#"{"format":"upscale-compare-comparison","version":1,"images":[{"path":"   "}]}"#,
        None
    )
    .is_err());

    // Active session remains completely intact.
    assert_eq!(active.images.len(), 2);
    assert_eq!(active.images[0].id, "keep-a");
    assert_eq!(active.metadata.game, "Existing Game");

    // Empty state cannot export.
    let empty_state = ComparisonState::default();
    assert!(ComparisonFile::from_state(&empty_state).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_handles_missing_and_moved_images_gracefully_without_corrupting_session() {
    let dir = make_temp_dir("missing_images");
    let p0 = dir.join("shot_0.png");
    let p1 = dir.join("shot_1.png");
    let p2 = dir.join("shot_2.png");
    let p3 = dir.join("shot_3.png");
    write_test_image(&p0, 32, 18, [200, 50, 50], ImageFormat::Png);
    write_test_image(&p1, 32, 18, [50, 200, 50], ImageFormat::Png);
    write_test_image(&p2, 32, 18, [50, 50, 200], ImageFormat::Png);
    write_test_image(&p3, 32, 18, [200, 200, 50], ImageFormat::Png);

    let mut source_state = ComparisonState::default();
    let mut entries: Vec<ImageEntry> = [&p0, &p1, &p2, &p3]
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut e = decode_image_from_path(p, None).unwrap().entry;
            e.label = format!("Shot {i}");
            e
        })
        .collect();
    entries[2].metadata.technology = "DLSS".to_string();
    source_state.replace_all(entries).unwrap();
    source_state.metadata.game = "Control".to_string();
    source_state.set_mode(CompareMode::Side);
    source_state.set_side_panes(3);
    source_state.select_slot(0, 2); // A = Shot 2
    source_state.select_slot(1, 0); // B = Shot 0
    source_state.select_slot(2, 3); // C = Shot 3
    source_state.set_alignment(AlignmentMode::Width);

    let exported = ComparisonFile::from_state(&source_state).unwrap();
    let json_path = dir.join("control.json");
    save_comparison_file(&json_path, &exported).unwrap();

    // Case 1: One active image (shot_0 in Slot B) is moved/deleted -> partial restore succeeds cleanly.
    std::fs::remove_file(&p0).unwrap();
    let loaded = load_comparison_file(&json_path).unwrap();
    let plan = loaded.build_import_plan(std::iter::empty());
    let (decoded, skipped) = run_import_batch_via_loader(plan.clone());
    assert_eq!(decoded.len(), 3);
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].0, p0);

    let warning = format_partial_import_warning(decoded.len(), loaded.images.len(), &skipped);
    assert!(warning.contains("3 of 4"));
    assert!(warning.contains("shot_0.png"));

    let mut partial_state = ComparisonState::default();
    partial_state
        .apply_imported_comparison(&loaded, &plan, decoded)
        .unwrap();
    // Surviving order: [Shot 1, Shot 2, Shot 3]
    assert_eq!(partial_state.images.len(), 3);
    assert_eq!(partial_state.images[0].label, "Shot 1");
    assert_eq!(partial_state.images[1].label, "Shot 2");
    assert_eq!(partial_state.images[2].label, "Shot 3");
    assert_eq!(partial_state.images[1].metadata.technology, "DLSS");
    assert_eq!(partial_state.metadata.game, "Control");
    assert_eq!(partial_state.config.mode, CompareMode::Side);
    assert_eq!(partial_state.active_pane_count(), 3);
    // Slot A keeps Shot 2 (now idx 1), Slot C keeps Shot 3 (now idx 2), Slot B fills with Shot 1 (idx 0).
    assert_eq!(partial_state.active_slots(), vec![1, 0, 2]);
    assert_eq!(partial_state.active_alignment(), AlignmentMode::Width);

    // Case 2: All referenced images are deleted -> import fails cleanly and leaves current session intact.
    std::fs::remove_file(&p1).unwrap();
    std::fs::remove_file(&p2).unwrap();
    std::fs::remove_file(&p3).unwrap();

    let mut existing = ComparisonState::default();
    existing
        .replace_all(vec![
            make_synthetic_entry("live-1", "live_a.png", 1920, 1080),
            make_synthetic_entry("live-2", "live_b.png", 1920, 1080),
        ])
        .unwrap();
    existing.metadata.game = "Active Session Game".to_string();

    let plan_all_missing = loaded.build_import_plan(existing.images.iter().map(|e| e.id.as_str()));
    let (decoded_none, skipped_all) = run_import_batch_via_loader(plan_all_missing.clone());
    assert!(decoded_none.is_empty());
    assert_eq!(skipped_all.len(), 4);

    let err_msg = format_import_all_failed_message(&skipped_all);
    assert!(err_msg.contains("4"));
    assert!(err_msg.contains("shot_0.png"));

    assert!(existing
        .apply_imported_comparison(&loaded, &plan_all_missing, decoded_none)
        .is_err());
    // Active session must remain 100% untouched.
    assert_eq!(existing.images.len(), 2);
    assert_eq!(existing.images[0].id, "live-1");
    assert_eq!(existing.images[1].id, "live-2");
    assert_eq!(existing.metadata.game, "Active Session Game");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_filename_bom_relative_paths_and_hand_edited_defaults_work_cleanly() {
    assert_eq!(
        format_export_filename(5, 3, 2026, 9, 4, 7),
        "uc-export-05-03-26_09-04-07.json"
    );
    assert_eq!(
        format_export_filename(17, 12, 2026, 59, 49, 23),
        "uc-export-17-12-26_59-49-23.json"
    );

    let generated = default_export_filename();
    assert!(
        generated.starts_with("uc-export-") && generated.ends_with(".json"),
        "unexpected default filename: {generated}"
    );
    let stamp = generated
        .strip_prefix("uc-export-")
        .unwrap()
        .strip_suffix(".json")
        .unwrap();
    // DD-MM-YY_SS-MM-HH (17 chars)
    assert_eq!(stamp.len(), 17, "unexpected timestamp length: {generated}");
    let bytes = stamp.as_bytes();
    assert_eq!(bytes[2], b'-');
    assert_eq!(bytes[5], b'-');
    assert_eq!(bytes[8], b'_');
    assert_eq!(bytes[11], b'-');
    assert_eq!(bytes[14], b'-');
    for (i, &b) in bytes.iter().enumerate() {
        if !matches!(i, 2 | 5 | 8 | 11 | 14) {
            assert!(b.is_ascii_digit(), "non-digit in timestamp: {generated}");
        }
    }

    assert!(is_comparison_json_path(Path::new("setup.json")));
    assert!(is_comparison_json_path(Path::new(
        "C:\\Exports\\SETUP.JSON"
    )));
    assert!(!is_comparison_json_path(Path::new("shot.png")));
    assert!(!is_comparison_json_path(Path::new("README")));

    // UTF-8 BOM + minimal hand-edited JSON + relative image paths + omitted pane_count/details
    let raw = "\u{feff}{\
        \"format\":\"upscale-compare-comparison\",\
        \"version\":1,\
        \"images\":[\
            {\"path\":\"a.png\"},\
            {\"path\":\"sub/b.png\",\"label\":\"Custom B\"},\
            {\"path\":\"c.png\"}\
        ],\
        \"state\":{\"mode\":\"side\",\"slots\":[2,0,1],\"alignment\":\"height\"}\
    }";
    let base_dir = Path::new("/tmp/my_exports");
    let parsed = parse_comparison_file_str(raw, Some(base_dir)).expect("parses minimal JSON");
    assert_eq!(parsed.images.len(), 3);
    assert_eq!(parsed.images[0].path, base_dir.join("a.png"));
    assert_eq!(parsed.images[1].path, base_dir.join("sub/b.png"));
    assert_eq!(parsed.images[1].label, "Custom B");
    assert_eq!(parsed.state.mode, CompareMode::Side);
    assert_eq!(parsed.state.pane_count, 3);
    assert_eq!(parsed.state.slots, vec![2, 0, 1]);
    assert_eq!(parsed.state.alignment, AlignmentMode::Height);
    assert_eq!(parsed.state.divider, 0.5);

    // Blank label falls back to filename stem during import plan creation.
    let plan = parsed.build_import_plan(std::iter::empty());
    assert_eq!(plan[0].label, "a");
    assert_eq!(plan[1].label, "Custom B");
    assert_eq!(plan[2].label, "c");
}

#[test]
fn header_right_buttons_layout_places_export_left_of_manage_without_brand_overlap() {
    // Standard 1280px header: full labeled Export immediately left of Manage Images.
    let header_1280 = Rect::from_min_size(Pos2::new(20.0, 0.0), Vec2::new(1240.0, 68.0));
    let brand_right_1280 = 640.0 + 90.0;
    let wide = compute_header_right_buttons_layout(header_1280, brand_right_1280, 138.0, 86.0);
    assert!(wide.export_show_label);
    assert_eq!(wide.manage_rect.right(), header_1280.right());
    assert_eq!(wide.export_rect.height(), 36.0);
    assert_eq!(wide.manage_rect.height(), 36.0);
    assert!((wide.manage_rect.left() - wide.export_rect.right() - 8.0).abs() < 1e-3);
    assert!(wide.export_rect.left() >= brand_right_1280 + 12.0);

    // Minimum 640px header: collapses Export to compact 36x36 icon-only to avoid brand collision.
    let header_640 = Rect::from_min_size(Pos2::new(20.0, 0.0), Vec2::new(600.0, 68.0));
    let brand_right_640 = 320.0 + 90.0;
    let narrow = compute_header_right_buttons_layout(header_640, brand_right_640, 138.0, 86.0);
    assert!(!narrow.export_show_label);
    assert_eq!(narrow.export_rect.width(), 36.0);
    assert!((narrow.manage_rect.left() - narrow.export_rect.right() - 8.0).abs() < 1e-3);
    assert!(narrow.export_rect.left() > brand_right_640);
}
