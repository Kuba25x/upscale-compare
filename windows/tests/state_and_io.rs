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
fn state_enforces_1_to_20_images_and_preserves_surviving_selection() {
    let mut state = ComparisonState::default();
    assert!(state.replace_all(vec![]).is_err());

    // Starting with 21 images is rejected cleanly.
    let twenty_one: Vec<ImageEntry> = (1..=21)
        .map(|i| make_entry(&i.to_string(), &format!("shot_{i}.png"), 1920, 1080))
        .collect();
    assert!(state.replace_all(twenty_one).is_err());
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

    // Adding images up to 20 succeeds.
    let more: Vec<ImageEntry> = (4..=20)
        .map(|i| make_entry(&i.to_string(), &format!("shot_{i}.png"), 3840, 2160))
        .collect();
    state.add_images(more).unwrap();
    assert_eq!(state.images.len(), 20);

    // Side-by-Side remains capped at 10 simultaneous panes (A..J) even with 20 loaded images.
    state.set_mode(CompareMode::Side);
    assert_eq!(state.max_side_panes(), 10);
    state.set_side_panes(20);
    assert_eq!(state.active_pane_count(), 10);
    state.set_mode(CompareMode::Split);

    // Attempting to exceed 20 images returns clear feedback without mutating the current session.
    let err = state
        .add_images(vec![make_entry("21", "extra.png", 3840, 2160)])
        .unwrap_err();
    assert!(err.contains("20"), "unexpected limit error: {err}");
    assert_eq!(state.images.len(), 20);
    assert_eq!(state.config.selected, [0, 1]);

    // Select slot B = index 19 ("shot_20"), then remove index 0 ("dlss"):
    // Slot B should stay on "shot_20" (now index 18), and slot A fills with first free (0).
    state.select_slot(1, 19);
    assert_eq!(state.config.selected, [0, 19]);
    state.remove_image(0);
    assert_eq!(state.images.len(), 19);
    assert_eq!(state.images[state.config.selected[1]].id, "20");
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
fn session_round_trip_supports_1_image_and_20_images() {
    let tmp_dir =
        std::env::temp_dir().join(format!("upscale-compare-1to20-{}", std::process::id()));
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

    // 20-image session persists and restores cleanly, including slots pointing past index 10.
    let mut twenty = ComparisonState::default();
    let entries: Vec<ImageEntry> = (1..=20)
        .map(|i| make_entry(&format!("img_{i}"), &format!("frame_{i}.png"), 2560, 1440))
        .collect();
    twenty.replace_all(entries).unwrap();
    twenty.set_mode(CompareMode::Side);
    twenty.set_side_panes(10);
    twenty.select_slot(1, 19);
    twenty.select_slot(9, 15);
    let saved_twenty = SavedSession::new(
        twenty.images.clone(),
        twenty.config.clone(),
        twenty.metadata.clone(),
        twenty.alignment_choices.clone(),
    );
    save_session_to(&session_file, &saved_twenty).unwrap();
    let restored_twenty = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored_twenty.images.len(), 20);
    assert_eq!(restored_twenty.config.selected, [0, 19]);
    assert_eq!(restored_twenty.config.side_panes, 10);
    assert_eq!(restored_twenty.config.extra_selected.last(), Some(&15));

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

    // Picking an image already displayed in another active slot swaps the two slots (no duplicates).
    state.select_slot(5, 0);
    assert_eq!(state.active_slots(), vec![2, 5, 1, 3, 4, 0, 6, 7, 8, 9]);
    state.select_slot(9, 2);
    assert_eq!(state.active_slots(), vec![9, 5, 1, 3, 4, 0, 6, 7, 8, 2]);

    // Decreasing panes preserves the leading slots and clamps cleanly.
    state.set_side_panes(3);
    assert_eq!(state.active_pane_count(), 3);
    assert_eq!(state.active_slots(), vec![9, 5, 1]);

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

#[test]
fn multi_pane_slot_selection_swaps_instead_of_duplicating_and_preserves_camera_stability() {
    use std::collections::HashSet;
    use upscale_compare::geometry::{
        panel_size_for_panes, physical_image_transform, scale_for, source_pixel_at_physical_coord,
    };
    use upscale_compare::model::{ComparisonConfig, Size};
    use upscale_compare::state::normalize_side_slots;

    let stage = Size::new(2560.0, 1200.0);
    let dpr = 1.25;

    // 1) Selecting an image already displayed in another active slot swaps across all 4 panes,
    //    and swapping with Slot A (even when initiated from Slot D) keeps every pane stationary
    //    under Match Width and Match Height.
    for alignment in [AlignmentMode::Width, AlignmentMode::Height] {
        let mut state = ComparisonState::default();
        state
            .replace_all(vec![
                make_entry("a5k", "5k_taa.png", 5120, 2880),
                make_entry("b1440", "dlss_1440p.png", 2560, 1440),
                make_entry("c4k", "xess_4k.png", 3840, 2160),
                make_entry("d1440", "test_1440p.png", 2560, 1440),
                make_entry("e1080", "fsr_1080p.png", 1920, 1080),
            ])
            .unwrap();
        state.set_mode(CompareMode::Side);
        state.set_side_panes(4);
        state.set_alignment(alignment);
        state.set_zoom(Some(1.2)); // 120% on 5K -> 240% visual equivalent on 1440p
        let (target_u, target_v) = (0.42, 0.68);
        state.config.view.center = Point::new(5120.0 * target_u, 2880.0 * target_v);

        // Selecting an undisplayed image (index 4) in Slot C replaces Slot C only.
        state.select_slot(2, 4);
        assert_eq!(state.active_slots(), vec![0, 1, 4, 3]);

        // Selecting Slot B's image (index 1) in Slot C swaps B <-> C without affecting zoom/center.
        let view_before_bc = state.config.view;
        state.select_slot(2, 1);
        assert_eq!(state.active_slots(), vec![0, 4, 1, 3]);
        assert_eq!(state.config.view, view_before_bc);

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

        // In Slot D (index 3, 1440p), pick Slot A's image (index 0, 5K):
        // Slots A and D swap ([3, 4, 1, 0]) and zoom updates 120% -> 240% so every image keeps
        // its exact visual size and normalized framing.
        state.select_slot(3, 0);
        assert_eq!(state.active_slots(), vec![3, 4, 1, 0]);
        assert!(
            (state.config.view.zoom.unwrap() - 2.4).abs() < 1e-9,
            "expected 240% zoom after swapping 5K (A) <-> 1440p (D) under {alignment:?}"
        );

        let g_after = state.active_multi_geometry().unwrap();
        let s_after = scale_for(state.config.view, panel, g_after.bounds, dpr);
        let panel_center_phys = Point::new(panel.width * dpr / 2.0, panel.height * dpr / 2.0);
        // Active images are now [d1440 (2560), e1080 (1920), b1440 (2560), a5k (5120)].
        let expected_before_slot = [3usize, 1, 2, 0];
        let dims = [
            (2560.0, 1440.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (5120.0, 2880.0),
        ];
        for pane_idx in 0..4 {
            let tx_after = physical_image_transform(
                state.config.view,
                panel,
                s_after,
                dpr,
                Point::ZERO,
                g_after.relative_scales[pane_idx],
            );
            assert!(
                (tx_after.phys_scale - before_scales[expected_before_slot[pane_idx]]).abs() < 1e-9,
                "pane {pane_idx} visual scale jumped on A<->D swap under {alignment:?}"
            );
            let sampled = source_pixel_at_physical_coord(panel_center_phys, tx_after);
            let (w, h) = dims[pane_idx];
            assert!(((sampled.x / w) - target_u).abs() < 1e-6);
            assert!(((sampled.y / h) - target_v).abs() < 1e-6);
        }
    }

    // 2) Original Size: swapping A <-> D keeps zoom and center unchanged with zero visual jump,
    //    and cycling Slot A (`[`/`]`) + `swap()` never introduce duplicate active slots.
    let mut orig = ComparisonState::default();
    orig.replace_all(vec![
        make_entry("a5k", "5k.png", 5120, 2880),
        make_entry("b1440", "b.png", 2560, 1440),
        make_entry("c1440", "c.png", 2560, 1440),
        make_entry("d1440", "d.png", 2560, 1440),
    ])
    .unwrap();
    orig.set_mode(CompareMode::Side);
    orig.set_side_panes(4);
    orig.set_alignment(AlignmentMode::Original);
    orig.set_zoom(Some(1.0));
    orig.config.view.center = Point::new(900.0, 500.0);

    orig.select_slot(3, 0);
    assert_eq!(orig.active_slots(), vec![3, 1, 2, 0]);
    assert_eq!(orig.config.view.zoom, Some(1.0));
    assert_eq!(orig.config.view.center, Point::new(900.0, 500.0));

    orig.swap();
    assert_eq!(orig.active_slots(), vec![1, 3, 2, 0]);
    assert_eq!(orig.config.view.zoom, Some(1.0));
    assert_eq!(orig.config.view.center, Point::new(900.0, 500.0));

    for forward in [true, true, true, false, false] {
        orig.cycle_slot_a(forward);
        let slots = orig.active_slots();
        let unique: HashSet<usize> = slots.iter().copied().collect();
        assert_eq!(
            unique.len(),
            slots.len(),
            "cycle_slot_a must never duplicate active slots: {slots:?}"
        );
    }

    // 3) normalize_side_slots repairs any legacy/corrupted duplicate slot indices.
    let mut dup_cfg = ComparisonConfig {
        mode: CompareMode::Side,
        selected: [0, 0],
        side_panes: 5,
        extra_selected: vec![1, 1, 0],
        ..ComparisonConfig::default()
    };
    normalize_side_slots(&mut dup_cfg, 5);
    let repaired = vec![
        dup_cfg.selected[0],
        dup_cfg.selected[1],
        dup_cfg.extra_selected[0],
        dup_cfg.extra_selected[1],
        dup_cfg.extra_selected[2],
    ];
    let unique: HashSet<usize> = repaired.iter().copied().collect();
    assert_eq!(
        unique.len(),
        5,
        "repaired slots must be distinct: {repaired:?}"
    );
}

#[test]
fn restored_session_and_added_images_never_collide_on_image_id_or_dimensions() {
    use std::collections::HashSet;
    use upscale_compare::loader::generate_image_id;
    use upscale_compare::model::ComparisonConfig;
    use upscale_compare::state::remap_config_slots_by_ids;

    let tmp_dir = std::env::temp_dir().join(format!(
        "upscale-compare-id-collision-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Write real PNG files with distinct 2:1 dimensions (simulating 5K vs 1440p).
    let path_5k = tmp_dir.join("5K_TAA.png");
    let path_1440_a = tmp_dir.join("dlss_1440p.png");
    let path_1440_b = tmp_dir.join("added_1440p.png");

    RgbaImage::from_pixel(64, 36, Rgba([220, 40, 40, 255]))
        .save_with_format(&path_5k, ImageFormat::Png)
        .unwrap();
    RgbaImage::from_pixel(32, 18, Rgba([40, 220, 40, 255]))
        .save_with_format(&path_1440_a, ImageFormat::Png)
        .unwrap();
    RgbaImage::from_pixel(32, 18, Rgba([40, 40, 220, 255]))
        .save_with_format(&path_1440_b, ImageFormat::Png)
        .unwrap();

    // 1) Simulate relaunching the app with a saved session containing high numeric IDs
    //    (guaranteed above any earlier test's NEXT_IMAGE_ID), restoring those files, then
    //    adding a brand-new 1440p file via decode_image_from_path(..., None).
    let session_file = tmp_dir.join("session.json");
    let mut e_5k = make_entry("img-900001", "5K_TAA.png", 64, 36);
    e_5k.path = path_5k.clone();
    let mut e_1440 = make_entry("img-900002", "dlss_1440p.png", 32, 18);
    e_1440.path = path_1440_a.clone();

    let saved = SavedSession::new(
        vec![e_5k.clone(), e_1440.clone()],
        ComparisonConfig::default(),
        ComparisonMetadata::default(),
        vec![],
    );
    save_session_to(&session_file, &saved).unwrap();

    let restored = load_session_from(&session_file).unwrap().unwrap();
    assert_eq!(restored.images[0].id, "img-900001");
    assert_eq!(restored.images[1].id, "img-900002");

    // Restoring preserved entries + decoding a newly added image must produce a strictly fresh ID.
    let dec_5k = decode_image_from_path(&restored.images[0].path, Some(&restored.images[0]))
        .expect("restores 5K entry");
    let dec_1440_a = decode_image_from_path(&restored.images[1].path, Some(&restored.images[1]))
        .expect("restores 1440p entry");
    let dec_1440_b = decode_image_from_path(&path_1440_b, None).expect("decodes added 1440p entry");

    assert_eq!(dec_5k.entry.id, "img-900001");
    assert_eq!((dec_5k.entry.width, dec_5k.entry.height), (64, 36));
    assert_eq!(&dec_5k.rgba[0..4], &[220, 40, 40, 255]);
    assert_eq!(dec_1440_a.entry.id, "img-900002");
    assert_eq!((dec_1440_a.entry.width, dec_1440_a.entry.height), (32, 18));
    assert_ne!(
        dec_1440_b.entry.id, dec_5k.entry.id,
        "newly added image must NEVER collide with restored img-900001"
    );
    assert_ne!(
        dec_1440_b.entry.id, dec_1440_a.entry.id,
        "newly added image must NEVER collide with restored img-900002"
    );
    let added_num: u64 = dec_1440_b
        .entry
        .id
        .strip_prefix("img-")
        .unwrap()
        .parse()
        .unwrap();
    assert!(added_num > 900002);

    // 2) Self-heal a corrupted session.json where two entries already share the exact same ID.
    let corrupted_file = tmp_dir.join("corrupted_session.json");
    let mut dup_5k = make_entry("img-950001", "5K_TAA.png", 5120, 2880);
    dup_5k.path = path_5k.clone();
    let mut dup_1440 = make_entry("img-950001", "added_1440p.png", 2560, 1440);
    dup_1440.path = path_1440_b.clone();
    let corrupted = SavedSession::new(
        vec![dup_5k, dup_1440],
        ComparisonConfig::default(),
        ComparisonMetadata::default(),
        vec![],
    );
    save_session_to(&corrupted_file, &corrupted).unwrap();

    let healed = load_session_from(&corrupted_file).unwrap().unwrap();
    assert_eq!(healed.images.len(), 2);
    assert_ne!(
        healed.images[0].id, healed.images[1].id,
        "load_session_from must deduplicate colliding IDs"
    );
    assert_eq!(
        (healed.images[0].width, healed.images[0].height),
        (5120, 2880)
    );
    assert_eq!(
        (healed.images[1].width, healed.images[1].height),
        (2560, 1440)
    );
    let next_id = generate_image_id();
    assert_ne!(next_id, healed.images[0].id);
    assert_ne!(next_id, healed.images[1].id);

    // 3) State mutation helpers defensively deduplicate colliding IDs on add_images & replace_one.
    let mut state = ComparisonState::default();
    state
        .replace_all(vec![
            make_entry("img-960001", "5k.png", 5120, 2880),
            make_entry("img-960002", "1440p.png", 2560, 1440),
        ])
        .unwrap();
    state
        .add_images(vec![make_entry("img-960001", "collide.png", 2560, 1440)])
        .unwrap();
    let ids: HashSet<&str> = state.images.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(
        (state.images[0].width, state.images[0].height),
        (5120, 2880)
    );

    state
        .replace_one(1, make_entry("img-960001", "replaced.png", 1920, 1080))
        .unwrap();
    let ids_after_replace: HashSet<&str> = state.images.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids_after_replace.len(), 3);

    // 4) remap_config_slots_by_ids keeps surviving images in their assigned panes when a saved file is missing.
    let old_images = vec![
        make_entry("id_a", "a.png", 2560, 1440),
        make_entry("id_b", "b.png", 2560, 1440),
        make_entry("id_c", "c.png", 2560, 1440),
        make_entry("id_d", "d.png", 2560, 1440),
    ];
    let surviving_images = vec![
        make_entry("id_a", "a.png", 2560, 1440),
        make_entry("id_c", "c.png", 2560, 1440),
        make_entry("id_d", "d.png", 2560, 1440),
    ];
    let mut cfg = ComparisonConfig {
        mode: CompareMode::Side,
        selected: [0, 2], // A=id_a, B=id_c
        side_panes: 4,
        extra_selected: vec![1, 3], // C=id_b (missing), D=id_d
        ..ComparisonConfig::default()
    };
    remap_config_slots_by_ids(&mut cfg, &old_images, &surviving_images);
    assert_eq!(cfg.side_panes, 3);
    // A stays id_a (0), B stays id_c (1), C fills with surviving unused id_d (2).
    assert_eq!(cfg.selected, [0, 1]);
    assert_eq!(cfg.extra_selected, vec![2]);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn details_display_order_matches_active_slots_and_appends_inactive_images_in_manage_order() {
    use upscale_compare::model::slot_label;
    use upscale_compare::state::DetailsDisplayEntry;

    // 1. Empty session produces no entries.
    let mut state = ComparisonState::default();
    assert!(state.details_display_order().is_empty());

    // 2. Single-image view displays slot A for the loaded image.
    state
        .replace_all(vec![make_entry("img_0", "first.png", 2560, 1440)])
        .unwrap();
    assert_eq!(
        state.details_display_order(),
        vec![DetailsDisplayEntry {
            image_index: 0,
            active_slot: Some(0),
        }]
    );
    assert_eq!(slot_label(0), "A");

    // 3. Split Screen with 2 images tracks swapped A/B slots.
    state
        .add_images(vec![make_entry("img_1", "second.png", 2560, 1440)])
        .unwrap();
    state.set_mode(CompareMode::Split);
    assert_eq!(
        state.details_display_order(),
        vec![
            DetailsDisplayEntry {
                image_index: 0,
                active_slot: Some(0),
            },
            DetailsDisplayEntry {
                image_index: 1,
                active_slot: Some(1),
            },
        ]
    );
    state.swap();
    assert_eq!(
        state.details_display_order(),
        vec![
            DetailsDisplayEntry {
                image_index: 1,
                active_slot: Some(0),
            },
            DetailsDisplayEntry {
                image_index: 0,
                active_slot: Some(1),
            },
        ]
    );

    // 4. Split Screen with 5 loaded images: active A & B first, remaining images in Manage Images order with no badge.
    let five: Vec<ImageEntry> = (0..5)
        .map(|i| make_entry(&format!("img_{i}"), &format!("shot_{i}.png"), 2560, 1440))
        .collect();
    state.replace_all(five).unwrap();
    state.set_mode(CompareMode::Split);
    state.select_slot(0, 3); // A = img_3
    state.select_slot(1, 1); // B = img_1
    assert_eq!(
        state.details_display_order(),
        vec![
            DetailsDisplayEntry {
                image_index: 3,
                active_slot: Some(0),
            },
            DetailsDisplayEntry {
                image_index: 1,
                active_slot: Some(1),
            },
            DetailsDisplayEntry {
                image_index: 0,
                active_slot: None,
            },
            DetailsDisplayEntry {
                image_index: 2,
                active_slot: None,
            },
            DetailsDisplayEntry {
                image_index: 4,
                active_slot: None,
            },
        ]
    );

    // 5. Side-by-Side 2-pane, 4-pane, and 10-pane (A..J) with custom slot assignments.
    let ten: Vec<ImageEntry> = (0..10)
        .map(|i| make_entry(&format!("t_{i}"), &format!("t_{i}.png"), 2560, 1440))
        .collect();
    state.replace_all(ten).unwrap();
    state.set_mode(CompareMode::Side);
    state.set_side_panes(2);
    state.select_slot(0, 4); // A = t_4
    state.select_slot(1, 2); // B = t_2
    let order_2 = state.details_display_order();
    assert_eq!(order_2.len(), 10);
    assert_eq!(
        &order_2[..2],
        &[
            DetailsDisplayEntry {
                image_index: 4,
                active_slot: Some(0),
            },
            DetailsDisplayEntry {
                image_index: 2,
                active_slot: Some(1),
            },
        ]
    );
    let inactive_2: Vec<usize> = order_2[2..]
        .iter()
        .map(|e| {
            assert_eq!(e.active_slot, None);
            e.image_index
        })
        .collect();
    assert_eq!(inactive_2, vec![0, 1, 3, 5, 6, 7, 8, 9]);

    // 4-pane Side-by-Side with custom A..D and 6 trailing unbadged images.
    state.set_side_panes(4);
    state.select_slot(2, 7); // C = t_7
    state.select_slot(3, 9); // D = t_9
    let order_4 = state.details_display_order();
    assert_eq!(
        &order_4[..4],
        &[
            DetailsDisplayEntry {
                image_index: 4,
                active_slot: Some(0),
            },
            DetailsDisplayEntry {
                image_index: 2,
                active_slot: Some(1),
            },
            DetailsDisplayEntry {
                image_index: 7,
                active_slot: Some(2),
            },
            DetailsDisplayEntry {
                image_index: 9,
                active_slot: Some(3),
            },
        ]
    );
    let inactive_4: Vec<usize> = order_4[4..]
        .iter()
        .map(|e| {
            assert_eq!(e.active_slot, None);
            e.image_index
        })
        .collect();
    assert_eq!(inactive_4, vec![0, 1, 3, 5, 6, 8]);

    // 10-pane Side-by-Side assigns A..J to all 10 images with zero unbadged trailing entries.
    state.set_side_panes(10);
    let active_10 = state.active_slots();
    let order_10 = state.details_display_order();
    assert_eq!(order_10.len(), 10);
    let letters: Vec<&str> = order_10
        .iter()
        .enumerate()
        .map(|(slot, entry)| {
            assert_eq!(entry.image_index, active_10[slot]);
            assert_eq!(entry.active_slot, Some(slot));
            slot_label(slot)
        })
        .collect();
    assert_eq!(
        letters,
        vec!["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]
    );
}

#[test]
fn saving_comparison_details_from_display_order_preserves_manage_order_and_active_slots() {
    use upscale_compare::model::{ComparisonMetadata, ImageMetadata};

    let mut state = ComparisonState::default();
    let five: Vec<ImageEntry> = (0..5)
        .map(|i| make_entry(&format!("img_{i}"), &format!("shot_{i}.png"), 2560, 1440))
        .collect();
    state.replace_all(five).unwrap();
    state.set_mode(CompareMode::Side);
    state.set_side_panes(3);
    state.select_slot(0, 4); // A = img_4
    state.select_slot(1, 1); // B = img_1
    state.select_slot(2, 3); // C = img_3
    let slots_before = state.active_slots();
    let manage_ids_before: Vec<String> = state.images.iter().map(|i| i.id.clone()).collect();

    // Simulate editing details in display order (`A=img_4, B=img_1, C=img_3, img_0, img_2`).
    let display = state.details_display_order();
    let updates: Vec<(String, ImageMetadata)> = display
        .iter()
        .map(|entry| {
            let img = &state.images[entry.image_index];
            let slot_tag = entry
                .active_slot
                .map(|s| format!("slot-{s}"))
                .unwrap_or_else(|| "inactive".to_string());
            (
                img.id.clone(),
                ImageMetadata {
                    game: String::new(),
                    technology: format!("Tech {}", img.id),
                    input: format!("Input {}", img.id),
                    preset: format!("Preset {slot_tag}"),
                    rendering_resolution: format!("{}x{}", 1000 + entry.image_index, 600),
                },
            )
        })
        .collect();

    state.apply_comparison_details(
        ComparisonMetadata {
            game: "  The Witcher 3  ".to_string(),
            gpu: "RTX 5060 Ti".to_string(),
            settings: "RT Ultra".to_string(),
            description: "Slot-ordered details test".to_string(),
        },
        &updates,
    );

    // Manage Images order and active slot assignments must remain completely unchanged.
    let manage_ids_after: Vec<String> = state.images.iter().map(|i| i.id.clone()).collect();
    assert_eq!(manage_ids_after, manage_ids_before);
    assert_eq!(state.active_slots(), slots_before);
    assert_eq!(state.metadata.game, "The Witcher 3");
    assert_eq!(state.metadata.gpu, "RTX 5060 Ti");
    assert!(state.dirty_session);

    // Every underlying image record receives its exact edited metadata.
    assert_eq!(state.images[4].metadata.technology, "Tech img_4");
    assert_eq!(state.images[4].metadata.input, "Input img_4");
    assert_eq!(state.images[4].metadata.preset, "Preset slot-0");
    assert_eq!(state.images[4].metadata.rendering_resolution, "1004x600");

    assert_eq!(state.images[1].metadata.technology, "Tech img_1");
    assert_eq!(state.images[1].metadata.preset, "Preset slot-1");
    assert_eq!(state.images[1].metadata.rendering_resolution, "1001x600");

    assert_eq!(state.images[3].metadata.technology, "Tech img_3");
    assert_eq!(state.images[3].metadata.preset, "Preset slot-2");
    assert_eq!(state.images[3].metadata.rendering_resolution, "1003x600");

    assert_eq!(state.images[0].metadata.technology, "Tech img_0");
    assert_eq!(state.images[0].metadata.preset, "Preset inactive");
    assert_eq!(state.images[0].metadata.rendering_resolution, "1000x600");

    assert_eq!(state.images[2].metadata.technology, "Tech img_2");
    assert_eq!(state.images[2].metadata.preset, "Preset inactive");
    assert_eq!(state.images[2].metadata.rendering_resolution, "1002x600");
}

#[test]
fn app_config_dir_uses_windows_appdata_name_and_linux_xdg_slug() {
    use std::path::Path;
    use upscale_compare::diagnostics::default_crash_log_path;
    use upscale_compare::resolve_app_config_dir;
    use upscale_compare::session::default_session_path;
    use upscale_compare::watch_folder::default_watch_config_path;

    assert_eq!(
        resolve_app_config_dir(Path::new("/base"), true),
        Path::new("/base").join("UpscaleCompare")
    );
    assert_eq!(
        resolve_app_config_dir(Path::new("/base"), false),
        Path::new("/base").join("upscale-compare")
    );

    let expected_dir_name = if cfg!(target_os = "windows") {
        "UpscaleCompare"
    } else {
        "upscale-compare"
    };

    if let Some(watch_path) = default_watch_config_path() {
        assert_eq!(
            watch_path.file_name().and_then(|n| n.to_str()),
            Some("watch_folders.json")
        );
        assert_eq!(
            watch_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some(expected_dir_name)
        );
    }

    if let Some(session_path) = default_session_path() {
        assert_eq!(
            session_path.file_name().and_then(|n| n.to_str()),
            Some("session.json")
        );
        assert_eq!(
            session_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some(expected_dir_name)
        );
    }

    if let Some(crash_path) = default_crash_log_path() {
        assert_eq!(
            crash_path.file_name().and_then(|n| n.to_str()),
            Some("crash.log")
        );
        assert_eq!(
            crash_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some(expected_dir_name)
        );
    }
}
