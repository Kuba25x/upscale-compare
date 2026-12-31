use upscale_compare::geometry::{
    comparison_geometry, interpolate_divider, origin_for, pan_by, panel_size_for,
    physical_image_transform, scale_for, source_pixel_at_physical_coord, zoom_at,
};
use upscale_compare::model::{AlignmentMode, CompareMode, Point, Size, View, ZOOM_PRESETS};

const PANEL: Size = Size::new(1000.0, 600.0);
const IMAGE_2K: Size = Size::new(2000.0, 1000.0);

#[test]
fn fit_mode_scales_without_cropping_or_stretching() {
    let fit = View {
        zoom: None,
        center: Point::new(1000.0, 500.0),
    };
    assert_eq!(scale_for(fit, PANEL, IMAGE_2K, 1.0), 0.5);
    assert_eq!(
        origin_for(fit, PANEL, 0.5, 1.0, Point::ZERO),
        Point::new(0.0, 50.0)
    );
}

#[test]
fn hundred_percent_zoom_maps_one_source_pixel_to_one_physical_pixel_across_windows_dpis() {
    let view = View {
        zoom: Some(1.0),
        center: Point::new(640.37, 360.82),
    };
    let panel_pos = Point::new(9.0, 77.0);

    for dpr in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
        let scale = scale_for(view, PANEL, IMAGE_2K, dpr);
        assert!(
            (scale * dpr - 1.0).abs() < 1e-12,
            "scale * dpr must equal 1.0 at DPR {dpr}"
        );

        let transform = physical_image_transform(view, PANEL, scale, dpr, panel_pos, 1.0);
        assert_eq!(transform.phys_scale, 1.0);
        assert!(transform.nearest);
        // Origin must snap to an exact integer physical pixel.
        assert_eq!(transform.origin_phys.x.fract(), 0.0);
        assert_eq!(transform.origin_phys.y.fract(), 0.0);

        // Consecutive physical pixel centers must map to exact consecutive source texel centers.
        let base_px = transform.origin_phys.x;
        let base_py = transform.origin_phys.y;
        let s0 =
            source_pixel_at_physical_coord(Point::new(base_px + 0.5, base_py + 0.5), transform);
        let s1 =
            source_pixel_at_physical_coord(Point::new(base_px + 1.5, base_py + 1.5), transform);
        let s100 =
            source_pixel_at_physical_coord(Point::new(base_px + 100.5, base_py + 50.5), transform);

        assert!((s0.x - 0.5).abs() < 1e-12);
        assert!((s0.y - 0.5).abs() < 1e-12);
        assert!((s1.x - 1.5).abs() < 1e-12);
        assert!((s1.y - 1.5).abs() < 1e-12);
        assert!((s100.x - 100.5).abs() < 1e-12);
        assert!((s100.y - 50.5).abs() < 1e-12);
    }
}

#[test]
fn integer_zoom_presets_produce_exact_crisp_blocks_at_high_dpi() {
    assert_eq!(ZOOM_PRESETS, [1.0, 2.0, 4.0]);
    let panel_pos = Point::new(11.0, 77.0);

    for &preset in &ZOOM_PRESETS {
        for dpr in [1.0, 1.25, 1.5, 2.0] {
            let view = View {
                zoom: Some(preset),
                center: Point::new(1920.25, 1080.75),
            };
            let scale = scale_for(view, PANEL, Size::new(3840.0, 2160.0), dpr);
            let transform = physical_image_transform(view, PANEL, scale, dpr, panel_pos, 1.0);
            assert_eq!(transform.phys_scale, preset);
            assert!(transform.nearest);
            assert_eq!(transform.origin_phys.x.fract(), 0.0);
            assert_eq!(transform.origin_phys.y.fract(), 0.0);

            // All `preset` physical pixels belonging to source texel 0 must floor to texel 0.
            let n = preset as i32;
            for step in 0..n {
                let frag = Point::new(
                    transform.origin_phys.x + step as f64 + 0.5,
                    transform.origin_phys.y + step as f64 + 0.5,
                );
                let src = source_pixel_at_physical_coord(frag, transform);
                assert_eq!(src.x.floor() as i32, 0);
                assert_eq!(src.y.floor() as i32, 0);
            }
            // The next physical pixel must land squarely in source texel 1.
            let next_frag = Point::new(
                transform.origin_phys.x + preset + 0.5,
                transform.origin_phys.y + preset + 0.5,
            );
            let next_src = source_pixel_at_physical_coord(next_frag, transform);
            assert_eq!(next_src.x.floor() as i32, 1);
            assert_eq!(next_src.y.floor() as i32, 1);
        }
    }
}

#[test]
fn snaps_to_global_display_grid_with_fractional_physical_panel_offset() {
    let position = Point::new(9.0, 77.0);
    let view = View {
        zoom: Some(1.0),
        center: Point::new(320.0, 240.0),
    };
    let result = origin_for(view, Size::new(631.0, 651.0), 0.8, 1.25, position);
    let phys_x = (result.x + position.x) * 1.25;
    let phys_y = (result.y + position.y) * 1.25;
    assert!((phys_x - phys_x.round()).abs() < 1e-10);
    assert!((phys_y - phys_y.round()).abs() < 1e-10);
}

#[test]
fn zoom_at_keeps_cursor_source_point_fixed() {
    let fit = View {
        zoom: None,
        center: Point::new(1000.0, 500.0),
    };
    let offset = Point::new(170.0, -120.0);
    let next = zoom_at(fit, 0.5, 2.0, offset, 2.0, None, Point::ZERO);
    assert_eq!(next.zoom, Some(2.0));
    assert!((next.center.x + offset.x / 1.0 - (fit.center.x + offset.x / 0.5)).abs() < 1e-10);
    assert!((next.center.y + offset.y / 1.0 - (fit.center.y + offset.y / 0.5)).abs() < 1e-10);
}

#[test]
fn zoom_at_clamps_extreme_values() {
    let fit = View {
        zoom: None,
        center: Point::new(1000.0, 500.0),
    };
    assert_eq!(
        zoom_at(fit, 0.5, 100.0, Point::ZERO, 1.0, None, Point::ZERO).zoom,
        Some(16.0)
    );
    assert_eq!(
        zoom_at(fit, 0.5, 0.0, Point::ZERO, 1.0, None, Point::ZERO).zoom,
        Some(0.025)
    );
}

#[test]
fn pan_by_moves_by_source_distance() {
    let view = View {
        zoom: None,
        center: Point::new(1000.0, 500.0),
    };
    let moved = pan_by(view, Point::new(20.0, -40.0), 0.5);
    assert_eq!(moved.center, Point::new(960.0, 580.0));
}

#[test]
fn comparison_geometry_alignment_modes_and_reciprocity() {
    let a = Size::new(1200.0, 600.0);
    let b = Size::new(800.0, 1200.0);

    let orig = comparison_geometry(a, b, AlignmentMode::Original);
    assert_eq!(orig.relative_scale, 1.0);
    assert_eq!(orig.aligned_b, Size::new(800.0, 1200.0));
    assert_eq!(orig.bounds, Size::new(1200.0, 1200.0));

    let width = comparison_geometry(a, b, AlignmentMode::Width);
    assert_eq!(width.relative_scale, 1.5);
    assert_eq!(width.aligned_b, Size::new(1200.0, 1800.0));
    assert_eq!(width.bounds, Size::new(1200.0, 1800.0));
    let width_swapped = comparison_geometry(b, a, AlignmentMode::Width);
    assert!((width_swapped.relative_scale - 1.0 / 1.5).abs() < 1e-12);

    let height = comparison_geometry(a, b, AlignmentMode::Height);
    assert_eq!(height.relative_scale, 0.5);
    assert_eq!(height.aligned_b, Size::new(400.0, 600.0));
    assert_eq!(height.bounds, Size::new(1200.0, 600.0));
    let height_swapped = comparison_geometry(b, a, AlignmentMode::Height);
    assert!((height_swapped.relative_scale - 2.0).abs() < 1e-12);
}

#[test]
fn per_layer_nearest_avoids_aliasing_when_b_is_downscaled_below_100_percent() {
    let view = View {
        zoom: Some(1.0),
        center: Point::new(960.0, 540.0),
    };
    let scale = scale_for(view, PANEL, Size::new(1920.0, 1080.0), 1.25);
    // Image A is 1080p (phys_scale = 1.0 -> nearest), Image B is 4K matched to A's width (phys_scale = 0.5 -> linear).
    let tx_a = physical_image_transform(view, PANEL, scale, 1.25, Point::ZERO, 1.0);
    let tx_b = physical_image_transform(view, PANEL, scale, 1.25, Point::ZERO, 0.5);
    assert!(tx_a.nearest);
    assert!(!tx_b.nearest);

    // At 200% zoom, Image B reaches 1:1 physical pixels -> nearest activates for both.
    let view_200 = View {
        zoom: Some(2.0),
        center: view.center,
    };
    let scale_200 = scale_for(view_200, PANEL, Size::new(1920.0, 1080.0), 1.25);
    let tx_b_200 = physical_image_transform(view_200, PANEL, scale_200, 1.25, Point::ZERO, 0.5);
    assert_eq!(tx_b_200.phys_scale, 1.0);
    assert!(tx_b_200.nearest);
}

#[test]
fn side_by_side_panel_accounts_for_1px_center_seam() {
    let stage = Size::new(1001.0, 600.0);
    assert_eq!(
        panel_size_for(stage, CompareMode::Split),
        Size::new(1001.0, 600.0)
    );
    assert_eq!(
        panel_size_for(stage, CompareMode::Side),
        Size::new(500.0, 600.0)
    );
}

#[test]
fn divider_interpolation_preserves_off_center_grab_and_reaches_edges() {
    let grab = 0.55;
    let initial_split = 0.50;
    // No jump at initial grab position.
    assert!((interpolate_divider(grab, grab, initial_split) - initial_split).abs() < 1e-12);
    // Reaches exact 0.0 and 1.0 at stage boundaries.
    assert_eq!(interpolate_divider(0.0, grab, initial_split), 0.0);
    assert_eq!(interpolate_divider(1.0, grab, initial_split), 1.0);
    // Monotonically increases from 0 -> grab -> 1.
    let mid_left = interpolate_divider(0.275, grab, initial_split);
    assert!((mid_left - 0.25).abs() < 1e-12);
    let mid_right = interpolate_divider(0.775, grab, initial_split);
    assert!((mid_right - 0.75).abs() < 1e-12);
}

#[test]
fn wgsl_image_shader_parses_validates_and_translates_to_hlsl_for_dx12() {
    let module = naga::front::wgsl::parse_str(upscale_compare::renderer::IMAGE_SHADER_WGSL)
        .expect("WGSL shader must parse cleanly");
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    let module_info = validator
        .validate(&module)
        .expect("WGSL shader must pass full naga validation");

    // Verify HLSL Shader Model 5.0 codegen (used by wgpu's DX12 FXC backend on Windows).
    let mut hlsl_output = String::new();
    let options = naga::back::hlsl::Options {
        shader_model: naga::back::hlsl::ShaderModel::V5_0,
        ..Default::default()
    };
    let pipeline_options = naga::back::hlsl::PipelineOptions::default();
    let mut writer = naga::back::hlsl::Writer::new(&mut hlsl_output, &options, &pipeline_options);
    writer
        .write(&module, &module_info, None)
        .expect("WGSL shader must translate cleanly to HLSL SM 5.0 for DX12");
    assert!(hlsl_output.contains("vs_main"));
    assert!(hlsl_output.contains("fs_main"));
}

#[test]
fn wgpu_presentation_config_selects_low_latency_dx12_mailbox_on_windows() {
    use eframe::wgpu;
    use upscale_compare::renderer::{
        build_wgpu_presentation_fallbacks, build_wgpu_presentation_fallbacks_with_dx12,
        select_wgpu_presentation_config,
    };

    let win_default = select_wgpu_presentation_config(true, None);
    assert_eq!(win_default.backends, wgpu::Backends::DX12);
    assert_eq!(
        win_default.dx12_swapchain_kind,
        wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual
    );
    assert!(win_default.transparent_backbuffer);
    assert_eq!(win_default.present_mode, wgpu::PresentMode::Mailbox);
    assert_eq!(win_default.desired_maximum_frame_latency, Some(2));

    // Windows startup fallback chain:
    // DX12 DirectComposition Mailbox (triple-buffered) -> DX12 HWND AutoVsync -> Vulkan/GL AutoVsync.
    let win_chain = build_wgpu_presentation_fallbacks(true, None);
    assert_eq!(win_chain.len(), 3);
    assert_eq!(win_chain[0].backends, wgpu::Backends::DX12);
    assert_eq!(
        win_chain[0].dx12_swapchain_kind,
        wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual
    );
    assert!(win_chain[0].transparent_backbuffer);
    assert_eq!(win_chain[0].present_mode, wgpu::PresentMode::Mailbox);
    assert_eq!(win_chain[0].desired_maximum_frame_latency, Some(2));

    assert_eq!(win_chain[1].backends, wgpu::Backends::DX12);
    assert_eq!(
        win_chain[1].dx12_swapchain_kind,
        wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd
    );
    assert!(!win_chain[1].transparent_backbuffer);
    assert_eq!(win_chain[1].present_mode, wgpu::PresentMode::AutoVsync);
    assert_eq!(win_chain[1].desired_maximum_frame_latency, Some(2));

    assert_eq!(
        win_chain[2].backends,
        wgpu::Backends::VULKAN | wgpu::Backends::GL
    );
    assert_eq!(
        win_chain[2].dx12_swapchain_kind,
        wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd
    );
    assert!(!win_chain[2].transparent_backbuffer);
    assert_eq!(win_chain[2].present_mode, wgpu::PresentMode::AutoVsync);
    assert_eq!(win_chain[2].desired_maximum_frame_latency, Some(2));

    // Explicit WGPU_DX12_PRESENTATION_SYSTEM=Hwnd override keeps opaque HWND swapchain on primary.
    let win_hwnd_override = build_wgpu_presentation_fallbacks_with_dx12(
        true,
        None,
        Some(wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd),
    );
    assert_eq!(win_hwnd_override.len(), 3);
    assert_eq!(
        win_hwnd_override[0].dx12_swapchain_kind,
        wgpu::wgt::Dx12SwapchainKind::DxgiFromHwnd
    );
    assert!(!win_hwnd_override[0].transparent_backbuffer);
    assert_eq!(
        win_hwnd_override[0].present_mode,
        wgpu::PresentMode::Mailbox
    );

    // Manual WGPU_BACKEND override tries the requested backend first, then falls back safely.
    let win_vulkan_chain = build_wgpu_presentation_fallbacks(true, Some(wgpu::Backends::VULKAN));
    assert_eq!(win_vulkan_chain.len(), 2);
    assert_eq!(win_vulkan_chain[0].backends, wgpu::Backends::VULKAN);
    assert!(!win_vulkan_chain[0].transparent_backbuffer);
    assert_eq!(
        win_vulkan_chain[0].present_mode,
        wgpu::PresentMode::AutoVsync
    );
    assert_eq!(win_vulkan_chain[0].desired_maximum_frame_latency, Some(1));
    assert_eq!(
        win_vulkan_chain[1].backends,
        wgpu::Backends::PRIMARY | wgpu::Backends::GL
    );
    assert!(!win_vulkan_chain[1].transparent_backbuffer);

    let non_win = select_wgpu_presentation_config(false, None);
    assert_eq!(non_win.backends, wgpu::Backends::VULKAN);
    assert!(!non_win.transparent_backbuffer);
    assert_eq!(non_win.present_mode, wgpu::PresentMode::AutoVsync);
    assert_eq!(non_win.desired_maximum_frame_latency, Some(2));

    // Linux/non-Windows startup fallback chain:
    // Vulkan AutoVsync (latency=2) -> OpenGL/GLES AutoVsync (latency=2) -> Vulkan/GL AutoVsync (latency=1).
    let non_win_chain = build_wgpu_presentation_fallbacks(false, None);
    assert_eq!(non_win_chain.len(), 3);
    assert_eq!(non_win_chain[0].backends, wgpu::Backends::VULKAN);
    assert!(!non_win_chain[0].transparent_backbuffer);
    assert_eq!(non_win_chain[0].present_mode, wgpu::PresentMode::AutoVsync);
    assert_eq!(non_win_chain[0].desired_maximum_frame_latency, Some(2));

    assert_eq!(non_win_chain[1].backends, wgpu::Backends::GL);
    assert!(!non_win_chain[1].transparent_backbuffer);
    assert_eq!(non_win_chain[1].present_mode, wgpu::PresentMode::AutoVsync);
    assert_eq!(non_win_chain[1].desired_maximum_frame_latency, Some(2));

    assert_eq!(
        non_win_chain[2].backends,
        wgpu::Backends::VULKAN | wgpu::Backends::GL
    );
    assert!(!non_win_chain[2].transparent_backbuffer);
    assert_eq!(non_win_chain[2].present_mode, wgpu::PresentMode::AutoVsync);
    assert_eq!(non_win_chain[2].desired_maximum_frame_latency, Some(1));
}

#[test]
fn app_clear_color_and_gdi_brush_match_opaque_bg_root() {
    use upscale_compare::ui::app_clear_color;
    use upscale_compare::win32_move::{rgb_to_colorref, BG_ROOT_COLORREF, BG_ROOT_RGB};

    let clear = app_clear_color();
    assert!((clear[0] - (0x10 as f32 / 255.0)).abs() < 1e-6);
    assert!((clear[1] - (0x11 as f32 / 255.0)).abs() < 1e-6);
    assert!((clear[2] - (0x14 as f32 / 255.0)).abs() < 1e-6);
    assert_eq!(
        clear[3], 1.0,
        "swapchain clear color must be strictly opaque"
    );

    // Win32 COLORREF layout is 0x00BBGGRR.
    assert_eq!(BG_ROOT_RGB, (0x10, 0x11, 0x14));
    assert_eq!(BG_ROOT_COLORREF, 0x0014_1110);
    assert_eq!(rgb_to_colorref(0x10, 0x11, 0x14), 0x0014_1110);
}

#[test]
fn win32_move_drag_filter_defers_pure_moves_but_allows_resizes_and_dpi_changes() {
    use upscale_compare::win32_move::{
        ExitSizeMoveFlush, MoveDragFilter, SIZE_MAXIMIZED_TYPE, SIZE_MINIMIZED_TYPE,
        SIZE_RESTORED_TYPE, SWP_FRAMECHANGED_FLAG, SWP_NOMOVE_FLAG, SWP_NOSIZE_FLAG,
    };

    let mut filter = MoveDragFilter::default();

    // Outside a modal size/move drag, nothing is ever deferred.
    assert!(!filter.should_defer_window_pos_changed(SWP_NOSIZE_FLAG));
    assert!(!filter.should_defer_paint());
    assert!(!filter.should_skip_paint());
    assert!(!filter.is_minimized());

    // Pure window drag: defers repeated WM_WINDOWPOSCHANGED and WM_PAINT until exit.
    filter.on_enter_size_move();
    assert!(filter.should_defer_window_pos_changed(SWP_NOSIZE_FLAG));
    assert!(filter.should_defer_paint());
    assert!(filter.should_skip_paint());
    // SWP_NOMOVE | SWP_NOSIZE (e.g. z-order only) is not a move and passes through.
    assert!(!filter.should_defer_window_pos_changed(SWP_NOSIZE_FLAG | SWP_NOMOVE_FLAG));
    assert_eq!(
        filter.on_exit_size_move(),
        ExitSizeMoveFlush {
            sync_final_position: true,
            request_repaint: true,
        }
    );
    // Subsequent events after exit pass through normally.
    assert!(!filter.should_defer_window_pos_changed(SWP_NOSIZE_FLAG));
    assert!(!filter.should_defer_paint());
    assert!(!filter.should_skip_paint());

    // Minimized state suppresses stale WM_PAINT until restored or maximized.
    filter.on_size(SIZE_MINIMIZED_TYPE);
    assert!(filter.is_minimized());
    assert!(filter.should_skip_paint());
    assert!(!filter.should_defer_paint());
    filter.on_size(SIZE_RESTORED_TYPE);
    assert!(!filter.is_minimized());
    assert!(!filter.should_skip_paint());
    filter.on_size(SIZE_MINIMIZED_TYPE);
    assert!(filter.should_skip_paint());
    filter.on_size(SIZE_MAXIMIZED_TYPE);
    assert!(!filter.is_minimized());
    assert!(!filter.should_skip_paint());

    // Live resize (WM_SIZING / missing SWP_NOSIZE): immediately bypasses deferral.
    filter.on_enter_size_move();
    filter.on_size_or_dpi_change();
    assert!(!filter.should_defer_window_pos_changed(SWP_NOSIZE_FLAG));
    assert!(!filter.should_defer_paint());
    assert_eq!(
        filter.on_exit_size_move(),
        ExitSizeMoveFlush {
            sync_final_position: false,
            request_repaint: false,
        }
    );

    // Resize detected directly via WM_WINDOWPOSCHANGED without SWP_NOSIZE also disables deferral.
    filter.on_enter_size_move();
    assert!(!filter.should_defer_window_pos_changed(0));
    assert!(!filter.should_defer_paint());
    let _ = filter.on_exit_size_move();

    // Frame/visibility changes never defer.
    filter.on_enter_size_move();
    assert!(!filter.should_defer_window_pos_changed(SWP_NOSIZE_FLAG | SWP_FRAMECHANGED_FLAG));
    assert!(!filter.should_defer_paint());
}

#[test]
fn wgsl_blur_shader_parses_validates_and_translates_to_hlsl_for_dx12() {
    let module = naga::front::wgsl::parse_str(upscale_compare::renderer::BLUR_SHADER_WGSL)
        .expect("Blur WGSL shader must parse cleanly");
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    let module_info = validator
        .validate(&module)
        .expect("Blur WGSL shader must pass full naga validation");

    let mut hlsl_output = String::new();
    let options = naga::back::hlsl::Options {
        shader_model: naga::back::hlsl::ShaderModel::V5_0,
        ..Default::default()
    };
    let pipeline_options = naga::back::hlsl::PipelineOptions::default();
    let mut writer = naga::back::hlsl::Writer::new(&mut hlsl_output, &options, &pipeline_options);
    writer
        .write(&module, &module_info, None)
        .expect("Blur WGSL shader must translate cleanly to HLSL SM 5.0 for DX12");
    assert!(hlsl_output.contains("vs_main"));
    assert!(hlsl_output.contains("fs_main"));
}

#[test]
fn modal_width_matches_desktop_css_and_clamps_to_viewport() {
    use upscale_compare::ui::compute_modal_outer_width;

    assert_eq!(compute_modal_outer_width(false, 1920.0), 520.0);
    assert_eq!(compute_modal_outer_width(true, 1920.0), 760.0);
    assert_eq!(compute_modal_outer_width(false, 480.0), 452.0);
    assert_eq!(compute_modal_outer_width(true, 700.0), 672.0);
}

#[test]
fn dropdown_menu_rect_adapts_to_long_labels_and_clamps_within_viewport() {
    use eframe::egui::{Pos2, Rect, Vec2};
    use upscale_compare::ui::compute_dropdown_menu_rect;

    let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));

    // Slot A trigger on the left with a long 480px filename -> expands past old 210px limit.
    let trigger_a = Rect::from_min_size(Pos2::new(62.0, 660.0), Vec2::new(220.0, 29.0));
    let menu_a = compute_dropdown_menu_rect(trigger_a, 480.0, 4, viewport);
    assert!(menu_a.width() >= 508.0);
    assert_eq!(menu_a.left(), trigger_a.left());
    assert!(menu_a.bottom() < trigger_a.top());
    assert!(menu_a.top() >= 6.0);

    // Slot B trigger on the right with a long 600px filename -> shifts left to stay inside viewport.
    let trigger_b = Rect::from_min_size(Pos2::new(820.0, 660.0), Vec2::new(220.0, 29.0));
    let menu_b = compute_dropdown_menu_rect(trigger_b, 600.0, 3, viewport);
    assert!(menu_b.width() >= 628.0);
    assert!(menu_b.right() <= viewport.right() - 6.0 + 1e-3);
    assert!(menu_b.left() >= viewport.left() + 6.0);

    // Pathologically long label wider than the entire viewport clamps safely with 6px margins.
    let menu_huge = compute_dropdown_menu_rect(trigger_b, 2400.0, 2, viewport);
    assert!((menu_huge.width() - (viewport.width() - 12.0)).abs() < 1e-3);
    assert!((menu_huge.left() - 6.0).abs() < 1e-3);
    assert!((menu_huge.right() - (viewport.right() - 6.0)).abs() < 1e-3);
}

#[test]
fn inline_editor_width_never_shrinks_below_displayed_label_and_fits_long_names() {
    use upscale_compare::ui::compute_inline_editor_width;

    // Short name gets comfortable 96px floor.
    let short_w = compute_inline_editor_width(36.0, 54.0, 520.0);
    assert!(short_w >= 96.0);
    assert!(short_w <= 520.0);

    // Long filename (380px) inside a 520px slot expands beyond old 260px cap so full name fits.
    let long_w = compute_inline_editor_width(380.0, 398.0, 520.0);
    assert!(long_w >= 402.0);
    assert!(long_w <= 520.0);

    // Extra-long filename wider than the slot uses the full available width (never shrinks to 260px).
    let clamped_w = compute_inline_editor_width(720.0, 460.0, 520.0);
    assert_eq!(clamped_w, 520.0);
}

#[test]
fn modal_card_hugs_tall_content_without_400px_clipping_and_has_no_cross_modal_bleed() {
    use eframe::egui::{self, Pos2, Rect, Vec2};
    use upscale_compare::ui::{configure_fonts, show_modal_card, ModalCardResponse};

    let ctx = egui::Context::default();
    configure_fonts(&ctx);

    let run_modal = |viewport: Rect,
                     key: &'static str,
                     title: &str,
                     wide: bool,
                     body_height: f32|
     -> ModalCardResponse {
        let mut last = None;
        for i in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                last = Some(show_modal_card(
                    ctx,
                    key,
                    title,
                    wide,
                    true,
                    i == 0,
                    |ui, w| {
                        ui.allocate_exact_size(Vec2::new(w, body_height), egui::Sense::hover());
                    },
                ));
            });
        }
        last.expect("modal must render")
    };

    // Help modal (~557px total) on 1280x720 must fit without clipping at egui's 400px default.
    let vp_720 = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let help = run_modal(vp_720, "help", "A closer look at every pixel", false, 460.0);
    assert!(
        help.rect.height() >= 550.0,
        "Help modal clipped unexpectedly: height={}",
        help.rect.height()
    );
    assert!(
        !help.scroll_overflow,
        "Help modal must not scroll when it fits"
    );
    assert!((help.rect.width() - 520.0).abs() <= 2.0);
    assert!((help.rect.center().y - vp_720.center().y).abs() <= 2.0);

    // Wide Metadata modal (~777px total) on 1920x1080 must fit completely without scrolling.
    let vp_1080 = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    let meta_before = run_modal(vp_1080, "metadata", "Comparison details", true, 680.0);
    assert!(
        meta_before.rect.height() >= 770.0,
        "Metadata modal clipped unexpectedly: height={}",
        meta_before.rect.height()
    );
    assert!(!meta_before.scroll_overflow);
    assert!((meta_before.rect.width() - 760.0).abs() <= 2.0);

    // Compact Privacy modal (~237px total) must hug its own compact content.
    let privacy = run_modal(vp_1080, "privacy", "Your images, your choice", false, 140.0);
    assert!(
        privacy.rect.height() <= 260.0,
        "Privacy modal stretched unexpectedly: height={}",
        privacy.rect.height()
    );
    assert!(!privacy.scroll_overflow);

    // Compact Supported formats modal must hug its own compact content without leaking height
    // into tall modals (Metadata or Help).
    let formats = run_modal(
        vp_1080,
        "supported_formats",
        "Supported formats",
        false,
        290.0,
    );
    assert!(
        formats.rect.height() >= 360.0 && formats.rect.height() <= 420.0,
        "Supported formats modal height unexpected: height={}",
        formats.rect.height()
    );
    assert!(!formats.scroll_overflow);
    assert!((formats.rect.width() - 520.0).abs() <= 2.0);

    // Re-opening Metadata and Help AFTER Privacy and Supported formats must preserve their full
    // heights with zero cross-modal bleed.
    let meta_after = run_modal(vp_1080, "metadata", "Comparison details", true, 680.0);
    assert!(
        (meta_after.rect.height() - meta_before.rect.height()).abs() <= 1.0,
        "Metadata height shrank after compact modals: before={}, after={}",
        meta_before.rect.height(),
        meta_after.rect.height()
    );
    assert!(!meta_after.scroll_overflow);

    let help_after = run_modal(vp_720, "help", "A closer look at every pixel", false, 460.0);
    assert!(
        (help_after.rect.height() - help.rect.height()).abs() <= 1.0,
        "Help height shrank after Supported formats modal: before={}, after={}",
        help.rect.height(),
        help_after.rect.height()
    );
    assert!(!help_after.scroll_overflow);

    // Watch folder setup guide modal uses standard 520px width, scrolls cleanly on a short
    // viewport, and does not bleed height back into the compact Watch folder modal.
    let watch_compact = run_modal(vp_1080, "watch_folder", "Watch folder", false, 290.0);
    assert!(!watch_compact.scroll_overflow);
    assert!((watch_compact.rect.width() - 520.0).abs() <= 2.0);

    let vp_short = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 520.0));
    let watch_guide = run_modal(
        vp_short,
        "watch_folder_guide",
        "Watch folder setup guide",
        false,
        620.0,
    );
    assert!((watch_guide.rect.width() - 520.0).abs() <= 2.0);
    assert!(watch_guide.scroll_overflow);
    assert!(watch_guide.rect.height() <= vp_short.height() - 38.0);

    let watch_after = run_modal(vp_1080, "watch_folder", "Watch folder", false, 290.0);
    assert!(
        (watch_after.rect.height() - watch_compact.rect.height()).abs() <= 1.0,
        "Watch folder height changed after guide modal: before={}, after={}",
        watch_compact.rect.height(),
        watch_after.rect.height()
    );
    assert!(!watch_after.scroll_overflow);
}

#[test]
fn watch_folder_guide_long_text_wraps_without_expanding_modal_width() {
    use eframe::egui::{self, Align, Layout, Pos2, Rect, Sense, Vec2};
    use upscale_compare::ui::{
        configure_fonts, show_modal_card_with_sections, ModalCardResponse, ModalSection,
    };

    let ctx = egui::Context::default();
    configure_fonts(&ctx);

    let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let long_text = "Unhooked in-game upscalers (such as statically linked FSR 2/3 without Pattern Matching enabled in OptiScaler) are not seen by OptiScaler. With LogLevel=1, Watch folder detects stopped frame evaluations (~2.5 s) and falls back to the plain filename with empty per-image details. With LogLevel=2, a silent switch where the game keeps the old handle alive writes no log line, so stale labels can remain until the feature is released or switched.";

    let mut last: Option<ModalCardResponse> = None;
    for _ in 0..4 {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(viewport);
        let mut resp_slot = None;
        let _ = ctx.run(raw, |ctx| {
            resp_slot = Some(show_modal_card_with_sections(
                ctx,
                "watch_folder_guide_wrap_test",
                "Watch folder setup guide",
                false,
                true,
                false,
                None,
                |section, ui, inner_w| {
                    if section == ModalSection::Body {
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        let gutter = 14.0;
                        let text_w = (inner_w - gutter).max(80.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(inner_w, 0.0),
                            Layout::left_to_right(Align::Min),
                            |ui| {
                                ui.set_width(inner_w);
                                ui.set_max_width(inner_w);
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let _ =
                                    ui.allocate_exact_size(Vec2::new(gutter, 16.0), Sense::hover());
                                ui.allocate_ui_with_layout(
                                    Vec2::new(text_w, 0.0),
                                    Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.set_width(text_w);
                                        ui.set_max_width(text_w);
                                        ui.add(egui::Label::new(long_text).wrap());
                                    },
                                );
                            },
                        );
                    }
                },
            ));
        });
        last = resp_slot;
    }

    let modal = last.expect("expected modal response");
    assert!(
        (modal.rect.width() - 520.0).abs() <= 2.0,
        "modal expanded beyond 520px: width={}",
        modal.rect.width()
    );
    assert!(
        (modal.rect.center().x - viewport.center().x).abs() <= 2.0,
        "modal not horizontally centered: center_x={}, viewport_center_x={}",
        modal.rect.center().x,
        viewport.center().x
    );
    assert!(modal.rect.left() >= viewport.left() + 16.0);
    assert!(modal.rect.right() <= viewport.right() - 16.0);
}

#[test]
fn modal_card_expands_dynamically_and_clamps_to_viewport_max_height() {
    use eframe::egui::{self, Pos2, Rect, Vec2};
    use upscale_compare::ui::{configure_fonts, show_modal_card, ModalCardResponse};

    let ctx = egui::Context::default();
    configure_fonts(&ctx);

    let run_manage = |viewport: Rect, body_height: f32| -> ModalCardResponse {
        let mut last = None;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                last = Some(show_modal_card(
                    ctx,
                    "manage_images",
                    "Your images",
                    false,
                    true,
                    false,
                    |ui, w| {
                        ui.allocate_exact_size(Vec2::new(w, body_height), egui::Sense::hover());
                    },
                ));
            });
        }
        last.expect("modal must render")
    };

    let vp_900 = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 900.0));
    let two_images = run_manage(vp_900, 200.0);
    assert!(two_images.rect.height() <= 320.0);
    assert!(!two_images.scroll_overflow);

    // Dynamically growing the same modal from 2 to 4 images must expand instead of ratcheting.
    let four_images = run_manage(vp_900, 540.0);
    assert!(
        four_images.rect.height() >= 630.0,
        "Modal ratcheted to smaller previous height: {}",
        four_images.rect.height()
    );
    assert!(!four_images.scroll_overflow);
    assert!((four_images.rect.center().y - vp_900.center().y).abs() <= 2.0);

    // On a short viewport (420px), modal must clamp to <= 380px (calc(100dvh - 40px)) and scroll.
    let vp_short = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 420.0));
    let clamped = run_manage(vp_short, 540.0);
    assert!(
        clamped.rect.height() <= 382.0,
        "Modal exceeded calc(100dvh - 40px): {}",
        clamped.rect.height()
    );
    assert!(
        clamped.scroll_overflow,
        "Modal must scroll when content exceeds viewport max-height"
    );

    // Expanding the viewport back to 900px restores full unclipped height without scrolling.
    let restored = run_manage(vp_900, 540.0);
    assert!(restored.rect.height() >= 630.0);
    assert!(!restored.scroll_overflow);
}

#[test]
fn modal_card_opens_and_switches_instantly_in_single_frame_with_full_opacity() {
    use eframe::egui::{self, Color32, Pos2, Rect, Shape, Vec2};
    use upscale_compare::ui::{configure_fonts, configure_visuals, show_modal_card};

    let ctx = egui::Context::default();
    configure_fonts(&ctx);
    configure_visuals(&ctx);

    let vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let bg_modal = Color32::from_rgb(0x1a, 0x1c, 0x22);

    let has_opaque_modal_fill = |shapes: &[egui::epaint::ClippedShape]| -> bool {
        fn visit(shape: &Shape, target: Color32) -> bool {
            match shape {
                Shape::Rect(r) => r.fill == target,
                Shape::Vec(v) => v.iter().any(|s| visit(s, target)),
                _ => false,
            }
        }
        shapes.iter().any(|cs| visit(&cs.shape, bg_modal))
    };

    // 1) First-ever open of Help modal must complete sizing + centered opaque render in ONE frame.
    let mut help_resp = None;
    let first_open = ctx.run(
        egui::RawInput {
            screen_rect: Some(vp),
            time: Some(0.0),
            ..Default::default()
        },
        |ctx| {
            help_resp = Some(show_modal_card(
                ctx,
                "help",
                "A closer look at every pixel",
                false,
                true,
                true,
                |ui, w| {
                    ui.allocate_exact_size(Vec2::new(w, 460.0), egui::Sense::hover());
                },
            ));
        },
    );
    let help = help_resp.expect("Help modal must render");
    assert!(
        !first_open.platform_output.requested_discard(),
        "First-open modal must settle within max_passes in a single frame"
    );
    assert!(help.rect.height() >= 550.0);
    assert!(!help.scroll_overflow);
    assert!((help.rect.center().y - vp.center().y).abs() <= 2.0);
    assert!(
        has_opaque_modal_fill(&first_open.shapes),
        "Modal must render at 100% opacity on frame 1 (no fade-in)"
    );

    // 2) Switching directly from Help -> never-before-opened Privacy (Pass 1 switch, Pass 2 size,
    //    Pass 3 final centered render) must settle completely inside ONE presented frame.
    let mut active = "help";
    let mut switched = false;
    let mut switch_resp = None;
    let direct_switch = ctx.run(
        egui::RawInput {
            screen_rect: Some(vp),
            time: Some(0.016),
            ..Default::default()
        },
        |ctx| {
            let before = active;
            let (title, body_h) = if active == "help" {
                ("A closer look at every pixel", 460.0)
            } else {
                ("Your images, your choice", 140.0)
            };
            switch_resp = Some(show_modal_card(
                ctx,
                active,
                title,
                false,
                true,
                false,
                |ui, w| {
                    ui.allocate_exact_size(Vec2::new(w, body_h), egui::Sense::hover());
                    if active == "help" && !switched {
                        switched = true;
                        active = "privacy";
                    }
                },
            ));
            if active != before {
                ctx.request_discard("modal state transition");
            }
        },
    );
    let privacy = switch_resp.expect("Privacy modal must render");
    assert_eq!(active, "privacy");
    assert_eq!(direct_switch.platform_output.num_completed_passes, 3);
    assert!(
        !direct_switch.platform_output.requested_discard(),
        "Direct switch to never-opened modal must settle in 1 frame via 3 passes"
    );
    assert!(privacy.rect.height() <= 260.0);
    assert!(!privacy.scroll_overflow);
    assert!((privacy.rect.center().y - vp.center().y).abs() <= 2.0);
    assert!(
        has_opaque_modal_fill(&direct_switch.shapes),
        "Switched modal must render at 100% opacity immediately"
    );

    // 3) Re-opening a previously sized modal settles in 1 single pass at 100% opacity.
    let mut reopen_resp = None;
    let reopen = ctx.run(
        egui::RawInput {
            screen_rect: Some(vp),
            time: Some(0.032),
            ..Default::default()
        },
        |ctx| {
            reopen_resp = Some(show_modal_card(
                ctx,
                "help",
                "A closer look at every pixel",
                false,
                true,
                true,
                |ui, w| {
                    ui.allocate_exact_size(Vec2::new(w, 460.0), egui::Sense::hover());
                },
            ));
        },
    );
    assert_eq!(reopen.platform_output.num_completed_passes, 1);
    assert!(has_opaque_modal_fill(&reopen.shapes));
    assert!((reopen_resp.unwrap().rect.height() - help.rect.height()).abs() <= 1.0);
}

#[test]
fn pan_cursor_transitions_resync_only_across_default_boundary() {
    use upscale_compare::win32_move::PanCursor;

    assert_eq!(PanCursor::from_u8(0), PanCursor::Default);
    assert_eq!(PanCursor::from_u8(1), PanCursor::Grab);
    assert_eq!(PanCursor::from_u8(2), PanCursor::Grabbing);
    assert_eq!(PanCursor::from_u8(255), PanCursor::Default);

    // Entering or leaving custom hand cursors crosses the winit cursor boundary -> resync.
    assert!(PanCursor::needs_setcursor_resync(
        PanCursor::Default,
        PanCursor::Grab
    ));
    assert!(PanCursor::needs_setcursor_resync(
        PanCursor::Grab,
        PanCursor::Default
    ));
    assert!(PanCursor::needs_setcursor_resync(
        PanCursor::Default,
        PanCursor::Grabbing
    ));
    assert!(PanCursor::needs_setcursor_resync(
        PanCursor::Grabbing,
        PanCursor::Default
    ));

    // Pressing/releasing directly between Grab and Grabbing swaps HCURSOR immediately without resync.
    assert!(!PanCursor::needs_setcursor_resync(
        PanCursor::Grab,
        PanCursor::Grabbing
    ));
    assert!(!PanCursor::needs_setcursor_resync(
        PanCursor::Grabbing,
        PanCursor::Grab
    ));

    // No-op transitions never resync.
    assert!(!PanCursor::needs_setcursor_resync(
        PanCursor::Default,
        PanCursor::Default
    ));
    assert!(!PanCursor::needs_setcursor_resync(
        PanCursor::Grab,
        PanCursor::Grab
    ));
    assert!(!PanCursor::needs_setcursor_resync(
        PanCursor::Grabbing,
        PanCursor::Grabbing
    ));
}

#[test]
fn split_divider_line_shadow_is_strictly_symmetrical_and_feathered_across_positions_and_dpis() {
    use eframe::egui::{self, Pos2, Rect, Vec2};
    use upscale_compare::ui::{build_divider_line_mesh, compute_divider_line_layout};

    let stage = Rect::from_min_size(Pos2::new(10.0, 53.0), Vec2::new(1260.0, 620.0));
    let handle_radius = 20.0f32;

    for &ppp in &[1.0f32, 1.25, 1.5, 1.75, 2.0] {
        // Sweep across many fractional subpixel phases to verify zero 1px/2px flip wobble.
        for step in 0..25 {
            let split_x = 500.0 + step as f32 * 0.073;
            let layout = compute_divider_line_layout(split_x, stage.left(), stage.right(), ppp);

            assert_eq!(layout.line_width_px, (1.0 * ppp).round().max(1.0) as i32);
            assert!(
                layout.shadow_alphas.len() >= 3,
                "Shadow must feather across multiple physical pixels at ppp={ppp}"
            );
            // Must be subtle (matching CSS `0 0 2px #0009`), never the heavy 0x55 (85) flat bar.
            assert!(
                layout.shadow_alphas[0] <= 50,
                "Peak divider shadow alpha too heavy at ppp={ppp}: {}",
                layout.shadow_alphas[0]
            );
            assert!(
                *layout.shadow_alphas.last().unwrap() <= 5,
                "Outer divider shadow must feather gently toward zero"
            );
            for pair in layout.shadow_alphas.windows(2) {
                assert!(
                    pair[0] > pair[1],
                    "Divider shadow alpha must decrease monotonically: {:?}",
                    layout.shadow_alphas
                );
            }

            let hc = Pos2::new(layout.line_center_x, stage.center().y);
            let mesh = build_divider_line_mesh(stage, hc, handle_radius, &layout, ppp);
            assert_eq!(mesh.vertices.len() % 4, 0);
            assert_eq!(mesh.indices.len(), (mesh.vertices.len() / 4) * 6);

            // Extract every quad and verify each left shadow strip has an exact mirror on the right.
            let mut left_strips: Vec<(i32, i32, u8, f32)> = Vec::new();
            let mut right_strips: Vec<(i32, i32, u8, f32)> = Vec::new();
            for quad in mesh.vertices.chunks_exact(4) {
                let x0_px = (quad[0].pos.x * ppp).round() as i32;
                let x1_px = (quad[1].pos.x * ppp).round() as i32;
                let col = quad[0].color;
                assert_eq!(quad[0].uv, egui::epaint::WHITE_UV);

                if col.r() == 0 && col.g() == 0 && col.b() == 0 {
                    assert_eq!(
                        x1_px - x0_px,
                        1,
                        "Each shadow strip must span exactly 1 physical pixel"
                    );
                    let h = quad[2].pos.y - quad[0].pos.y;
                    if x1_px <= layout.line_left_px {
                        let dist_k = layout.line_left_px - x0_px;
                        left_strips.push((
                            dist_k,
                            if quad[0].pos.y < hc.y { 0 } else { 1 },
                            col.a(),
                            h,
                        ));
                    } else {
                        assert!(x0_px >= layout.line_right_px);
                        let dist_k = x1_px - layout.line_right_px;
                        right_strips.push((
                            dist_k,
                            if quad[0].pos.y < hc.y { 0 } else { 1 },
                            col.a(),
                            h,
                        ));
                    }
                } else {
                    // Center divider line must sit on exact integer physical pixels and not cut inside handle.
                    assert_eq!(x0_px, layout.line_left_px);
                    assert_eq!(x1_px, layout.line_right_px);
                    assert!(
                        quad[2].pos.y <= hc.y - (handle_radius - 0.51)
                            || quad[0].pos.y >= hc.y + (handle_radius - 0.51)
                    );
                }
            }

            assert_eq!(left_strips.len(), right_strips.len());
            assert_eq!(left_strips.len(), layout.shadow_alphas.len() * 2);
            for (l, r) in left_strips.iter().zip(right_strips.iter()) {
                assert_eq!(l.0, r.0, "Left/right shadow offset mismatch");
                assert_eq!(l.1, r.1, "Left/right segment mismatch");
                assert_eq!(l.2, r.2, "Left/right shadow alpha must be identical");
                assert!(
                    (l.3 - r.3).abs() < 1e-4,
                    "Left/right shadow segment heights must match"
                );
            }
        }
    }
}

#[test]
fn split_handle_shadow_matches_css_gaussian_with_smooth_feather_and_no_cutoff() {
    use eframe::egui::{self, Pos2};
    use upscale_compare::ui::{build_handle_shadow_mesh, handle_shadow_alpha_at};

    // Exact horizontal symmetry across all vertical slices.
    for dy in [-32.0, -22.0, 0.0, 22.0, 32.0] {
        for dx in [0.0, 10.0, 20.0, 25.0, 35.0] {
            let l = handle_shadow_alpha_at(-dx, dy);
            let r = handle_shadow_alpha_at(dx, dy);
            assert!(
                (l - r).abs() < 1e-12,
                "Handle shadow must be horizontally symmetrical at ({dx}, {dy})"
            );
        }
    }

    // Verify smooth CSS `box-shadow: 0 2px 12px #0007` Gaussian falloff (top, sides, bottom):
    // soft near rim, smooth feather across >14pt above & below, and vanishing (< 0.001) at outer edge.
    let top_near = handle_shadow_alpha_at(0.0, -20.5);
    let side_near = handle_shadow_alpha_at(20.5, 0.0);
    let bot_near = handle_shadow_alpha_at(0.0, 20.5);
    assert!((0.12..=0.16).contains(&top_near), "top_near={top_near}");
    assert!((0.17..=0.20).contains(&side_near), "side_near={side_near}");
    assert!((0.23..=0.26).contains(&bot_near), "bot_near={bot_near}");
    // Spot-check directly against measured desktop Chromium render at (dx=4pt, dy=±21.2pt).
    assert!((handle_shadow_alpha_at(4.0, -21.2) - 0.109).abs() < 0.01);
    assert!((handle_shadow_alpha_at(4.0, 21.2) - 0.217).abs() < 0.01);
    // Top shadow must extend smoothly well past 8–10pt outside the top rim (old epaint::Shadow cut off at 4pt).
    assert!(
        handle_shadow_alpha_at(0.0, -28.0) > 0.012 && handle_shadow_alpha_at(0.0, -30.0) > 0.005,
        "Top shadow must feather smoothly instead of cutting off early"
    );
    // Outer ring at 42.5pt must fade below 0.001 (0/255 -> zero cutoff edge).
    assert!(handle_shadow_alpha_at(0.0, 42.5) < 0.001);
    assert!(handle_shadow_alpha_at(0.0, -42.5) < 0.001);
    assert!(handle_shadow_alpha_at(42.5, 0.0) < 0.001);

    // Inspect generated mesh geometry and vertex alpha bounds.
    let center = Pos2::new(640.0, 360.0);
    let mesh = build_handle_shadow_mesh(center);
    assert!(!mesh.vertices.is_empty());
    assert_eq!(mesh.indices.len() % 3, 0);
    let mut outer_count = 0usize;
    for v in &mesh.vertices {
        assert_eq!(v.uv, egui::epaint::WHITE_UV);
        assert_eq!((v.color.r(), v.color.g(), v.color.b()), (0, 0, 0));
        let dist = (v.pos - center).length();
        // Shadow is clipped outside the translucent handle interior (r >= 19.8pt).
        assert!(
            dist >= 19.8,
            "Handle shadow must not darken the translucent handle interior: dist={dist}"
        );
        if dist >= 42.0 {
            outer_count += 1;
            assert_eq!(
                v.color.a(),
                0,
                "Outermost shadow ring must be alpha=0 for zero cutoff edge"
            );
        }
    }
    assert!(outer_count >= 32);
    for &idx in &mesh.indices {
        assert!((idx as usize) < mesh.vertices.len());
    }
}

#[test]
fn open_images_hero_button_dims_top_highlight_without_altering_resting_colors() {
    use eframe::egui::Color32;
    use upscale_compare::ui::hero_button_colors;

    // Resting and hovered states must remain strictly unchanged.
    let (rest_bg, rest_hi) = hero_button_colors(true, false);
    assert_eq!(rest_bg, Color32::from_rgb(0xb2, 0xe3, 0x8e));
    assert_eq!(
        rest_hi,
        Color32::from_rgba_unmultiplied(0xd2, 0xf7, 0xb6, 0x45)
    );
    let (hover_bg, hover_hi) = hero_button_colors(true, true);
    assert_eq!(hover_bg, Color32::from_rgb(0xc3, 0xee, 0xa5));
    assert_eq!(hover_hi, rest_hi);

    // Dimmed state (while native file picker is open or loading): simulate egui-wgpu's
    // gamma-space `One / OneMinusSrcAlpha` compositing over the dimmed fill.
    let (dim_bg, dim_hi) = hero_button_colors(false, false);
    assert_eq!(hero_button_colors(false, true), (dim_bg, dim_hi));
    let inv_a = 1.0 - (dim_hi.a() as f32 / 255.0);
    let blend = |src: u8, dst: u8| -> u8 { (src as f32 + dst as f32 * inv_a).round() as u8 };
    let top_r = blend(dim_hi.r(), dim_bg.r());
    let top_g = blend(dim_hi.g(), dim_bg.g());
    let top_b = blend(dim_hi.b(), dim_bg.b());

    // Top edge must stay gently brighter (+2..+12) than the dimmed fill — never the bright
    // leftover (189, 227, 159) neon strip that exceeded the resting button's fill.
    assert!(
        top_r >= dim_bg.r() && top_r <= dim_bg.r() + 12,
        "top_r={top_r}, dim_bg.r={}",
        dim_bg.r()
    );
    assert!(
        top_g >= dim_bg.g() && top_g <= dim_bg.g() + 12,
        "top_g={top_g}, dim_bg.g={}",
        dim_bg.g()
    );
    assert!(
        top_b >= dim_bg.b() && top_b <= dim_bg.b() + 12,
        "top_b={top_b}, dim_bg.b={}",
        dim_bg.b()
    );
    assert!(top_g < rest_bg.g() - 60);
}

#[cfg(target_os = "windows")]
#[test]
fn windows_build_compiles_and_enumerates_dx12_backend() {
    use eframe::wgpu;

    let mut backend_options = wgpu::BackendOptions::default();
    backend_options.dx12.presentation_system = wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: wgpu::InstanceFlags::empty(),
        backend_options,
        ..Default::default()
    });
    let adapters = instance.enumerate_adapters(wgpu::Backends::DX12);
    assert!(
        !adapters.is_empty(),
        "Expected at least one DX12 adapter (hardware GPU or Windows WARP); \
         ensure wgpu's `dx12` feature is enabled on Windows"
    );
    assert!(adapters
        .iter()
        .all(|adapter| adapter.get_info().backend == wgpu::Backend::Dx12));
}

#[test]
fn format_chips_optically_center_glyph_ink_horizontally_and_vertically() {
    use eframe::egui::{self, Color32, FontId, Pos2, Rect, Vec2};
    use upscale_compare::ui::{compute_optical_chip_text_pos, configure_fonts};

    let ctx = egui::Context::default();
    configure_fonts(&ctx);

    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0))),
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let font = FontId::monospace(11.0);
            let cap_galley =
                ui.painter()
                    .layout_no_wrap("H".to_string(), font.clone(), Color32::WHITE);
            assert!(cap_galley.mesh_bounds.is_positive());
            let cap_center_y = cap_galley.mesh_bounds.center().y;

            let mut baseline_y: Option<f32> = None;
            for fmt in [
                "PNG", "JPEG", "WebP", "BMP", "TIFF", "AVIF", "HEIC", "HEIF", "JXL", "JXR",
            ] {
                let galley =
                    ui.painter()
                        .layout_no_wrap(fmt.to_string(), font.clone(), Color32::WHITE);
                let chip_w = (galley.size().x + 16.0).ceil();
                let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(chip_w, 24.0));
                let pos = compute_optical_chip_text_pos(rect, &galley, cap_center_y);

                // Every chip in the row shares the exact same vertical origin / baseline.
                if let Some(prev_y) = baseline_y {
                    assert!(
                        (pos.y - prev_y).abs() < 1e-4,
                        "{fmt} baseline drifted: prev={prev_y}, cur={}",
                        pos.y
                    );
                } else {
                    baseline_y = Some(pos.y);
                }

                // Rendered glyph ink is centered horizontally and vertically within the chip rect.
                let ink = galley.mesh_bounds.translate(pos.to_vec2());
                let left_pad = ink.left() - rect.left();
                let right_pad = rect.right() - ink.right();
                let top_pad = ink.top() - rect.top();
                let bottom_pad = rect.bottom() - ink.bottom();

                assert!(
                    (left_pad - right_pad).abs() <= 0.5,
                    "{fmt} horizontal ink imbalance: left={left_pad}, right={right_pad}"
                );
                assert!(
                    (top_pad - bottom_pad).abs() <= 1.0,
                    "{fmt} vertical ink imbalance: top={top_pad}, bottom={bottom_pad}"
                );
            }
        });
    });
}

#[test]
fn custom_scrollbar_metrics_and_drag_math_match_overflow_rules() {
    use upscale_compare::ui::{
        compute_scrollbar_metrics, scroll_offset_from_thumb_drag, scroll_offset_from_track_click,
    };

    // Overflow-only visibility: fitting content returns None.
    assert!(compute_scrollbar_metrics(0.0, 200.0, 200.0, 192.0).is_none());
    assert!(compute_scrollbar_metrics(0.0, 180.0, 240.0, 232.0).is_none());

    // Overflowing content returns valid thumb dimensions & proportional position.
    let m0 = compute_scrollbar_metrics(0.0, 600.0, 300.0, 292.0).expect("must overflow");
    assert!((m0.max_scroll - 300.0).abs() < 1e-4);
    assert!((m0.thumb_height - 146.0).abs() < 1e-4);
    assert_eq!(m0.thumb_top, 0.0);

    let m_end = compute_scrollbar_metrics(300.0, 600.0, 300.0, 292.0).expect("must overflow");
    assert!((m_end.thumb_top - m_end.max_thumb_top).abs() < 1e-4);

    // Extreme overflow enforces the 28px minimum thumb height.
    let m_tiny = compute_scrollbar_metrics(0.0, 20_000.0, 200.0, 192.0).expect("must overflow");
    assert!((m_tiny.thumb_height - 28.0).abs() < 1e-4);

    // Dragging the thumb from top to bottom maps smoothly across 0..=max_scroll.
    assert_eq!(scroll_offset_from_thumb_drag(0.0, 0.0, m0), 0.0);
    assert!((scroll_offset_from_thumb_drag(0.0, m0.max_thumb_top * 0.5, m0) - 150.0).abs() < 1e-3);
    assert!((scroll_offset_from_thumb_drag(0.0, m0.max_thumb_top, m0) - 300.0).abs() < 1e-3);
    // Clamping outside track range never produces negative or over-scrolled offsets.
    assert_eq!(scroll_offset_from_thumb_drag(50.0, -500.0, m0), 0.0);
    assert_eq!(
        scroll_offset_from_thumb_drag(50.0, 5000.0, m0),
        m0.max_scroll
    );

    // Track click jumps thumb center to clicked position.
    let track_top = 100.0;
    assert_eq!(
        scroll_offset_from_track_click(track_top, track_top, m0),
        0.0
    );
    assert!(
        (scroll_offset_from_track_click(track_top + 292.0, track_top, m0) - m0.max_scroll).abs()
            < 1e-3
    );
}

#[test]
fn modal_card_with_sections_pins_header_and_footer_and_shows_overflow_only_scrollbar() {
    use eframe::egui::{self, Pos2, Rect, Vec2};
    use upscale_compare::ui::{
        configure_fonts, configure_visuals, show_modal_card_with_sections, ModalCardResponse,
        ModalSection,
    };

    let ctx = egui::Context::default();
    configure_fonts(&ctx);
    configure_visuals(&ctx);

    let vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0));

    let run_sectioned =
        |body_h: f32, cap: Option<f32>, raw_events: Vec<egui::Event>| -> ModalCardResponse {
            let mut last = None;
            for step in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(vp),
                    events: if step == 0 {
                        raw_events.clone()
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    last = Some(show_modal_card_with_sections(
                        ctx,
                        "manage_images_test",
                        "Your images",
                        false,
                        true,
                        false,
                        cap,
                        |section, ui, w| match section {
                            ModalSection::Top => {
                                ui.allocate_exact_size(Vec2::new(w, 60.0), egui::Sense::hover());
                            }
                            ModalSection::Body => {
                                ui.allocate_exact_size(Vec2::new(w, body_h), egui::Sense::hover());
                            }
                            ModalSection::Footer => {
                                ui.allocate_exact_size(Vec2::new(w, 72.0), egui::Sense::hover());
                            }
                        },
                    ));
                });
            }
            last.expect("modal must render")
        };

    // 1) Fitting list (e.g. 2 cards = 130px < 360px cap): scrollbar is completely hidden.
    let fit = run_sectioned(130.0, Some(360.0), Vec::new());
    assert!(!fit.scroll_overflow);
    assert!(fit.scrollbar_rect.is_none());
    assert!(fit.thumb_rect.is_none());
    let fit_footer = fit.footer_rect.expect("pinned footer must be measured");
    assert!(fit.header_rect.top() >= fit.rect.top());
    assert!(fit_footer.bottom() <= fit.rect.bottom() + 0.5);

    // 2) Overflowing list (10 cards = 660px > 360px cap): header & footer remain pinned while
    //    only the middle body scrolls with the custom overflow-only scrollbar.
    let overflow = run_sectioned(660.0, Some(360.0), Vec::new());
    assert!(overflow.scroll_overflow);
    let sb = overflow
        .scrollbar_rect
        .expect("custom scrollbar must be visible on overflow");
    let thumb = overflow
        .thumb_rect
        .expect("custom scrollbar thumb must be visible on overflow");
    let footer = overflow
        .footer_rect
        .expect("pinned footer must stay visible");

    assert!(overflow.header_rect.top() >= overflow.rect.top());
    assert!(footer.bottom() <= overflow.rect.bottom() + 0.5);
    assert!(
        sb.top() > overflow.header_rect.bottom(),
        "scrollbar must stay below pinned header"
    );
    assert!(
        sb.bottom() <= footer.top() + 0.5,
        "scrollbar must stay above pinned footer"
    );
    assert!(thumb.height() >= 28.0);

    // 3) Dragging the custom scrollbar thumb downward moves the thumb while header & footer stay pinned.
    let initial_thumb_top = thumb.top();
    let drag_start = thumb.center();
    let drag_end = Pos2::new(drag_start.x, drag_start.y + 80.0);
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(vp),
            events: vec![
                egui::Event::PointerMoved(drag_start),
                egui::Event::PointerButton {
                    pos: drag_start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ctx| {
            let _ = show_modal_card_with_sections(
                ctx,
                "manage_images_test",
                "Your images",
                false,
                true,
                false,
                Some(360.0),
                |section, ui, w| match section {
                    ModalSection::Top => {
                        ui.allocate_exact_size(Vec2::new(w, 60.0), egui::Sense::hover());
                    }
                    ModalSection::Body => {
                        ui.allocate_exact_size(Vec2::new(w, 660.0), egui::Sense::hover());
                    }
                    ModalSection::Footer => {
                        ui.allocate_exact_size(Vec2::new(w, 72.0), egui::Sense::hover());
                    }
                },
            );
        },
    );
    let mut after_drag = None;
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(vp),
            events: vec![egui::Event::PointerMoved(drag_end)],
            ..Default::default()
        },
        |ctx| {
            after_drag = Some(show_modal_card_with_sections(
                ctx,
                "manage_images_test",
                "Your images",
                false,
                true,
                false,
                Some(360.0),
                |section, ui, w| match section {
                    ModalSection::Top => {
                        ui.allocate_exact_size(Vec2::new(w, 60.0), egui::Sense::hover());
                    }
                    ModalSection::Body => {
                        ui.allocate_exact_size(Vec2::new(w, 660.0), egui::Sense::hover());
                    }
                    ModalSection::Footer => {
                        ui.allocate_exact_size(Vec2::new(w, 72.0), egui::Sense::hover());
                    }
                },
            ));
        },
    );
    let dragged = after_drag.expect("dragged modal must render");
    let dragged_thumb = dragged.thumb_rect.expect("thumb stays visible during drag");
    assert!(
        dragged_thumb.top() > initial_thumb_top + 40.0,
        "dragging custom scrollbar thumb must move scroll position: before={initial_thumb_top}, after={}",
        dragged_thumb.top()
    );
    assert!(
        (dragged.header_rect.top() - overflow.header_rect.top()).abs() <= 1.0,
        "pinned header must not scroll"
    );
    assert!(
        (dragged.footer_rect.unwrap().top() - footer.top()).abs() <= 1.0,
        "pinned footer must not scroll"
    );
}

#[test]
fn dropdown_menu_rect_fits_all_10_items_on_tall_viewport_and_scrolls_only_when_viewport_is_short() {
    use eframe::egui::{Pos2, Rect, Vec2};
    use upscale_compare::ui::compute_dropdown_menu_rect;

    // On a normal/tall desktop viewport (1280x720), all 10 items (10 * 34 + 8 = 348px) fit
    // above the trigger without any arbitrary 300px cap and without reserving scrollbar width.
    let tall_vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let tall_trigger = Rect::from_min_size(Pos2::new(62.0, 660.0), Vec2::new(220.0, 29.0));
    let menu_8_tall = compute_dropdown_menu_rect(tall_trigger, 280.0, 8, tall_vp);
    let menu_10_tall = compute_dropdown_menu_rect(tall_trigger, 280.0, 10, tall_vp);
    assert!((menu_8_tall.height() - 280.0).abs() < 1e-3);
    assert!((menu_10_tall.height() - 348.0).abs() < 1e-3);
    assert!((menu_10_tall.width() - menu_8_tall.width()).abs() < 1e-3);
    assert!(menu_10_tall.top() >= tall_vp.top() + 6.0);

    // On a short viewport (1280x360, trigger top at 300px -> available above = 288px):
    // 8 items (280px) still fit with no scrollbar, while 10 items (348px) clamp to 288px
    // (leaving 6px top margin) and reserve 15px for the overflow-only custom scrollbar.
    let short_vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 360.0));
    let short_trigger = Rect::from_min_size(Pos2::new(62.0, 300.0), Vec2::new(220.0, 29.0));
    let menu_8_short = compute_dropdown_menu_rect(short_trigger, 280.0, 8, short_vp);
    let menu_10_short = compute_dropdown_menu_rect(short_trigger, 280.0, 10, short_vp);
    assert!((menu_8_short.height() - 280.0).abs() < 1e-3);
    assert!((menu_10_short.height() - 288.0).abs() < 1e-3);
    assert!((menu_10_short.top() - 6.0).abs() < 1e-3);
    assert!((menu_10_short.width() - menu_8_short.width() - 15.0).abs() < 1e-3);

    // With 20 loaded images (20 * 34 + 8 = 688px):
    // - On a 1080p viewport (trigger top at 1020px -> 1008px available), all 20 items fit without a scrollbar.
    // - On a 720p viewport (trigger top at 660px -> 648px available), clamps to 648px and reserves 15px scrollbar.
    let fhd_vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    let fhd_trigger = Rect::from_min_size(Pos2::new(62.0, 1020.0), Vec2::new(220.0, 29.0));
    let menu_20_fhd = compute_dropdown_menu_rect(fhd_trigger, 280.0, 20, fhd_vp);
    assert!((menu_20_fhd.height() - 688.0).abs() < 1e-3);
    assert!((menu_20_fhd.width() - menu_10_tall.width()).abs() < 1e-3);

    let menu_20_hd = compute_dropdown_menu_rect(tall_trigger, 280.0, 20, tall_vp);
    assert!((menu_20_hd.height() - 648.0).abs() < 1e-3);
    assert!((menu_20_hd.top() - 6.0).abs() < 1e-3);
    assert!((menu_20_hd.width() - menu_10_tall.width() - 15.0).abs() < 1e-3);
}

#[test]
fn stage_wheel_zoom_is_blocked_over_open_slot_dropdown_and_allowed_outside_it() {
    use eframe::egui::{Pos2, Rect, Vec2};
    use upscale_compare::ui::should_stage_handle_wheel_zoom;

    let stage = Rect::from_min_size(Pos2::new(10.0, 52.0), Vec2::new(1260.0, 600.0));
    let toolbar = Rect::from_min_size(Pos2::new(500.0, 600.0), Vec2::new(280.0, 39.0));
    let open_dropdown = Rect::from_min_size(Pos2::new(62.0, 306.0), Vec2::new(308.0, 348.0));

    let over_dropdown_point = Some(Pos2::new(160.0, 460.0));
    let outside_dropdown_stage_point = Some(Pos2::new(800.0, 300.0));
    let over_toolbar_point = Some(Pos2::new(600.0, 620.0));
    let outside_stage_point = Some(Pos2::new(160.0, 680.0));

    // When no dropdown is open, scrolling on the stage zooms normally.
    assert!(should_stage_handle_wheel_zoom(
        false,
        stage,
        toolbar,
        None,
        over_dropdown_point
    ));

    // When an A/B dropdown is open, scrolling over it must NEVER zoom the stage underneath.
    assert!(!should_stage_handle_wheel_zoom(
        false,
        stage,
        toolbar,
        Some(open_dropdown),
        over_dropdown_point
    ));

    // Scrolling on the stage outside the open dropdown (and outside toolbar) remains allowed.
    assert!(should_stage_handle_wheel_zoom(
        false,
        stage,
        toolbar,
        Some(open_dropdown),
        outside_dropdown_stage_point
    ));

    // Scrolling over the floating toolbar, outside the stage, or while a modal is open is blocked.
    assert!(!should_stage_handle_wheel_zoom(
        false,
        stage,
        toolbar,
        None,
        over_toolbar_point
    ));
    assert!(!should_stage_handle_wheel_zoom(
        false,
        stage,
        toolbar,
        None,
        outside_stage_point
    ));
    assert!(!should_stage_handle_wheel_zoom(
        true,
        stage,
        toolbar,
        None,
        outside_dropdown_stage_point
    ));
}

#[test]
fn gpu_texture_eviction_keeps_20_4k_images_resident_and_evicts_lru_unpinned_over_budget() {
    use upscale_compare::renderer::{select_gpu_eviction_ids, GPU_TEXTURE_BUDGET_BYTES};

    // 20 x 4K RGBA8 screenshots (~632.8 MiB) sit comfortably inside the 1 GiB budget -> 0 evictions.
    let four_k_bytes = 3840u64 * 2160 * 4;
    let twenty_4k: Vec<(String, u64, u64)> = (1..=20)
        .map(|i| (format!("img_{i}"), four_k_bytes, i))
        .collect();
    let pinned = ["img_1", "img_2"];
    assert!(
        select_gpu_eviction_ids(&twenty_4k, &pinned, GPU_TEXTURE_BUDGET_BYTES).is_empty(),
        "20 x 4K textures must all stay resident in VRAM for instant 180 Hz switching"
    );

    // Extreme 64 MP workload (> 1 GiB): evicts oldest unpinned textures first,
    // NEVER evicts active pinned slots even if they have the oldest access timestamps.
    let sixty_four_mp_bytes = 8192u64 * 8192 * 4; // 256 MiB each
    let extreme: Vec<(String, u64, u64)> = (1..=6)
        .map(|i| (format!("huge_{i}"), sixty_four_mp_bytes, i))
        .collect();
    let evicted =
        select_gpu_eviction_ids(&extreme, &["huge_1", "huge_2"], GPU_TEXTURE_BUDGET_BYTES);
    assert_eq!(evicted, vec!["huge_3".to_string(), "huge_4".to_string()]);
    assert!(!evicted.iter().any(|id| id == "huge_1" || id == "huge_2"));
}

#[test]
fn single_row_side_by_side_geometry_supports_2_through_10_panes_with_exact_seams_and_hit_testing() {
    use upscale_compare::geometry::{
        panel_size_for_panes, side_pane_bounds_x, side_pane_index_at_x,
    };

    let stage_left = 9.0;
    let stage_w = 1902.0;
    let stage_h = 920.0;
    let stage = Size::new(stage_w, stage_h);

    for pane_count in 2..=10 {
        let panel = panel_size_for_panes(stage, CompareMode::Side, pane_count);
        // Single horizontal row: height is always the full stage height (never a 2D grid).
        assert_eq!(panel.height, stage_h);
        let expected_w = (stage_w - (pane_count - 1) as f64) / pane_count as f64;
        assert!(
            (panel.width - expected_w).abs() < 1e-9,
            "pane_count={pane_count}: panel.width={}, expected={expected_w}",
            panel.width
        );

        let mut prev_right: Option<f64> = None;
        for idx in 0..pane_count {
            let (left, right) = side_pane_bounds_x(stage_left, stage_w, pane_count, idx);
            assert!(right > left);
            if idx == 0 {
                assert!((left - stage_left).abs() < 1e-9);
            }
            if let Some(prev) = prev_right {
                // Crisp 1px vertical seam between adjacent panes.
                assert!(
                    ((left - prev) - 1.0).abs() < 1e-9,
                    "expected 1px seam between panes {} and {}: prev={prev}, left={left}",
                    idx - 1,
                    idx
                );
            }
            if idx + 1 == pane_count {
                assert!((right - (stage_left + stage_w)).abs() < 1e-9);
            } else {
                assert!(((right - left) - panel.width).abs() < 1e-9);
            }

            // Center of pane `idx` maps back to `idx` for cursor-anchored wheel zoom.
            let local_center = (left + right) * 0.5 - stage_left;
            assert_eq!(
                side_pane_index_at_x(local_center, panel.width, pane_count),
                idx
            );
            prev_right = Some(right);
        }

        // Out-of-bounds coordinates clamp cleanly to first/last pane.
        assert_eq!(side_pane_index_at_x(-50.0, panel.width, pane_count), 0);
        assert_eq!(
            side_pane_index_at_x(stage_w + 500.0, panel.width, pane_count),
            pane_count - 1
        );
    }
}

#[test]
fn multi_pane_geometry_aligns_all_panes_to_slot_a_and_preserves_100_percent_pixel_accuracy() {
    use upscale_compare::geometry::{multi_pane_geometry, panel_size_for_panes};

    let sizes = [
        Size::new(2560.0, 1440.0), // A: 1440p baseline
        Size::new(3840.0, 2160.0), // B: 4K
        Size::new(1920.0, 1080.0), // C: 1080p
        Size::new(3440.0, 1440.0), // D: 21:9 ultrawide
    ];

    let orig = multi_pane_geometry(&sizes, AlignmentMode::Original).unwrap();
    assert_eq!(orig.relative_scales, vec![1.0, 1.0, 1.0, 1.0]);
    assert_eq!(orig.bounds, Size::new(3840.0, 2160.0));

    let width = multi_pane_geometry(&sizes, AlignmentMode::Width).unwrap();
    assert!((width.relative_scales[0] - 1.0).abs() < 1e-12);
    assert!((width.relative_scales[1] - (2560.0 / 3840.0)).abs() < 1e-12);
    assert!((width.relative_scales[2] - (2560.0 / 1920.0)).abs() < 1e-12);
    assert!((width.relative_scales[3] - (2560.0 / 3440.0)).abs() < 1e-12);
    assert!((width.bounds.width - 2560.0).abs() < 1e-9);
    assert!((width.bounds.height - 1440.0).abs() < 1e-9);

    let height = multi_pane_geometry(&sizes, AlignmentMode::Height).unwrap();
    assert!((height.relative_scales[0] - 1.0).abs() < 1e-12);
    assert!((height.relative_scales[1] - (1440.0 / 2160.0)).abs() < 1e-12);
    assert!((height.relative_scales[2] - (1440.0 / 1080.0)).abs() < 1e-12);
    assert!((height.relative_scales[3] - 1.0).abs() < 1e-12);
    assert!((height.bounds.width - 3440.0).abs() < 1e-9);
    assert!((height.bounds.height - 1440.0).abs() < 1e-9);

    // At 100% zoom across 10 panes in Original Size, every pane maintains exact 1:1 physical pixels.
    let stage = Size::new(2544.0, 1300.0);
    let panel10 = panel_size_for_panes(stage, CompareMode::Side, 10);
    let view_100 = View {
        zoom: Some(1.0),
        center: Point::new(1280.4, 720.6),
    };
    for dpr in [1.0, 1.25, 1.5, 2.0] {
        let scale = scale_for(view_100, panel10, orig.bounds, dpr);
        for pane_idx in 0..10 {
            let pane_pos = Point::new(9.0 + pane_idx as f64 * (panel10.width + 1.0), 77.0);
            let tx = physical_image_transform(view_100, panel10, scale, dpr, pane_pos, 1.0);
            assert_eq!(tx.phys_scale, 1.0);
            assert!(tx.nearest);
            assert_eq!(tx.origin_phys.x.fract(), 0.0);
            assert_eq!(tx.origin_phys.y.fract(), 0.0);
        }
    }
}

#[test]
fn multi_slot_bottom_bar_layout_keeps_badge_trigger_and_pencil_clickable_and_in_bounds_at_10_panes()
{
    use eframe::egui::{Pos2, Rect};
    use upscale_compare::geometry::side_pane_bounds_x;
    use upscale_compare::ui::compute_multi_slot_layout;

    for bar_w in [
        3424.0f64, 2544.0, 1904.0, 1520.0, 1264.0, 1008.0, 784.0, 624.0,
    ] {
        for pane_count in [3usize, 5, 8, 10] {
            for slot in 0..pane_count {
                let (left_x, right_x) = side_pane_bounds_x(9.0, bar_w, pane_count, slot);
                let col_rect = Rect::from_min_max(
                    Pos2::new(left_x as f32, 650.0),
                    Pos2::new(right_x as f32, 713.0),
                );
                for label_w in [18.0f32, 120.0, 480.0] {
                    let l = compute_multi_slot_layout(col_rect, label_w);
                    assert!(
                        l.badge_rect.left() >= col_rect.left() - 1e-3,
                        "badge overflowed left at bar_w={bar_w}, panes={pane_count}"
                    );
                    assert!(
                        l.badge_rect.width() >= 12.0 && l.badge_rect.height() >= 12.0,
                        "badge too small at bar_w={bar_w}, panes={pane_count}"
                    );
                    assert!(
                        l.trigger_rect.left() >= l.badge_rect.right() - 1e-3,
                        "trigger overlapped badge at bar_w={bar_w}, panes={pane_count}"
                    );
                    assert!(
                        l.trigger_rect.width() >= 10.0 && l.trigger_rect.height() >= 20.0,
                        "trigger too small at bar_w={bar_w}, panes={pane_count}"
                    );
                    assert!(
                        l.pencil_rect.left() >= l.trigger_rect.right() - 1e-3,
                        "pencil overlapped trigger at bar_w={bar_w}, panes={pane_count}"
                    );
                    assert!(
                        l.pencil_rect.right() <= col_rect.right() + 1e-3,
                        "pencil pushed outside column at bar_w={bar_w}, panes={pane_count}: pencil_right={}, col_right={}",
                        l.pencil_rect.right(),
                        col_rect.right()
                    );
                    assert!(
                        l.pencil_rect.width() >= 12.0 && l.pencil_rect.height() >= 20.0,
                        "pencil too small at bar_w={bar_w}, panes={pane_count}"
                    );
                    assert!(l.info_left >= col_rect.left() - 1e-3);
                    assert!(l.info_left + l.info_max_width <= col_rect.right() + 1e-3);
                    if col_rect.width() >= 160.0 {
                        assert!(
                            (l.badge_rect.center().y - col_rect.center().y).abs() <= 1e-3,
                            "badge not vertically centered at bar_w={bar_w}, panes={pane_count}: badge_cy={}, col_cy={}",
                            l.badge_rect.center().y,
                            col_rect.center().y
                        );
                    } else {
                        let info_top = l.top_row.bottom() + 4.0;
                        assert!(
                            l.badge_rect.bottom() <= info_top - 2.0 + 1e-3,
                            "badge overlapped metadata row at bar_w={bar_w}, panes={pane_count}: badge_bottom={}, info_top={info_top}",
                            l.badge_rect.bottom()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn pane_overlay_badges_stay_clipped_within_each_pane_up_to_10_panes() {
    use eframe::egui::{Pos2, Rect};
    use upscale_compare::geometry::side_pane_bounds_x;
    use upscale_compare::ui::compute_pane_overlay_badge_layout;

    for stage_w in [2540.0f64, 1900.0, 1260.0, 780.0] {
        for pane_count in 3..=10 {
            for idx in 0..pane_count {
                let (left_x, right_x) = side_pane_bounds_x(9.0, stage_w, pane_count, idx);
                let pane_rect = Rect::from_min_max(
                    Pos2::new(left_x as f32, 77.0),
                    Pos2::new(right_x as f32, 700.0),
                );
                let (badge_rect, _show_label) = compute_pane_overlay_badge_layout(pane_rect, 600.0);
                assert!(badge_rect.left() >= pane_rect.left());
                assert!(
                    badge_rect.right() <= pane_rect.right() + 1e-3,
                    "badge overflowed pane {idx}/{pane_count} at stage_w={stage_w}: badge_right={}, pane_right={}",
                    badge_rect.right(),
                    pane_rect.right()
                );
                assert!(badge_rect.top() >= pane_rect.top());
            }
        }
    }
}

#[test]
fn floating_inline_editor_and_header_pane_selector_stay_within_viewport_bounds() {
    use eframe::egui::{Pos2, Rect, Vec2};
    use upscale_compare::ui::{
        compute_dropdown_menu_rect, compute_floating_inline_editor_rect, compute_pane_menu_rect,
        compute_pane_selector_tier, PaneSelectorTier,
    };

    // Header pane selector degrades gracefully so it never collides with centered brand.
    assert_eq!(
        compute_pane_selector_tier(260.0),
        PaneSelectorTier::EyebrowAndFull
    );
    assert_eq!(
        compute_pane_selector_tier(180.0),
        PaneSelectorTier::FullNoEyebrow
    );
    assert_eq!(
        compute_pane_selector_tier(130.0),
        PaneSelectorTier::CompactStepper
    );
    assert_eq!(
        compute_pane_selector_tier(70.0),
        PaneSelectorTier::DropdownOnly
    );
    assert_eq!(compute_pane_selector_tier(30.0), PaneSelectorTier::Hidden);

    let vp = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));

    // Pane count menu matches the full trigger width snugly (no excess right-hand empty space).
    let header_trigger = Rect::from_min_size(Pos2::new(360.0, 19.0), Vec2::new(82.0, 30.0));
    let pane_menu = compute_pane_menu_rect(header_trigger, 50.0, 9, vp);
    assert!(pane_menu.top() > header_trigger.bottom());
    assert!((pane_menu.left() - header_trigger.left()).abs() < 1e-3);
    assert!(
        (pane_menu.width() - header_trigger.width()).abs() < 1e-3,
        "PANES dropdown should match trigger width snugly: menu={}, trigger={}",
        pane_menu.width(),
        header_trigger.width()
    );
    assert!(pane_menu.right() <= vp.right() - 6.0 + 1e-3);
    assert!(pane_menu.bottom() <= vp.bottom() - 6.0 + 1e-3);

    // Compact numeric trigger (`3 ▾`) expands only enough to fit `"10 panes"` without clipping.
    let compact_trigger = Rect::from_min_size(Pos2::new(360.0, 19.0), Vec2::new(44.0, 30.0));
    let compact_menu = compute_pane_menu_rect(compact_trigger, 50.0, 9, vp);
    assert!((compact_menu.width() - 78.0).abs() < 1e-3);
    assert!(compact_menu.width() < 96.0);

    // Narrow rightmost Slot J floating inline editor shifts left to stay 100% inside viewport.
    let slot_j_row = Rect::from_min_size(Pos2::new(1180.0, 660.0), Vec2::new(82.0, 29.0));
    let editor_j = compute_floating_inline_editor_rect(slot_j_row, 340.0, vp);
    assert!(editor_j.width() >= 220.0);
    assert!(editor_j.left() >= 6.0);
    assert!(editor_j.right() <= vp.right() - 6.0 + 1e-3);

    // Narrow rightmost Slot J dropdown menu shifts left to remain readable inside viewport.
    let slot_j_trigger = Rect::from_min_size(Pos2::new(1180.0, 660.0), Vec2::new(56.0, 29.0));
    let menu_j = compute_dropdown_menu_rect(slot_j_trigger, 360.0, 10, vp);
    assert!(menu_j.width() >= 380.0);
    assert!(menu_j.left() >= 6.0);
    assert!(menu_j.right() <= vp.right() - 6.0 + 1e-3);
    assert!(menu_j.bottom() < slot_j_trigger.top());
}

#[test]
fn tooltips_center_glyph_ink_symmetrically_horizontally_and_vertically() {
    use eframe::egui::{self, Color32, FontId, Pos2, Rect, Vec2};
    use upscale_compare::ui::{
        compute_centered_tooltip_size, compute_centered_tooltip_text_pos, configure_fonts,
    };

    let ctx = egui::Context::default();
    configure_fonts(&ctx);
    let mut raw = egui::RawInput::default();
    raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0)));

    let _ = ctx.run(raw, |ctx| {
        let painter = ctx.debug_painter();
        for text in [
            "Remove watch folder",
            "Remove image",
            "Zoom out (-)",
            "Line one\nLine two",
        ] {
            let galley =
                painter.layout(text.to_string(), FontId::proportional(12.0), Color32::WHITE, 480.0);
            let box_size = compute_centered_tooltip_size(&galley, 9.0, 6.0);
            let rect = Rect::from_min_size(Pos2::new(100.0, 200.0), box_size);
            let text_pos = compute_centered_tooltip_text_pos(rect, &galley);

            let ink_rect = galley.mesh_bounds.translate(text_pos.to_vec2());
            let top_pad = ink_rect.top() - rect.top();
            let bottom_pad = rect.bottom() - ink_rect.bottom();
            let left_pad = ink_rect.left() - rect.left();
            let right_pad = rect.right() - ink_rect.right();

            assert!(
                (top_pad - bottom_pad).abs() <= 0.01,
                "tooltip '{text}' vertical padding not centered: top={top_pad}, bottom={bottom_pad}"
            );
            assert!(
                (left_pad - right_pad).abs() <= 0.01,
                "tooltip '{text}' horizontal padding not centered: left={left_pad}, right={right_pad}"
            );
            assert!(
                top_pad >= 5.9 && left_pad >= 8.9,
                "tooltip '{text}' padding smaller than requested: top={top_pad}, left={left_pad}"
            );
        }
    });
}
