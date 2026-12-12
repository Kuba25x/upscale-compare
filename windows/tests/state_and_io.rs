use image::{ImageFormat, Rgba, RgbaImage};
use std::ffi::OsString;
use std::path::PathBuf;
use upscale_compare::loader::decode_image_from_path;
use upscale_compare::model::{
    AlignmentMode, CompareMode, ComparisonMetadata, ImageEntry, ImageFormatKind, ImageMetadata,
    Point, View,
};
use upscale_compare::parse_cli_paths;
use upscale_compare::session::{
    clear_session_at, load_session_from, save_session_to, SavedSession,
};
use upscale_compare::state::ComparisonState;

fn make_entry(id: &str, name: &str, width: u32, height: u32) -> ImageEntry {
    ImageEntry {
        id: id.to_string(),
        path: PathBuf::from(format!("C:\\screenshots\\{name}")),
        name: name.to_string(),
        label: name.trim_end_matches(".png").to_string(),
        width,
        height,
        file_size: 1_048_576,
        format: ImageFormatKind::Png,
        metadata: ImageMetadata::default(),
    }
}

#[test]
fn state_enforces_1_to_10_images_and_preserves_surviving_selection() {
    let mut state = ComparisonState::default();
    assert!(state.replace_all(vec![]).is_err());

    // Starting with 11 images is rejected cleanly.
    let eleven: Vec<ImageEntry> = (1..=11)
        .map(|i| make_entry(&i.to_string(), &format!("shot_{i}.png"), 1920, 1080))
        .collect();
    assert!(state.replace_all(eleven).is_err());
    assert!(state.images.is_empty());

    // Starting with a single image succeeds in 1-image mode.
    state
        .replace_all(vec![make_entry("1", "a.png", 1920, 1080)])
        .unwrap();
    assert!(state.has_images());
    assert!(state.is_ready());
    assert!(!state.can_compare());
    assert_eq!(state.config.selected, [0, 0]);
    assert!(state.active_image_a().is_some());
    assert!(state.active_pair().is_none());

    // Replacing with 3 images transitions into full A/B comparison.
    let initial = vec![
        make_entry("1", "dlss.png", 3840, 2160),
        make_entry("2", "fsr.png", 3840, 2160),
        make_entry("3", "xess.png", 3840, 2160),
    ];
    state.replace_all(initial).unwrap();
    assert!(state.is_ready());
    assert!(state.can_compare());
    assert_eq!(state.config.selected, [0, 1]);
    assert_eq!(state.config.view.zoom, None);
    assert_eq!(state.config.view.center, Point::new(1920.0, 1080.0));

    // Adding images up to 10 succeeds.
    let more: Vec<ImageEntry> = (4..=10)
        .map(|i| make_entry(&i.to_string(), &format!("shot_{i}.png"), 3840, 2160))
        .collect();
    state.add_images(more).unwrap();
    assert_eq!(state.images.len(), 10);

    // Attempting to exceed 10 images returns clear feedback without mutating the current session.
    let err = state
        .add_images(vec![make_entry("11", "extra.png", 3840, 2160)])
        .unwrap_err();
    assert!(err.contains("10"), "unexpected limit error: {err}");
    assert_eq!(state.images.len(), 10);
    assert_eq!(state.config.selected, [0, 1]);

    // Select slot B = index 9 ("shot_10"), then remove index 0 ("dlss"):
    // Slot B should stay on "shot_10" (now index 8), and slot A fills with first free (0).
    state.select_slot(1, 9);
    assert_eq!(state.config.selected, [0, 9]);
    state.remove_image(0);
    assert_eq!(state.images.len(), 9);
    assert_eq!(state.images[state.config.selected[1]].id, "10");
    assert_ne!(state.config.selected[0], state.config.selected[1]);
}

#[test]
fn single_image_transitions_1_to_2_2_to_1_and_1_to_0() {
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![make_entry("a", "first.png", 2560, 1440)])
        .unwrap();
    assert!(state.has_images());
    assert!(!state.can_compare());
    assert_eq!(state.config.selected, [0, 0]);
    assert_eq!(state.config.view.center, Point::new(1280.0, 720.0));

    // Single-image geometry supports Fit, zoom, and pan while two-image actions stay safe no-ops.
    let geom = state.active_geometry().expect("single image has geometry");
    assert_eq!(geom.relative_scale, 1.0);
    assert_eq!(geom.bounds.width, 2560.0);
    assert_eq!(geom.bounds.height, 1440.0);
    state.swap();
    state.select_slot(1, 0);
    assert_eq!(state.config.selected, [0, 0]);
    assert!(!state.should_prompt_alignment());

    // 1 -> 2: adding a second image assigns Slot B automatically and enables comparison.
    state
        .add_images(vec![make_entry("b", "second.png", 2560, 1440)])
        .unwrap();
    assert!(state.can_compare());
    assert_eq!(state.config.selected, [0, 1]);
    let (a, b) = state.active_pair().expect("pair ready after 1->2");
    assert_eq!(a.id, "a");
    assert_eq!(b.id, "b");

    // 2 -> 1: removing image A transitions cleanly to single-image view centered on image B.
    let removed_a = state.remove_image(0).expect("removes first image");
    assert_eq!(removed_a.id, "a");
    assert_eq!(state.images.len(), 1);
    assert!(state.has_images());
    assert!(!state.can_compare());
    assert_eq!(state.config.selected, [0, 0]);
    assert_eq!(state.active_image_a().unwrap().id, "b");
    assert!(state.active_pair().is_none());

    // 1 -> 0: removing the last image returns cleanly to empty landing state.
    let removed_b = state.remove_image(0).expect("removes last image");
    assert_eq!(removed_b.id, "b");
    assert!(state.images.is_empty());
    assert!(!state.has_images());
    assert!(!state.is_ready());
    assert!(!state.can_compare());
    assert!(state.active_image_a().is_none());
    assert!(state.active_geometry().is_none());
    assert!(state.alignment_choices.is_empty());
}

#[test]
fn alignment_mismatch_prompts_once_per_session_and_resets_only_on_new_session() {
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make_entry("a", "uhd.png", 3840, 2160),
            make_entry("b", "fhd.png", 1920, 1080),
        ])
        .unwrap();

    // First mismatched pair prompts once.
    assert!(state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Original);

    // Clicking Apply with Match Width satisfies the session prompt.
    state.set_alignment(AlignmentMode::Width);
    assert!(!state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Width);

    // Swapping A <-> B does NOT re-prompt and keeps Match Width.
    state.swap();
    assert!(!state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Width);

    // Adding a 3rd mismatched image (1440p) and switching pairs does NOT re-prompt;
    // Match Width applies automatically to subsequent pairs.
    state
        .add_images(vec![make_entry("c", "qhd.png", 2560, 1440)])
        .unwrap();
    state.select_slot(1, 2);
    assert!(!state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Width);

    // Removing down to 1 image (3 -> 2 -> 1) and adding another mismatched image stays in the
    // same session and still does NOT re-prompt.
    state.remove_image(2);
    state.remove_image(1);
    assert_eq!(state.images.len(), 1);
    state
        .add_images(vec![make_entry("d", "hd.png", 1280, 720)])
        .unwrap();
    assert!(!state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Width);

    // Removing the last image (1 -> 0) starts a new session and resets the prompt state.
    state.remove_image(1);
    state.remove_image(0);
    assert!(state.alignment_choices.is_empty());

    // New session via replace_all resets the prompt state; dismissing (keeping Original) also
    // suppresses re-prompting for the rest of that session.
    state
        .replace_all(vec![
            make_entry("x", "uhd.png", 3840, 2160),
            make_entry("y", "fhd.png", 1920, 1080),
            make_entry("z", "qhd.png", 2560, 1440),
        ])
        .unwrap();
    assert!(state.should_prompt_alignment());
    state.set_alignment(AlignmentMode::Original);
    assert!(!state.should_prompt_alignment());
    state.select_slot(1, 2);
    assert!(!state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Original);

    // Replace all images resets the prompt state for the new session.
    state
        .replace_all(vec![
            make_entry("p", "uhd.png", 3840, 2160),
            make_entry("q", "fhd.png", 1920, 1080),
        ])
        .unwrap();
    assert!(state.should_prompt_alignment());

    // Clear comparison resets the prompt state.
    state.set_alignment(AlignmentMode::Height);
    assert!(!state.should_prompt_alignment());
    state.clear();
    assert!(state.alignment_choices.is_empty());
}

#[test]
fn session_round_trip_supports_1_image_and_10_images() {
    let tmp_dir =
        std::env::temp_dir().join(format!("upscale-compare-1to10-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let session_file = tmp_dir.join("session.json");

    // 1-image session persists and restores cleanly.
    let mut single = ComparisonState::default();
    single
        .replace_all(vec![make_entry("only", "solo.png", 3840, 2160)])
        .unwrap();
    single.set_zoom(Some(2.0));
    let saved_single = SavedSession::new(
        single.images.clone(),
        single.config.clone(),
        single.metadata.clone(),
        single.alignment_choices.clone(),
    );
    save_session_to(&session_file, &saved_single).unwrap();
    let restored_single = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored_single.images.len(), 1);
    assert_eq!(restored_single.config.selected, [0, 0]);
    assert_eq!(restored_single.config.view.zoom, Some(2.0));

    // 10-image session persists and restores cleanly.
    let mut ten = ComparisonState::default();
    let entries: Vec<ImageEntry> = (1..=10)
        .map(|i| make_entry(&format!("img_{i}"), &format!("frame_{i}.png"), 2560, 1440))
        .collect();
    ten.replace_all(entries).unwrap();
    ten.select_slot(1, 9);
    let saved_ten = SavedSession::new(
        ten.images.clone(),
        ten.config.clone(),
        ten.metadata.clone(),
        ten.alignment_choices.clone(),
    );
    save_session_to(&session_file, &saved_ten).unwrap();
    let restored_ten = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored_ten.images.len(), 10);
    assert_eq!(restored_ten.config.selected, [0, 9]);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn selecting_opposite_slot_image_swaps_slots_and_scales_center_for_alignment() {
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make_entry("a", "uhd.png", 3840, 2160),
            make_entry("b", "fhd.png", 1920, 1080),
        ])
        .unwrap();

    // Mismatched dimensions trigger alignment prompt until chosen.
    assert!(state.should_prompt_alignment());
    state.set_alignment(AlignmentMode::Width);
    assert!(!state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Width);

    // Zoom to 100% and pan to a specific coordinate, then swap A and B.
    state.set_zoom(Some(1.0));
    state.config.view.center = Point::new(1000.0, 500.0);
    state.swap();
    // Swapping UHD (A) <-> FHD (B) under Match Width has new relative_scale = 1920 / 3840 = 0.5.
    assert_eq!(state.config.selected, [1, 0]);
    assert_eq!(state.config.view.center, Point::new(500.0, 250.0));

    // Selecting slot 0 = index 0 swaps them back cleanly.
    state.select_slot(0, 0);
    assert_eq!(state.config.selected, [0, 1]);
    assert_eq!(state.config.view.center, Point::new(1000.0, 500.0));
}

#[test]
fn inline_rename_sanitizes_and_falls_back_to_filename_stem() {
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make_entry("a", "DLSS_Quality.png", 1920, 1080),
            make_entry("b", "FSR_Quality.png", 1920, 1080),
        ])
        .unwrap();

    state.rename_image(0, "  DLSS 4\x07 Balanced  ");
    assert_eq!(state.images[0].label, "DLSS 4 Balanced");

    // Blank label restores default filename stem.
    state.rename_image(0, "   ");
    assert_eq!(state.images[0].label, "DLSS_Quality");
}

#[test]
fn decodes_png_jpeg_webp_bmp_without_altering_source_bytes() {
    let tmp_dir = std::env::temp_dir().join(format!("upscale-compare-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Build a deterministic 16x12 test image with distinct corner pixels.
    let mut img = RgbaImage::new(16, 12);
    for y in 0..12 {
        for x in 0..16 {
            img.put_pixel(x, y, Rgba([(x * 16) as u8, (y * 20) as u8, 128, 255]));
        }
    }
    img.put_pixel(0, 0, Rgba([12, 34, 56, 255]));
    img.put_pixel(15, 11, Rgba([210, 180, 90, 255]));

    let cases = [
        ("sample.png", ImageFormat::Png, ImageFormatKind::Png, true),
        (
            "sample.jpg",
            ImageFormat::Jpeg,
            ImageFormatKind::Jpeg,
            false,
        ),
        (
            "sample.webp",
            ImageFormat::WebP,
            ImageFormatKind::WebP,
            true,
        ),
        ("sample.bmp", ImageFormat::Bmp, ImageFormatKind::Bmp, true),
    ];

    for (filename, enc_fmt, expected_kind, lossless) in cases {
        let path = tmp_dir.join(filename);
        if enc_fmt == ImageFormat::Jpeg {
            image::DynamicImage::ImageRgba8(img.clone())
                .to_rgb8()
                .save_with_format(&path, enc_fmt)
                .unwrap();
        } else {
            img.save_with_format(&path, enc_fmt).unwrap();
        }
        let original_bytes = std::fs::read(&path).unwrap();

        let decoded = decode_image_from_path(&path, None).unwrap();
        assert_eq!(decoded.entry.width, 16);
        assert_eq!(decoded.entry.height, 12);
        assert_eq!(decoded.entry.format, expected_kind);
        assert_eq!(decoded.entry.file_size, original_bytes.len() as u64);
        assert_eq!(decoded.rgba.len(), 16 * 12 * 4);
        assert!(decoded.thumbnail.width <= 120 && decoded.thumbnail.height <= 72);

        if lossless {
            // Exact pixel fidelity check on lossless formats (PNG, lossless WebP, BMP).
            assert_eq!(&decoded.rgba[0..4], &[12, 34, 56, 255]);
            let last = (11 * 16 + 15) * 4;
            assert_eq!(&decoded.rgba[last..last + 4], &[210, 180, 90, 255]);
        }

        // Source file bytes on disk MUST remain completely untouched.
        let after_bytes = std::fs::read(&path).unwrap();
        assert_eq!(
            original_bytes, after_bytes,
            "{filename} bytes were altered!"
        );
    }

    // Unsupported file must fail cleanly.
    let bad_path = tmp_dir.join("notes.txt");
    std::fs::write(&bad_path, b"not an image").unwrap();
    assert!(decode_image_from_path(&bad_path, None).is_err());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn session_round_trip_and_clear() {
    let tmp_dir =
        std::env::temp_dir().join(format!("upscale-compare-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let session_file = tmp_dir.join("session.json");

    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make_entry("a", "shot_a.png", 3840, 2160),
            make_entry("b", "shot_b.webp", 2560, 1440),
        ])
        .unwrap();
    state.set_mode(CompareMode::Side);
    state.set_divider(0.35);
    state.set_zoom(Some(4.0));
    state.set_alignment(AlignmentMode::Width);
    state.metadata = ComparisonMetadata {
        game: "Cyberpunk 2077".to_string(),
        gpu: "RTX 5080".to_string(),
        settings: "Path Tracing".to_string(),
        description: "4K comparison".to_string(),
    };

    let saved = SavedSession::new(
        state.images.clone(),
        state.config.clone(),
        state.metadata.clone(),
        state.alignment_choices.clone(),
    );
    save_session_to(&session_file, &saved).unwrap();

    let restored = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored.images, state.images);
    assert_eq!(restored.config, state.config);
    assert_eq!(restored.metadata, state.metadata);
    assert_eq!(restored.alignment_choices, state.alignment_choices);
    assert_eq!(
        restored.config.view,
        View {
            zoom: Some(4.0),
            center: state.config.view.center
        }
    );

    clear_session_at(&session_file).unwrap();
    assert_eq!(load_session_from(&session_file).unwrap(), None);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn cli_path_parser_handles_files_flags_and_double_dash() {
    let args = vec![
        OsString::from("upscale-compare.exe"),
        OsString::from("--ignored-flag"),
        OsString::from("C:\\shots\\a.png"),
        OsString::from("C:\\shots\\b.bmp"),
        OsString::from("--"),
        OsString::from("-leading-dash.webp"),
    ];
    let paths = parse_cli_paths(args);
    assert_eq!(
        paths,
        vec![
            PathBuf::from("C:\\shots\\a.png"),
            PathBuf::from("C:\\shots\\b.bmp"),
            PathBuf::from("-leading-dash.webp"),
        ]
    );
}

#[test]
fn background_session_writer_coalesces_and_flushes() {
    use upscale_compare::session::BackgroundSessionWriter;

    let tmp_dir =
        std::env::temp_dir().join(format!("upscale-compare-bg-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let session_file = tmp_dir.join("session.json");

    let writer = BackgroundSessionWriter::spawn(session_file.clone());
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make_entry("a", "a.png", 3840, 2160),
            make_entry("b", "b.png", 3840, 2160),
        ])
        .unwrap();

    for i in 1..=10 {
        state.set_divider(i as f64 / 10.0);
        writer.save(SavedSession::new(
            state.images.clone(),
            state.config.clone(),
            state.metadata.clone(),
            state.alignment_choices.clone(),
        ));
    }
    writer.flush();

    let restored = load_session_from(&session_file).unwrap().unwrap();
    assert!((restored.config.divider - 1.0).abs() < 1e-12);

    writer.clear();
    writer.flush();
    assert_eq!(load_session_from(&session_file).unwrap(), None);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn crash_log_creates_directory_appends_entries_and_formats_dialog_message() {
    use upscale_compare::diagnostics::{append_crash_log, format_startup_error_message};

    let tmp_dir =
        std::env::temp_dir().join(format!("upscale-compare-crash-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let log_file = tmp_dir.join("UpscaleCompare").join("crash.log");

    append_crash_log(&log_file, "Startup Error", "NoSuitableAdapterFound").unwrap();
    append_crash_log(&log_file, "Unhandled Panic", "simulated panic detail").unwrap();

    let contents = std::fs::read_to_string(&log_file).unwrap();
    assert!(contents.contains("event: Startup Error"));
    assert!(contents.contains("NoSuitableAdapterFound"));
    assert!(contents.contains("event: Unhandled Panic"));
    assert!(contents.contains("simulated panic detail"));

    let dialog_text = format_startup_error_message("Adapter init failed", Some(&log_file));
    assert!(dialog_text.contains("Adapter init failed"));
    assert!(dialog_text.contains("crash.log"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn app_version_label_formats_semver_and_short_sha_with_clean_fallback() {
    use upscale_compare::{app_version_label, format_app_version_label};

    assert_eq!(
        format_app_version_label("0.1.0", Some("39a0446e1234567890abcdef")),
        "Version 0.1.0+39a0446e"
    );
    assert_eq!(
        format_app_version_label("1.2.3", Some("ABCDEF012345")),
        "Version 1.2.3+abcdef01"
    );
    assert_eq!(
        format_app_version_label("0.1.0", Some("  1c8400f\n")),
        "Version 0.1.0+1c8400f"
    );

    // Fallback cleanly to `Version <version>` outside a git repository or on invalid SHA.
    assert_eq!(format_app_version_label("0.1.0", None), "Version 0.1.0");
    assert_eq!(format_app_version_label("0.1.0", Some("")), "Version 0.1.0");
    assert_eq!(
        format_app_version_label("0.1.0", Some("   ")),
        "Version 0.1.0"
    );
    assert_eq!(
        format_app_version_label("0.1.0", Some("not-a-sha")),
        "Version 0.1.0"
    );
    assert_eq!(
        format_app_version_label("0.1.0", Some("12345")),
        "Version 0.1.0"
    );

    let live = app_version_label();
    let expected_prefix = format!("Version {}", env!("CARGO_PKG_VERSION"));
    assert!(
        live.starts_with(&expected_prefix),
        "unexpected live version label: {live}"
    );

    // When built inside a git checkout or GitHub Actions CI, a real 8-char short SHA must be embedded.
    let in_git_or_ci = std::env::var("GITHUB_SHA").is_ok()
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .is_some_and(|p| p.join(".git").exists());
    if in_git_or_ci {
        let suffix = live
            .strip_prefix(&format!("{expected_prefix}+"))
            .unwrap_or_else(|| panic!("expected '+<short-sha>' in live version label: {live}"));
        assert_eq!(suffix.len(), 8, "expected 8-char short SHA, got '{suffix}'");
        assert!(
            suffix
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "expected lowercase hex short SHA, got '{suffix}'"
        );
    }
}

#[test]
fn switching_image_a_between_1440p_and_5k_preserves_visual_size_and_normalized_framing_in_split_and_side_modes(
) {
    use upscale_compare::geometry::{
        panel_size_for, physical_image_transform, scale_for, source_pixel_at_physical_coord,
    };
    use upscale_compare::model::Size;

    let stage = Size::new(1920.0, 1080.0);
    let dpr = 1.25;

    for compare_mode in [CompareMode::Split, CompareMode::Side] {
        for alignment in [
            AlignmentMode::Width,
            AlignmentMode::Height,
            AlignmentMode::Original,
        ] {
            let mut state = ComparisonState::default();
            state
                .replace_all(vec![
                    make_entry("a1440", "dlss_1440p.png", 2560, 1440),
                    make_entry("b1440", "fsr_1440p.png", 2560, 1440),
                    make_entry("c5k", "native_5k.png", 5120, 2880),
                ])
                .unwrap();
            state.set_mode(compare_mode);
            state.set_alignment(alignment);

            // Zoom to 240% (>200%) and pan to a specific off-center detail at normalized (0.72, 0.31).
            state.set_zoom(Some(2.4));
            let target_u = 0.72;
            let target_v = 0.31;
            state.config.view.center = Point::new(2560.0 * target_u, 1440.0 * target_v);

            let panel = panel_size_for(stage, compare_mode);
            let geom_before = state.active_geometry().unwrap();
            let scale_before = scale_for(state.config.view, panel, geom_before.bounds, dpr);
            let tx_a_before = physical_image_transform(
                state.config.view,
                panel,
                scale_before,
                dpr,
                Point::ZERO,
                1.0,
            );
            let tx_b_before = physical_image_transform(
                state.config.view,
                panel,
                scale_before,
                dpr,
                Point::ZERO,
                geom_before.relative_scale,
            );
            let visual_width_a_before = 2560.0 * tx_a_before.phys_scale;
            let visual_width_b_before = 2560.0 * tx_b_before.phys_scale;

            // Switch Slot A from 1440p (index 0) -> 5K (index 2).
            state.select_slot(0, 2);
            assert_eq!(state.config.selected, [2, 1]);

            // Zoom % recalculates from 240% -> 120% so visual size stays identical.
            let zoom_after = state.config.view.zoom.expect("stays zoomed");
            assert!(
                (zoom_after - 1.2).abs() < 1e-9,
                "expected 120% zoom for 5K after 240% on 1440p ({compare_mode:?}/{alignment:?}), got {zoom_after}"
            );

            // Normalized center stays locked on (0.72, 0.31) on the 5K image.
            assert!(
                ((state.config.view.center.x / 5120.0) - target_u).abs() < 1e-9,
                "horizontal normalized center drifted"
            );
            assert!(
                ((state.config.view.center.y / 2880.0) - target_v).abs() < 1e-9,
                "vertical normalized center drifted"
            );

            // Verify actual rendered transforms in this mode (Split Screen or Side-by-Side).
            let geom_after = state.active_geometry().unwrap();
            let scale_after = scale_for(state.config.view, panel, geom_after.bounds, dpr);
            let tx_a_after = physical_image_transform(
                state.config.view,
                panel,
                scale_after,
                dpr,
                Point::ZERO,
                1.0,
            );
            let tx_b_after = physical_image_transform(
                state.config.view,
                panel,
                scale_after,
                dpr,
                Point::ZERO,
                geom_after.relative_scale,
            );
            let visual_width_a_after = 5120.0 * tx_a_after.phys_scale;
            assert!(
                (visual_width_a_after - visual_width_a_before).abs() < 1e-6,
                "Image A visual width jumped: before={visual_width_a_before}, after={visual_width_a_after}"
            );

            // Center of panel still samples the exact same normalized point on Image A.
            let panel_center_phys = Point::new(panel.width * dpr / 2.0, panel.height * dpr / 2.0);
            let sampled_a = source_pixel_at_physical_coord(panel_center_phys, tx_a_after);
            assert!(((sampled_a.x / 5120.0) - target_u).abs() < 1e-6);
            assert!(((sampled_a.y / 2880.0) - target_v).abs() < 1e-6);

            // Under Match Width / Match Height, Image B stays completely stationary & same visual size.
            if alignment != AlignmentMode::Original {
                let visual_width_b_after = 2560.0 * tx_b_after.phys_scale;
                assert!(
                    (visual_width_b_after - visual_width_b_before).abs() < 1e-6,
                    "Image B visual width jumped under {alignment:?}"
                );
                let sampled_b = source_pixel_at_physical_coord(panel_center_phys, tx_b_after);
                assert!(((sampled_b.x / 2560.0) - target_u).abs() < 1e-6);
                assert!(((sampled_b.y / 1440.0) - target_v).abs() < 1e-6);
            }

            // Switching Image A back from 5K -> 1440p restores 240% and original pixel center.
            state.select_slot(0, 0);
            assert!((state.config.view.zoom.unwrap() - 2.4).abs() < 1e-9);
            assert!((state.config.view.center.x - 2560.0 * target_u).abs() < 1e-9);
            assert!((state.config.view.center.y - 1440.0 * target_v).abs() < 1e-9);
        }
    }
}

#[test]
fn swapping_1080p_and_4k_preserves_visual_size_and_recalculates_zoom_across_alignment_modes() {
    use upscale_compare::geometry::{panel_size_for, physical_image_transform, scale_for};
    use upscale_compare::model::{Size, MAX_ZOOM, MIN_ZOOM};

    let stage = Size::new(1920.0, 1080.0);
    let dpr = 1.0;

    // 1) Match Width & Match Height: A = 1080p at 100%, B = 4K -> Swap keeps exact visual size
    //    and framing of both images and updates zoom readout from 100% -> 50%.
    for alignment in [AlignmentMode::Width, AlignmentMode::Height] {
        for compare_mode in [CompareMode::Split, CompareMode::Side] {
            let mut state = ComparisonState::default();
            state
                .replace_all(vec![
                    make_entry("fhd", "fhd.png", 1920, 1080),
                    make_entry("uhd", "uhd.png", 3840, 2160),
                ])
                .unwrap();
            state.set_mode(compare_mode);
            state.set_alignment(alignment);
            state.set_zoom(Some(1.0));
            state.config.view.center = Point::new(600.0, 350.0);

            let panel = panel_size_for(stage, compare_mode);
            let g0 = state.active_geometry().unwrap();
            let s0 = scale_for(state.config.view, panel, g0.bounds, dpr);
            let tx_fhd_before =
                physical_image_transform(state.config.view, panel, s0, dpr, Point::ZERO, 1.0);
            let tx_uhd_before = physical_image_transform(
                state.config.view,
                panel,
                s0,
                dpr,
                Point::ZERO,
                g0.relative_scale,
            );

            state.swap();
            assert_eq!(state.config.selected, [1, 0]);
            assert!(
                (state.config.view.zoom.unwrap() - 0.5).abs() < 1e-9,
                "expected 50% zoom after swapping 1080p (100%) <-> 4K under {alignment:?}"
            );
            assert!((state.config.view.center.x - 1200.0).abs() < 1e-9);
            assert!((state.config.view.center.y - 700.0).abs() < 1e-9);

            let g1 = state.active_geometry().unwrap();
            let s1 = scale_for(state.config.view, panel, g1.bounds, dpr);
            let tx_uhd_after =
                physical_image_transform(state.config.view, panel, s1, dpr, Point::ZERO, 1.0);
            let tx_fhd_after = physical_image_transform(
                state.config.view,
                panel,
                s1,
                dpr,
                Point::ZERO,
                g1.relative_scale,
            );

            assert!((tx_uhd_after.phys_scale - tx_uhd_before.phys_scale).abs() < 1e-9);
            assert!((tx_fhd_after.phys_scale - tx_fhd_before.phys_scale).abs() < 1e-9);
            // Integer zoom (100%) intentionally snaps origin_phys to the nearest physical pixel
            // grid (<= 0.5px) for crisp 1:1 rendering; fractional zoom (50%) does not snap.
            assert!((tx_uhd_after.origin_phys.x - tx_uhd_before.origin_phys.x).abs() <= 0.5 + 1e-6);
            assert!((tx_uhd_after.origin_phys.y - tx_uhd_before.origin_phys.y).abs() <= 0.5 + 1e-6);
            assert!((tx_fhd_after.origin_phys.x - tx_fhd_before.origin_phys.x).abs() <= 0.5 + 1e-6);
            assert!((tx_fhd_after.origin_phys.y - tx_fhd_before.origin_phys.y).abs() <= 0.5 + 1e-6);

            // Swapping back returns cleanly to 100% and (600, 350).
            state.swap();
            assert!((state.config.view.zoom.unwrap() - 1.0).abs() < 1e-9);
            assert!((state.config.view.center.x - 600.0).abs() < 1e-9);
            assert!((state.config.view.center.y - 350.0).abs() < 1e-9);
        }
    }

    // 2) Original Size: both images already share the same source-pixel scale, so Swap keeps
    //    zoom (100%) and center unchanged with zero visual size or position jump.
    let mut orig = ComparisonState::default();
    orig.replace_all(vec![
        make_entry("fhd", "fhd.png", 1920, 1080),
        make_entry("uhd", "uhd.png", 3840, 2160),
    ])
    .unwrap();
    orig.set_alignment(AlignmentMode::Original);
    orig.set_zoom(Some(1.0));
    orig.config.view.center = Point::new(600.0, 350.0);
    orig.swap();
    assert_eq!(orig.config.selected, [1, 0]);
    assert_eq!(orig.config.view.zoom, Some(1.0));
    assert_eq!(orig.config.view.center, Point::new(600.0, 350.0));

    // 3) Zoom clamping at MIN_ZOOM / MAX_ZOOM preserves normalized center cleanly.
    let mut clamp_state = ComparisonState::default();
    clamp_state
        .replace_all(vec![
            make_entry("uhd", "uhd.png", 3840, 2160),
            make_entry("fhd", "fhd.png", 1920, 1080),
        ])
        .unwrap();
    clamp_state.set_alignment(AlignmentMode::Width);
    clamp_state.set_zoom(Some(12.0)); // 1200% on 4K -> 2400% on 1080p -> clamps to MAX_ZOOM (1600%)
    clamp_state.config.view.center = Point::new(3840.0 * 0.25, 2160.0 * 0.75);
    clamp_state.swap();
    assert_eq!(clamp_state.config.view.zoom, Some(MAX_ZOOM));
    assert!(((clamp_state.config.view.center.x / 1920.0) - 0.25).abs() < 1e-9);
    assert!(((clamp_state.config.view.center.y / 1080.0) - 0.75).abs() < 1e-9);

    clamp_state.set_zoom(Some(MIN_ZOOM)); // MIN_ZOOM on 1080p -> half on 4K -> clamps to MIN_ZOOM
    clamp_state.swap();
    assert_eq!(clamp_state.config.view.zoom, Some(MIN_ZOOM));
    assert!(((clamp_state.config.view.center.x / 3840.0) - 0.25).abs() < 1e-9);
    assert!(((clamp_state.config.view.center.y / 2160.0) - 0.75).abs() < 1e-9);

    // 4) Fit mode stays Fit without unintended jumps on Swap.
    let mut fit_state = ComparisonState::default();
    fit_state
        .replace_all(vec![
            make_entry("fhd", "fhd.png", 1920, 1080),
            make_entry("uhd", "uhd.png", 3840, 2160),
        ])
        .unwrap();
    fit_state.set_alignment(AlignmentMode::Width);
    assert_eq!(fit_state.config.view.zoom, None);
    assert_eq!(fit_state.config.view.center, Point::new(960.0, 540.0));
    fit_state.swap();
    assert_eq!(fit_state.config.view.zoom, None);
    assert_eq!(fit_state.config.view.center, Point::new(1920.0, 1080.0));
}

#[test]
fn side_by_side_pane_count_defaults_to_2_auto_populates_distinct_slots_and_preserves_assignments() {
    use upscale_compare::model::{slot_label, SLOT_LABELS};

    assert_eq!(
        SLOT_LABELS,
        ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]
    );
    for (idx, expected) in SLOT_LABELS.iter().enumerate() {
        assert_eq!(slot_label(idx), *expected);
    }

    let mut state = ComparisonState::default();
    let ten: Vec<ImageEntry> = (1..=10)
        .map(|i| make_entry(&format!("id_{i}"), &format!("shot_{i}.png"), 2560, 1440))
        .collect();
    state.replace_all(ten).unwrap();

    // Split Screen never displays pane count selector and always compares A/B (2 panes).
    assert_eq!(state.config.mode, CompareMode::Split);
    assert!(!state.can_select_side_panes());
    assert_eq!(state.active_pane_count(), 2);
    assert!(!state.is_multi_pane_side());

    // Switching to Side-by-Side defaults to 2 panes (preserving existing 2-pane default).
    state.set_mode(CompareMode::Side);
    assert!(state.can_select_side_panes());
    assert_eq!(state.max_side_panes(), 10);
    assert_eq!(state.active_pane_count(), 2);
    assert!(!state.is_multi_pane_side());
    assert_eq!(state.active_slots(), vec![0, 1]);

    // Customize A=2, B=0, then grow 2 -> 4 -> 10: existing assignments stay intact and newly
    // added slots auto-populate with distinct undisplayed images in loaded order.
    state.select_slot(0, 2);
    state.select_slot(1, 0);
    assert_eq!(state.active_slots(), vec![2, 0]);

    state.set_side_panes(4);
    assert!(state.is_multi_pane_side());
    assert_eq!(state.active_pane_count(), 4);
    assert_eq!(state.active_slots(), vec![2, 0, 1, 3]);

    state.set_side_panes(10);
    assert_eq!(state.active_pane_count(), 10);
    assert_eq!(state.active_slots(), vec![2, 0, 1, 3, 4, 5, 6, 7, 8, 9]);

    // Users can freely change any slot (A..J) to any loaded image without mutating other slots.
    state.select_slot(5, 0);
    assert_eq!(state.active_slots(), vec![2, 0, 1, 3, 4, 0, 6, 7, 8, 9]);
    state.select_slot(9, 2);
    assert_eq!(state.active_slots(), vec![2, 0, 1, 3, 4, 0, 6, 7, 8, 2]);

    // Decreasing panes preserves the leading slots and clamps cleanly.
    state.set_side_panes(3);
    assert_eq!(state.active_pane_count(), 3);
    assert_eq!(state.active_slots(), vec![2, 0, 1]);

    // Out-of-range counts clamp safely to 2..=loaded_count.
    state.set_side_panes(1);
    assert_eq!(state.active_pane_count(), 2);
    state.set_side_panes(99);
    assert_eq!(state.active_pane_count(), 10);
}

#[test]
fn side_by_side_pane_count_clamps_on_delete_persists_across_mode_switches_and_resets_on_new_session(
) {
    let mut state = ComparisonState::default();
    let five: Vec<ImageEntry> = (1..=5)
        .map(|i| make_entry(&format!("img_{i}"), &format!("v{i}.png"), 1920, 1080))
        .collect();
    state.replace_all(five).unwrap();
    state.set_mode(CompareMode::Side);
    state.set_side_panes(5);
    assert_eq!(state.active_pane_count(), 5);
    assert_eq!(state.active_slots(), vec![0, 1, 2, 3, 4]);

    // Switching to Split Screen compares A and B; returning to Side-by-Side restores 5 panes.
    state.set_mode(CompareMode::Split);
    assert!(!state.can_select_side_panes());
    assert_eq!(state.active_pane_count(), 2);
    assert_eq!(state.active_slots(), vec![0, 1]);

    state.set_mode(CompareMode::Side);
    assert_eq!(state.active_pane_count(), 5);
    assert_eq!(state.active_slots(), vec![0, 1, 2, 3, 4]);

    // Deleting an image clamps active pane count from 5 -> 4 while preserving surviving slots.
    state.remove_image(2); // removes img_3
    assert_eq!(state.images.len(), 4);
    assert_eq!(state.active_pane_count(), 4);
    let ids_4: Vec<&str> = state
        .active_slots()
        .iter()
        .map(|&i| state.images[i].id.as_str())
        .collect();
    assert_eq!(ids_4, vec!["img_1", "img_2", "img_5", "img_4"]);

    // Deleting down to 2 images clamps to 2 and hides pane selector.
    state.remove_image(3);
    state.remove_image(2);
    assert_eq!(state.images.len(), 2);
    assert_eq!(state.active_pane_count(), 2);
    assert!(!state.can_select_side_panes());

    // Deleting down to 1 image transitions to single-image view; 0 images to empty.
    state.remove_image(1);
    assert_eq!(state.active_pane_count(), 1);
    assert!(!state.can_compare());
    state.remove_image(0);
    assert_eq!(state.active_pane_count(), 0);
    assert!(!state.has_images());

    // Starting a new session via replace_all resets pane count back to 2.
    let six: Vec<ImageEntry> = (1..=6)
        .map(|i| make_entry(&format!("n_{i}"), &format!("n{i}.png"), 1920, 1080))
        .collect();
    state.replace_all(six).unwrap();
    state.set_mode(CompareMode::Side);
    state.set_side_panes(6);
    assert_eq!(state.active_pane_count(), 6);

    let four: Vec<ImageEntry> = (1..=4)
        .map(|i| make_entry(&format!("r_{i}"), &format!("r{i}.png"), 1920, 1080))
        .collect();
    state.replace_all(four).unwrap();
    assert_eq!(state.config.side_panes, 2);
    assert!(state.config.extra_selected.is_empty());
    state.set_mode(CompareMode::Side);
    assert_eq!(state.active_pane_count(), 2);

    // Clear comparison resets pane count cleanly.
    state.set_side_panes(4);
    assert_eq!(state.active_pane_count(), 4);
    state.clear();
    assert_eq!(state.config.side_panes, 2);
    assert!(state.config.extra_selected.is_empty());
}

#[test]
fn multi_pane_slot_a_resolution_switch_keeps_all_other_panes_stationary_under_match_width_and_height(
) {
    use upscale_compare::geometry::{
        panel_size_for_panes, physical_image_transform, scale_for, source_pixel_at_physical_coord,
    };
    use upscale_compare::model::Size;

    let stage = Size::new(2560.0, 1200.0);
    let dpr = 1.25;

    for alignment in [AlignmentMode::Width, AlignmentMode::Height] {
        let mut state = ComparisonState::default();
        state
            .replace_all(vec![
                make_entry("a1440", "dlss_1440p.png", 2560, 1440),
                make_entry("b1440", "fsr_1440p.png", 2560, 1440),
                make_entry("c4k", "xess_4k.png", 3840, 2160),
                make_entry("d1080", "taa_1080p.png", 1920, 1080),
                make_entry("e5k", "native_5k.png", 5120, 2880),
            ])
            .unwrap();
        state.set_mode(CompareMode::Side);
        state.set_side_panes(4);
        state.set_alignment(alignment);
        state.set_zoom(Some(2.4));
        let (target_u, target_v) = (0.64, 0.37);
        state.config.view.center = Point::new(2560.0 * target_u, 1440.0 * target_v);

        let panel = panel_size_for_panes(stage, CompareMode::Side, 4);
        let g_before = state.active_multi_geometry().unwrap();
        let s_before = scale_for(state.config.view, panel, g_before.bounds, dpr);
        let before_scales: Vec<f64> = g_before
            .relative_scales
            .iter()
            .map(|&rel| {
                physical_image_transform(state.config.view, panel, s_before, dpr, Point::ZERO, rel)
                    .phys_scale
            })
            .collect();

        // Switch Slot A from 1440p (0) -> 5K (4).
        state.select_slot(0, 4);
        assert_eq!(state.active_slots(), vec![4, 1, 2, 3]);
        assert!((state.config.view.zoom.unwrap() - 1.2).abs() < 1e-9);

        let g_after = state.active_multi_geometry().unwrap();
        let s_after = scale_for(state.config.view, panel, g_after.bounds, dpr);
        let panel_center_phys = Point::new(panel.width * dpr / 2.0, panel.height * dpr / 2.0);

        // Panes B (1440p), C (4K), and D (1080p) keep identical physical scale and normalized framing.
        let other_dims = [(2560.0, 1440.0), (3840.0, 2160.0), (1920.0, 1080.0)];
        for (offset, (w, h)) in other_dims.into_iter().enumerate() {
            let pane_idx = offset + 1;
            let tx_after = physical_image_transform(
                state.config.view,
                panel,
                s_after,
                dpr,
                Point::ZERO,
                g_after.relative_scales[pane_idx],
            );
            assert!(
                (tx_after.phys_scale - before_scales[pane_idx]).abs() < 1e-9,
                "pane {pane_idx} visual scale jumped under {alignment:?}"
            );
            let sampled = source_pixel_at_physical_coord(panel_center_phys, tx_after);
            assert!(((sampled.x / w) - target_u).abs() < 1e-6);
            assert!(((sampled.y / h) - target_v).abs() < 1e-6);
        }
    }
}

#[test]
fn multi_pane_alignment_mismatch_triggers_once_when_third_pane_introduces_new_resolution() {
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make_entry("a", "a_1440p.png", 2560, 1440),
            make_entry("b", "b_1440p.png", 2560, 1440),
            make_entry("c", "c_4k.png", 3840, 2160),
        ])
        .unwrap();
    state.set_mode(CompareMode::Side);
    assert!(!state.should_prompt_alignment());

    // Revealing Slot C (4K) triggers the once-per-session mismatch prompt on Slot 2 (C).
    state.set_side_panes(3);
    assert!(state.should_prompt_alignment());
    let (slot, a, c) = state.first_mismatched_active_slot().unwrap();
    assert_eq!(slot, 2);
    assert_eq!(a.id, "a");
    assert_eq!(c.id, "c");

    state.set_alignment(AlignmentMode::Width);
    assert!(!state.should_prompt_alignment());
    assert_eq!(state.active_alignment(), AlignmentMode::Width);
}

#[test]
fn multi_pane_session_round_trip_and_legacy_session_backwards_compatibility() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "upscale-compare-multipane-session-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let session_file = tmp_dir.join("session.json");

    // 1) 6-pane Side-by-Side session persists and restores exact pane count and slot assignments.
    let mut state = ComparisonState::default();
    let entries: Vec<ImageEntry> = (1..=8)
        .map(|i| make_entry(&format!("s_{i}"), &format!("shot_{i}.png"), 2560, 1440))
        .collect();
    state.replace_all(entries).unwrap();
    state.set_mode(CompareMode::Side);
    state.set_side_panes(6);
    state.select_slot(4, 7);
    let saved = SavedSession::new(
        state.images.clone(),
        state.config.clone(),
        state.metadata.clone(),
        state.alignment_choices.clone(),
    );
    save_session_to(&session_file, &saved).unwrap();

    let restored = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored.config.mode, CompareMode::Side);
    assert_eq!(restored.config.side_panes, 6);
    assert_eq!(restored.config.selected, [0, 1]);
    assert_eq!(restored.config.extra_selected, vec![2, 3, 7, 5]);

    // 2) Legacy session JSON without `side_panes` or `extra_selected` loads cleanly with default 2 panes.
    let mut legacy_val: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&session_file).unwrap()).unwrap();
    let cfg_obj = legacy_val
        .get_mut("config")
        .and_then(|v| v.as_object_mut())
        .unwrap();
    cfg_obj.remove("side_panes");
    cfg_obj.remove("extra_selected");
    std::fs::write(
        &session_file,
        serde_json::to_string_pretty(&legacy_val).unwrap(),
    )
    .unwrap();

    let restored_legacy = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored_legacy.config.side_panes, 2);
    assert!(restored_legacy.config.extra_selected.is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
