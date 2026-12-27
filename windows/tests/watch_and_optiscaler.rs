use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use upscale_compare::loader::decode_image_from_path;
use upscale_compare::model::{ComparisonMetadata, ImageEntry, ImageFormatKind, ImageMetadata};
use upscale_compare::optiscaler::{
    apply_optiscaler_to_entry, maybe_populate_gpu, parse_optiscaler_log_str,
    resolve_latest_optiscaler_log, OptiQualityPreset, OptiScalerDirReader, OptiScalerLogReader,
    OptiScalerState,
};
use upscale_compare::state::ComparisonState;
use upscale_compare::watch_folder::{
    is_supported_watch_image_path, FolderWatcher, WatchConfig, WatchEvent,
};

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "upscale-compare-watch-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_tiny_png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut img = image::RgbaImage::new(8, 8);
    for px in img.pixels_mut() {
        *px = image::Rgba([r, g, b, 255]);
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn wait_for_event(watcher: &FolderWatcher, timeout: Duration) -> WatchEvent {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(ev) = watcher.poll() {
            return ev;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    panic!("timed out waiting for WatchEvent after {timeout:?}");
}

#[test]
fn parses_realistic_dx12_optiscaler_log_and_tracks_runtime_backend_switches() {
    // 1. Initial launch with DX12 XeSS Quality (1707x960 -> 2560x1440) + Detected GPUs block.
    let log_part1 = "\
[14:10:01.102345] [I] Detected GPUs:
                      NVIDIA GeForce RTX 4090
                          vendorId: 10DE, deviceId: 2684, VRAM: 24564MB
                          dxgi is dxvk: false, d3d12 is vkd3d-proton: false
                          Upscaler support - fsr4: false, dlss: true
[14:10:02.210000] [I] XeSSProxy::InitXeSS XeSS Version: v2.0.1
[14:10:02.450000] [I] DLSSFeature::ReadVersion DLSS v3.10.2 loaded.
[14:10:02.610000] [I] FfxApiProxy::InitFfxDx12 FfxApi Dx12 version: 3.1.3
[14:10:05.100000] [I] NVSDK_NGX_D3D12_CreateFeature Creating OptiScaler feature, HandleId: 1000000
[14:10:05.100100] [I] NVSDK_NGX_D3D12_CreateFeature Creating XeSS upscaler feature
[14:10:05.102300] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
";

    let st1 = parse_optiscaler_log_str(log_part1);
    assert_eq!(st1.gpu_name.as_deref(), Some("NVIDIA GeForce RTX 4090"));
    assert_eq!(st1.upscaler.as_deref(), Some("XeSS"));
    assert_eq!(st1.xess_version.as_deref(), Some("2.0.1"));
    assert_eq!(st1.dlss_version.as_deref(), Some("3.10.2"));
    assert_eq!(st1.ffx_version.as_deref(), Some("3.1.3"));
    assert_eq!(st1.input_api.as_deref(), Some("DLSS"));
    assert_eq!(st1.render_resolution, Some((1707, 960)));
    assert_eq!(st1.display_resolution, Some((2560, 1440)));
    assert_eq!(st1.quality_preset, Some(OptiQualityPreset::Quality));
    assert_eq!(st1.detailed_technology().as_deref(), Some("XeSS 2.0.1"));
    assert_eq!(st1.detailed_input().as_deref(), Some("DLSS"));
    assert_eq!(st1.detailed_preset().as_deref(), Some("Quality"));
    assert_eq!(
        st1.rendering_resolution_string().as_deref(),
        Some("1707x960")
    );
    assert_eq!(
        st1.format_label(Some((2560, 1440))).as_deref(),
        Some("XeSS · Quality · 960p → 1440p")
    );

    // 2. Runtime hot-swap to FSR 3.X/4 with FSR 4 auto-exposure confirmation + Performance mode.
    let log_part2 = format!(
        "{log_part1}\
[14:12:15.001000] [I] FeatureProvider_Dx12::ChangeFeature changeBackend is true, counter: 1
[14:12:15.001200] [I] FeatureProvider_Dx12::ChangeFeature changing backend to FSR 3.X/4
[14:12:15.015000] [I] FeatureProvider_Dx12::ChangeFeature changeBackend is true, counter: 2
[14:12:15.015100] [I] FeatureProvider_Dx12::ChangeFeature Creating new FSR 3.X/4 upscaler
[14:12:15.015900] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0
[14:12:15.030000] [I] FeatureProvider_Dx12::ChangeFeature changeBackend is true, counter: 3
[14:12:15.032000] [I] FFXFeatureDx12::InitFFX Using OptiScaler auto exposure instead of FSR's
[14:12:15.040000] [I] FeatureProvider_Dx12::ChangeFeature init successful for FSR 3.X/4, upscaler changed
"
    );

    let st2 = parse_optiscaler_log_str(&log_part2);
    assert_eq!(st2.upscaler.as_deref(), Some("FSR 3.X/4"));
    assert!(st2.fsr4_active);
    assert_eq!(st2.short_upscaler_name().as_deref(), Some("FSR 4"));
    assert_eq!(st2.detailed_technology().as_deref(), Some("FSR 4"));
    assert_eq!(st2.detailed_input().as_deref(), Some("DLSS"));
    assert_eq!(st2.detailed_preset().as_deref(), Some("Performance"));
    assert_eq!(st2.render_resolution, Some((1280, 720)));
    assert_eq!(
        st2.format_label(Some((2560, 1440))).as_deref(),
        Some("FSR 4 · Performance · 720p → 1440p")
    );

    // 3. Runtime hot-swap to DLSS DLAA with Debug-level Preset K override (11 -> K).
    let log_part3 = format!(
        "{log_part2}\
[14:14:00.100000] [I] FeatureProvider_Dx12::ChangeFeature changing backend to DLSS
[14:14:00.120000] [I] FeatureProvider_Dx12::ChangeFeature Creating new DLSS upscaler
[14:14:00.121000] [I] IFeature::SetInitParameters Render Resolution: 2560x1440, Display Resolution 2560x1440, Quality: 5
[14:14:00.122000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 11
[14:14:00.122100] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:
[14:14:00.130000] [I] FeatureProvider_Dx12::ChangeFeature init successful for DLSS, upscaler changed
"
    );

    let st3 = parse_optiscaler_log_str(&log_part3);
    assert_eq!(st3.upscaler.as_deref(), Some("DLSS"));
    assert!(!st3.fsr4_active);
    assert_eq!(
        st3.detailed_technology().as_deref(),
        Some("DLSS (Preset K)")
    );
    assert_eq!(st3.detailed_input().as_deref(), Some("DLSS"));
    assert_eq!(st3.detailed_preset().as_deref(), Some("DLAA"));
    assert_eq!(
        st3.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS K · DLAA · 1440p")
    );
}

#[test]
fn parses_async_tab_format_legacy_codes_vulkan_dx11_and_ignores_framegen_lines() {
    let log = "\
18:01:00.001000\tI\tDetected GPUs:
                      Microsoft Basic Render Driver
                          vendorId: 1414, deviceId: 8C, VRAM: 0MB
                      AMD Radeon RX 9070 XT
                          vendorId: 1002, deviceId: 7550, VRAM: 16384MB
                          dxgi is dxvk: false, d3d12 is vkd3d-proton: false
                          Upscaler support - fsr4: fp8, dlss: false
18:01:02.100000\tI\tNVSDK_NGX_VULKAN_CreateFeature Creating new FSR 2.2.1 upscaler
18:01:02.100500\tI\tIFeature::SetInitParameters Render Resolution: 2560x1440, Display Resolution 3840x2160, Quality: 2
18:01:03.000000\tI\tNVSDK_NGX_VULKAN_CreateFeature Creating new Nvngx_FG DLSSG feature with HandleId: 2000001
18:01:05.200000\tD\tFFXFeatureDx12::EvaluateInternal Input Resolution: 2227x1253
";

    let st = parse_optiscaler_log_str(log);
    assert_eq!(st.gpu_name.as_deref(), Some("AMD Radeon RX 9070 XT"));
    // Frame Generation (`DLSSG`) line must NOT clobber the active upscaler (`FSR 2.2.1`).
    assert_eq!(st.upscaler.as_deref(), Some("FSR 2.2.1"));
    // Dynamic resolution update preserves display resolution while updating render resolution.
    assert_eq!(st.render_resolution, Some((2227, 1253)));
    assert_eq!(st.display_resolution, Some((3840, 2160)));
    assert_eq!(
        st.format_label(None).as_deref(),
        Some("FSR 2.2.1 · Quality · 1253p → 2160p")
    );

    // Legacy lowercase backend names & `w/Dx12` suffix normalize cleanly.
    let legacy = "[09:00:00.000000] [I] FeatureProvider_Dx11::ChangeFeature changing backend to XeSS w/Dx12\n\
                  [09:00:00.001000] [I] IFeature::SetInitParameters Render Resolution: 1920x1080, Display Resolution 3840x2160, Quality: 3\n";
    let st_legacy = parse_optiscaler_log_str(legacy);
    assert_eq!(st_legacy.upscaler.as_deref(), Some("XeSS"));
    assert_eq!(
        st_legacy.format_label(None).as_deref(),
        Some("XeSS · Ultra Performance · 1080p → 2160p")
    );
}

#[test]
fn incremental_log_reader_handles_appends_partial_lines_and_game_restart_truncation() {
    let tmp_dir = unique_temp_dir("reader");
    let log_path = tmp_dir.join("OptiScaler.log");

    // Initial write with an unterminated trailing line.
    std::fs::write(
        &log_path,
        "[10:00:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating XeSS upscaler feature\n\
         [10:00:00.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2",
    )
    .unwrap();

    let mut reader = OptiScalerLogReader::new(log_path.clone());
    let s1 = reader.refresh().unwrap();
    assert_eq!(s1.upscaler.as_deref(), Some("XeSS"));
    assert_eq!(s1.render_resolution, Some((1707, 960)));
    assert_eq!(s1.quality_preset, Some(OptiQualityPreset::Quality));

    // Complete that line and append a backend switch.
    {
        let mut f = OpenOptions::new().append(true).open(&log_path).unwrap();
        writeln!(f).unwrap();
        writeln!(
            f,
            "[10:01:00.000000] [I] FeatureProvider_Dx12::ChangeFeature init successful for DLSS, upscaler changed"
        )
        .unwrap();
        writeln!(
            f,
            "[10:01:00.002000] [I] IFeature::SetInitParameters Render Resolution: 1488x837, Display Resolution 2560x1440, Quality: 1"
        )
        .unwrap();
    }
    let s2 = reader.refresh().unwrap();
    assert_eq!(s2.upscaler.as_deref(), Some("DLSS"));
    assert_eq!(s2.render_resolution, Some((1488, 837)));
    assert_eq!(s2.quality_preset, Some(OptiQualityPreset::Balanced));

    // Simulate game restart truncating `OptiScaler.log` (`SingleFile=true`) to a shorter file.
    std::fs::write(
        &log_path,
        "[11:00:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating FSR 2.1.2 upscaler feature\n",
    )
    .unwrap();
    let s3 = reader.refresh().unwrap();
    assert_eq!(s3.upscaler.as_deref(), Some("FSR 2.1.2"));
    assert_eq!(s3.render_resolution, None);
    assert_eq!(s3.quality_preset, None);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn auto_labeling_disambiguates_duplicates_populates_details_and_preserves_manual_gpu() {
    let state = parse_optiscaler_log_str(
        "[12:00:00.000000] [I] Detected GPUs:\n\
                              NVIDIA GeForce RTX 4080 SUPER\n\
                                  vendorId: 10DE, deviceId: 2702, VRAM: 16384MB\n\
         [12:00:01.000000] [I] XeSSProxy::InitXeSS XeSS Version: v2.0.1\n\
         [12:00:02.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating XeSS upscaler feature\n\
         [12:00:02.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2\n",
    );

    let make_entry = |name: &str| ImageEntry {
        id: format!("id-{name}"),
        path: PathBuf::from(name),
        name: name.to_string(),
        label: name.trim_end_matches(".png").to_string(),
        width: 2560,
        height: 1440,
        file_size: 1024,
        format: ImageFormatKind::Png,
        metadata: ImageMetadata::default(),
    };

    let mut e1 = make_entry("capture_001.png");
    assert!(apply_optiscaler_to_entry(&mut e1, &state, &[]));
    assert_eq!(e1.label, "XeSS · Quality · 960p → 1440p");
    assert_eq!(e1.metadata.technology, "XeSS 2.0.1");
    assert_eq!(e1.metadata.input, "DLSS");
    assert_eq!(e1.metadata.preset, "Quality");
    assert_eq!(e1.metadata.rendering_resolution, "1707x960");

    // Second screenshot with the exact same OptiScaler state gets a clean `(2)` disambiguator.
    let mut e2 = make_entry("capture_002.png");
    assert!(apply_optiscaler_to_entry(
        &mut e2,
        &state,
        std::slice::from_ref(&e1.label)
    ));
    assert_eq!(e2.label, "XeSS · Quality · 960p → 1440p (2)");

    // Empty OptiScaler state leaves filename label untouched.
    let mut e3 = make_entry("manual_shot.png");
    assert!(!apply_optiscaler_to_entry(
        &mut e3,
        &OptiScalerState::default(),
        &[]
    ));
    assert_eq!(e3.label, "manual_shot");
    assert_eq!(e3.metadata, ImageMetadata::default());

    // Comparison-level GPU is filled when empty, and never overwrites a user-entered value.
    let mut comp_meta = ComparisonMetadata::default();
    assert!(maybe_populate_gpu(&mut comp_meta, &state));
    assert_eq!(comp_meta.gpu, "NVIDIA GeForce RTX 4080 SUPER");

    let mut custom_meta = ComparisonMetadata {
        gpu: "My Custom GPU Rig".to_string(),
        ..Default::default()
    };
    assert!(!maybe_populate_gpu(&mut custom_meta, &state));
    assert_eq!(custom_meta.gpu, "My Custom GPU Rig");
}

#[test]
fn resolves_optiscaler_log_from_folder_before_launch_single_file_and_timestamped() {
    let tmp_dir = unique_temp_dir("opti-folder-resolve");
    let game_dir = tmp_dir.join("game");
    std::fs::create_dir_all(&game_dir).unwrap();

    // 1. Before game launch: only OptiScaler.ini and unrelated logs exist -> resolves to None.
    std::fs::write(game_dir.join("OptiScaler.ini"), "[Log]\nLogToFile=true\n").unwrap();
    std::fs::write(game_dir.join("other_mod.log"), "unrelated log\n").unwrap();
    assert_eq!(resolve_latest_optiscaler_log(&game_dir), None);

    let mut dir_reader = OptiScalerDirReader::new(game_dir.clone());
    assert_eq!(dir_reader.refresh().unwrap(), None);

    // 2. SingleFile=true: `OptiScaler.log` appears.
    let single_log = game_dir.join("OptiScaler.log");
    std::fs::write(
        &single_log,
        "[10:00:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating XeSS upscaler feature\n\
         [10:00:00.005000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2\n",
    )
    .unwrap();
    assert_eq!(
        resolve_latest_optiscaler_log(&game_dir),
        Some(single_log.clone())
    );
    let (resolved1, state1) = dir_reader
        .refresh()
        .unwrap()
        .expect("expected OptiScaler.log");
    assert_eq!(resolved1, single_log);
    assert_eq!(state1.upscaler.as_deref(), Some("XeSS"));

    // 3. SingleFile=false: newer timestamped `OptiScaler_1700000100.log` appears and takes over.
    std::thread::sleep(Duration::from_millis(25));
    let ts_log_1 = game_dir.join("OptiScaler_1700000100.log");
    std::fs::write(
        &ts_log_1,
        "[11:00:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature\n\
         [11:00:00.005000] [I] IFeature::SetInitParameters Render Resolution: 1488x837, Display Resolution 2560x1440, Quality: 1\n",
    )
    .unwrap();
    assert_eq!(
        resolve_latest_optiscaler_log(&game_dir),
        Some(ts_log_1.clone())
    );
    let (resolved2, state2) = dir_reader
        .refresh()
        .unwrap()
        .expect("expected timestamped log 1");
    assert_eq!(resolved2, ts_log_1);
    assert_eq!(state2.upscaler.as_deref(), Some("DLSS"));
    assert_eq!(state2.quality_preset, Some(OptiQualityPreset::Balanced));

    // 4. Subsequent launch creates an even newer `OptiScaler_1700000200.log`.
    std::thread::sleep(Duration::from_millis(25));
    let ts_log_2 = game_dir.join("OptiScaler_1700000200.log");
    std::fs::write(
        &ts_log_2,
        "[12:00:00.000000] [I] FeatureProvider_Dx12::ChangeFeature init successful for FSR 3.X/4, upscaler changed\n\
         [12:00:00.002000] [I] FFXFeatureDx12::InitFFX Using OptiScaler auto exposure instead of FSR's\n\
         [12:00:00.005000] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0\n",
    )
    .unwrap();
    assert_eq!(
        resolve_latest_optiscaler_log(&game_dir),
        Some(ts_log_2.clone())
    );
    let (resolved3, state3) = dir_reader
        .refresh()
        .unwrap()
        .expect("expected timestamped log 2");
    assert_eq!(resolved3, ts_log_2);
    assert_eq!(state3.short_upscaler_name().as_deref(), Some("FSR 4"));
    assert_eq!(state3.quality_preset, Some(OptiQualityPreset::Performance));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn watch_folder_ignores_preexisting_waits_for_write_and_snapshots_optiscaler_live() {
    let tmp_dir = unique_temp_dir("live-opti");
    let shots_dir = tmp_dir.join("screenshots");
    let opti_dir = tmp_dir.join("game_optiscaler");
    std::fs::create_dir_all(&shots_dir).unwrap();
    std::fs::create_dir_all(&opti_dir).unwrap();

    // Pre-existing screenshot must NOT be auto-imported when watching starts.
    let preexisting = shots_dir.join("old_before_watch.png");
    std::fs::write(&preexisting, make_tiny_png(10, 10, 10)).unwrap();

    // Start Watch Folder BEFORE launching the game (no OptiScaler*.log exists in `opti_dir` yet).
    std::fs::write(opti_dir.join("OptiScaler.ini"), "[Log]\nLogToFile=true\n").unwrap();
    let mut cfg = WatchConfig::new(shots_dir.clone(), Some(opti_dir.clone()));
    cfg.poll_interval = Duration::from_millis(30);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    // Non-image files are ignored.
    std::fs::write(shots_dir.join("notes.txt"), b"ignore me").unwrap();
    std::fs::write(shots_dir.join("partial.tmp"), b"still saving").unwrap();

    // 1. Screenshot captured before OptiScaler creates a log falls back cleanly to filename.
    let png0 = make_tiny_png(120, 120, 120);
    let shot0_path = shots_dir.join("pre_launch.png");
    std::fs::write(&shot0_path, &png0).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path, optiscaler, ..
        } => {
            assert_eq!(path, shot0_path);
            assert!(optiscaler.is_none());
            let decoded = decode_image_from_path(&path, None).unwrap();
            assert_eq!(decoded.entry.label, "pre_launch");
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    // 2. Game launches and creates `OptiScaler.log`: XeSS Quality 960p -> 1440p on RTX 4090.
    let log_path = opti_dir.join("OptiScaler.log");
    std::fs::write(
        &log_path,
        "[15:00:00.000000] [I] Detected GPUs:\n\
                              NVIDIA GeForce RTX 4090\n\
                                  vendorId: 10DE, deviceId: 2684, VRAM: 24564MB\n\
         [15:00:01.000000] [I] XeSSProxy::InitXeSS XeSS Version: v2.0.1\n\
         [15:00:02.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating XeSS upscaler feature\n\
         [15:00:02.005000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2\n",
    )
    .unwrap();

    // Write shot_1.png incrementally across two writes to verify write-completion stabilization.
    let png1 = make_tiny_png(220, 40, 40);
    let shot1_path = shots_dir.join("shot_1.png");
    let split = png1.len() / 2;
    std::fs::write(&shot1_path, &png1[..split]).unwrap();
    std::thread::sleep(Duration::from_millis(45));
    {
        let mut f = OpenOptions::new().append(true).open(&shot1_path).unwrap();
        f.write_all(&png1[split..]).unwrap();
        f.flush().unwrap();
    }

    let ev1 = wait_for_event(&watcher, Duration::from_secs(3));
    let mut comp_state = ComparisonState::default();
    match ev1 {
        WatchEvent::NewScreenshot {
            path, optiscaler, ..
        } => {
            assert_eq!(path, shot1_path);
            let mut decoded = decode_image_from_path(&path, None).unwrap();
            let opti = optiscaler.expect("OptiScaler snapshot expected");
            assert!(apply_optiscaler_to_entry(&mut decoded.entry, &opti, &[]));
            assert!(maybe_populate_gpu(&mut comp_state.metadata, &opti));
            assert_eq!(decoded.entry.label, "XeSS · Quality · 960p → 1440p");
            assert_eq!(decoded.entry.metadata.technology, "XeSS 2.0.1");
            assert_eq!(decoded.entry.metadata.input, "DLSS");
            assert_eq!(decoded.entry.metadata.preset, "Quality");
            assert_eq!(decoded.entry.metadata.rendering_resolution, "1707x960");
            assert_eq!(comp_state.metadata.gpu, "NVIDIA GeForce RTX 4090");
            comp_state.add_images(vec![decoded.entry]).unwrap();
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }
    // Original screenshot bytes untouched.
    assert_eq!(std::fs::read(&shot1_path).unwrap(), png1);

    // 3. Game restarts with `SingleFile=false`, writing a newer timestamped `OptiScaler_987654.log`
    //    for FSR 4 Performance (720p -> 1440p), and we capture shot_2.png.
    std::thread::sleep(Duration::from_millis(25));
    let ts_log_path = opti_dir.join("OptiScaler_987654.log");
    std::fs::write(
        &ts_log_path,
        "[15:02:00.000000] [I] FeatureProvider_Dx12::ChangeFeature changing backend to FSR 3.X/4\n\
         [15:02:00.010000] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0\n\
         [15:02:00.020000] [I] FFXFeatureDx12::InitFFX Using OptiScaler auto exposure instead of FSR's\n\
         [15:02:00.030000] [I] FeatureProvider_Dx12::ChangeFeature init successful for FSR 3.X/4, upscaler changed\n",
    )
    .unwrap();

    let png2 = make_tiny_png(40, 220, 40);
    let shot2_path = shots_dir.join("shot_2.png");
    std::fs::write(&shot2_path, &png2).unwrap();

    let ev2 = wait_for_event(&watcher, Duration::from_secs(3));
    match ev2 {
        WatchEvent::NewScreenshot {
            path, optiscaler, ..
        } => {
            assert_eq!(path, shot2_path);
            let mut decoded = decode_image_from_path(&path, None).unwrap();
            let opti = optiscaler.expect("OptiScaler snapshot expected");
            let existing: Vec<String> = comp_state
                .images
                .iter()
                .map(|img| img.display_label().to_string())
                .collect();
            assert!(apply_optiscaler_to_entry(
                &mut decoded.entry,
                &opti,
                &existing
            ));
            assert_eq!(decoded.entry.label, "FSR 4 · Performance · 720p → 1440p");
            assert_eq!(decoded.entry.metadata.technology, "FSR 4");
            assert_eq!(decoded.entry.metadata.preset, "Performance");
            assert_eq!(decoded.entry.metadata.rendering_resolution, "1280x720");
            comp_state.add_images(vec![decoded.entry]).unwrap();
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }
    assert_eq!(comp_state.images.len(), 2);
    assert_eq!(std::fs::read(&shot2_path).unwrap(), png2);

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn watch_folder_standalone_without_optiscaler_and_supported_extensions_filter() {
    for ext in [
        "png", "PNG", "jpg", "JPEG", "webp", "bmp", "avif", "jxl", "jxr", "heic", "HEIF", "tif",
        "TIFF",
    ] {
        let p = Path::new("shot").with_extension(ext);
        assert!(
            is_supported_watch_image_path(&p),
            "expected .{ext} to be accepted by Watch Folder"
        );
    }
    for rejected in ["json", "log", "ini", "tmp", "txt", "mp4"] {
        let p = Path::new("file").with_extension(rejected);
        assert!(
            !is_supported_watch_image_path(&p),
            "expected .{rejected} to be ignored by Watch Folder"
        );
    }
    let dng_path = Path::new("file.dng");
    let expect_dng = upscale_compare::wic::is_discovered_wic_extension("dng");
    assert_eq!(
        is_supported_watch_image_path(dng_path),
        expect_dng,
        "expected .dng acceptance ({expect_dng}) to match installed Windows WIC codecs"
    );

    let tmp_dir = unique_temp_dir("standalone");
    let mut cfg = WatchConfig::new(tmp_dir.clone(), None);
    cfg.poll_interval = Duration::from_millis(30);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    let shot_path = tmp_dir.join("Standalone_Capture.png");
    let png = make_tiny_png(80, 120, 240);
    std::fs::write(&shot_path, &png).unwrap();

    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path, optiscaler, ..
        } => {
            assert_eq!(path, shot_path);
            assert!(optiscaler.is_none());
            let decoded = decode_image_from_path(&path, None).unwrap();
            assert_eq!(decoded.entry.label, "Standalone_Capture");
            assert_eq!(decoded.entry.metadata, ImageMetadata::default());
        }
        WatchEvent::Error(e) => panic!("unexpected standalone watch error: {e}"),
    }

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn extracts_dlss_preset_letters_from_active_override_external_and_restored_logs() {
    // 1. Active/detected game preset (no OptiScaler override): Quality -> Preset M (13).
    let active_native = "\
[16:00:00.000000] [I] DLSSFeature::ReadVersion DLSS v3.10.2 loaded.
[16:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature
[16:00:01.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
[16:00:01.002000] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 11
[16:00:01.002100] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 13
[16:00:01.002200] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 10
";
    let st_active = parse_optiscaler_log_str(active_native);
    assert_eq!(st_active.dlss_preset_letter.as_deref(), Some("M"));
    assert_eq!(
        st_active.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS M · Quality · 960p → 1440p")
    );
    assert_eq!(
        st_active.detailed_technology().as_deref(),
        Some("DLSS (Preset M)")
    );
    assert_eq!(st_active.detailed_preset().as_deref(), Some("Quality"));

    // 2. OptiScaler per-quality override: RenderPresetForAll=0, Preset_Quality=10 (J),
    //    then RenderPresetForAll=13 (M), then disabling override restores Original Preset_Quality=5 (E).
    let override_per_q = format!(
        "{active_native}\
[16:01:00.000000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 0
[16:01:00.000100] [D] DLSSFeature::ProcessInitParams RenderPresetQuality: 10
[16:01:00.000200] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:
[16:01:00.000300] [D] DLSSFeature::ProcessInitParams Preset_Quality 10
"
    );
    let st_j = parse_optiscaler_log_str(&override_per_q);
    assert_eq!(st_j.dlss_preset_letter.as_deref(), Some("J"));
    assert_eq!(
        st_j.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS J · Quality · 960p → 1440p")
    );
    assert_eq!(
        st_j.detailed_technology().as_deref(),
        Some("DLSS (Preset J)")
    );
    assert_eq!(st_j.detailed_preset().as_deref(), Some("Quality"));

    let restored_e = format!(
        "{override_per_q}\
[16:02:00.000000] [D] DLSSFeature::ProcessInitParams Restoring Preset_DLAA 0
[16:02:00.000100] [D] DLSSFeature::ProcessInitParams Restoring Preset_Quality 5
"
    );
    let st_e = parse_optiscaler_log_str(&restored_e);
    assert_eq!(st_e.dlss_preset_letter.as_deref(), Some("E"));
    assert_eq!(
        st_e.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS E · Quality · 960p → 1440p")
    );
    assert_eq!(
        st_e.detailed_technology().as_deref(),
        Some("DLSS (Preset E)")
    );
    assert_eq!(st_e.detailed_preset().as_deref(), Some("Quality"));

    // 3. External override (NvApiHooks) and Default (0) / NV_PRESET_LATEST (0x00FFFFFF).
    let external_k = "\
[16:03:00.000000] [D] NvApiHooks::GetSetting DLSS External override: 11
[16:03:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature
[16:03:01.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
";
    let st_ext = parse_optiscaler_log_str(external_k);
    assert_eq!(st_ext.dlss_preset_letter.as_deref(), Some("K"));
    assert_eq!(
        st_ext.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS K · Quality · 960p → 1440p")
    );
    assert_eq!(
        st_ext.detailed_technology().as_deref(),
        Some("DLSS (Preset K)")
    );
    assert_eq!(st_ext.detailed_preset().as_deref(), Some("Quality"));

    let default_zero = "\
[16:04:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature
[16:04:00.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
[16:04:00.002000] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 0
";
    let st_default = parse_optiscaler_log_str(default_zero);
    assert_eq!(st_default.dlss_preset_letter, None);
    assert_eq!(
        st_default.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS · Quality · 960p → 1440p")
    );
    assert_eq!(st_default.detailed_technology().as_deref(), Some("DLSS"));
    assert_eq!(st_default.detailed_preset().as_deref(), Some("Quality"));

    let latest_sentinel = "\
[16:05:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature
[16:05:00.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
[16:05:00.002000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 16777215
";
    let st_latest = parse_optiscaler_log_str(latest_sentinel);
    assert_eq!(st_latest.dlss_preset_letter, None);
    assert_eq!(
        st_latest.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS · Quality · 960p → 1440p")
    );
    assert_eq!(st_latest.detailed_technology().as_deref(), Some("DLSS"));
}

#[test]
fn formats_clean_technology_and_dedicated_input_field_when_translating_backends() {
    // 1. DLSS input -> FSR 3.1 output.
    let dlss_to_fsr31 = "\
[17:00:00.000000] [I] FfxApiProxy::InitFfxDx12 FfxApi Dx12 version: 3.1.3
[17:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating FSR 3.X/4 upscaler feature
[17:00:01.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
";
    let st_dlss_fsr = parse_optiscaler_log_str(dlss_to_fsr31);
    assert_eq!(
        st_dlss_fsr.detailed_technology().as_deref(),
        Some("FSR 3.1.3")
    );
    assert_eq!(st_dlss_fsr.detailed_input().as_deref(), Some("DLSS"));
    assert_eq!(
        st_dlss_fsr.format_label(Some((2560, 1440))).as_deref(),
        Some("FSR 3.1 · Quality · 960p → 1440p")
    );

    // 2. FSR 3.1 input -> DLSS output with Preset M (13): technology carries `(Preset M)` without
    //    DLL version, dedicated input carries `FSR 3.1`, and quality preset stays clean (`Quality`).
    let fsr31_to_dlss_m = "\
[17:01:00.000000] [I] DLSSFeature::ReadVersion DLSS v310.9.1 loaded.
[17:01:01.000000] [I] FfxApi_Dx12::hkffxCreateContext Creating DLSS upscaler feature
[17:01:01.001000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
[17:01:01.002000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 13
[17:01:01.002100] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:
[17:01:01.002200] [D] DLSSFeature::ProcessInitParams Preset_Quality 13
";
    let st_fsr_dlss = parse_optiscaler_log_str(fsr31_to_dlss_m);
    assert_eq!(
        st_fsr_dlss.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS M · Quality · 960p → 1440p")
    );
    assert_eq!(
        st_fsr_dlss.detailed_technology().as_deref(),
        Some("DLSS (Preset M)")
    );
    assert_eq!(st_fsr_dlss.detailed_input().as_deref(), Some("FSR 3.1"));
    assert_eq!(st_fsr_dlss.detailed_preset().as_deref(), Some("Quality"));

    let mut entry = ImageEntry {
        id: "id-fsr-dlss".to_string(),
        path: PathBuf::from("shot.png"),
        name: "shot.png".to_string(),
        label: "shot".to_string(),
        width: 2560,
        height: 1440,
        file_size: 1024,
        format: ImageFormatKind::Png,
        metadata: ImageMetadata::default(),
    };
    assert!(apply_optiscaler_to_entry(&mut entry, &st_fsr_dlss, &[]));
    assert_eq!(entry.label, "DLSS M · Quality · 960p → 1440p");
    assert_eq!(entry.metadata.technology, "DLSS (Preset M)");
    assert_eq!(entry.metadata.input, "FSR 3.1");
    assert_eq!(entry.metadata.preset, "Quality");
    assert_eq!(entry.metadata.rendering_resolution, "1707x960");
}

#[test]
fn parses_optiscaler_v095_bit31_dlss_presets_and_gpu_lines_including_large_debug_logs() {
    // Exact real-world `OptiScaler v0.9.5-final` log lines (The Witcher 3, RTX 5060 Ti, LogLevel=1).
    let v095_header = "\
[18:46:54.704402] [W] OptiScaler v0.9.5-final (90d9568) loaded
[18:47:01.761487] [I] hkD3D12CreateDevice Adapter Desc: NVIDIA GeForce RTX 5060 Ti
[18:47:07.977801] [I] hkD3D12CreateDevice Adapter Desc: Microsoft Basic Render Driver
[18:47:13.570046] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB
[18:47:55.000000] [I] DLSSFeature::ReadVersion DLSS v310.9.1 loaded.
[18:47:57.080000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature
[18:47:57.085000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
[18:47:57.086438] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 2147483659
[18:47:57.086446] [D] DLSSFeature::ProcessInitParams Original Preset_UltraQuality 2147483659
[18:47:57.086453] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659
[18:47:57.086460] [D] DLSSFeature::ProcessInitParams Original Preset_Balanced 2147483659
[18:47:57.086467] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 2147483661
[18:47:57.086474] [D] DLSSFeature::ProcessInitParams Original Preset_UltraPerformance 2147483660
";

    // Quality (2) -> 2147483659 = 0x80000000 | 11 -> Preset K.
    let st_q = parse_optiscaler_log_str(v095_header);
    assert_eq!(st_q.gpu_name.as_deref(), Some("NVIDIA GeForce RTX 5060 Ti"));
    assert_eq!(st_q.dlss_preset_letter.as_deref(), Some("K"));
    assert_eq!(
        st_q.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS K · Quality · 960p → 1440p")
    );
    assert_eq!(
        st_q.detailed_technology().as_deref(),
        Some("DLSS (Preset K)")
    );
    assert_eq!(st_q.detailed_input().as_deref(), Some("DLSS"));
    assert_eq!(st_q.detailed_preset().as_deref(), Some("Quality"));

    // Performance (0) -> 2147483661 = 0x80000000 | 13 -> Preset M.
    let perf_log = format!(
        "{v095_header}[18:48:10.000000] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0\n"
    );
    let st_p = parse_optiscaler_log_str(&perf_log);
    assert_eq!(st_p.dlss_preset_letter.as_deref(), Some("M"));
    assert_eq!(
        st_p.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS M · Performance · 720p → 1440p")
    );

    // Ultra Performance (3) -> 2147483660 = 0x80000000 | 12 -> Preset L.
    let up_log = format!(
        "{v095_header}[18:48:20.000000] [I] IFeature::SetInitParameters Render Resolution: 853x480, Display Resolution 2560x1440, Quality: 3\n"
    );
    let st_up = parse_optiscaler_log_str(&up_log);
    assert_eq!(st_up.dlss_preset_letter.as_deref(), Some("L"));
    assert_eq!(
        st_up.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS L · Ultra Performance · 480p → 1440p")
    );

    // Large Debug log (> 5 MB of per-frame noise after startup): startup GPU and bit-31 presets
    // must still be preserved by `OptiScalerLogReader`, and subsequent refreshes remain incremental.
    let tmp_dir = unique_temp_dir("large-v095-log");
    let log_path = tmp_dir.join("OptiScaler.log");
    {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&log_path).unwrap());
        f.write_all(v095_header.as_bytes()).unwrap();
        let noise = "[18:49:00.000000] [D] DLSSFeatureDx12::Evaluate frame=12345 jitter=(0.125,-0.25) exposure=1.000000\n";
        for _ in 0..60_000 {
            f.write_all(noise.as_bytes()).unwrap();
        }
        f.flush().unwrap();
    }
    assert!(std::fs::metadata(&log_path).unwrap().len() > 5 * 1024 * 1024);

    let mut reader = OptiScalerLogReader::new(log_path.clone());
    let st_large = reader.refresh().unwrap();
    assert_eq!(
        st_large.gpu_name.as_deref(),
        Some("NVIDIA GeForce RTX 5060 Ti")
    );
    assert_eq!(st_large.dlss_preset_letter.as_deref(), Some("K"));
    assert_eq!(
        st_large.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS K · Quality · 960p → 1440p")
    );

    // Appending a runtime Quality -> Performance switch after the 5 MB noise updates incrementally.
    {
        let mut f = OpenOptions::new().append(true).open(&log_path).unwrap();
        writeln!(
            f,
            "[18:55:00.000000] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0"
        )
        .unwrap();
    }
    let st_large2 = reader.refresh().unwrap();
    assert_eq!(
        st_large2.gpu_name.as_deref(),
        Some("NVIDIA GeForce RTX 5060 Ti")
    );
    assert_eq!(st_large2.dlss_preset_letter.as_deref(), Some("M"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn loglevel2_omits_dlss_preset_letter_even_with_ini_and_startup_config_dump() {
    let tmp_dir = unique_temp_dir("loglevel2-no-preset");
    // Even if OptiScaler.ini has saved DLSS/DLSSD preset overrides, LogLevel=2 logs must NEVER
    // populate a preset letter from the INI file or from startup `Config parameters:` info dumps.
    std::fs::write(
        tmp_dir.join("OptiScaler.ini"),
        "[Log]\nLogToFile=true\nLogLevel=2\n\n[DLSS]\nRenderPresetOverride=true\nRenderPresetForAll=11\nRenderPresetQuality=13\n\n[DLSSD]\nRenderPresetOverride=true\nRenderPresetForAll=11\n",
    )
    .unwrap();
    std::fs::write(
        tmp_dir.join("OptiScaler.log"),
        "[19:00:00.000000] [I] Config parameters:\n\
         [19:00:00.000010] [I]   RenderPresetOverride: true\n\
         [19:00:00.000020] [I]   RenderPresetForAll: 11\n\
         [19:00:00.000030] [I]   RenderPresetQuality: 11\n\
         [19:00:00.000100] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB\n\
         [19:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature\n\
         [19:00:01.005000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2\n",
    )
    .unwrap();

    let mut dir_reader = OptiScalerDirReader::new(tmp_dir.clone());
    let (_, state) = dir_reader
        .refresh()
        .unwrap()
        .expect("expected OptiScaler.log state");
    assert_eq!(
        state.gpu_name.as_deref(),
        Some("NVIDIA GeForce RTX 5060 Ti")
    );
    assert_eq!(state.dlss_preset_letter, None);
    assert_eq!(
        state.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS · Quality · 960p → 1440p")
    );
    assert_eq!(state.detailed_technology().as_deref(), Some("DLSS"));

    // DLSS RR (DLSSD) at LogLevel=2 must also omit preset letters cleanly.
    std::fs::write(
        tmp_dir.join("OptiScaler.log"),
        "[19:01:00.000000] [I] Config parameters:\n\
         [19:01:00.000020] [I]   RenderPresetForAll: 11\n\
         [19:01:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSSD upscaler feature\n\
         [19:01:01.005000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2\n",
    )
    .unwrap();
    let (_, rr_state) = dir_reader
        .refresh()
        .unwrap()
        .expect("expected DLSSD OptiScaler.log state");
    assert_eq!(rr_state.dlss_preset_letter, None);
    assert_eq!(
        rr_state.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS RR · Quality · 960p → 1440p")
    );
    assert_eq!(rr_state.detailed_technology().as_deref(), Some("DLSS RR"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn preserves_game_default_dlss_preset_with_override_off_despite_debug_probes_and_override_toggles()
{
    // Reproduces real LogLevel=1 gameplay (e.g. The Witcher 3 + OptiScaler v0.9.5-final) where:
    // - RenderPresetOverride is OFF, so OptiScaler logs `Original Preset_* 2147483659` etc.
    // - The game's graphics menu also invokes `hk_xessGetInputResolution` (Quality: 102, XeSS enum)
    //   and `NVSDK_NGX_DLSS_GetOptimalSettingsCallback` (`Display Resolution: ... Render Resolution: ...`).
    //   Neither probe may wipe `quality_preset` or `render_resolution` or drop the DLSS preset letter.
    let log = "\
[18:47:13.570046] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB
[18:47:55.000000] [I] DLSSFeature::ReadVersion DLSS v310.9.1 loaded.
[18:47:57.080000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000
[18:47:57.080100] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler
[18:47:57.085000] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2
[18:47:57.086000] [I] DLSSFeatureDx12::Init Creating DLSS feature
[18:47:57.086438] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 2147483659
[18:47:57.086446] [D] DLSSFeature::ProcessInitParams Original Preset_UltraQuality 2147483659
[18:47:57.086453] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659
[18:47:57.086460] [D] DLSSFeature::ProcessInitParams Original Preset_Balanced 2147483659
[18:47:57.086467] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 2147483661
[18:47:57.086474] [D] DLSSFeature::ProcessInitParams Original Preset_UltraPerformance 2147483660
[18:47:58.100000] [D] hk_xessGetInputResolution Display Resolution: 2560x1440 Render Resolution: 1280x720, Quality: 102
[18:47:58.100100] [D] NVSDK_NGX_DLSS_GetOptimalSettingsCallback: Display Resolution: 2560x1440 Render Resolution: 1280x720
[18:47:58.200000] [D] DLSSDFeature::ProcessInitParams Original Preset_Quality 0
";

    let st = parse_optiscaler_log_str(log);
    assert_eq!(st.quality_preset, Some(OptiQualityPreset::Quality));
    assert_eq!(st.render_resolution, Some((1707, 960)));
    assert_eq!(st.dlss_preset_letter.as_deref(), Some("K"));
    assert_eq!(
        st.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS K · Quality · 960p → 1440p")
    );
    assert_eq!(st.detailed_technology().as_deref(), Some("DLSS (Preset K)"));
    assert_eq!(st.detailed_preset().as_deref(), Some("Quality"));

    // Turning RenderPresetOverride ON (`M`), then later entering a fresh override-off
    // `Original Preset_*` block (even without a `Restoring Preset_*` line), returns cleanly to `K`.
    let toggled = format!(
        "{log}\
[18:48:00.000000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 13
[18:48:00.000100] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:
[18:48:00.000200] [D] DLSSFeature::ProcessInitParams Preset_Quality 13
"
    );
    let st_on = parse_optiscaler_log_str(&toggled);
    assert_eq!(st_on.dlss_preset_letter.as_deref(), Some("M"));
    assert_eq!(
        st_on.detailed_technology().as_deref(),
        Some("DLSS (Preset M)")
    );
    assert_eq!(st_on.detailed_preset().as_deref(), Some("Quality"));

    let back_to_original = format!(
        "{toggled}\
[18:49:00.000000] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 2147483659
[18:49:00.000100] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659
"
    );
    let st_off = parse_optiscaler_log_str(&back_to_original);
    assert_eq!(st_off.dlss_preset_letter.as_deref(), Some("K"));
    assert_eq!(
        st_off.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS K · Quality · 960p → 1440p")
    );
    assert_eq!(
        st_off.detailed_technology().as_deref(),
        Some("DLSS (Preset K)")
    );
    assert_eq!(st_off.detailed_preset().as_deref(), Some("Quality"));
}

#[test]
fn tracks_mid_session_game_input_api_switches_across_dlss_fsr_and_xess() {
    let mut parser = upscale_compare::optiscaler::OptiScalerLogParser::new();

    // Startup hook registration lines must NOT set input_api to FSR 2/3 before the game chooses.
    for line in [
        "[19:00:00.000000] [I] HookFSR2ExeInputs Trying to hook FSR2 methods",
        "[19:00:00.001000] [D] HookFSR2ExeInputs ffxFsr2ContextCreate_Dx12: 7FF600001000",
        "[19:00:00.002000] [D] HookFSR3Inputs ffxFsr3UpscalerContextCreate_Dx12: 7FF600002000",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.state().input_api, None);

    // 1. Game starts with DLSS input (direct NGX CreateFeature + EvaluateFeature) + DLSSG FG.
    for line in [
        "[19:01:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000",
        "[19:01:00.000100] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[19:01:00.000200] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2",
        "[19:01:00.005000] [I] NVSDK_NGX_D3D12_CreateFeature Creating new modded DLSSG feature with HandleId: 2000001",
        "[19:01:00.016000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000000, CmdList: 1234",
        "[19:01:00.017000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 2000001, CmdList: 1234",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.state().input_api.as_deref(), Some("DLSS"));
    assert_eq!(parser.state().upscaler.as_deref(), Some("DLSS"));

    // 2. Game switches to FSR 2 input (OptiScaler internally delegates via CreateDLSSContext ->
    //    NVSDK_NGX_D3D12_CreateFeature & EvaluateFeature; Input must update to "FSR 2"!).
    for line in [
        "[19:02:00.000000] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000000",
        "[19:02:00.001000] [D] ffxFsr2ContextCreate_Dx12 ",
        "[19:02:00.001500] [I] ffxFsr2ContextCreate_Dx12 context created: 7FF001",
        "[19:02:00.010000] [D] ffxFsr2ContextDispatch_Dx12 ",
        "[19:02:00.010100] [D] CreateDLSSContext ",
        "[19:02:00.010200] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000001",
        "[19:02:00.010300] [I] NVSDK_NGX_D3D12_CreateFeature Creating new xess upscaler",
        "[19:02:00.010400] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2",
        "[19:02:00.010500] [D] ffxFsr2ContextDispatch_Dx12 handle: 1000001, internalResolution: 1707x960",
        "[19:02:00.010600] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000001, CmdList: 1234",
        // DLSSG FG evaluation must NOT flip Input back to DLSS.
        "[19:02:00.011000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 2000001, CmdList: 1234",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.state().input_api.as_deref(), Some("FSR 2"));
    assert_eq!(parser.state().upscaler.as_deref(), Some("XeSS"));

    // 3. Game switches to FSR 3.1 (FfxApi) input (with FG swapchain dispatch ignored).
    for line in [
        "[19:03:00.000000] [I] ffxFsr2ContextDestroy_Dx12 result: 0",
        "[19:03:00.001000] [I] ffxCreateContext_Dx12 context created: 7FF002",
        "[19:03:00.002000] [D] ffxDispatch_Dx12 context: 7FF002, type: FFX_API_DISPATCH_DESC_TYPE_UPSCALE",
        "[19:03:00.002100] [D] CreateDLSSContext context: 7FF002",
        "[19:03:00.002200] [I] TryCreateOptiFeature Creating OptiScaler feature, HandleId: 1000002",
        "[19:03:00.002300] [I] TryCreateOptiFeature Creating FSR 3.X/4 upscaler feature",
        "[19:03:00.002400] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2",
        "[19:03:00.002500] [I] CreateDLSSContext context created: 7FF002",
        "[19:03:00.002600] [D] ffxDispatch_Dx12 handle: 1000002, internalResolution: 1707x960",
        "[19:03:00.002700] [D] NVSDK_NGX_D3D12_EvaluateFeature EvaluateFeature - Handle: 1000002, CmdList: 0x1234",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.state().input_api.as_deref(), Some("FSR 3.1"));
    assert_eq!(parser.state().upscaler.as_deref(), Some("FSR 3.X/4"));

    // 4. Game switches to XeSS input (note: hk_xessD3D12Execute logs BEFORE CreateDLSSContext
    //    and does NOT log a second time before EvaluateFeature on frame 1).
    for line in [
        "[19:04:00.000000] [I] ffxDestroyContext_Dx12 result: 0",
        "[19:04:00.001000] [D] hk_xessD3D12CreateContext ",
        "[19:04:00.001100] [D] hk_xessD3D12Init ",
        "[19:04:00.010000] [D] hk_xessD3D12Execute ",
        "[19:04:00.010100] [D] CreateDLSSContext ",
        "[19:04:00.010200] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000003",
        "[19:04:00.010300] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[19:04:00.010400] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2",
        "[19:04:00.010500] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000003, CmdList: 1234",
        // Frame 2 of XeSS:
        "[19:04:00.026000] [D] hk_xessD3D12Execute ",
        "[19:04:00.026100] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000003, CmdList: 1234",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.state().input_api.as_deref(), Some("XeSS"));
    assert_eq!(parser.state().upscaler.as_deref(), Some("DLSS"));

    // 5. Game switches BACK to DLSS input (direct NGX CreateFeature + EvaluateFeature).
    for line in [
        "[19:05:00.000000] [D] hk_xessDestroyContext hContext: 1",
        "[19:05:00.001000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000004",
        "[19:05:00.001100] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[19:05:00.001200] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2",
        "[19:05:00.016000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000004, CmdList: 1234",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.state().input_api.as_deref(), Some("DLSS"));
    assert_eq!(parser.state().upscaler.as_deref(), Some("DLSS"));
}

#[test]
fn formats_dlss_rr_without_dll_version_and_with_clean_quality_preset() {
    let dlssd_with_preset = "\
[20:00:00.000000] [I] DLSSFeature::ReadVersion DLSS v310.9.1 loaded.
[20:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating new DLSSD feature for Ray Reconstruction
[20:00:01.001000] [I] IFeature::SetInitParameters Render Resolution: 1969x1107, Display Resolution 2560x1440, Quality: 2
[20:00:01.002000] [D] DLSSDFeature::ProcessInitParams Original Preset_Quality 2147483659
";
    let st = parse_optiscaler_log_str(dlssd_with_preset);
    assert_eq!(
        st.detailed_technology().as_deref(),
        Some("DLSS RR (Preset K)")
    );
    assert_eq!(st.detailed_preset().as_deref(), Some("Quality"));
    assert_eq!(
        st.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS RR K · Quality · 1107p → 1440p")
    );

    let dlssd_no_preset = "\
[20:00:00.000000] [I] DLSSFeature::ReadVersion DLSS v310.9.1 loaded.
[20:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating new DLSSD feature for Ray Reconstruction
[20:00:01.001000] [I] IFeature::SetInitParameters Render Resolution: 1969x1107, Display Resolution 2560x1440, Quality: 2
";
    let st_plain = parse_optiscaler_log_str(dlssd_no_preset);
    assert_eq!(st_plain.detailed_technology().as_deref(), Some("DLSS RR"));
    assert_eq!(st_plain.detailed_preset().as_deref(), Some("Quality"));
    assert_eq!(
        st_plain.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS RR · Quality · 1107p → 1440p")
    );
}

#[test]
fn release_feature_clears_active_upscaler_while_ignoring_dlssg_and_superseded_handles() {
    let mut parser = upscale_compare::optiscaler::OptiScalerLogParser::new();

    for line in [
        "[21:00:00.000000] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB",
        "[21:00:00.100000] [I] DLSSFeature::ReadVersion DLSS v310.9.1 loaded.",
        "[21:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000",
        "[21:00:01.000100] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature",
        "[21:00:01.000200] [I] IFeature::SetInitParameters Render Resolution: 1969x1107, Display Resolution 2560x1440, Quality: 2",
        "[21:00:01.000300] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659",
    ] {
        parser.feed_line(line);
    }
    assert!(parser.effective_state().has_upscaler_info());

    // Releasing a modded DLSSG FG handle (>= 2_000_000) or native NGX handle (< 1_000_000)
    // must NOT clear the active upscaler.
    parser.feed_line(
        "[21:00:02.000000] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 2000001",
    );
    parser.feed_line(
        "[21:00:02.100000] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 42",
    );
    assert_eq!(parser.effective_state().upscaler.as_deref(), Some("DLSS"));

    // Creating a new handle (1000001) and then releasing the old handle (1000000) keeps 1000001 active.
    for line in [
        "[21:00:03.000000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000001",
        "[21:00:03.000100] [I] NVSDK_NGX_D3D12_CreateFeature Creating XeSS upscaler feature",
        "[21:00:03.000200] [I] IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2",
        "[21:00:03.000500] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000000",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.effective_state().upscaler.as_deref(), Some("XeSS"));

    // Releasing the active upscaler handle (1000001) clears upscaler/input/preset/render-res
    // while preserving GPU adapter name so subsequent screenshots fall back cleanly to filename.
    parser.feed_line(
        "[21:00:04.000000] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000001",
    );
    let inactive = parser.effective_state();
    assert!(!inactive.has_upscaler_info());
    assert_eq!(inactive.upscaler, None);
    assert_eq!(inactive.input_api, None);
    assert_eq!(inactive.quality_preset, None);
    assert_eq!(inactive.render_resolution, None);
    assert_eq!(inactive.dlss_preset_letter, None);
    assert_eq!(
        inactive.gpu_name.as_deref(),
        Some("NVIDIA GeForce RTX 5060 Ti")
    );

    let mut native_shot = ImageEntry {
        id: "id-native".to_string(),
        path: PathBuf::from("witcher3_native.png"),
        name: "witcher3_native.png".to_string(),
        label: "witcher3_native".to_string(),
        width: 2560,
        height: 1440,
        file_size: 1024,
        format: ImageFormatKind::Png,
        metadata: ImageMetadata::default(),
    };
    assert!(!apply_optiscaler_to_entry(&mut native_shot, &inactive, &[]));
    assert_eq!(native_shot.label, "witcher3_native");
    assert_eq!(native_shot.metadata, ImageMetadata::default());
}

#[test]
fn detects_frozen_unused_upscaler_by_log_timestamp_gap_and_resumes_when_evaluated_again() {
    // Reproduces The Witcher 3 switching to native / unhooked static FSR 2 at LogLevel=1:
    // the game keeps the DLSS handle alive without calling ReleaseFeature, stops calling
    // EvaluateFeature, and OptiScaler shows "DLSS active, but currently not used by the game".
    let active_log = "\
[23:59:58.000000] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB
[23:59:58.100000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000
[23:59:58.100100] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature
[23:59:58.100200] [I] IFeature::SetInitParameters Render Resolution: 1969x1107, Display Resolution 2560x1440, Quality: 2
[23:59:58.100300] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659
[23:59:59.500000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000000, CmdList: 1234
[23:59:59.500200] [D] DLSSFeature::ProcessEvaluateParams Render Size: 1969x1107, Target Size: 2560x1440, Display Size: 2560x1440
";
    let st_active = parse_optiscaler_log_str(active_log);
    assert!(st_active.has_upscaler_info());
    assert_eq!(
        st_active.detailed_technology().as_deref(),
        Some("DLSS (Preset K)")
    );

    // Log advances past midnight by 3.5 seconds with non-evaluate lines -> upscaler is frozen/inactive.
    let frozen_log = format!(
        "{active_log}[00:00:03.000000] [D] hkPresent swapchain frame presented without upscaler\n"
    );
    let st_frozen = parse_optiscaler_log_str(&frozen_log);
    assert!(!st_frozen.has_upscaler_info());
    assert_eq!(st_frozen.upscaler, None);
    assert_eq!(st_frozen.input_api, None);
    assert_eq!(st_frozen.quality_preset, None);
    assert_eq!(st_frozen.render_resolution, None);
    assert_eq!(
        st_frozen.gpu_name.as_deref(),
        Some("NVIDIA GeForce RTX 5060 Ti")
    );

    // Game switches back to DLSS and resumes evaluating the same handle -> full state restored!
    let resumed_log = format!(
        "{frozen_log}[00:00:04.000000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000000, CmdList: 1234\n"
    );
    let st_resumed = parse_optiscaler_log_str(&resumed_log);
    assert!(st_resumed.has_upscaler_info());
    assert_eq!(
        st_resumed.detailed_technology().as_deref(),
        Some("DLSS (Preset K)")
    );
    assert_eq!(st_resumed.detailed_input().as_deref(), Some("DLSS"));
    assert_eq!(st_resumed.detailed_preset().as_deref(), Some("Quality"));
    assert_eq!(
        st_resumed.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS K · Quality · 1107p → 1440p")
    );
}

#[test]
fn live_watcher_clears_stale_metadata_when_loglevel1_evaluate_stops_silently_and_resumes() {
    let tmp_dir = unique_temp_dir("silent-frozen-watch");
    let shots_dir = tmp_dir.join("screenshots");
    let opti_dir = tmp_dir.join("game");
    std::fs::create_dir_all(&shots_dir).unwrap();
    std::fs::create_dir_all(&opti_dir).unwrap();

    let log_path = opti_dir.join("OptiScaler.log");
    std::fs::write(
        &log_path,
        "[18:47:13.570046] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB\n\
         [18:47:57.080000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000\n\
         [18:47:57.080100] [I] NVSDK_NGX_D3D12_CreateFeature Creating DLSS upscaler feature\n\
         [18:47:57.085000] [I] IFeature::SetInitParameters Render Resolution: 1969x1107, Display Resolution 2560x1440, Quality: 2\n\
         [18:47:57.086453] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659\n\
         [18:47:57.100000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000000, CmdList: 1234\n",
    )
    .unwrap();

    let mut cfg = WatchConfig::new(shots_dir.clone(), Some(opti_dir.clone()));
    cfg.poll_interval = Duration::from_millis(25);
    cfg.stable_polls_required = 2;
    cfg.optiscaler_eval_stale_timeout = Duration::from_millis(160);
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    // 1. Game stops calling EvaluateFeature silently (zero new lines written, handle kept alive).
    //    Wait past the staleness window, then capture a screenshot -> must NOT get stale DLSS metadata.
    std::thread::sleep(Duration::from_millis(260));
    let unhooked_shot = shots_dir.join("witcher3_fsr2_unhooked.png");
    std::fs::write(&unhooked_shot, make_tiny_png(90, 140, 200)).unwrap();

    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path, optiscaler, ..
        } => {
            assert_eq!(path, unhooked_shot);
            let opti = optiscaler.expect("log exists so state snapshot is returned");
            assert!(
                !opti.has_upscaler_info(),
                "expected inactive state after EvaluateFeature stopped, got: {opti:?}"
            );
            assert_eq!(opti.gpu_name.as_deref(), Some("NVIDIA GeForce RTX 5060 Ti"));
            let mut decoded = decode_image_from_path(&path, None).unwrap();
            assert!(!apply_optiscaler_to_entry(&mut decoded.entry, &opti, &[]));
            assert_eq!(decoded.entry.label, "witcher3_fsr2_unhooked");
            assert_eq!(decoded.entry.metadata, ImageMetadata::default());
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    // 2. Game switches back to DLSS and resumes EvaluateFeature -> next screenshot gets full DLSS details.
    {
        let mut f = OpenOptions::new().append(true).open(&log_path).unwrap();
        writeln!(
            f,
            "[18:48:10.000000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000000, CmdList: 1234"
        )
        .unwrap();
        f.flush().unwrap();
    }
    let resumed_shot = shots_dir.join("witcher3_dlss_again.png");
    std::fs::write(&resumed_shot, make_tiny_png(200, 140, 90)).unwrap();

    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path, optiscaler, ..
        } => {
            assert_eq!(path, resumed_shot);
            let opti = optiscaler.expect("OptiScaler snapshot expected");
            assert!(opti.has_upscaler_info());
            let mut decoded = decode_image_from_path(&path, None).unwrap();
            assert!(apply_optiscaler_to_entry(&mut decoded.entry, &opti, &[]));
            assert_eq!(decoded.entry.label, "DLSS K · Quality · 1107p → 1440p");
            assert_eq!(decoded.entry.metadata.technology, "DLSS (Preset K)");
            assert_eq!(decoded.entry.metadata.input, "DLSS");
            assert_eq!(decoded.entry.metadata.preset, "Quality");
            assert_eq!(decoded.entry.metadata.rendering_resolution, "1969x1107");
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn watch_folder_intakes_up_to_20_screenshots_and_caps_side_by_side_at_10_panes() {
    use upscale_compare::model::{CompareMode, MAX_IMAGES, MAX_SIDE_PANES};

    let tmp_dir = unique_temp_dir("watch-20-limit");
    let mut cfg = WatchConfig::new(tmp_dir.clone(), None);
    cfg.poll_interval = Duration::from_millis(20);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    // Write 12 screenshots after watching starts into a session that already has 9 images
    // (total 21): images 10..=20 must be added cleanly, and image 21 must hit the 20-image cap.
    let mut comp_state = ComparisonState::default();
    let seed: Vec<ImageEntry> = (1..=9)
        .map(|i| ImageEntry {
            id: format!("seed-{i}"),
            path: tmp_dir.join(format!("seed_{i}.png")),
            name: format!("seed_{i}.png"),
            label: format!("Seed {i}"),
            width: 8,
            height: 8,
            file_size: 128,
            format: ImageFormatKind::Png,
            metadata: ImageMetadata::default(),
        })
        .collect();
    comp_state.replace_all(seed).unwrap();

    for i in 10..=21u8 {
        let p = tmp_dir.join(format!("cap_{i:02}.png"));
        std::fs::write(&p, make_tiny_png(i * 10, 120, 200)).unwrap();
    }

    let mut received = 0usize;
    let mut rejected = 0usize;
    while received < 12 {
        match wait_for_event(&watcher, Duration::from_secs(3)) {
            WatchEvent::NewScreenshot { path, .. } => {
                received += 1;
                let decoded = decode_image_from_path(&path, None).unwrap();
                if comp_state.add_images(vec![decoded.entry]).is_err() {
                    rejected += 1;
                }
            }
            WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
        }
    }

    assert_eq!(comp_state.images.len(), MAX_IMAGES);
    assert_eq!(MAX_IMAGES, 20);
    assert_eq!(rejected, 1);

    comp_state.set_mode(CompareMode::Side);
    comp_state.set_side_panes(20);
    assert_eq!(comp_state.max_side_panes(), MAX_SIDE_PANES);
    assert_eq!(comp_state.active_pane_count(), 10);

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn watch_folder_auto_switches_to_side_by_side_above_two_images_and_leaves_manual_add_unchanged() {
    use upscale_compare::model::{CompareMode, MAX_IMAGES, MAX_SIDE_PANES};

    let make_dummy = |idx: usize| ImageEntry {
        id: format!("img-{idx}"),
        path: PathBuf::from(format!("shot_{idx}.png")),
        name: format!("shot_{idx}.png"),
        label: format!("Shot {idx}"),
        width: 1920,
        height: 1080,
        file_size: 1024,
        format: ImageFormatKind::Png,
        metadata: ImageMetadata::default(),
    };

    // 1. Watch Folder auto-imports:
    //    - 1..=2 images stay in Split mode
    //    - 3..=10 images auto-switch to Side-by-Side with pane_count == image count and slots 0..N
    //    - 11..=20 images stay Side-by-Side capped at 10 panes
    let mut watch_state = ComparisonState::default();
    watch_state.add_watch_image(make_dummy(1)).unwrap();
    assert_eq!(watch_state.config.mode, CompareMode::Split);
    assert_eq!(watch_state.images.len(), 1);

    watch_state.add_watch_image(make_dummy(2)).unwrap();
    assert_eq!(watch_state.config.mode, CompareMode::Split);
    assert_eq!(watch_state.active_slots(), vec![0, 1]);

    for n in 3..=MAX_SIDE_PANES {
        watch_state.add_watch_image(make_dummy(n)).unwrap();
        assert_eq!(watch_state.config.mode, CompareMode::Side);
        assert_eq!(watch_state.active_pane_count(), n);
        let expected_slots: Vec<usize> = (0..n).collect();
        assert_eq!(watch_state.active_slots(), expected_slots);
    }

    for n in (MAX_SIDE_PANES + 1)..=MAX_IMAGES {
        watch_state.add_watch_image(make_dummy(n)).unwrap();
        assert_eq!(watch_state.config.mode, CompareMode::Side);
        assert_eq!(watch_state.active_pane_count(), MAX_SIDE_PANES);
        assert_eq!(watch_state.images.len(), n);
    }

    // 2. Manual Open Images / Add images must NOT auto-switch out of Split mode.
    let mut manual_state = ComparisonState::default();
    manual_state
        .replace_all(vec![make_dummy(1), make_dummy(2)])
        .unwrap();
    manual_state.add_images(vec![make_dummy(3)]).unwrap();
    assert_eq!(manual_state.config.mode, CompareMode::Split);
    assert_eq!(manual_state.config.side_panes, 2);
}

#[test]
fn watch_folder_monitors_immediate_subfolders_and_detects_game_titles() {
    use upscale_compare::watch_folder::game_title_from_watch_path;

    let tmp_dir = unique_temp_dir("watch-subfolders");
    let existing_game_dir = tmp_dir.join("The Witcher 3");
    std::fs::create_dir_all(&existing_game_dir).unwrap();

    // Unit-level path helper checks
    assert_eq!(
        game_title_from_watch_path(&tmp_dir, &tmp_dir.join("root.png")),
        None
    );
    assert_eq!(
        game_title_from_watch_path(&tmp_dir, &existing_game_dir.join("shot.png")),
        Some("The Witcher 3".to_string())
    );
    assert_eq!(
        game_title_from_watch_path(&tmp_dir, &existing_game_dir.join("nested").join("deep.png")),
        None
    );

    // Pre-existing screenshot inside an existing game subfolder must be ignored.
    let preexisting = existing_game_dir.join("old_capture.png");
    std::fs::write(&preexisting, make_tiny_png(10, 20, 30)).unwrap();

    let mut cfg = WatchConfig::new(tmp_dir.clone(), None);
    cfg.poll_interval = Duration::from_millis(20);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    // 1. New screenshot in existing game subfolder -> detected_game == Some("The Witcher 3")
    let w3_shot = existing_game_dir.join("new_w3.png");
    std::fs::write(&w3_shot, make_tiny_png(100, 120, 140)).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            detected_game,
            ..
        } => {
            assert_eq!(path, w3_shot);
            assert_eq!(detected_game.as_deref(), Some("The Witcher 3"));
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    // 2. Brand new game subfolder created AFTER watching started -> detected_game == Some("Cyberpunk 2077")
    let new_game_dir = tmp_dir.join("Cyberpunk 2077");
    std::fs::create_dir_all(&new_game_dir).unwrap();
    let cp_shot = new_game_dir.join("dogtown.png");
    std::fs::write(&cp_shot, make_tiny_png(200, 50, 80)).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            detected_game,
            ..
        } => {
            assert_eq!(path, cp_shot);
            assert_eq!(detected_game.as_deref(), Some("Cyberpunk 2077"));
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    // 3. Screenshot saved directly in watched root -> detected_game == None
    let root_shot = tmp_dir.join("direct.png");
    std::fs::write(&root_shot, make_tiny_png(50, 200, 90)).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            detected_game,
            ..
        } => {
            assert_eq!(path, root_shot);
            assert_eq!(detected_game, None);
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn optiscaler_extracts_game_title_from_log_and_infers_cleanly_from_game_paths() {
    use upscale_compare::optiscaler::{infer_game_title_from_game_path, OptiScalerLogParser};

    // 1. Path inference across common PC game layouts and non-game / bogus paths.
    assert_eq!(
        infer_game_title_from_game_path(
            r"D:\SteamLibrary\steamapps\common\The Witcher 3\bin\x64_dx12"
        ),
        Some("The Witcher 3".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(
            r"C:\Program Files (x86)\Steam\steamapps\common\Hogwarts Legacy\Phoenix\Binaries\Win64"
        ),
        Some("Hogwarts Legacy".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(r"D:\Custom\Silent Hill 2\Binaries\Win64"),
        Some("Silent Hill 2".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(r"D:\Epic Games\Alan Wake 2"),
        Some("Alan Wake 2".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(r"D:\GOG Galaxy\Games\Cyberpunk 2077\bin\x64"),
        Some("Cyberpunk 2077".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(r"C:\XboxGames\Starfield\Content"),
        Some("Starfield".to_string())
    );
    // Must NEVER return bogus binary/architecture/system/username folder names.
    assert_eq!(
        infer_game_title_from_game_path(r"C:\Temp\bin\x64_dx12"),
        None
    );
    assert_eq!(infer_game_title_from_game_path(r"D:\Binaries\Win64"), None);
    assert_eq!(
        infer_game_title_from_game_path(r"C:\Users\Kuba\Desktop\OptiScaler"),
        None
    );

    // 2. Explicit `CheckQuirks Game Name:` takes precedence over `Setting DllPath to`.
    let explicit_log = "\
[18:46:54.705000] [I] Setting DllPath to D:\\SteamLibrary\\steamapps\\common\\The Witcher 3\\bin\\x64_dx12\n\
[18:46:55.100000] [I] CheckQuirks Game's Exe: witcher3.exe\n\
[18:46:55.100010] [I] CheckQuirks Game Name: The Witcher 3: Wild Hunt\n";
    let mut parser = OptiScalerLogParser::new();
    for line in explicit_log.lines() {
        parser.feed_line(line);
    }
    let state = parser.into_state();
    assert_eq!(state.game_name.as_deref(), Some("The Witcher 3: Wild Hunt"));
    // Persistent across inactive upscaler clears.
    assert_eq!(
        state.without_upscaler_info().game_name.as_deref(),
        Some("The Witcher 3: Wild Hunt")
    );

    // 3. Generic placeholder `Game Name: Unreal Engine` falls through cleanly to `Setting DllPath to`.
    let generic_ue_log = "\
[18:46:54.705000] [I] Setting DllPath to D:\\SteamLibrary\\steamapps\\common\\Hogwarts Legacy\\Phoenix\\Binaries\\Win64\n\
[18:46:55.100010] [I] CheckQuirks Game Name: Unreal Engine\n";
    let mut parser2 = OptiScalerLogParser::new();
    for line in generic_ue_log.lines() {
        parser2.feed_line(line);
    }
    assert_eq!(
        parser2.into_state().game_name.as_deref(),
        Some("Hogwarts Legacy")
    );
}

#[test]
fn watch_folder_game_title_precedence_and_flat_folder_optiscaler_fallback() {
    use upscale_compare::watch_folder::resolve_watch_game_title;

    let watch_root = PathBuf::from(r"D:\Wideo\NVIDIA");
    let subfolder_shot = watch_root.join("Cyberpunk 2077").join("shot.png");
    let flat_shot = watch_root.join("shot.png");

    let opti_state = OptiScalerState {
        game_name: Some("The Witcher 3".to_string()),
        ..Default::default()
    };
    let opti_folder = PathBuf::from(r"D:\SteamLibrary\steamapps\common\Control\bin\x64");

    // 1. Subfolder under watched root has highest priority over OptiScaler.
    assert_eq!(
        resolve_watch_game_title(
            &watch_root,
            &subfolder_shot,
            Some(&opti_state),
            Some(&opti_folder)
        )
        .as_deref(),
        Some("Cyberpunk 2077")
    );

    // 2. Flat screenshot folder falls back to OptiScaler.log game title.
    assert_eq!(
        resolve_watch_game_title(
            &watch_root,
            &flat_shot,
            Some(&opti_state),
            Some(&opti_folder)
        )
        .as_deref(),
        Some("The Witcher 3")
    );

    // 3. Flat screenshot folder with no log yet falls back to configured OptiScaler folder path.
    assert_eq!(
        resolve_watch_game_title(&watch_root, &flat_shot, None, Some(&opti_folder)).as_deref(),
        Some("Control")
    );

    // 4. Flat screenshot folder with generic non-game OptiScaler path yields None (no bogus title).
    let bogus_opti_folder = PathBuf::from(r"C:\Temp\OptiScaler\bin\x64_dx12");
    assert_eq!(
        resolve_watch_game_title(&watch_root, &flat_shot, None, Some(&bogus_opti_folder)),
        None
    );

    // 5. End-to-end live FolderWatcher on a flat screenshot folder with OptiScaler.log.
    let tmp_dir = unique_temp_dir("watch-flat-optiscaler-game");
    let shots_dir = tmp_dir.join("shots");
    let opti_dir = tmp_dir.join("bin").join("x64_dx12");
    std::fs::create_dir_all(&shots_dir).unwrap();
    std::fs::create_dir_all(&opti_dir).unwrap();

    std::fs::write(
        opti_dir.join("OptiScaler.log"),
        "[18:46:54.705000] [I] Setting DllPath to D:\\SteamLibrary\\steamapps\\common\\The Witcher 3\\bin\\x64_dx12\n",
    )
    .unwrap();

    let mut cfg = WatchConfig::new(shots_dir.clone(), Some(opti_dir.clone()));
    cfg.poll_interval = Duration::from_millis(20);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    let flat_capture = shots_dir.join("specialk_capture.png");
    std::fs::write(&flat_capture, make_tiny_png(120, 180, 90)).unwrap();

    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            detected_game,
            ..
        } => {
            assert_eq!(path, flat_capture);
            assert_eq!(detected_game.as_deref(), Some("The Witcher 3"));
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn ultra_performance_dlss_preset_preserved_across_restoring_preset_zero_and_without_override() {
    use upscale_compare::optiscaler::OptiScalerLogParser;

    let mut parser = OptiScalerLogParser::new();

    // 1. Initial DLSS Quality init logs all 6 bit-31 original presets including UltraPerformance (L).
    let init_log = "\
[18:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature creating new DLSS feature, HandleId: 1000000\n\
[18:00:01.000100] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2\n\
[18:00:01.000200] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 2147483659\n\
[18:00:01.000210] [D] DLSSFeature::ProcessInitParams Original Preset_UltraQuality 2147483659\n\
[18:00:01.000220] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659\n\
[18:00:01.000230] [D] DLSSFeature::ProcessInitParams Original Preset_Balanced 2147483659\n\
[18:00:01.000240] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 2147483661\n\
[18:00:01.000250] [D] DLSSFeature::ProcessInitParams Original Preset_UltraPerformance 2147483660\n";
    for line in init_log.lines() {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("K")
    );

    // 2. Switch to Ultra Performance (Quality: 3) without override -> Preset L.
    parser.feed_line(
        "[18:00:10.000000] [I] IFeature::SetInitParameters Render Resolution: 853x480, Display Resolution 2560x1440, Quality: 3",
    );
    let up_state = parser.effective_state();
    assert_eq!(up_state.dlss_preset_letter.as_deref(), Some("L"));
    assert_eq!(
        up_state.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS L · Ultra Performance · 480p → 1440p")
    );
    assert_eq!(
        up_state.detailed_technology().as_deref(),
        Some("DLSS (Preset L)")
    );

    // 3. Enable override (Preset M = 13), then turn override OFF where OptiScaler v0.9.5-final
    //    logs `Restoring Preset_UltraPerformance 0` -> must NOT erase Preset L!
    let toggle_log = "\
[18:00:20.000000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 13\n\
[18:00:20.000010] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:\n";
    for line in toggle_log.lines() {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("M")
    );

    let restore_zero_log = "\
[18:00:32.889035] [I] IFeature::SetInitParameters Render Resolution: 853x480, Display Resolution 2560x1440, Quality: 3\n\
[18:00:32.901333] [D] DLSSFeature::ProcessInitParams Restoring Preset_DLAA 0\n\
[18:00:32.901341] [D] DLSSFeature::ProcessInitParams Restoring Preset_UltraQuality 2147483659\n\
[18:00:32.901348] [D] DLSSFeature::ProcessInitParams Restoring Preset_Quality 0\n\
[18:00:32.901355] [D] DLSSFeature::ProcessInitParams Restoring Preset_Balanced 0\n\
[18:00:32.901362] [D] DLSSFeature::ProcessInitParams Restoring Preset_Performance 0\n\
[18:00:32.901370] [D] DLSSFeature::ProcessInitParams Restoring Preset_UltraPerformance 0\n";
    for line in restore_zero_log.lines() {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("L"),
        "Restoring Preset_UltraPerformance 0 must preserve previously observed Original Preset_UltraPerformance (L)"
    );
}

#[test]
fn watch_folder_started_before_game_launch_populates_game_title_for_flat_nvidia_game_folder() {
    use upscale_compare::watch_folder::resolve_watch_game_title;

    // Known capture root fallback works even without an OptiScaler folder, while generic desktop
    // folders do not produce bogus titles.
    let nvidia_game_dir = PathBuf::from(r"D:\Wideo\NVIDIA\The Witcher 3");
    assert_eq!(
        resolve_watch_game_title(
            &nvidia_game_dir,
            &nvidia_game_dir.join("shot.png"),
            None,
            None
        )
        .as_deref(),
        Some("The Witcher 3")
    );
    let custom_desktop_dir = PathBuf::from(r"C:\Users\Kuba\Desktop\MyShots");
    assert_eq!(
        resolve_watch_game_title(
            &custom_desktop_dir,
            &custom_desktop_dir.join("shot.png"),
            None,
            None
        ),
        None
    );

    // End-to-end pre-launch Watch Folder workflow matching Witcher 3 + OptiScaler v0.9.5-final
    // (no OptiScaler.log before launch, and log omits `Game Name:` / `Setting DllPath`).
    let tmp_dir = unique_temp_dir("watch-prelaunch-game-title");
    let shots_dir = tmp_dir.join("Wideo").join("NVIDIA").join("The Witcher 3");
    let opti_dir = tmp_dir
        .join("SteamLibrary")
        .join("steamapps")
        .join("common")
        .join("The Witcher 3")
        .join("bin")
        .join("x64_dx12");
    std::fs::create_dir_all(&shots_dir).unwrap();
    std::fs::create_dir_all(&opti_dir).unwrap();

    // Start watching BEFORE game launch (no OptiScaler.log exists yet).
    let mut cfg = WatchConfig::new(shots_dir.clone(), Some(opti_dir.clone()));
    cfg.poll_interval = Duration::from_millis(20);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    // Game launches and creates OptiScaler.log (v0.9.5-final without Game Name / DllPath lines).
    std::fs::write(
        opti_dir.join("OptiScaler.log"),
        "\
[18:00:01.000000] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB\n\
[18:00:02.000000] [I] NVSDK_NGX_D3D12_CreateFeature creating new DLSS feature, HandleId: 1000000\n\
[18:00:02.000100] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2\n\
[18:00:02.000200] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659\n",
    )
    .unwrap();

    let shot_path = shots_dir.join("witcher3_shot.png");
    std::fs::write(&shot_path, make_tiny_png(140, 160, 180)).unwrap();

    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            optiscaler,
            detected_game,
        } => {
            assert_eq!(path, shot_path);
            assert_eq!(detected_game.as_deref(), Some("The Witcher 3"));
            let opti = optiscaler.expect("OptiScaler snapshot expected");
            let mut decoded = decode_image_from_path(&path, None).unwrap();
            let mut comp_state = ComparisonState::default();
            assert!(apply_optiscaler_to_entry(&mut decoded.entry, &opti, &[]));
            assert!(maybe_populate_gpu(&mut comp_state.metadata, &opti));
            if let Some(game) = detected_game {
                decoded.entry.metadata.game = game;
            }
            comp_state.add_watch_image(decoded.entry).unwrap();
            assert!(comp_state.maybe_sync_session_game_from_images());
            assert_eq!(comp_state.metadata.game, "The Witcher 3");
            assert_eq!(comp_state.metadata.gpu, "NVIDIA GeForce RTX 5060 Ti");
            assert_eq!(comp_state.images[0].metadata.game, "The Witcher 3");
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn watch_config_persistence_round_trip_and_graceful_corrupt_recovery() {
    use upscale_compare::watch_folder::{
        load_watch_config_from, load_watch_config_or_default, save_watch_config_to, WatchEntry,
    };

    let tmp_dir = unique_temp_dir("watch-config-persist");
    let cfg_path = tmp_dir.join("UpscaleCompare").join("watch_folders.json");

    // 1. Missing file returns empty list cleanly without creating anything.
    assert!(load_watch_config_from(&cfg_path).unwrap().is_empty());
    assert!(load_watch_config_or_default(&cfg_path).is_empty());

    // 2. Round-trip multiple entries (enabled/disabled, optional OptiScaler, optional custom title).
    let mut e1 = WatchEntry::new(
        PathBuf::from(r"D:\Wideo\NVIDIA\The Witcher 3"),
        Some(PathBuf::from(
            r"D:\SteamLibrary\steamapps\common\The Witcher 3\bin\x64_dx12",
        )),
        "The Witcher 3: Next-Gen",
    );
    e1.enabled = true;

    let mut e2 = WatchEntry::new(PathBuf::from(r"D:\Wideo\NVIDIA"), None, "");
    e2.enabled = false;

    let e3 = WatchEntry::new(
        PathBuf::from(r"D:\Shots\SpecialK"),
        Some(PathBuf::from(r"D:\Games\Cyberpunk 2077\bin\x64")),
        "",
    );

    save_watch_config_to(&cfg_path, &[e1.clone(), e2.clone(), e3.clone()]).unwrap();
    let loaded = load_watch_config_from(&cfg_path).unwrap();
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[0].screenshot_folder, e1.screenshot_folder);
    assert_eq!(loaded[0].optiscaler_folder, e1.optiscaler_folder);
    assert_eq!(loaded[0].custom_game_title, "The Witcher 3: Next-Gen");
    assert!(loaded[0].enabled);

    assert_eq!(loaded[1].screenshot_folder, e2.screenshot_folder);
    assert_eq!(loaded[1].optiscaler_folder, None);
    assert_eq!(loaded[1].custom_game_title, "");
    assert!(!loaded[1].enabled);

    assert_eq!(loaded[2].screenshot_folder, e3.screenshot_folder);
    assert_eq!(loaded[2].optiscaler_folder, e3.optiscaler_folder);
    assert!(loaded[2].enabled);

    // 3. Corrupt JSON recovers gracefully via load_watch_config_or_default.
    std::fs::write(&cfg_path, "{ not valid json !!!").unwrap();
    assert!(load_watch_config_from(&cfg_path).is_err());
    assert!(load_watch_config_or_default(&cfg_path).is_empty());

    // 4. Unsupported future version returns empty list cleanly.
    std::fs::write(&cfg_path, r#"{"version": 999, "entries": []}"#).unwrap();
    assert!(load_watch_config_from(&cfg_path).unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn multi_entry_specificity_matching_custom_game_title_and_overlap_dedup() {
    use upscale_compare::watch_folder::{
        resolve_watch_entry_game_title, select_best_watch_entry_index, WatchEntry,
    };

    let root = PathBuf::from(r"D:\Wideo\NVIDIA");
    let witcher_dir = root.join("The Witcher 3");
    let cp_dir = root.join("Cyberpunk 2077");

    let root_entry = WatchEntry::new(root.clone(), None, "");
    let witcher_entry = WatchEntry::new(
        witcher_dir.clone(),
        Some(PathBuf::from(
            r"D:\SteamLibrary\steamapps\common\The Witcher 3\bin\x64_dx12",
        )),
        "Witcher 3 Custom",
    );
    let mut disabled_cp = WatchEntry::new(cp_dir.clone(), None, "Disabled CP");
    disabled_cp.enabled = false;

    let entries = vec![root_entry.clone(), witcher_entry.clone(), disabled_cp];

    // 1. Specific enabled entry beats broader root entry.
    let w3_shot = witcher_dir.join("shot.png");
    assert_eq!(select_best_watch_entry_index(&entries, &w3_shot), Some(1));

    // 2. Disabled specific entry is skipped, falling back to broader enabled root entry.
    let cp_shot = cp_dir.join("shot.png");
    assert_eq!(select_best_watch_entry_index(&entries, &cp_shot), Some(0));

    // 3. Custom game title overrides subfolder and OptiScaler log/path titles.
    let opti_state = OptiScalerState {
        game_name: Some("OptiScaler Log Name".to_string()),
        ..Default::default()
    };
    assert_eq!(
        resolve_watch_entry_game_title(&witcher_entry, &w3_shot, Some(&opti_state)).as_deref(),
        Some("Witcher 3 Custom")
    );
    // When custom_game_title is empty, subfolder under root takes precedence over OptiScaler.
    assert_eq!(
        resolve_watch_entry_game_title(&root_entry, &cp_shot, Some(&opti_state)).as_deref(),
        Some("Cyberpunk 2077")
    );

    // 4. End-to-end live FolderWatcher with overlapping root + specific game subfolder:
    //    must emit each screenshot ONCE with the most specific entry's OptiScaler & custom title.
    let tmp_dir = unique_temp_dir("watch-multi-overlap");
    let root_dir = tmp_dir.join("NVIDIA");
    let specific_dir = root_dir.join("The Witcher 3");
    let other_game_dir = root_dir.join("Cyberpunk 2077");
    let opti_w3 = tmp_dir.join("opti_w3");
    std::fs::create_dir_all(&specific_dir).unwrap();
    std::fs::create_dir_all(&other_game_dir).unwrap();
    std::fs::create_dir_all(&opti_w3).unwrap();

    std::fs::write(
        opti_w3.join("OptiScaler.log"),
        "\
[18:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature creating new DLSS feature, HandleId: 1000000\n\
[18:00:01.000100] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2\n",
    )
    .unwrap();

    let mut cfg = WatchConfig::from_entries(vec![
        WatchEntry::new(root_dir.clone(), None, ""),
        WatchEntry::new(
            specific_dir.clone(),
            Some(opti_w3.clone()),
            "Witcher 3 Custom",
        ),
    ]);
    cfg.poll_interval = Duration::from_millis(20);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();
    assert_eq!(watcher.active_entry_count(), 2);

    // Drop screenshot into overlapping specific subfolder -> matches specific entry with OptiScaler + custom title.
    let shot_w3 = specific_dir.join("novigrad.png");
    std::fs::write(&shot_w3, make_tiny_png(120, 140, 160)).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            optiscaler,
            detected_game,
        } => {
            assert_eq!(path, shot_w3);
            assert_eq!(detected_game.as_deref(), Some("Witcher 3 Custom"));
            assert_eq!(optiscaler.and_then(|s| s.upscaler).as_deref(), Some("DLSS"));
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    // Confirm no duplicate event is emitted for the overlapping root entry.
    std::thread::sleep(Duration::from_millis(120));
    assert!(
        watcher.poll().is_none(),
        "overlapping root + subfolder entries must not emit duplicate screenshot events"
    );

    // Drop screenshot into sibling subfolder -> matches root entry with subfolder game title & no OptiScaler.
    let shot_cp = other_game_dir.join("dogtown.png");
    std::fs::write(&shot_cp, make_tiny_png(180, 90, 60)).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            optiscaler,
            detected_game,
        } => {
            assert_eq!(path, shot_cp);
            assert!(optiscaler.is_none());
            assert_eq!(detected_game.as_deref(), Some("Cyberpunk 2077"));
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn shared_screenshot_folder_tie_breaks_by_most_recently_modified_optiscaler_log() {
    use std::time::SystemTime;
    use upscale_compare::watch_folder::{select_best_watch_entry_index, WatchEntry};

    let tmp_dir = unique_temp_dir("watch-shared-tiebreak");
    let shared_shots = tmp_dir.join("SharedShots");
    let opti_a = tmp_dir.join("GameA");
    let opti_b = tmp_dir.join("GameB");
    std::fs::create_dir_all(&shared_shots).unwrap();
    std::fs::create_dir_all(&opti_a).unwrap();
    std::fs::create_dir_all(&opti_b).unwrap();

    let log_a = opti_a.join("OptiScaler.log");
    let log_b = opti_b.join("OptiScaler.log");

    std::fs::write(
        &log_a,
        "\
[18:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature creating new XeSS feature, HandleId: 1000000\n\
[18:00:01.000100] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2\n",
    )
    .unwrap();
    std::fs::write(
        &log_b,
        "\
[18:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature creating new DLSS feature, HandleId: 1000000\n\
[18:00:01.000100] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0\n",
    )
    .unwrap();

    // Make log_b newer than log_a.
    let now = SystemTime::now();
    let older = now - Duration::from_secs(60);
    let newer = now - Duration::from_secs(10);
    std::fs::File::options()
        .write(true)
        .open(&log_a)
        .unwrap()
        .set_modified(older)
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&log_b)
        .unwrap()
        .set_modified(newer)
        .unwrap();

    let entry_a = WatchEntry::new(shared_shots.clone(), Some(opti_a.clone()), "Game A");
    let entry_b = WatchEntry::new(shared_shots.clone(), Some(opti_b.clone()), "Game B");
    let entries = vec![entry_a.clone(), entry_b.clone()];

    // Unit-level tie-breaker picks entry_b (index 1).
    let probe = shared_shots.join("probe.png");
    assert_eq!(select_best_watch_entry_index(&entries, &probe), Some(1));

    // Live FolderWatcher with both shared entries picks entry_b first...
    let mut cfg = WatchConfig::from_entries(entries);
    cfg.poll_interval = Duration::from_millis(20);
    cfg.stable_polls_required = 2;
    let mut watcher = FolderWatcher::start(cfg, || {}).unwrap();

    let shot1 = shared_shots.join("shot_b.png");
    std::fs::write(&shot1, make_tiny_png(40, 80, 120)).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            optiscaler,
            detected_game,
        } => {
            assert_eq!(path, shot1);
            assert_eq!(detected_game.as_deref(), Some("Game B"));
            assert_eq!(optiscaler.and_then(|s| s.upscaler).as_deref(), Some("DLSS"));
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    // ...and once log_a becomes more recently modified, the next screenshot switches to entry_a!
    let newest = SystemTime::now();
    std::fs::File::options()
        .write(true)
        .open(&log_a)
        .unwrap()
        .set_modified(newest)
        .unwrap();

    let shot2 = shared_shots.join("shot_a.png");
    std::fs::write(&shot2, make_tiny_png(120, 80, 40)).unwrap();
    match wait_for_event(&watcher, Duration::from_secs(3)) {
        WatchEvent::NewScreenshot {
            path,
            optiscaler,
            detected_game,
        } => {
            assert_eq!(path, shot2);
            assert_eq!(detected_game.as_deref(), Some("Game A"));
            assert_eq!(optiscaler.and_then(|s| s.upscaler).as_deref(), Some("XeSS"));
        }
        WatchEvent::Error(e) => panic!("unexpected watch error: {e}"),
    }

    watcher.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn replays_real_witcher3_optiscaler_v095_trace_steps_1_through_5_and_subsequent_override_toggle() {
    use upscale_compare::optiscaler::OptiScalerLogParser;

    let mut parser = OptiScalerLogParser::new();

    // Startup: OptiScaler v0.9.5-final launched with RenderPresetOverride=true (Preset K = 11),
    // and The Witcher 3 probes XeSS resolutions via `hk_xessD3D12CreateContext` + `hk_xessGetInputResolution`.
    let startup_and_step1 = "\
[14:44:37.236470] [W] OptiScaler v0.9.5-final (90d9568) loaded
[14:44:37.236656] [I] LogLevel: 1
[14:44:37.236743] [I] DLSS.RenderPresetOverride: true
[14:44:37.236854] [I] DLSS.RenderPresetForAll: 11
[14:44:37.236916] [I] Setting DllPath to D:\\SteamLibrary\\steamapps\\common\\The Witcher 3\\bin\\x64_dx12
[14:44:37.248414] [I] CheckQuirks Game Name: The Witcher 3
[14:44:42.666690] [I] hkD3D12CreateDevice Adapter Desc: NVIDIA GeForce RTX 5060 Ti
[14:44:47.865794] [I] XeSSProxy::Version XeSS Version: v2.0.2
[14:44:48.013484] [I] hkD3D12CreateDevice Adapter Desc: Microsoft Basic Render Driver
[14:44:52.653178] [D] hk_xessD3D12CreateContext
[14:44:52.754389] [I] CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB
[14:44:54.234080] [D] hk_xessGetInputResolution Display Resolution: 2560x1440 Render Resolution: 1280x720, Quality: 101
[14:44:54.234222] [D] NVSDK_NGX_DLSS_GetOptimalSettingsCallback Quality: 0
[14:45:36.346794] [I] NVSDK_NGX_D3D12_CreateFeature calling D3D12_CreateFeature for (11)
[14:45:36.452307] [I] NVSDK_NGX_D3D12_CreateFeature D3D12_CreateFeature HandleId for (11): 1
[14:45:36.601592] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000
[14:45:36.601608] [I] NVSDK_NGX_D3D12_CreateFeature Creating new fsr21 upscaler
[14:45:36.602719] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0
[14:45:36.629900] [D] FSR2FeatureDx12_212::Evaluate Input Resolution: 1280x720
";
    for line in startup_and_step1.lines() {
        parser.feed_line(line);
    }

    // Step 1: Input DLSS (Performance), Output FSR 2.1.2. Startup `hk_xessD3D12CreateContext` probe
    // must NOT hijack Input to "XeSS".
    let s1 = parser.effective_state();
    assert_eq!(s1.game_name.as_deref(), Some("The Witcher 3"));
    assert_eq!(s1.gpu_name.as_deref(), Some("NVIDIA GeForce RTX 5060 Ti"));
    assert_eq!(s1.input_api.as_deref(), Some("DLSS"));
    assert_eq!(s1.upscaler.as_deref(), Some("FSR 2.1.2"));
    assert_eq!(s1.quality_preset, Some(OptiQualityPreset::Performance));
    assert_eq!(s1.render_resolution, Some((1280, 720)));
    assert_eq!(s1.dlss_preset_letter, None);

    // Step 2: Hot-swap fsr21 -> dlss with RenderPresetOverride ON (Preset K = 11).
    let step2 = "\
[14:45:39.798086] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1
[14:46:10.646951] [I] NVSDK_NGX_D3D12_CreateFeature D3D12_CreateFeature HandleId for (11): 3
[14:46:17.122655] [I] FeatureProvider_Dx12::ChangeFeature changing backend to dlss
[14:46:18.141137] [I] FeatureProvider_Dx12::ChangeFeature Creating new dlss upscaler
[14:46:18.141256] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0
[14:46:18.658711] [I] DLSSFeatureDx12::Init Creating DLSS feature
[14:46:18.658757] [D] DLSSFeature::ProcessInitParams Render Size: 1280x720, Target Size: 2560x1440, Display Size: 2560x1440
[14:46:18.658773] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 0
[14:46:18.658781] [D] DLSSFeature::ProcessInitParams Original Preset_UltraQuality 2147483659
[14:46:18.658790] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 0
[14:46:18.658799] [D] DLSSFeature::ProcessInitParams Original Preset_Balanced 0
[14:46:18.658807] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 0
[14:46:18.658815] [D] DLSSFeature::ProcessInitParams Original Preset_UltraPerformance 0
[14:46:18.658825] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 11
[14:46:18.658833] [D] DLSSFeature::ProcessInitParams RenderPresetDLAA: 0
[14:46:18.658841] [D] DLSSFeature::ProcessInitParams RenderPresetUltraQuality: 0
[14:46:18.658849] [D] DLSSFeature::ProcessInitParams RenderPresetQuality: 0
[14:46:18.658856] [D] DLSSFeature::ProcessInitParams RenderPresetBalanced: 0
[14:46:18.658864] [D] DLSSFeature::ProcessInitParams RenderPresetPerformance: 0
[14:46:18.658872] [D] DLSSFeature::ProcessInitParams RenderPresetUltraPerformance: 0
[14:46:18.658880] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:
[14:46:18.658889] [D] DLSSFeature::ProcessInitParams Preset_DLAA 11
[14:46:18.658897] [D] DLSSFeature::ProcessInitParams Preset_UltraQuality 11
[14:46:18.658905] [D] DLSSFeature::ProcessInitParams Preset_Quality 11
[14:46:18.658912] [D] DLSSFeature::ProcessInitParams Preset_Balanced 11
[14:46:18.658923] [D] DLSSFeature::ProcessInitParams Preset_Performance 11
[14:46:18.658931] [D] DLSSFeature::ProcessInitParams Preset_UltraPerformance 11
[14:46:18.769474] [I] DLSSFeatureDx12::Init _CreateFeature result: NVSDK_NGX_Result_Success
[14:46:18.769842] [I] DLSSFeature::ReadVersion DLSS v310.9.1 loaded.
[14:46:18.774775] [I] FeatureProvider_Dx12::ChangeFeature init successful for dlss, upscaler changed
";
    for line in step2.lines() {
        parser.feed_line(line);
    }

    let s2 = parser.effective_state();
    assert_eq!(s2.input_api.as_deref(), Some("DLSS"));
    assert_eq!(s2.upscaler.as_deref(), Some("DLSS"));
    assert_eq!(s2.quality_preset, Some(OptiQualityPreset::Performance));
    assert_eq!(s2.dlss_preset_letter.as_deref(), Some("K"));
    assert_eq!(s2.detailed_technology().as_deref(), Some("DLSS (Preset K)"));

    // Step 3: Turn RenderPresetOverride OFF before NGX has ever logged resolved defaults.
    // OptiScaler logs `Restoring Preset_Performance 0` before calling `_CreateFeature`, so no
    // preset letter exists in the log yet: override Preset K must clear cleanly (never stale K,
    // never fabricated).
    let step3 = "\
[14:46:21.955945] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 3
[14:46:27.553406] [I] NVSDK_NGX_D3D12_CreateFeature D3D12_CreateFeature HandleId for (11): 4
[14:46:34.180304] [D] MenuCommon::RenderMenu Applying DLSS/DLSSD preset override changes, preset index: 11
[14:46:34.201537] [I] FeatureProvider_Dx12::ChangeFeature changing backend to dlss
[14:46:35.213770] [I] FeatureProvider_Dx12::ChangeFeature Creating new dlss upscaler
[14:46:35.213897] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0
[14:46:35.230498] [I] DLSSFeatureDx12::Init Creating DLSS feature
[14:46:35.230516] [D] DLSSFeature::ProcessInitParams Restoring Preset_DLAA 0
[14:46:35.230523] [D] DLSSFeature::ProcessInitParams Restoring Preset_UltraQuality 2147483659
[14:46:35.230530] [D] DLSSFeature::ProcessInitParams Restoring Preset_Quality 0
[14:46:35.230537] [D] DLSSFeature::ProcessInitParams Restoring Preset_Balanced 0
[14:46:35.230544] [D] DLSSFeature::ProcessInitParams Restoring Preset_Performance 0
[14:46:35.230551] [D] DLSSFeature::ProcessInitParams Restoring Preset_UltraPerformance 0
[14:46:35.289965] [I] DLSSFeatureDx12::Init _CreateFeature result: NVSDK_NGX_Result_Success
[14:46:35.293830] [I] FeatureProvider_Dx12::ChangeFeature init successful for dlss, upscaler changed
";
    for line in step3.lines() {
        parser.feed_line(line);
    }

    let s3 = parser.effective_state();
    assert_eq!(s3.input_api.as_deref(), Some("DLSS"));
    assert_eq!(s3.upscaler.as_deref(), Some("DLSS"));
    assert_eq!(s3.quality_preset, Some(OptiQualityPreset::Performance));
    assert_eq!(s3.dlss_preset_letter, None);

    // Step 4: Game switches in-game quality to Quality (2); NGX has now populated `InParameters`
    // with driver-resolved bit-31 defaults (K/M/L), logged for the first time via `Original Preset_*`.
    let step4 = "\
[14:46:38.012218] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 4
[14:47:21.747005] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000001
[14:47:21.747016] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler
[14:47:21.747182] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2
[14:47:21.747238] [I] DLSSFeatureDx12::Init Creating DLSS feature
[14:47:21.747252] [D] DLSSFeature::ProcessInitParams Render Size: 1706x960, Target Size: 2560x1440, Display Size: 2560x1440
[14:47:21.747265] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 2147483659
[14:47:21.747277] [D] DLSSFeature::ProcessInitParams Original Preset_UltraQuality 2147483659
[14:47:21.747288] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659
[14:47:21.747297] [D] DLSSFeature::ProcessInitParams Original Preset_Balanced 2147483659
[14:47:21.747307] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 2147483661
[14:47:21.747318] [D] DLSSFeature::ProcessInitParams Original Preset_UltraPerformance 2147483660
[14:47:21.798179] [I] DLSSFeatureDx12::Init _CreateFeature result: NVSDK_NGX_Result_Success
[14:47:21.832650] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000000
";
    for line in step4.lines() {
        parser.feed_line(line);
    }

    let s4 = parser.effective_state();
    assert_eq!(s4.input_api.as_deref(), Some("DLSS"));
    assert_eq!(s4.upscaler.as_deref(), Some("DLSS"));
    assert_eq!(s4.quality_preset, Some(OptiQualityPreset::Quality));
    assert_eq!(s4.render_resolution, Some((1706, 960)));
    assert_eq!(s4.dlss_preset_letter.as_deref(), Some("K"));

    // Step 5: Game switches back to Performance (0) -> Preset M.
    let step5 = "\
[14:47:33.948587] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000002
[14:47:33.948597] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler
[14:47:33.948720] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0
[14:47:33.948748] [D] DLSSFeature::ProcessInitParams Render Size: 1280x720, Target Size: 2560x1440, Display Size: 2560x1440
[14:47:33.948796] [D] DLSSFeature::ProcessInitParams Original Preset_DLAA 2147483659
[14:47:33.948807] [D] DLSSFeature::ProcessInitParams Original Preset_UltraQuality 2147483659
[14:47:33.948816] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659
[14:47:33.948824] [D] DLSSFeature::ProcessInitParams Original Preset_Balanced 2147483659
[14:47:33.948831] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 2147483661
[14:47:33.948838] [D] DLSSFeature::ProcessInitParams Original Preset_UltraPerformance 2147483660
[14:47:34.019668] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000001
";
    for line in step5.lines() {
        parser.feed_line(line);
    }

    let s5 = parser.effective_state();
    assert_eq!(s5.input_api.as_deref(), Some("DLSS"));
    assert_eq!(s5.upscaler.as_deref(), Some("DLSS"));
    assert_eq!(s5.quality_preset, Some(OptiQualityPreset::Performance));
    assert_eq!(s5.dlss_preset_letter.as_deref(), Some("M"));
    assert_eq!(
        s5.format_label(Some((2560, 1440))).as_deref(),
        Some("DLSS M · Performance · 720p → 1440p")
    );

    // Step 6: Once `Original Preset_Performance 2147483661` (M) has been observed in the session,
    // toggling RenderPresetOverride ON (even if fresh params log `Original Preset_Performance 0`)
    // and then turning it back OFF (`Restoring Preset_Performance 0`) MUST preserve Preset M!
    let step6 = "\
[14:47:40.000000] [I] FeatureProvider_Dx12::ChangeFeature changing backend to dlss
[14:47:40.000100] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0
[14:47:40.000200] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 0
[14:47:40.000300] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 11
[14:47:40.000400] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:
[14:47:40.000500] [D] DLSSFeature::ProcessInitParams Preset_Performance 11
";
    for line in step6.lines() {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("K")
    );

    let step6_off = "\
[14:47:41.000000] [I] FeatureProvider_Dx12::ChangeFeature changing backend to dlss
[14:47:41.000100] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0
[14:47:41.000200] [D] DLSSFeature::ProcessInitParams Restoring Preset_Performance 0
";
    for line in step6_off.lines() {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("M"),
        "Original Preset_Performance 0 during override-ON init must not wipe previously learned Preset M"
    );

    // Shutdown: releasing active upscaler handle 1000002 clears upscaler info cleanly.
    parser.feed_line("[14:48:48.469361] [D] hk_xessDestroyContext hContext: 13370001");
    parser.feed_line(
        "[14:48:48.825462] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000002",
    );
    assert!(!parser.effective_state().has_upscaler_info());
}

#[test]
fn dlss_and_dlssd_preset_overrides_transition_cleanly_without_stale_leakage() {
    use upscale_compare::optiscaler::OptiScalerLogParser;

    let mut parser = OptiScalerLogParser::new();

    // 1. Seed DLSS with game defaults: Quality=K (11), Performance=J (10).
    for line in [
        "[10:00:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000",
        "[10:00:00.000100] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[10:00:00.000200] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2",
        "[10:00:00.000300] [D] DLSSFeature::ProcessInitParams Original Preset_Quality 2147483659",
        "[10:00:00.000400] [D] DLSSFeature::ProcessInitParams Original Preset_Performance 2147483658",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("K")
    );

    // 2. Enable override with RenderPresetForAll: 13 (M).
    for line in [
        "[10:00:01.000000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 13",
        "[10:00:01.000100] [D] DLSSFeature::ProcessInitParams RenderPresetQuality: 0",
        "[10:00:01.000200] [D] DLSSFeature::ProcessInitParams RenderPresetPerformance: 0",
        "[10:00:01.000300] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:",
        "[10:00:01.000400] [D] DLSSFeature::ProcessInitParams Preset_Quality 13",
        "[10:00:01.000500] [D] DLSSFeature::ProcessInitParams Preset_Performance 13",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("M")
    );

    // 3. Second consecutive override init (no `Original Preset_*` logged because
    //    `dlssPresetsOverridenByOpti` is already true): switch from RenderPresetForAll=13 to
    //    RenderPresetForAll=0 + per-quality Quality=12 (L), Performance=0 (auto -> falls back to J).
    for line in [
        "[10:00:02.000000] [D] DLSSFeature::ProcessInitParams RenderPresetForAll: 0",
        "[10:00:02.000100] [D] DLSSFeature::ProcessInitParams RenderPresetQuality: 12",
        "[10:00:02.000200] [D] DLSSFeature::ProcessInitParams RenderPresetPerformance: 0",
        "[10:00:02.000300] [D] DLSSFeature::ProcessInitParams Preset override active, config overrides:",
        "[10:00:02.000400] [D] DLSSFeature::ProcessInitParams Preset_Quality 12",
        "[10:00:02.000500] [D] DLSSFeature::ProcessInitParams Preset_Performance 0",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("L")
    );

    // Switch quality to Performance while still in per-quality override mode -> must fall back
    // to original Performance preset J (NOT stale M from the previous RenderPresetForAll!).
    parser.feed_line(
        "[10:00:02.500000] [I] IFeature::SetInitParameters Render Resolution: 1280x720, Display Resolution 2560x1440, Quality: 0",
    );
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("J")
    );

    // 4. Switch to FSR 3.1 -> no DLSS preset leaks; switch to DLSSD (Ray Reconstruction) which
    //    only logs `Preset override active` + `Preset_*` (never `RenderPresetForAll:`).
    for line in [
        "[10:00:03.000000] [I] FeatureProvider_Dx12::ChangeFeature changing backend to fsr31",
        "[10:00:03.000100] [I] FeatureProvider_Dx12::ChangeFeature init successful for fsr31, upscaler changed",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().upscaler.as_deref(),
        Some("FSR 3.1")
    );
    assert_eq!(parser.effective_state().dlss_preset_letter, None);

    for line in [
        "[10:00:04.000000] [I] NVSDK_NGX_D3D12_CreateFeature Creating new DLSSD feature for Ray Reconstruction",
        "[10:00:04.000100] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2",
        "[10:00:04.000200] [D] DLSSDFeature::ProcessInitParams Original Preset_Quality 2147483659",
        "[10:00:04.000300] [D] DLSSDFeature::ProcessInitParams Preset override active, config overrides:",
        "[10:00:04.000400] [D] DLSSDFeature::ProcessInitParams Preset_Quality 13",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(parser.effective_state().upscaler.as_deref(), Some("DLSSD"));
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("M")
    );

    // Second DLSSD override clears Quality back to 0 (auto) -> falls back to DLSSD original K.
    for line in [
        "[10:00:05.000000] [D] DLSSDFeature::ProcessInitParams Preset override active, config overrides:",
        "[10:00:05.000100] [D] DLSSDFeature::ProcessInitParams Preset_Quality 0",
    ] {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.effective_state().dlss_preset_letter.as_deref(),
        Some("K")
    );
}

#[test]
fn input_api_state_machine_ignores_probes_skipped_fsr_dispatches_and_native_releases_and_preserves_xess_recreate(
) {
    use upscale_compare::optiscaler::OptiScalerLogParser;

    // 1. At LogLevel=1, startup XeSS context probe AND an unused FfxApi context creation must NOT
    //    hijack a direct DLSS `CreateFeature` (which is outside `CreateDLSSContext`).
    let mut p1 = OptiScalerLogParser::new();
    for line in [
        "[11:00:00.000000] [D] hk_xessD3D12CreateContext ",
        "[11:00:00.000100] [D] hk_xessD3D12Init ",
        "[11:00:00.000200] [I] ffxCreateContext_Dx12 context created: 7FF100",
        "[11:00:01.000000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000",
        "[11:00:01.000100] [I] NVSDK_NGX_D3D12_CreateFeature Creating new xess upscaler",
        "[11:00:01.000200] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2",
    ] {
        p1.feed_line(line);
    }
    assert_eq!(p1.effective_state().input_api.as_deref(), Some("DLSS"));
    assert_eq!(p1.effective_state().upscaler.as_deref(), Some("XeSS"));

    // 2. Skipped FSR 2 dispatch (`UseFsr2Inputs not enabled, skipping`) must NOT overwrite
    //    `input_api` to "FSR 2" and must NOT reset `saw_eval_log` / keep a frozen upscaler alive.
    let mut p2 = OptiScalerLogParser::new();
    for line in [
        "[11:01:00.000000] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000000",
        "[11:01:00.000100] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[11:01:00.000200] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2",
        "[11:01:00.010000] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000000, CmdList: 1234",
        // Game switches to unhooked FSR 2; OptiScaler logs entry then "not enabled, skipping".
        "[11:01:05.000000] [D] ffxFsr2ContextDispatch_Dx12 ",
        "[11:01:05.000010] [D] ffxFsr2ContextDispatch_Dx12 UseFsr2Inputs not enabled, skipping",
    ] {
        p2.feed_line(line);
    }
    assert!(
        !p2.effective_state().has_upscaler_info(),
        "skipped FSR 2 dispatch must not keep frozen DLSS upscaler alive"
    );

    // 3. Interleaved native NGX / DLSSG FG ReleaseFeature handles (< 1M or >= 2M) must NOT wipe
    //    in-flight FSR 2 `CreateDLSSContext` input attribution.
    let mut p3 = OptiScalerLogParser::new();
    for line in [
        "[11:02:00.000000] [I] ffxFsr2ContextCreate_Dx12 context created: 7FF200",
        "[11:02:00.001000] [D] ffxFsr2ContextDispatch_Dx12 ",
        "[11:02:00.001100] [D] CreateDLSSContext ",
        "[11:02:00.001200] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 3",
        "[11:02:00.001300] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 2000001",
        "[11:02:00.001400] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000001",
        "[11:02:00.001500] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[11:02:00.001600] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2",
    ] {
        p3.feed_line(line);
    }
    assert_eq!(p3.effective_state().input_api.as_deref(), Some("FSR 2"));
    assert_eq!(p3.effective_state().upscaler.as_deref(), Some("DLSS"));

    // 4. `hk_xessD3D12Execute Recreating the feature` releases and immediately recreates the NGX
    //    handle -> must preserve Input = "XeSS" at both LogLevel=1 and LogLevel=2 (without
    //    tripping `saw_eval_log` at LogLevel=2).
    let mut p4_info = OptiScalerLogParser::new();
    for line in [
        "[11:03:00.000000] [I] hk_xessD3D12Execute Recreating the feature, render resolution motion vectors: true",
        "[11:03:00.000100] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000000",
        "[11:03:00.000200] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000001",
        "[11:03:00.000300] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[11:03:00.000400] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2",
    ] {
        p4_info.feed_line(line);
    }
    assert_eq!(p4_info.effective_state().input_api.as_deref(), Some("XeSS"));
    assert_eq!(p4_info.effective_state().dlss_preset_letter, None);
    assert!(
        !p4_info.saw_eval_log(),
        "LogLevel=2 Info recreate line must not flip saw_eval_log"
    );

    let mut p4_debug = OptiScalerLogParser::new();
    for line in [
        "[11:04:00.000000] [D] hk_xessD3D12Execute ",
        "[11:04:00.000100] [I] hk_xessD3D12Execute Recreating the feature, render resolution motion vectors: true",
        "[11:04:00.000200] [I] NVSDK_NGX_D3D12_ReleaseFeature releasing feature with id 1000000",
        "[11:04:00.000300] [D] CreateDLSSContext ",
        "[11:04:00.000400] [I] NVSDK_NGX_D3D12_CreateFeature HandleId: 1000001",
        "[11:04:00.000500] [I] NVSDK_NGX_D3D12_CreateFeature Creating new dlss upscaler",
        "[11:04:00.000600] [I] IFeature::SetInitParameters Render Resolution: 1706x960, Display Resolution 2560x1440, Quality: 2",
        "[11:04:00.000700] [D] NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000001, CmdList: 1234",
    ] {
        p4_debug.feed_line(line);
    }
    assert_eq!(
        p4_debug.effective_state().input_api.as_deref(),
        Some("XeSS")
    );
    assert_eq!(p4_debug.effective_state().upscaler.as_deref(), Some("DLSS"));
}

#[test]
fn optiscaler_infers_game_title_from_linux_and_wine_proton_paths() {
    use upscale_compare::optiscaler::{infer_game_title_from_game_path, OptiScalerLogParser};
    use upscale_compare::watch_folder::resolve_watch_game_title;

    // 1. Wine/Proton Windows-style Z:\ paths and extended \\?\Z:\ paths.
    assert_eq!(
        infer_game_title_from_game_path(
            r"Z:\home\deck\.local\share\Steam\steamapps\common\Cyberpunk 2077\bin\x64"
        ),
        Some("Cyberpunk 2077".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(
            r"\\?\Z:\home\user\steamapps\common\The Witcher 3\bin\x64_dx12"
        ),
        Some("The Witcher 3".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(
            r"Z:\home\user\.var\app\com.valvesoftware.Steam\.local\share\Steam\steamapps\common\Elden Ring\Game"
        ),
        Some("Elden Ring".to_string())
    );

    // 2. Native Linux Steam, Flatpak Steam, SteamOS SD cards, Heroic, Lutris, UE Linux, and Proton prefixes.
    assert_eq!(
        infer_game_title_from_game_path(
            "/home/deck/.local/share/Steam/steamapps/common/Hogwarts Legacy/Phoenix/Binaries/Win64"
        ),
        Some("Hogwarts Legacy".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(
            "/run/media/mmcblk0p1/steamapps/common/Silent Hill 2/SHProto/Binaries/Win64"
        ),
        Some("Silent Hill 2".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path("/home/deck/Games/Heroic/Alan Wake 2"),
        Some("Alan Wake 2".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(r"Z:\home\deck\Games\Heroic\Alan Wake 2\AlanWake2.exe"),
        Some("Alan Wake 2".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path("/home/user/Games/Lutris/Control/bin/x64"),
        Some("Control".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path(
            "/home/user/.local/share/Steam/steamapps/compatdata/1091500/pfx/drive_c/Program Files/Cyberpunk 2077/bin/x64"
        ),
        Some("Cyberpunk 2077".to_string())
    );
    assert_eq!(
        infer_game_title_from_game_path("/mnt/ssd/Silent Hill 2/Binaries/Linux"),
        Some("Silent Hill 2".to_string())
    );

    // 3. Must NEVER return Linux usernames, Flatpak app IDs, Proton AppIDs, or prefix/system folders.
    assert_eq!(
        infer_game_title_from_game_path(r"Z:\home\deck\Downloads\OptiScaler\bin\x64"),
        None
    );
    assert_eq!(
        infer_game_title_from_game_path(
            "/home/deck/.local/share/Steam/steamapps/compatdata/1091500/pfx/drive_c/users/steamuser/Desktop/OptiScaler"
        ),
        None
    );
    assert_eq!(
        infer_game_title_from_game_path("/run/media/deck/bin/x64"),
        None
    );
    assert_eq!(
        infer_game_title_from_game_path("/home/user/.var/app/com.valvesoftware.Steam/OptiScaler"),
        None
    );

    // 4. Full OptiScaler.log parser extracts game title from a Proton Z:\ DllPath line.
    let proton_log = "[18:46:54.705000] [I] Setting DllPath to Z:\\home\\deck\\.local\\share\\Steam\\steamapps\\common\\Cyberpunk 2077\\bin\\x64\n";
    let mut parser = OptiScalerLogParser::new();
    for line in proton_log.lines() {
        parser.feed_line(line);
    }
    assert_eq!(
        parser.into_state().game_name.as_deref(),
        Some("Cyberpunk 2077")
    );

    // 5. Linux capture roots (MangoHud / Screenshots) infer flat game folder titles cleanly.
    let mangohud_game = PathBuf::from("/home/deck/Pictures/MangoHud/Cyberpunk 2077");
    let shot = mangohud_game.join("shot_001.png");
    assert_eq!(
        resolve_watch_game_title(&mangohud_game, &shot, None, None),
        Some("Cyberpunk 2077".to_string())
    );
}
