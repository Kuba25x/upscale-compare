use crate::comparison_file::{
    default_export_filename, format_import_all_failed_message, format_partial_import_warning,
    is_comparison_json_path, load_comparison_file, save_comparison_file, ComparisonFile,
};
use crate::embedded_metadata::{
    export_screenshots_to_folder_with_options, format_supports_lossless_metadata,
    maybe_populate_session_metadata, EmbeddedSessionMetadata, ScreenshotExportOptions,
    ScreenshotExportReport,
};
use crate::geometry::{
    interpolate_divider, panel_size_for_panes, physical_image_transform, scale_for,
    side_pane_bounds_x, side_pane_index_at_x,
};
use crate::icons::{draw_brand_mark, draw_icon, draw_icon_with_stroke, Icon};
use crate::loader::{BackgroundLoader, DecodedImage, LoadAction, LoadEvent, LoadRequest};
use crate::model::{
    format_bytes, format_physical_zoom, slot_label, AlignmentMode, CompareMode, ComparisonMetadata,
    ImageEntry, Point, Size, MAX_DIMENSION, MAX_FILE_BYTES, MAX_IMAGES, MAX_LABEL_CHARS,
    MAX_PIXELS, MAX_SIDE_PANES, MIN_SIDE_PANES, ZOOM_PRESETS,
};
use crate::optiscaler::{
    apply_optiscaler_to_entry, maybe_populate_gpu, OptiScalerDirReader, OptiScalerState,
};
use crate::renderer::{
    BackdropStageSlot, ComparisonPaintCallback, FullUiBackdropBlurCallback, GpuImageStore,
    ImageLayerDraw,
};
use crate::session::{
    default_session_path, load_session_from, BackgroundSessionWriter, SavedSession,
};
use crate::state::ComparisonState;
use crate::watch_folder::{
    default_watch_config_path, load_watch_config_or_default, save_watch_config_to, FolderWatcher,
    WatchConfig, WatchEntry, WatchEvent, MAX_WATCH_ENTRIES,
};
use crate::win32_move::{hide_window_for_exit, set_pan_cursor, PanCursor};
use eframe::egui::epaint::text::TextWrapping;
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Id, Key, Layout,
    Margin, Order, Pos2, Rect, Response, RichText, Sense, Shadow, Stroke, StrokeKind, TextFormat,
    TextureHandle, TextureOptions, Ui, Vec2,
};
use eframe::egui_wgpu;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

// Exact visual tokens matching src/styles.css
const BG_ROOT: Color32 = Color32::from_rgb(0x10, 0x11, 0x14);

/// Opaque gamma-space swapchain clear color matching `BG_ROOT` (`#101114`, `alpha = 1.0`).
///
/// Overriding `eframe::App::clear_color` with opaque `BG_ROOT` avoids `eframe`'s default
/// semi-transparent `(12, 12, 12, 180)` clear and keeps every pixel of our DirectComposition
/// `DXGI_ALPHA_MODE_PREMULTIPLIED` swapchain strictly opaque (`alpha == 1.0`).
pub fn app_clear_color() -> [f32; 4] {
    BG_ROOT.to_normalized_gamma_f32()
}
const BG_GUTTER: Color32 = Color32::from_rgb(0x0c, 0x0d, 0x10);
const BG_HEADER: Color32 = Color32::from_rgb(0x14, 0x15, 0x19);
const BG_SURFACE: Color32 = Color32::from_rgb(0x19, 0x1b, 0x20);
const BG_STAGE: Color32 = Color32::from_rgb(0x17, 0x19, 0x1e);
const BG_SEGMENTED: Color32 = Color32::from_rgb(0x0e, 0x0f, 0x12);
const BG_SEGMENTED_ACTIVE: Color32 = Color32::from_rgb(0x26, 0x2e, 0x22);
const BG_BUTTON: Color32 = Color32::from_rgb(0x20, 0x22, 0x28);
const BG_BUTTON_HOVER: Color32 = Color32::from_rgb(0x2b, 0x2e, 0x36);
const BG_INPUT: Color32 = Color32::from_rgb(0x11, 0x13, 0x18);
const BG_INLINE_INPUT: Color32 = Color32::from_rgb(0x14, 0x16, 0x1b);
const BG_QUICK_ADD_HOVER: Color32 = Color32::from_rgb(0x20, 0x24, 0x2c);
const BG_MODAL: Color32 = Color32::from_rgb(0x1a, 0x1c, 0x22);
const BG_TOOLBAR: Color32 = Color32::from_rgba_premultiplied(20, 22, 26, 242);
const BG_TOOLBAR_SELECTED: Color32 = Color32::from_rgb(0x30, 0x3a, 0x28);
const BG_BADGE: Color32 = Color32::from_rgba_premultiplied(14, 15, 19, 207);
const BG_HANDLE: Color32 = Color32::from_rgba_premultiplied(24, 28, 23, 217);
const BG_HANDLE_HOVER: Color32 = Color32::from_rgb(0x30, 0x3c, 0x27);

const BORDER_DEFAULT: Color32 = Color32::from_rgb(0x2c, 0x2f, 0x36);
const BORDER_STAGE: Color32 = Color32::from_rgb(0x24, 0x27, 0x2e);
const BORDER_BAR: Color32 = Color32::from_rgb(0x2c, 0x30, 0x38);
const BORDER_SEGMENTED: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x34);
const BORDER_SEGMENTED_ACTIVE: Color32 = Color32::from_rgb(0x3d, 0x45, 0x36);
const BORDER_HOVER: Color32 = Color32::from_rgb(0x48, 0x4d, 0x58);
const BORDER_TOOLBAR: Color32 = Color32::from_rgb(0x3a, 0x3f, 0x48);
const BORDER_MODAL: Color32 = Color32::from_rgb(0x3a, 0x3e, 0x49);
const BORDER_INPUT: Color32 = Color32::from_rgb(0x38, 0x3c, 0x45);
const BORDER_INLINE_INPUT: Color32 = Color32::from_rgb(0x30, 0x34, 0x3d);
const BORDER_QUICK_ADD: Color32 = Color32::from_rgb(0x3d, 0x43, 0x50);
const BORDER_QUICK_ADD_HOVER: Color32 = Color32::from_rgb(0x6f, 0x8a, 0x5b);
const BORDER_ITEM: Color32 = Color32::from_rgb(0x30, 0x34, 0x3e);
const SIDE_SEAM: Color32 = Color32::from_rgb(0x55, 0x5a, 0x65);
const SEPARATOR_COLOR: Color32 = Color32::from_rgb(0x35, 0x39, 0x41);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xe8, 0xe9, 0xed);
const TEXT_MODAL: Color32 = Color32::from_rgb(0xdc, 0xe0, 0xe7);
const TEXT_LABEL: Color32 = Color32::from_rgb(0xbf, 0xc3, 0xcb);
const TEXT_INLINE_INPUT: Color32 = Color32::from_rgb(0xb0, 0xb6, 0xc2);
const TEXT_PLACEHOLDER: Color32 = Color32::from_rgb(0x68, 0x6e, 0x7b);
const TEXT_MUTED: Color32 = Color32::from_rgb(0x91, 0x95, 0x9f);
const TEXT_EYEBROW: Color32 = Color32::from_rgb(0x77, 0x7d, 0x89);
const TEXT_FILE_INFO: Color32 = Color32::from_rgb(0x77, 0x7f, 0x8e);
const TEXT_HINT: Color32 = Color32::from_rgb(0x65, 0x6c, 0x78);
const TEXT_ACTIVE_SEG: Color32 = Color32::from_rgb(0xe9, 0xed, 0xdf);
const TEXT_INACTIVE_SEG: Color32 = Color32::from_rgb(0x94, 0x99, 0xa5);
const TEXT_TOOLBAR: Color32 = Color32::from_rgb(0xa2, 0xa8, 0xb3);
const TEXT_TOOLBAR_ICON: Color32 = Color32::from_rgb(0x98, 0x9e, 0xaa);
const TEXT_TOOLBAR_SELECTED: Color32 = Color32::from_rgb(0xc6, 0xe7, 0xaf);
const TEXT_SELECTOR_NAME: Color32 = Color32::from_rgb(0xd8, 0xdd, 0xe6);
const TEXT_QUICK_ADD_HOVER: Color32 = Color32::from_rgb(0xee, 0xf3, 0xea);

const ACCENT: Color32 = Color32::from_rgb(0xb2, 0xe3, 0x8e);
const ACCENT_HOVER: Color32 = Color32::from_rgb(0xc3, 0xee, 0xa5);
const ACCENT_INK: Color32 = Color32::from_rgb(0x15, 0x22, 0x0e);
const DIVIDER_LINE: Color32 = Color32::from_rgb(0xef, 0xf7, 0xe5);

// Custom dark subtle scrollbar tokens matching src/styles.css (.custom-scrollbar-track / -thumb)
const SCROLLBAR_TRACK_WIDTH: f32 = 6.0;
const SCROLLBAR_TRACK_MARGIN_Y: f32 = 4.0;
const SCROLLBAR_HIT_EXPAND_X: f32 = 3.0;
const SCROLLBAR_THUMB_MIN_HEIGHT: f32 = 28.0;
const SCROLLBAR_TRACK_BG: Color32 = Color32::from_rgb(0x11, 0x13, 0x18);
const SCROLLBAR_TRACK_BORDER: Color32 = Color32::from_rgb(0x26, 0x29, 0x32);
const SCROLLBAR_THUMB_BG: Color32 = Color32::from_rgb(0x58, 0x60, 0x6f);
const SCROLLBAR_THUMB_HOVER: Color32 = Color32::from_rgb(0x6f, 0x78, 0x8a);
const SCROLLBAR_THUMB_DRAG: Color32 = Color32::from_rgb(0x85, 0x90, 0xa5);

const SLOT_A_BG: Color32 = Color32::from_rgb(0x28, 0x31, 0x21);
const SLOT_A_BORDER: Color32 = Color32::from_rgb(0x52, 0x65, 0x44);
const SLOT_A_TEXT: Color32 = Color32::from_rgb(0xbd, 0xe7, 0x9e);
const BADGE_A_BG: Color32 = Color32::from_rgba_premultiplied(24, 30, 19, 34);
const BADGE_A_TEXT: Color32 = Color32::from_rgb(0xc8, 0xea, 0xb1);

const SLOT_B_BG: Color32 = Color32::from_rgb(0x25, 0x2b, 0x40);
const SLOT_B_BORDER: Color32 = Color32::from_rgb(0x47, 0x4f, 0x70);
const SLOT_B_TEXT: Color32 = Color32::from_rgb(0xbc, 0xca, 0xfa);
const BADGE_B_BG: Color32 = Color32::from_rgba_premultiplied(23, 25, 32, 32);
const BADGE_B_TEXT: Color32 = Color32::from_rgb(0xc1, 0xce, 0xff);

#[derive(Debug, Clone, Copy)]
struct SlotPalette {
    slot_bg: Color32,
    slot_border: Color32,
    slot_text: Color32,
    menu_selected_bg: Color32,
    menu_selected_text: Color32,
    overlay_chip_bg: Color32,
    overlay_chip_text: Color32,
}

fn slot_badge_palette(slot: usize) -> SlotPalette {
    match slot {
        0 => SlotPalette {
            slot_bg: SLOT_A_BG,
            slot_border: SLOT_A_BORDER,
            slot_text: SLOT_A_TEXT,
            menu_selected_bg: BG_TOOLBAR_SELECTED,
            menu_selected_text: ACCENT,
            overlay_chip_bg: BADGE_A_BG,
            overlay_chip_text: BADGE_A_TEXT,
        },
        1 => SlotPalette {
            slot_bg: SLOT_B_BG,
            slot_border: SLOT_B_BORDER,
            slot_text: SLOT_B_TEXT,
            menu_selected_bg: SLOT_B_BG,
            menu_selected_text: SLOT_B_TEXT,
            overlay_chip_bg: BADGE_B_BG,
            overlay_chip_text: BADGE_B_TEXT,
        },
        2 => SlotPalette {
            // C: Warm Amber
            slot_bg: Color32::from_rgb(0x35, 0x2c, 0x1e),
            slot_border: Color32::from_rgb(0x69, 0x56, 0x37),
            slot_text: Color32::from_rgb(0xf0, 0xd3, 0x99),
            menu_selected_bg: Color32::from_rgb(0x35, 0x2c, 0x1e),
            menu_selected_text: Color32::from_rgb(0xf0, 0xd3, 0x99),
            overlay_chip_bg: Color32::from_rgba_premultiplied(36, 30, 20, 42),
            overlay_chip_text: Color32::from_rgb(0xf4, 0xd8, 0xa2),
        },
        3 => SlotPalette {
            // D: Rose
            slot_bg: Color32::from_rgb(0x38, 0x24, 0x2b),
            slot_border: Color32::from_rgb(0x6e, 0x44, 0x53),
            slot_text: Color32::from_rgb(0xf4, 0xb8, 0xcb),
            menu_selected_bg: Color32::from_rgb(0x38, 0x24, 0x2b),
            menu_selected_text: Color32::from_rgb(0xf4, 0xb8, 0xcb),
            overlay_chip_bg: Color32::from_rgba_premultiplied(38, 24, 29, 42),
            overlay_chip_text: Color32::from_rgb(0xf8, 0xc0, 0xd2),
        },
        4 => SlotPalette {
            // E: Teal
            slot_bg: Color32::from_rgb(0x1e, 0x31, 0x33),
            slot_border: Color32::from_rgb(0x3c, 0x62, 0x66),
            slot_text: Color32::from_rgb(0x9d, 0xe3, 0xe6),
            menu_selected_bg: Color32::from_rgb(0x1e, 0x31, 0x33),
            menu_selected_text: Color32::from_rgb(0x9d, 0xe3, 0xe6),
            overlay_chip_bg: Color32::from_rgba_premultiplied(20, 34, 36, 42),
            overlay_chip_text: Color32::from_rgb(0xa8, 0xe9, 0xec),
        },
        5 => SlotPalette {
            // F: Violet
            slot_bg: Color32::from_rgb(0x2e, 0x24, 0x3a),
            slot_border: Color32::from_rgb(0x5a, 0x45, 0x73),
            slot_text: Color32::from_rgb(0xd4, 0xbd, 0xf5),
            menu_selected_bg: Color32::from_rgb(0x2e, 0x24, 0x3a),
            menu_selected_text: Color32::from_rgb(0xd4, 0xbd, 0xf5),
            overlay_chip_bg: Color32::from_rgba_premultiplied(32, 25, 40, 42),
            overlay_chip_text: Color32::from_rgb(0xdc, 0xc6, 0xfa),
        },
        6 => SlotPalette {
            // G: Peach
            slot_bg: Color32::from_rgb(0x36, 0x28, 0x20),
            slot_border: Color32::from_rgb(0x6b, 0x4c, 0x3b),
            slot_text: Color32::from_rgb(0xf2, 0xc4, 0xa6),
            menu_selected_bg: Color32::from_rgb(0x36, 0x28, 0x20),
            menu_selected_text: Color32::from_rgb(0xf2, 0xc4, 0xa6),
            overlay_chip_bg: Color32::from_rgba_premultiplied(38, 28, 22, 42),
            overlay_chip_text: Color32::from_rgb(0xf6, 0xcb, 0xaf),
        },
        7 => SlotPalette {
            // H: Sky
            slot_bg: Color32::from_rgb(0x20, 0x2d, 0x3b),
            slot_border: Color32::from_rgb(0x3f, 0x5a, 0x75),
            slot_text: Color32::from_rgb(0xa8, 0xd4, 0xf8),
            menu_selected_bg: Color32::from_rgb(0x20, 0x2d, 0x3b),
            menu_selected_text: Color32::from_rgb(0xa8, 0xd4, 0xf8),
            overlay_chip_bg: Color32::from_rgba_premultiplied(22, 31, 41, 42),
            overlay_chip_text: Color32::from_rgb(0xb2, 0xdc, 0xfc),
        },
        8 => SlotPalette {
            // I: Mint
            slot_bg: Color32::from_rgb(0x22, 0x33, 0x29),
            slot_border: Color32::from_rgb(0x42, 0x66, 0x52),
            slot_text: Color32::from_rgb(0xa7, 0xe8, 0xc3),
            menu_selected_bg: Color32::from_rgb(0x22, 0x33, 0x29),
            menu_selected_text: Color32::from_rgb(0xa7, 0xe8, 0xc3),
            overlay_chip_bg: Color32::from_rgba_premultiplied(23, 35, 28, 42),
            overlay_chip_text: Color32::from_rgb(0xb2, 0xee, 0xcc),
        },
        _ => SlotPalette {
            // J: Silver
            slot_bg: Color32::from_rgb(0x2a, 0x2d, 0x35),
            slot_border: Color32::from_rgb(0x51, 0x57, 0x66),
            slot_text: Color32::from_rgb(0xcf, 0xd5, 0xe2),
            menu_selected_bg: Color32::from_rgb(0x2a, 0x2d, 0x35),
            menu_selected_text: Color32::from_rgb(0xcf, 0xd5, 0xe2),
            overlay_chip_bg: Color32::from_rgba_premultiplied(30, 32, 38, 42),
            overlay_chip_text: Color32::from_rgb(0xd8, 0xde, 0xeb),
        },
    }
}

const TOAST_ERR_BG: Color32 = Color32::from_rgb(0x34, 0x22, 0x1f);
const TOAST_ERR_BORDER: Color32 = Color32::from_rgb(0x71, 0x47, 0x3e);
const TOAST_ERR_TEXT: Color32 = Color32::from_rgb(0xff, 0xd0, 0xc6);

const LOADING_BG: Color32 = Color32::from_rgb(0x21, 0x27, 0x1d);
const LOADING_BORDER: Color32 = Color32::from_rgb(0x3a, 0x41, 0x33);
const LOADING_TEXT: Color32 = Color32::from_rgb(0xc8, 0xe4, 0xb7);

const SOURCE_URL: &str = "https://github.com/Kuba25x/upscale-compare";
const SEMIBOLD_FAMILY: &str = "semibold";
/// Inner top-corner clip radius for the comparison stage (`5px` outer border-radius minus
/// `1px` `.viewer-content` border = `4px`, matching CSS `border-radius: 5px 5px 0 0; overflow: hidden`).
const STAGE_TOP_CORNER_RADIUS: f32 = 4.0;

fn dim_color_over(fg: Color32, bg: Color32, factor: f32) -> Color32 {
    let f = factor.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 { (a as f32 * f + b as f32 * (1.0 - f)).round() as u8 };
    Color32::from_rgb(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
    )
}

fn font_regular(size: f32) -> FontId {
    FontId::proportional(size)
}

fn font_semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD_FAMILY.into()))
}

fn font_mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Computes the outer modal width matching CSS `.modal` (`520px`) and `.modal.wide` (`760px`),
/// clamped to `calc(100vw - 28px)`.
pub fn compute_modal_outer_width(wide: bool, viewport_width: f32) -> f32 {
    let base: f32 = if wide { 760.0 } else { 520.0 };
    base.min((viewport_width - 28.0).max(260.0))
}

/// Computes the anchored image-selector dropdown rectangle (`width: max-content`, clamped within
/// `6px` of all viewport edges). Shows all loaded images without scrolling whenever they fit in
/// the available height above the trigger; only constrains height and reserves room for the subtle
/// custom dark scrollbar (`6px` gap + `6px` track + `3px` right pad) when the window is too short.
pub fn compute_dropdown_menu_rect(
    trigger: Rect,
    max_label_width: f32,
    item_count: usize,
    viewport: Rect,
) -> Rect {
    let gap = 6.0f32;
    let frame_pad = 4.0f32; // 3px padding + 1px border per side
    let item_pad_x = 20.0f32; // 10px left + 10px right
    let row_h = 34.0f32;

    let available_above =
        (trigger.top() - gap - (viewport.top() + gap)).max(row_h + frame_pad * 2.0);
    let max_allowed_h = available_above
        .min(viewport.height() - gap * 2.0)
        .max(row_h + frame_pad * 2.0);
    let raw_menu_h = item_count.max(1) as f32 * row_h + frame_pad * 2.0;
    let overflows = raw_menu_h > max_allowed_h + 0.5;
    let menu_h = raw_menu_h.min(max_allowed_h);

    let scrollbar_extra = if overflows {
        6.0 + SCROLLBAR_TRACK_WIDTH + 3.0
    } else {
        0.0
    };
    let max_allowed_w = (viewport.width() - gap * 2.0).max(120.0);
    let desired_w = (max_label_width + item_pad_x + scrollbar_extra + frame_pad * 2.0)
        .max(trigger.width())
        .max(120.0);
    let menu_w = desired_w.min(max_allowed_w);

    let min_x = viewport.left() + gap;
    let max_x = (viewport.right() - gap - menu_w).max(min_x);
    let left = trigger.left().clamp(min_x, max_x);
    let top = (trigger.top() - gap - menu_h).max(viewport.top() + gap);

    Rect::from_min_size(Pos2::new(left, top), Vec2::new(menu_w, menu_h))
}

/// Returns `true` when mouse-wheel / trackpad-pinch zoom at `pointer_pos` should zoom the
/// comparison stage. Blocks stage zoom while a modal is open, when the pointer is outside
/// `stage_rect`, over the floating inspection toolbar, or over an open A/B slot dropdown
/// (even when the dropdown does not overflow or has reached its scroll boundary).
pub fn should_stage_handle_wheel_zoom(
    modal_open: bool,
    stage_rect: Rect,
    toolbar_rect: Rect,
    open_slot_menu_rect: Option<Rect>,
    pointer_pos: Option<Pos2>,
) -> bool {
    if modal_open {
        return false;
    }
    let Some(pos) = pointer_pos else {
        return false;
    };
    if !stage_rect.contains(pos) || toolbar_rect.contains(pos) {
        return false;
    }
    if open_slot_menu_rect.is_some_and(|menu| menu.contains(pos)) {
        return false;
    }
    true
}

/// Computes the stable width for the inline image-label editor when clicking the pencil button,
/// matching `DesktopImageName.tsx`:
/// - Fits the entire label cleanly without horizontal scroll when space allows.
/// - Never shrinks narrower than the label displayed prior to clicking the pencil.
/// - Stays within `available_width` and remains fixed while typing.
pub fn compute_inline_editor_width(
    full_label_width: f32,
    displayed_label_width: f32,
    available_width: f32,
) -> f32 {
    let input_chrome = 22.0f32; // 7px*2 padding + 2px border + 6px caret headroom
    let avail = available_width.max(60.0);
    let fit_full = full_label_width + input_chrome;
    if fit_full <= avail {
        fit_full.max(96.0).max(displayed_label_width).min(avail)
    } else {
        avail.max(displayed_label_width).min(avail)
    }
}

/// Adaptive display density for the Side-by-Side pane-count control in the header so it never
/// crowds or overlaps the centered `Upscale Compare` brand on any window width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneSelectorTier {
    /// `PANES` eyebrow + `[ − | N panes ▾ | + ]`
    EyebrowAndFull,
    /// `[ − | N panes ▾ | + ]`
    FullNoEyebrow,
    /// `[ − | N ▾ | + ]`
    CompactStepper,
    /// `[ N ▾ ]`
    DropdownOnly,
    /// Window is too narrow to place beside the centered brand safely.
    Hidden,
}

/// Chooses the richest pane-count selector variant that fits strictly to the left of the centered
/// brand with comfortable breathing room (`available_width = brand_left - 14.0 - (mode_right + 12.0)`).
pub fn compute_pane_selector_tier(available_width: f32) -> PaneSelectorTier {
    if available_width >= 216.0 {
        PaneSelectorTier::EyebrowAndFull
    } else if available_width >= 152.0 {
        PaneSelectorTier::FullNoEyebrow
    } else if available_width >= 112.0 {
        PaneSelectorTier::CompactStepper
    } else if available_width >= 54.0 {
        PaneSelectorTier::DropdownOnly
    } else {
        PaneSelectorTier::Hidden
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeaderRightButtonsLayout {
    pub manage_rect: Rect,
    pub export_rect: Rect,
    pub export_show_label: bool,
}

/// Computes non-overlapping top-bar rects for the secondary `Export` button immediately to the
/// left of the primary `Manage Images` button. Collapses `Export` to a compact 36×36 icon-only
/// secondary button on very narrow viewports so it never collides with the centered brand.
pub fn compute_header_right_buttons_layout(
    header_rect: Rect,
    brand_right_x: f32,
    manage_w: f32,
    export_full_w: f32,
) -> HeaderRightButtonsLayout {
    let btn_h = 36.0f32;
    let gap = 8.0f32;
    let top = header_rect.center().y - btn_h * 0.5;
    let manage_rect = Rect::from_min_size(
        Pos2::new(header_rect.right() - manage_w, top),
        Vec2::new(manage_w, btn_h),
    );
    let min_left_x = brand_right_x + 12.0;
    let full_export_left = manage_rect.left() - gap - export_full_w;
    if full_export_left >= min_left_x {
        HeaderRightButtonsLayout {
            manage_rect,
            export_rect: Rect::from_min_size(
                Pos2::new(full_export_left, top),
                Vec2::new(export_full_w, btn_h),
            ),
            export_show_label: true,
        }
    } else {
        let icon_w = btn_h;
        HeaderRightButtonsLayout {
            manage_rect,
            export_rect: Rect::from_min_size(
                Pos2::new(manage_rect.left() - gap - icon_w, top),
                Vec2::new(icon_w, btn_h),
            ),
            export_show_label: false,
        }
    }
}

/// Computes the anchored dropdown rectangle below the header pane-count trigger, matching the
/// trigger's width snugly while guaranteeing the widest option label fits without clipping
/// and staying clamped within `6px` of viewport edges.
pub fn compute_pane_menu_rect(
    trigger: Rect,
    max_label_width: f32,
    item_count: usize,
    viewport: Rect,
) -> Rect {
    let gap = 6.0f32;
    let frame_pad = 4.0f32; // 3px inner margin + 1px border per side
    let item_pad_x = 20.0f32; // 10px left + 10px right
    let row_h = 30.0f32;
    let min_content_w = (max_label_width + item_pad_x + frame_pad * 2.0).ceil();
    let menu_w = trigger
        .width()
        .max(min_content_w)
        .min((viewport.width() - gap * 2.0).max(60.0));
    let raw_h = item_count.max(1) as f32 * row_h + frame_pad * 2.0;
    let max_h = (viewport.bottom() - gap - (trigger.bottom() + gap)).max(row_h + frame_pad * 2.0);
    let menu_h = raw_h.min(max_h);
    let min_x = viewport.left() + gap;
    let max_x = (viewport.right() - gap - menu_w).max(min_x);
    let left = trigger.left().clamp(min_x, max_x);
    let top =
        (trigger.bottom() + gap).min((viewport.bottom() - gap - menu_h).max(viewport.top() + gap));
    Rect::from_min_size(Pos2::new(left, top), Vec2::new(menu_w, menu_h))
}

/// Non-overlapping layout rectangles for a single column in the 3–10 pane bottom slot bar.
/// Guarantees that the letter badge, dropdown trigger, and rename pencil button all remain
/// strictly inside `col_rect` and clickable even at 10 panes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultiSlotLayout {
    pub badge_rect: Rect,
    pub trigger_rect: Rect,
    pub pencil_rect: Rect,
    pub top_row: Rect,
    pub max_label_width: f32,
    pub chevron_size: f32,
    pub badge_font_size: f32,
    pub info_left: f32,
    pub info_max_width: f32,
}

pub fn compute_multi_slot_layout(col_rect: Rect, measured_label_width: f32) -> MultiSlotLayout {
    let w = col_rect.width().max(1.0);
    let (pad_x, badge_size, badge_gap, pencil_w, pencil_gap, chevron_size, badge_font_size) =
        if w >= 210.0 {
            (12.0f32, 26.0f32, 8.0f32, 24.0f32, 3.0f32, 13.0f32, 11.0f32)
        } else if w >= 130.0 {
            (8.0f32, 24.0f32, 6.0f32, 22.0f32, 2.0f32, 12.0f32, 10.5f32)
        } else if w >= 66.0 {
            (4.0f32, 20.0f32, 4.0f32, 20.0f32, 2.0f32, 11.0f32, 10.0f32)
        } else {
            // Ultra-narrow fallback: proportionally fit badge, chevron trigger, and pencil inside col_rect.
            let pad = 2.0f32.min(w * 0.04);
            let inner = (w - pad * 2.0).max(12.0);
            let b = (inner * 0.30).clamp(12.0, 18.0);
            let p = (inner * 0.30).clamp(12.0, 18.0);
            (pad, b, 2.0f32, p, 1.0f32, 10.0f32, 9.0f32)
        };

    let inner_left = col_rect.left() + pad_x;
    let inner_right = (col_rect.right() - pad_x).max(inner_left + 1.0);
    let top_y = col_rect.top() + 9.0;
    let row_h = 29.0f32;

    let centered_badge_y = col_rect.center().y - badge_size * 0.5;
    let badge_y = if w >= 160.0 {
        centered_badge_y
    } else {
        // When metadata wraps below the badge (info_left == inner_left), keep 2px clearance.
        let max_badge_y = top_y + row_h + 4.0 - badge_size - 2.0;
        centered_badge_y.min(max_badge_y).max(top_y)
    };
    let badge_rect = Rect::from_min_size(Pos2::new(inner_left, badge_y), Vec2::splat(badge_size));

    let fields_left = (badge_rect.right() + badge_gap).min(inner_right);
    let top_row = Rect::from_min_max(
        Pos2::new(fields_left, top_y),
        Pos2::new(inner_right, top_y + row_h),
    );

    let max_trigger_w = (top_row.width() - pencil_w - pencil_gap).max(chevron_size + 4.0);
    let trigger_chrome = 2.0 + 3.0 + chevron_size + 2.0;
    let max_label_width = (max_trigger_w - trigger_chrome).max(0.0);
    let desired_trigger_w = if max_label_width >= 8.0 {
        (2.0 + measured_label_width.min(max_label_width) + 3.0 + chevron_size + 2.0)
            .clamp(chevron_size + 6.0, max_trigger_w)
    } else {
        max_trigger_w
    };
    let trigger_w =
        desired_trigger_w.min((inner_right - fields_left - pencil_w - pencil_gap).max(1.0));
    let trigger_rect = Rect::from_min_size(top_row.min, Vec2::new(trigger_w, row_h));

    let pencil_left =
        (trigger_rect.right() + pencil_gap).min((inner_right - pencil_w).max(trigger_rect.right()));
    let pencil_right = (pencil_left + pencil_w).min(inner_right);
    let pencil_rect = Rect::from_min_max(
        Pos2::new(pencil_left, top_y),
        Pos2::new(pencil_right.max(pencil_left + 1.0), top_y + row_h),
    );

    // On narrower columns (< 160px), align metadata flush with inner_left below the badge so it
    // gets the full column width instead of being squeezed behind the badge.
    let (info_left, info_max_width) = if w >= 160.0 {
        (fields_left, (inner_right - fields_left).max(1.0))
    } else {
        (inner_left, (inner_right - inner_left).max(1.0))
    };

    MultiSlotLayout {
        badge_rect,
        trigger_rect,
        pencil_rect,
        top_row,
        max_label_width,
        chevron_size,
        badge_font_size,
        info_left,
        info_max_width,
    }
}

/// Computes an elevated floating inline-editor rectangle for narrow multi-pane columns so
/// renaming stays comfortable and never clips past viewport edges even on Slot J at 10 panes.
pub fn compute_floating_inline_editor_rect(
    top_row: Rect,
    full_label_width: f32,
    viewport: Rect,
) -> Rect {
    let margin = 6.0f32;
    let max_w = (viewport.width() - margin * 2.0).max(120.0);
    let desired_w = (full_label_width + 22.0).clamp(220.0, max_w);
    let min_x = viewport.left() + margin;
    let max_x = (viewport.right() - margin - desired_w).max(min_x);
    let left = top_row.left().clamp(min_x, max_x);
    Rect::from_min_size(Pos2::new(left, top_row.top()), Vec2::new(desired_w, 29.0))
}

/// Computes the top-left overlay badge rectangle inside a single multi-pane stage column (`3..=10`
/// panes), guaranteeing the badge never exceeds its pane bounds. Returns `(rect, show_label)`.
pub fn compute_pane_overlay_badge_layout(pane_rect: Rect, text_width: f32) -> (Rect, bool) {
    let pad_x = if pane_rect.width() >= 180.0 {
        10.0
    } else {
        6.0
    };
    let pad_y = 12.0;
    let max_w = (pane_rect.width() - pad_x * 2.0).max(24.0);
    let badge_h = 30.0f32;
    let show_label = max_w >= 54.0;
    let badge_w = if show_label {
        let max_text_w = (max_w - 44.0).max(8.0);
        (5.0 + 21.0 + 8.0 + text_width.min(max_text_w) + 10.0).min(max_w)
    } else {
        31.0f32.min(max_w)
    };
    let rect = Rect::from_min_size(
        Pos2::new(pane_rect.left() + pad_x, pane_rect.top() + pad_y),
        Vec2::new(badge_w, badge_h),
    );
    (rect, show_label)
}

/// Returns `(fill, top_inset_highlight)` for the landing-screen `Open Images` hero button.
///
/// Resting and hovered states preserve the exact CSS `.upload-hero` fill and `0 1px 0 #d2f7b645 inset`
/// top bevel. When disabled/busy (while the native file picker is open or images are loading), the
/// top inset highlight dims proportionally using premultiplied sRGB channels so `egui`'s gamma-space
/// `One / OneMinusSrcAlpha` blending produces a subtle dimmed bevel instead of a bright top strip.
pub fn hero_button_colors(enabled: bool, hovered: bool) -> (Color32, Color32) {
    if !enabled {
        (
            Color32::from_rgb(0x6c, 0x85, 0x58),
            Color32::from_rgba_premultiplied(0x22, 0x2a, 0x1c, 0x45),
        )
    } else if hovered {
        (
            ACCENT_HOVER,
            Color32::from_rgba_unmultiplied(0xd2, 0xf7, 0xb6, 0x45),
        )
    } else {
        (
            ACCENT,
            Color32::from_rgba_unmultiplied(0xd2, 0xf7, 0xb6, 0x45),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ActiveModal {
    ManageImages,
    Export,
    WatchFolder,
    WatchFolderGuide,
    AlignmentMismatch(AlignmentMode),
    Metadata,
    Help,
    Privacy { return_to_help: bool },
    SupportedFormats { return_to_manage: bool },
}

impl ActiveModal {
    fn key(&self) -> &'static str {
        match self {
            ActiveModal::ManageImages => "manage_images",
            ActiveModal::Export => "export",
            ActiveModal::WatchFolder => "watch_folder",
            ActiveModal::WatchFolderGuide => "watch_folder_guide",
            ActiveModal::AlignmentMismatch(_) => "alignment_mismatch",
            ActiveModal::Metadata => "metadata",
            ActiveModal::Help => "help",
            ActiveModal::Privacy { .. } => "privacy",
            ActiveModal::SupportedFormats { .. } => "supported_formats",
        }
    }

    fn title(&self) -> &'static str {
        match self {
            ActiveModal::ManageImages => "Your images",
            ActiveModal::Export => "Export",
            ActiveModal::WatchFolder => "Watch folder",
            ActiveModal::WatchFolderGuide => "Watch folder setup guide",
            ActiveModal::AlignmentMismatch(_) => "Image size mismatch",
            ActiveModal::Metadata => "Comparison details",
            ActiveModal::Help => "A closer look at every pixel",
            ActiveModal::Privacy { .. } => "Your images, your choice",
            ActiveModal::SupportedFormats { .. } => "Supported formats",
        }
    }

    fn is_wide(&self) -> bool {
        matches!(self, ActiveModal::Metadata)
    }
}

struct DividerDrag {
    grab: f64,
    initial_split: f64,
}

struct InlineRename {
    slot: usize,
    image_index: usize,
    draft: String,
    width: f32,
    floating: bool,
    just_opened: bool,
}

struct MetadataDraftEntry {
    image: ImageEntry,
    active_slot: Option<usize>,
}

struct MetadataDraft {
    metadata: ComparisonMetadata,
    entries: Vec<MetadataDraftEntry>,
    error: String,
}

struct ExportDraft {
    selected_ids: HashSet<String>,
    organize_by_game: bool,
}

enum PickerResult {
    LoadImages {
        action: LoadAction,
        paths: Vec<PathBuf>,
    },
    ExportComparison {
        result: Result<Option<PathBuf>, String>,
    },
    ExportScreenshots {
        result: Result<Option<ScreenshotExportReport>, String>,
    },
    ImportComparison {
        path: Option<PathBuf>,
    },
    PickWatchFolder {
        entry_id: Option<String>,
        path: Option<PathBuf>,
    },
    PickOptiScalerFolder {
        entry_id: String,
        path: Option<PathBuf>,
    },
}

struct PendingImport {
    file: ComparisonFile,
    plan_entries: Vec<ImageEntry>,
}

struct WatchCapture {
    path: PathBuf,
    optiscaler: Option<OptiScalerState>,
    detected_game: Option<String>,
}

type OptiScalerPreviewResult = Result<Option<(PathBuf, OptiScalerState)>, String>;

pub struct UpscaleCompareApp {
    state: ComparisonState,
    render_state: egui_wgpu::RenderState,
    loader: BackgroundLoader,
    next_batch_id: u64,
    active_batch_id: Option<u64>,
    staged_entries: Vec<ImageEntry>,
    staged_embedded_session_meta: Vec<EmbeddedSessionMetadata>,
    staged_import_failures: Vec<(PathBuf, String)>,
    reloading_texture_ids: HashSet<String>,
    thumbnails: HashMap<String, TextureHandle>,
    picker_tx: Sender<PickerResult>,
    picker_rx: Receiver<PickerResult>,
    picker_open: bool,
    loading: bool,
    error_message: Option<String>,
    notice_message: Option<(String, Instant)>,
    modal: Option<ActiveModal>,
    #[cfg(windows)]
    supported_formats_show_wic: bool,
    last_modal_key: Option<&'static str>,
    pending_backdrop_stage_layers: Option<Vec<ImageLayerDraw>>,
    backdrop_font_gen: u64,
    last_ppp: f32,
    metadata_draft: Option<MetadataDraft>,
    export_draft: Option<ExportDraft>,
    inline_rename: Option<InlineRename>,
    open_slot_menu: Option<usize>,
    slot_menu_just_opened: bool,
    last_slot_menu_rect: Option<Rect>,
    open_pane_menu: bool,
    last_pane_menu_rect: Option<Rect>,
    divider_drag: Option<DividerDrag>,
    desired_pan_cursor: PanCursor,
    fullscreen: bool,
    last_stage_rect: Rect,
    session_path: Option<PathBuf>,
    session_writer: Option<BackgroundSessionWriter>,
    last_session_dirty: Option<Instant>,
    pending_restore_session: Option<SavedSession>,
    pending_import: Option<PendingImport>,
    watch_config_path: Option<PathBuf>,
    watch_entries: Vec<WatchEntry>,
    watch_editing_entry_id: Option<String>,
    watch_config_dirty: bool,
    watch_watcher: Option<FolderWatcher>,
    watch_queue: VecDeque<WatchCapture>,
    pending_watch_optiscaler: Option<OptiScalerState>,
    pending_watch_game: Option<String>,
    watch_loading_active: bool,
    watch_modal_error: Option<String>,
    watch_preview_reader: Option<OptiScalerDirReader>,
    watch_preview_cache: Option<(PathBuf, Instant, OptiScalerPreviewResult)>,
    watch_limit_notified: bool,
}

impl UpscaleCompareApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cli_paths: Vec<PathBuf>) -> Self {
        let render_state = cc
            .wgpu_render_state
            .clone()
            .expect("wgpu render state must be available");
        GpuImageStore::init(&render_state);
        crate::win32_move::install_smooth_move_subclass(cc);
        configure_fonts(&cc.egui_ctx);
        configure_visuals(&cc.egui_ctx);

        let ctx_clone = cc.egui_ctx.clone();
        let loader = BackgroundLoader::spawn(move || {
            ctx_clone.request_repaint();
        });
        let (picker_tx, picker_rx) = mpsc::channel();
        let session_path = default_session_path();
        let session_writer = session_path.clone().map(BackgroundSessionWriter::spawn);
        let watch_config_path = default_watch_config_path();
        let watch_entries = watch_config_path
            .as_deref()
            .map(load_watch_config_or_default)
            .unwrap_or_default();

        let mut app = Self {
            state: ComparisonState::default(),
            render_state,
            loader,
            next_batch_id: 1,
            active_batch_id: None,
            staged_entries: Vec::new(),
            staged_embedded_session_meta: Vec::new(),
            staged_import_failures: Vec::new(),
            reloading_texture_ids: HashSet::new(),
            thumbnails: HashMap::new(),
            picker_tx,
            picker_rx,
            picker_open: false,
            loading: false,
            error_message: None,
            notice_message: None,
            modal: None,
            #[cfg(windows)]
            supported_formats_show_wic: false,
            last_modal_key: None,
            pending_backdrop_stage_layers: None,
            backdrop_font_gen: 1,
            last_ppp: cc.egui_ctx.pixels_per_point(),
            metadata_draft: None,
            export_draft: None,
            inline_rename: None,
            open_slot_menu: None,
            slot_menu_just_opened: false,
            last_slot_menu_rect: None,
            open_pane_menu: false,
            last_pane_menu_rect: None,
            divider_drag: None,
            desired_pan_cursor: PanCursor::Default,
            fullscreen: false,
            last_stage_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0)),
            session_path,
            session_writer,
            last_session_dirty: None,
            pending_restore_session: None,
            pending_import: None,
            watch_config_path,
            watch_entries,
            watch_editing_entry_id: None,
            watch_config_dirty: false,
            watch_watcher: None,
            watch_queue: VecDeque::new(),
            pending_watch_optiscaler: None,
            pending_watch_game: None,
            watch_loading_active: false,
            watch_modal_error: None,
            watch_preview_reader: None,
            watch_preview_cache: None,
            watch_limit_notified: false,
        };

        if !cli_paths.is_empty() {
            if cli_paths.len() == 1 && is_comparison_json_path(&cli_paths[0]) {
                app.begin_import_comparison(cli_paths[0].clone());
            } else if cli_paths.len() > MAX_IMAGES {
                app.error_message = Some(format!("Select up to {MAX_IMAGES} images."));
            } else {
                app.submit_batch(LoadAction::ReplaceAll, cli_paths);
            }
        } else if let Some(path) = app.session_path.clone() {
            match load_session_from(&path) {
                Ok(Some(saved)) => {
                    let entries = saved.images.clone();
                    app.pending_restore_session = Some(saved);
                    app.submit_batch(LoadAction::RestoreSession(entries), Vec::new());
                }
                Ok(None) => {}
                Err(err) => {
                    app.error_message = Some(err);
                }
            }
        }

        app
    }

    fn alloc_batch_id(&mut self) -> u64 {
        let id = self.next_batch_id;
        self.next_batch_id = self.next_batch_id.wrapping_add(1).max(1);
        id
    }

    fn submit_batch(&mut self, action: LoadAction, paths: Vec<PathBuf>) {
        let batch_id = self.alloc_batch_id();
        self.active_batch_id = Some(batch_id);
        self.staged_entries.clear();
        self.staged_embedded_session_meta.clear();
        self.staged_import_failures.clear();
        self.loading = true;
        self.loader.submit(LoadRequest {
            batch_id,
            action,
            paths,
        });
    }

    fn request_file_dialog(&mut self, ctx: &egui::Context, action: LoadAction) {
        if self.loading || self.picker_open {
            return;
        }
        self.picker_open = true;
        let tx = self.picker_tx.clone();
        let ctx_clone = ctx.clone();
        let single = matches!(action, LoadAction::ReplaceOne(_));

        std::thread::Builder::new()
            .name("file-picker".to_string())
            .spawn(move || {
                let all_exts = crate::wic::all_supported_image_extensions();
                let ext_refs: Vec<&str> = all_exts.iter().map(String::as_str).collect();
                let filter_label = if crate::wic::discovered_wic_extensions().is_empty() {
                    "Images (PNG, JPEG, WebP, BMP, TIFF, AVIF, HEIC, HEIF, JXL, JXR)"
                } else {
                    "Images (PNG, JPEG, WebP, BMP, TIFF, AVIF, HEIC, HEIF, JXL, JXR + system codecs)"
                };
                let dialog = rfd::FileDialog::new()
                    .set_title("Choose comparison images")
                    .add_filter(filter_label, &ext_refs);
                let paths = if single {
                    dialog.pick_file().into_iter().collect()
                } else {
                    dialog.pick_files().unwrap_or_default()
                };
                let _ = tx.send(PickerResult::LoadImages { action, paths });
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn request_export_dialog(&mut self, ctx: &egui::Context) {
        if self.loading || self.picker_open || !self.state.has_images() {
            return;
        }
        if let Some(rename) = self.inline_rename.take() {
            self.state.rename_image(rename.image_index, &rename.draft);
            self.save_session_now();
        }
        self.open_slot_menu = None;
        self.open_pane_menu = false;
        self.last_pane_menu_rect = None;

        let comparison_file = match ComparisonFile::from_state(&self.state) {
            Ok(file) => file,
            Err(err) => {
                self.error_message = Some(err);
                self.notice_message = None;
                return;
            }
        };
        let default_name = default_export_filename();
        let initial_dir = self
            .state
            .images
            .first()
            .and_then(|entry| entry.path.parent())
            .filter(|dir| dir.exists())
            .map(PathBuf::from);

        self.picker_open = true;
        let tx = self.picker_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::Builder::new()
            .name("export-picker".to_string())
            .spawn(move || {
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Export comparison")
                    .set_file_name(&default_name)
                    .add_filter("Upscale Compare JSON (*.json)", &["json"]);
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                let result = match dialog.save_file() {
                    Some(mut path) => {
                        if path.extension().is_none() {
                            path.set_extension("json");
                        }
                        save_comparison_file(&path, &comparison_file).map(|()| Some(path))
                    }
                    None => Ok(None),
                };
                let _ = tx.send(PickerResult::ExportComparison { result });
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn open_export_modal(&mut self) {
        if self.loading || self.picker_open || !self.state.has_images() {
            return;
        }
        if let Some(rename) = self.inline_rename.take() {
            self.state.rename_image(rename.image_index, &rename.draft);
            self.save_session_now();
        }
        self.open_slot_menu = None;
        self.open_pane_menu = false;
        self.last_pane_menu_rect = None;
        let selected_ids: HashSet<String> =
            self.state.images.iter().map(|img| img.id.clone()).collect();
        self.export_draft = Some(ExportDraft {
            selected_ids,
            organize_by_game: true,
        });
        self.modal = Some(ActiveModal::Export);
    }

    fn request_export_screenshots_dialog(
        &mut self,
        ctx: &egui::Context,
        entries: Vec<ImageEntry>,
        options: ScreenshotExportOptions,
    ) {
        if self.loading || self.picker_open || entries.is_empty() {
            return;
        }
        let comparison_meta = self.state.metadata.clone();
        let initial_dir = entries
            .first()
            .and_then(|entry| entry.path.parent())
            .filter(|dir| dir.exists())
            .map(PathBuf::from);

        self.picker_open = true;
        let tx = self.picker_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::Builder::new()
            .name("export-screenshots-picker".to_string())
            .spawn(move || {
                let mut dialog =
                    rfd::FileDialog::new().set_title("Choose destination folder for screenshots");
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                let result = match dialog.pick_folder() {
                    Some(dest_dir) => export_screenshots_to_folder_with_options(
                        &dest_dir,
                        &entries,
                        &comparison_meta,
                        options,
                    )
                    .map(Some),
                    None => Ok(None),
                };
                let _ = tx.send(PickerResult::ExportScreenshots { result });
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn request_import_dialog(&mut self, ctx: &egui::Context) {
        if self.loading || self.picker_open {
            return;
        }
        self.open_slot_menu = None;
        self.open_pane_menu = false;
        self.last_pane_menu_rect = None;

        let initial_dir = self
            .state
            .images
            .first()
            .and_then(|entry| entry.path.parent())
            .filter(|dir| dir.exists())
            .map(PathBuf::from);

        self.picker_open = true;
        let tx = self.picker_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::Builder::new()
            .name("import-picker".to_string())
            .spawn(move || {
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Import comparison")
                    .add_filter("Upscale Compare JSON (*.json)", &["json"]);
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                let path = dialog.pick_file();
                let _ = tx.send(PickerResult::ImportComparison { path });
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn is_watching(&self) -> bool {
        self.watch_watcher.is_some()
    }

    fn enabled_watch_entry_count(&self) -> usize {
        self.watch_entries.iter().filter(|e| e.enabled).count()
    }

    fn save_watch_config_now(&mut self) {
        self.watch_config_dirty = false;
        if let Some(path) = &self.watch_config_path {
            let _ = save_watch_config_to(path, &self.watch_entries);
        }
    }

    fn sync_live_watcher(&mut self, ctx: &egui::Context, show_toast: bool) {
        if !self.is_watching() {
            return;
        }
        if self.enabled_watch_entry_count() == 0 {
            self.stop_watch_folder();
            if show_toast {
                self.notice_message =
                    Some(("Stopped watching folders".to_string(), Instant::now()));
            }
        } else {
            self.start_watch_folder(ctx, show_toast);
        }
    }

    fn flush_watch_config_if_dirty(&mut self, ctx: &egui::Context) {
        if self.watch_config_dirty {
            self.save_watch_config_now();
            self.sync_live_watcher(ctx, false);
        }
    }

    fn open_watch_folder_modal(&mut self) {
        self.open_slot_menu = None;
        self.open_pane_menu = false;
        self.last_pane_menu_rect = None;
        self.watch_modal_error = None;
        self.watch_preview_cache = None;
        if let Some(editing_id) = &self.watch_editing_entry_id {
            if !self.watch_entries.iter().any(|e| &e.id == editing_id) {
                self.watch_editing_entry_id = None;
            }
        }
        self.modal = Some(ActiveModal::WatchFolder);
    }

    fn request_watch_folder_dialog(&mut self, ctx: &egui::Context, entry_id: Option<String>) {
        if self.picker_open {
            return;
        }
        let initial_dir = entry_id
            .as_deref()
            .and_then(|id| self.watch_entries.iter().find(|e| e.id == id))
            .map(|e| e.screenshot_folder.clone())
            .filter(|dir| dir.exists())
            .or_else(|| {
                self.watch_entries
                    .last()
                    .map(|e| e.screenshot_folder.clone())
                    .filter(|dir| dir.exists())
            })
            .or_else(|| {
                self.state
                    .images
                    .first()
                    .and_then(|entry| entry.path.parent())
                    .filter(|dir| dir.exists())
                    .map(PathBuf::from)
            });

        self.picker_open = true;
        let tx = self.picker_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::Builder::new()
            .name("watch-folder-picker".to_string())
            .spawn(move || {
                let mut dialog =
                    rfd::FileDialog::new().set_title("Choose screenshot folder to watch");
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                let path = dialog.pick_folder();
                let _ = tx.send(PickerResult::PickWatchFolder { entry_id, path });
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn request_optiscaler_folder_dialog(&mut self, ctx: &egui::Context, entry_id: String) {
        if self.picker_open {
            return;
        }
        let entry = self.watch_entries.iter().find(|e| e.id == entry_id);
        let initial_dir = entry
            .and_then(|e| e.optiscaler_folder.clone())
            .filter(|dir| dir.exists())
            .or_else(|| {
                entry
                    .map(|e| e.screenshot_folder.clone())
                    .filter(|d| d.exists())
            });

        self.picker_open = true;
        let tx = self.picker_tx.clone();
        let ctx_clone = ctx.clone();

        std::thread::Builder::new()
            .name("optiscaler-folder-picker".to_string())
            .spawn(move || {
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Choose OptiScaler folder (containing OptiScaler.ini)");
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                let path = dialog.pick_folder();
                let _ = tx.send(PickerResult::PickOptiScalerFolder { entry_id, path });
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn start_watch_folder(&mut self, ctx: &egui::Context, show_toast: bool) {
        self.save_watch_config_now();
        let enabled_entries: Vec<WatchEntry> = self
            .watch_entries
            .iter()
            .filter(|e| e.enabled && !e.screenshot_folder.as_os_str().is_empty())
            .cloned()
            .collect();
        if enabled_entries.is_empty() {
            self.watch_modal_error = Some(if self.watch_entries.is_empty() {
                "Add a screenshot folder to watch first.".to_string()
            } else {
                "Enable at least one watch folder entry first.".to_string()
            });
            return;
        }

        self.stop_watch_folder();
        let cfg = WatchConfig::from_entries(enabled_entries.clone());
        let ctx_clone = ctx.clone();
        match FolderWatcher::start(cfg, move || {
            ctx_clone.request_repaint();
        }) {
            Ok(watcher) => {
                let active_count = watcher.active_entry_count();
                self.watch_watcher = Some(watcher);
                self.watch_modal_error = None;
                self.watch_limit_notified = false;
                if show_toast {
                    let msg = if active_count == 1 {
                        let only = &enabled_entries[0];
                        let title = only.display_title();
                        if only.optiscaler_folder.is_some() {
                            format!("Watching {title} with OptiScaler")
                        } else {
                            format!("Watching {title} for new screenshots")
                        }
                    } else {
                        format!("Watching {active_count} folders for new screenshots")
                    };
                    self.error_message = None;
                    self.notice_message = Some((msg, Instant::now()));
                }
            }
            Err(err) => {
                self.watch_modal_error = Some(err);
            }
        }
    }

    fn stop_watch_folder(&mut self) {
        if let Some(mut watcher) = self.watch_watcher.take() {
            watcher.stop();
        }
        self.watch_queue.clear();
        self.watch_limit_notified = false;
    }

    fn optiscaler_folder_preview_for(&mut self, path: &std::path::Path) -> OptiScalerPreviewResult {
        let now = Instant::now();
        if let Some((cached_path, fetched_at, res)) = &self.watch_preview_cache {
            if cached_path.as_path() == path
                && now.duration_since(*fetched_at) < Duration::from_secs(1)
            {
                return res.clone();
            }
        }
        let needs_new = self
            .watch_preview_reader
            .as_ref()
            .is_none_or(|reader| reader.source() != path);
        if needs_new {
            self.watch_preview_reader = Some(OptiScalerDirReader::new(path.to_path_buf()));
        }
        let res = self
            .watch_preview_reader
            .as_mut()
            .expect("watch_preview_reader was just initialized")
            .refresh();
        self.watch_preview_cache = Some((path.to_path_buf(), now, res.clone()));
        res
    }

    fn begin_import_comparison(&mut self, path: PathBuf) {
        if self.loading || self.picker_open {
            return;
        }
        let file = match load_comparison_file(&path) {
            Ok(file) => file,
            Err(err) => {
                self.error_message = Some(err);
                self.notice_message = None;
                return;
            }
        };

        self.error_message = None;
        self.notice_message = None;
        let gpu_ids = GpuImageStore::all_image_ids(&self.render_state);
        let plan_entries = file.build_import_plan(
            self.state
                .images
                .iter()
                .map(|e| e.id.as_str())
                .chain(self.staged_entries.iter().map(|e| e.id.as_str()))
                .chain(self.thumbnails.keys().map(String::as_str))
                .chain(gpu_ids.iter().map(String::as_str)),
        );
        self.pending_import = Some(PendingImport {
            file,
            plan_entries: plan_entries.clone(),
        });
        self.submit_batch(LoadAction::ImportComparison(plan_entries), Vec::new());
    }

    fn enqueue_paths(&mut self, paths: Vec<PathBuf>, action: LoadAction) {
        if paths.is_empty() || self.loading || self.picker_open {
            return;
        }
        self.error_message = None;
        self.notice_message = None;
        let max_allowed = match action {
            LoadAction::ReplaceAll => MAX_IMAGES,
            LoadAction::ReplaceOne(_) => 1,
            LoadAction::Add | LoadAction::WatchAdd => {
                MAX_IMAGES.saturating_sub(self.state.images.len())
            }
            LoadAction::RestoreSession(_)
            | LoadAction::ImportComparison(_)
            | LoadAction::ReloadTexture(_) => MAX_IMAGES,
        };
        if paths.len() > max_allowed {
            self.error_message = Some(match action {
                LoadAction::ReplaceAll => format!("Select up to {MAX_IMAGES} images."),
                LoadAction::ReplaceOne(_) => "Choose one replacement image.".to_string(),
                LoadAction::Add | LoadAction::WatchAdd => {
                    if max_allowed == 0 {
                        format!(
                            "A session can contain up to {MAX_IMAGES} images. Remove an image to add another."
                        )
                    } else {
                        let noun = if max_allowed == 1 { "image" } else { "images" };
                        format!(
                            "You can add up to {max_allowed} more {noun} (up to {MAX_IMAGES} total)."
                        )
                    }
                }
                LoadAction::RestoreSession(_)
                | LoadAction::ImportComparison(_)
                | LoadAction::ReloadTexture(_) => String::new(),
            });
            return;
        }

        self.submit_batch(action, paths);
    }

    fn upload_single_decoded(&mut self, ctx: &egui::Context, mut img: DecodedImage) -> ImageEntry {
        // Guarantee the uploaded texture and thumbnail keys can never collide with any existing
        // session image, staged entry, thumbnail, or resident GPU texture.
        let gpu_ids = GpuImageStore::all_image_ids(&self.render_state);
        let collides = img.entry.id.trim().is_empty()
            || self.state.images.iter().any(|e| e.id == img.entry.id)
            || self.staged_entries.iter().any(|e| e.id == img.entry.id)
            || self.thumbnails.contains_key(&img.entry.id)
            || gpu_ids.iter().any(|id| id == &img.entry.id);
        if collides {
            let used = self
                .state
                .images
                .iter()
                .map(|e| e.id.as_str())
                .chain(self.staged_entries.iter().map(|e| e.id.as_str()))
                .chain(self.thumbnails.keys().map(String::as_str))
                .chain(gpu_ids.iter().map(String::as_str));
            img.entry.id = crate::loader::generate_unique_image_id(used);
        } else {
            crate::loader::advance_image_id_past(&img.entry.id);
        }

        // Upload full-resolution pixels directly to GPU and drop CPU Vec<u8> immediately.
        GpuImageStore::upload_image(
            &self.render_state,
            &img.entry.id,
            img.entry.width,
            img.entry.height,
            &img.rgba,
        );
        drop(img.rgba);

        // Keep only the tiny thumbnail (~34 KB) for the Manage Images dialog.
        let thumb_image = egui::ColorImage::from_rgba_unmultiplied(
            [img.thumbnail.width as usize, img.thumbnail.height as usize],
            &img.thumbnail.rgba,
        );
        let handle = ctx.load_texture(
            format!("thumb-{}", img.entry.id),
            thumb_image,
            TextureOptions::LINEAR,
        );
        self.thumbnails.insert(img.entry.id.clone(), handle);
        img.entry
    }

    fn active_pinned_ids(&self) -> Vec<String> {
        let mut pinned = Vec::with_capacity(self.state.active_pane_count());
        for idx in self.state.active_slots() {
            if let Some(img) = self.state.images.get(idx) {
                if !pinned.contains(&img.id) {
                    pinned.push(img.id.clone());
                }
            }
        }
        pinned
    }

    fn sync_gpu_cache(&mut self) {
        let keep_ids: Vec<String> = self.state.images.iter().map(|i| i.id.clone()).collect();
        GpuImageStore::retain_images(&self.render_state, &keep_ids);
        self.thumbnails.retain(|id, _| keep_ids.contains(id));
        self.reloading_texture_ids
            .retain(|id| keep_ids.contains(id));
        let pinned = self.active_pinned_ids();
        GpuImageStore::touch_and_enforce_budget(&self.render_state, &pinned);
        self.backdrop_font_gen = self.backdrop_font_gen.wrapping_add(1);
    }

    /// Ensures the currently visible image(s) are resident in GPU VRAM. Normal 20 × 4K sessions
    /// stay 100% resident inside the 1 GiB budget; if extreme 8K/64 MP images caused LRU eviction
    /// of an inactive texture, switching back to it re-uploads lazily on the background thread.
    fn ensure_active_textures_loaded(&mut self) {
        if self.loading {
            return;
        }
        let mut visible: Vec<ImageEntry> = Vec::with_capacity(self.state.active_pane_count());
        let mut seen = HashSet::new();
        for idx in self.state.active_slots() {
            if let Some(img) = self.state.images.get(idx) {
                if seen.insert(img.id.clone()) {
                    visible.push(img.clone());
                }
            }
        }
        if visible.is_empty() {
            return;
        }
        let pinned: Vec<String> = visible.iter().map(|e| e.id.clone()).collect();
        GpuImageStore::touch_and_enforce_budget(&self.render_state, &pinned);

        for entry in visible {
            if !GpuImageStore::has_image_matching(
                &self.render_state,
                &entry.id,
                entry.width,
                entry.height,
            ) && self.reloading_texture_ids.insert(entry.id.clone())
            {
                let batch_id = self.alloc_batch_id();
                self.loader.submit(LoadRequest {
                    batch_id,
                    action: LoadAction::ReloadTexture(entry),
                    paths: Vec::new(),
                });
            }
        }
    }

    fn poll_async(&mut self, ctx: &egui::Context) {
        while let Ok(picked) = self.picker_rx.try_recv() {
            self.picker_open = false;
            match picked {
                PickerResult::LoadImages { action, paths } => {
                    if !paths.is_empty() {
                        self.enqueue_paths(paths, action);
                    }
                }
                PickerResult::ExportComparison { result } => match result {
                    Ok(Some(path)) => {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("comparison.json");
                        if matches!(self.modal, Some(ActiveModal::Export)) {
                            self.modal = None;
                            self.export_draft = None;
                        }
                        self.error_message = None;
                        self.notice_message =
                            Some((format!("Exported comparison to {name}"), Instant::now()));
                    }
                    Ok(None) => {}
                    Err(err) => {
                        self.error_message = Some(err);
                        self.notice_message = None;
                    }
                },
                PickerResult::ExportScreenshots { result } => match result {
                    Ok(Some(report)) => {
                        if matches!(self.modal, Some(ActiveModal::Export)) {
                            self.modal = None;
                            self.export_draft = None;
                        }
                        self.error_message = None;
                        self.notice_message = Some((report.format_toast_message(), Instant::now()));
                    }
                    Ok(None) => {}
                    Err(err) => {
                        self.error_message = Some(err);
                        self.notice_message = None;
                    }
                },
                PickerResult::ImportComparison { path } => {
                    if let Some(path) = path {
                        self.begin_import_comparison(path);
                    }
                }
                PickerResult::PickWatchFolder { entry_id, path } => {
                    if let Some(path) = path {
                        match entry_id {
                            Some(id) => {
                                if let Some(entry) =
                                    self.watch_entries.iter_mut().find(|e| e.id == id)
                                {
                                    entry.screenshot_folder = path;
                                }
                            }
                            None => {
                                if self.watch_entries.len() < MAX_WATCH_ENTRIES {
                                    let entry = WatchEntry::new(path, None, "");
                                    let new_id = entry.id.clone();
                                    self.watch_entries.push(entry);
                                    self.watch_editing_entry_id = Some(new_id);
                                }
                            }
                        }
                        self.watch_modal_error = None;
                        self.save_watch_config_now();
                        self.sync_live_watcher(ctx, false);
                    }
                }
                PickerResult::PickOptiScalerFolder { entry_id, path } => {
                    if let Some(path) = path {
                        if let Some(entry) =
                            self.watch_entries.iter_mut().find(|e| e.id == entry_id)
                        {
                            entry.optiscaler_folder = Some(path);
                            self.watch_preview_cache = None;
                            self.watch_modal_error = None;
                            self.save_watch_config_now();
                            self.sync_live_watcher(ctx, false);
                        }
                    }
                }
            }
        }

        // Drain newly stabilized screenshots from the active Watch Folder thread.
        if let Some(watcher) = &self.watch_watcher {
            while let Some(event) = watcher.poll() {
                match event {
                    WatchEvent::NewScreenshot {
                        path,
                        optiscaler,
                        detected_game,
                    } => {
                        self.watch_queue.push_back(WatchCapture {
                            path,
                            optiscaler,
                            detected_game,
                        });
                    }
                    WatchEvent::Error(err) => {
                        self.error_message = Some(err);
                    }
                }
            }
        }

        // Upload at most 2 streamed images per frame so multi-image loads never hitch the UI thread.
        let mut uploads_this_frame = 0usize;
        while uploads_this_frame < 2 {
            let Some(event) = self.loader.poll() else {
                break;
            };
            match event {
                LoadEvent::ImageDecoded { batch_id, image } => {
                    if self.active_batch_id == Some(batch_id) {
                        if let Some(session_meta) = image.embedded_session_meta.clone() {
                            self.staged_embedded_session_meta.push(session_meta);
                        }
                        let entry = self.upload_single_decoded(ctx, image);
                        self.staged_entries.push(entry);
                        uploads_this_frame += 1;
                    } else if self.reloading_texture_ids.contains(&image.entry.id) {
                        let id = image.entry.id.clone();
                        if let Some(existing) =
                            self.state.images.iter_mut().find(|img| img.id == id)
                        {
                            let dims_changed = existing.width != image.entry.width
                                || existing.height != image.entry.height;
                            existing.width = image.entry.width;
                            existing.height = image.entry.height;
                            existing.file_size = image.entry.file_size;
                            existing.format = image.entry.format;
                            GpuImageStore::upload_image(
                                &self.render_state,
                                &image.entry.id,
                                image.entry.width,
                                image.entry.height,
                                &image.rgba,
                            );
                            let thumb_image = egui::ColorImage::from_rgba_unmultiplied(
                                [
                                    image.thumbnail.width as usize,
                                    image.thumbnail.height as usize,
                                ],
                                &image.thumbnail.rgba,
                            );
                            let handle = ctx.load_texture(
                                format!("thumb-{}", image.entry.id),
                                thumb_image,
                                TextureOptions::LINEAR,
                            );
                            self.thumbnails.insert(image.entry.id.clone(), handle);
                            if dims_changed {
                                self.state.dirty_session = true;
                            }
                            let pinned = self.active_pinned_ids();
                            GpuImageStore::touch_and_enforce_budget(&self.render_state, &pinned);
                            self.backdrop_font_gen = self.backdrop_font_gen.wrapping_add(1);
                        }
                        drop(image.rgba);
                        uploads_this_frame += 1;
                    }
                }
                LoadEvent::ImageSkipped {
                    batch_id,
                    path,
                    error,
                } => {
                    if self.active_batch_id == Some(batch_id) {
                        self.staged_import_failures.push((path, error));
                    }
                }
                LoadEvent::BatchFinished {
                    batch_id,
                    action,
                    result,
                } => {
                    if let LoadAction::ReloadTexture(entry) = action {
                        self.reloading_texture_ids.remove(&entry.id);
                        if let Err(err) = result {
                            self.error_message = Some(err);
                        }
                        continue;
                    }
                    if self.active_batch_id != Some(batch_id) {
                        continue;
                    }
                    self.active_batch_id = None;
                    self.loading = false;
                    self.watch_loading_active = false;
                    let entries = std::mem::take(&mut self.staged_entries);
                    let import_failures = std::mem::take(&mut self.staged_import_failures);
                    let embedded_session_meta =
                        std::mem::take(&mut self.staged_embedded_session_meta);

                    match result {
                        Err(err) => {
                            // Atomic rollback: drop any textures/thumbnails staged during the failed batch.
                            self.pending_import = None;
                            self.pending_watch_optiscaler = None;
                            self.pending_watch_game = None;
                            self.sync_gpu_cache();
                            self.error_message = Some(err);
                        }
                        Ok(()) => match action {
                            LoadAction::RestoreSession(_) => {
                                let saved = self.pending_restore_session.take();
                                if !entries.is_empty() {
                                    if let Some(saved) = saved {
                                        let missing_files = entries.len() != saved.images.len();
                                        self.state.images = entries;
                                        self.state.metadata = saved.metadata;
                                        self.state.alignment_choices = crate::state::retain_choices(
                                            &saved.alignment_choices,
                                            &self.state.images,
                                        );
                                        let mut cfg = saved.config;
                                        crate::state::remap_config_slots_by_ids(
                                            &mut cfg,
                                            &saved.images,
                                            &self.state.images,
                                        );
                                        self.state.config = cfg;
                                        self.state.dirty_session = missing_files;
                                        self.sync_gpu_cache();
                                    }
                                } else {
                                    // No restored files still exist on disk; clear stale session.
                                    self.sync_gpu_cache();
                                    if let Some(writer) = &self.session_writer {
                                        writer.clear();
                                    }
                                }
                            }
                            LoadAction::ImportComparison(_) => {
                                let pending = self.pending_import.take();
                                if entries.is_empty() {
                                    // Never corrupt or clear the current session when no imported images could be opened.
                                    self.sync_gpu_cache();
                                    self.error_message =
                                        Some(format_import_all_failed_message(&import_failures));
                                    self.notice_message = None;
                                } else if let Some(pending) = pending {
                                    let loaded_count = entries.len();
                                    let total_count = pending.file.images.len();
                                    if let Err(err) = self.state.apply_imported_comparison(
                                        &pending.file,
                                        &pending.plan_entries,
                                        entries,
                                    ) {
                                        self.sync_gpu_cache();
                                        self.error_message = Some(err);
                                        self.notice_message = None;
                                    } else {
                                        self.inline_rename = None;
                                        self.open_slot_menu = None;
                                        self.open_pane_menu = false;
                                        self.last_pane_menu_rect = None;
                                        self.metadata_draft = None;
                                        self.export_draft = None;
                                        self.modal = None;
                                        self.sync_gpu_cache();
                                        self.save_session_now();
                                        if !import_failures.is_empty() {
                                            self.error_message =
                                                Some(format_partial_import_warning(
                                                    loaded_count,
                                                    total_count,
                                                    &import_failures,
                                                ));
                                            self.notice_message = None;
                                        } else {
                                            self.error_message = None;
                                            let noun =
                                                if loaded_count == 1 { "image" } else { "images" };
                                            self.notice_message = Some((
                                                format!(
                                                    "Imported comparison ({loaded_count} {noun})"
                                                ),
                                                Instant::now(),
                                            ));
                                        }
                                    }
                                } else {
                                    self.sync_gpu_cache();
                                }
                            }
                            LoadAction::ReplaceAll => {
                                if let Err(err) = self.state.replace_all(entries) {
                                    self.sync_gpu_cache();
                                    self.error_message = Some(err);
                                } else {
                                    maybe_populate_session_metadata(
                                        &mut self.state.metadata,
                                        &embedded_session_meta,
                                    );
                                    self.inline_rename = None;
                                    self.open_slot_menu = None;
                                    self.open_pane_menu = false;
                                    self.last_pane_menu_rect = None;
                                    self.sync_gpu_cache();
                                    self.save_session_now();
                                }
                            }
                            LoadAction::Add => {
                                if let Err(err) = self.state.add_images(entries) {
                                    self.sync_gpu_cache();
                                    self.error_message = Some(err);
                                } else {
                                    maybe_populate_session_metadata(
                                        &mut self.state.metadata,
                                        &embedded_session_meta,
                                    );
                                    self.sync_gpu_cache();
                                    self.save_session_now();
                                }
                            }
                            LoadAction::WatchAdd => {
                                let opti = self.pending_watch_optiscaler.take();
                                let detected_game = self.pending_watch_game.take();
                                if let Some(mut entry) = entries.into_iter().next() {
                                    let existing_labels: Vec<String> = self
                                        .state
                                        .images
                                        .iter()
                                        .map(|img| img.display_label().to_string())
                                        .collect();
                                    if let Some(opti_state) = &opti {
                                        apply_optiscaler_to_entry(
                                            &mut entry,
                                            opti_state,
                                            &existing_labels,
                                        );
                                        maybe_populate_gpu(&mut self.state.metadata, opti_state);
                                    }
                                    if let Some(game) = detected_game {
                                        if entry.metadata.game.trim().is_empty() {
                                            entry.metadata.game = game;
                                        }
                                    }
                                    let added_label = entry.display_label().to_string();
                                    if let Err(err) = self.state.add_watch_image(entry) {
                                        self.sync_gpu_cache();
                                        self.notice_message = Some((err, Instant::now()));
                                    } else {
                                        maybe_populate_session_metadata(
                                            &mut self.state.metadata,
                                            &embedded_session_meta,
                                        );
                                        self.state.maybe_sync_session_game_from_images();
                                        self.sync_gpu_cache();
                                        self.save_session_now();
                                        let count = self.state.images.len();
                                        let msg = if count >= MAX_IMAGES {
                                            format!(
                                                "Added {added_label} ({MAX_IMAGES}/{MAX_IMAGES} — session full)"
                                            )
                                        } else {
                                            format!("Added {added_label} ({count}/{MAX_IMAGES})")
                                        };
                                        self.error_message = None;
                                        self.notice_message = Some((msg, Instant::now()));
                                    }
                                } else {
                                    self.sync_gpu_cache();
                                }
                            }
                            LoadAction::ReplaceOne(index) => {
                                if let Some(replacement) = entries.into_iter().next() {
                                    if let Err(err) = self.state.replace_one(index, replacement) {
                                        self.sync_gpu_cache();
                                        self.error_message = Some(err);
                                    } else {
                                        maybe_populate_session_metadata(
                                            &mut self.state.metadata,
                                            &embedded_session_meta,
                                        );
                                        self.inline_rename = None;
                                        self.sync_gpu_cache();
                                        self.save_session_now();
                                    }
                                }
                            }
                            LoadAction::ReloadTexture(_) => {}
                        },
                    }
                }
            }
        }
        if uploads_this_frame >= 2 {
            ctx.request_repaint();
        }

        if self.state.images.len() < MAX_IMAGES {
            self.watch_limit_notified = false;
        }

        // Dequeue newly watched screenshots one at a time when the loader is idle.
        if !self.loading {
            if let Some(capture) = self.watch_queue.pop_front() {
                if self.state.images.len() >= MAX_IMAGES {
                    self.watch_queue.clear();
                    if !self.watch_limit_notified {
                        self.watch_limit_notified = true;
                        self.error_message = None;
                        self.notice_message = Some((
                            format!(
                                "Watch Folder: session reached the {MAX_IMAGES}-image limit — remove an image to capture more."
                            ),
                            Instant::now(),
                        ));
                    }
                } else {
                    self.pending_watch_optiscaler = capture.optiscaler;
                    self.pending_watch_game = capture.detected_game;
                    self.watch_loading_active = true;
                    self.submit_batch(LoadAction::WatchAdd, vec![capture.path]);
                }
            }
        }

        self.ensure_active_textures_loaded();

        // Check if mismatched dimensions need the alignment dialog (at most once per session).
        if !self.loading && self.modal.is_none() && self.state.should_prompt_alignment() {
            let current = self.state.active_alignment();
            self.modal = Some(ActiveModal::AlignmentMismatch(current));
        }
    }

    /// Trailing-edge debounce for view/divider persistence: never writes during an active drag,
    /// schedules a single wake after 400 ms of quiet, and executes disk I/O off the UI thread.
    fn maybe_debounce_session_save(&mut self, ctx: &egui::Context) {
        if !self.state.dirty_session {
            return;
        }
        let debounce = Duration::from_millis(400);
        let actively_dragging =
            self.divider_drag.is_some() || ctx.input(|i| i.pointer.primary_down());
        if actively_dragging {
            self.last_session_dirty = Some(Instant::now());
            return;
        }
        match self.last_session_dirty {
            None => {
                self.last_session_dirty = Some(Instant::now());
                ctx.request_repaint_after(debounce);
            }
            Some(since) => {
                let elapsed = since.elapsed();
                if elapsed >= debounce {
                    self.save_session_now();
                } else {
                    ctx.request_repaint_after(debounce - elapsed);
                }
            }
        }
    }

    fn save_session_now(&mut self) {
        self.state.dirty_session = false;
        self.last_session_dirty = None;
        let Some(writer) = &self.session_writer else {
            return;
        };
        if self.state.images.is_empty() {
            writer.clear();
            return;
        }
        let saved = SavedSession::new(
            self.state.images.clone(),
            self.state.config.clone(),
            self.state.metadata.clone(),
            self.state.alignment_choices.clone(),
        );
        writer.save(saved);
    }

    fn close_manage_images(&mut self) {
        if self.loading {
            return;
        }
        self.modal = None;
    }

    fn open_supported_formats(&mut self, return_to_manage: bool) {
        #[cfg(windows)]
        {
            self.supported_formats_show_wic = false;
        }
        self.modal = Some(ActiveModal::SupportedFormats { return_to_manage });
    }

    fn close_supported_formats(&mut self, return_to_manage: bool) {
        #[cfg(windows)]
        {
            self.supported_formats_show_wic = false;
        }
        self.modal = if return_to_manage {
            Some(ActiveModal::ManageImages)
        } else {
            None
        };
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
        let escape_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
        if escape_pressed {
            if self.inline_rename.is_some() {
                self.inline_rename = None;
                return;
            }
            if self.open_slot_menu.is_some() {
                self.open_slot_menu = None;
                return;
            }
            if self.open_pane_menu {
                self.open_pane_menu = false;
                self.last_pane_menu_rect = None;
                return;
            }
            if let Some(modal) = self.modal.clone() {
                match modal {
                    ActiveModal::ManageImages => self.close_manage_images(),
                    ActiveModal::AlignmentMismatch(_) => {
                        let mode = self.state.active_alignment();
                        self.state.set_alignment(mode);
                        self.save_session_now();
                        self.modal = None;
                    }
                    ActiveModal::Privacy { return_to_help } => {
                        self.modal = if return_to_help {
                            Some(ActiveModal::Help)
                        } else {
                            None
                        };
                    }
                    ActiveModal::SupportedFormats { return_to_manage } => {
                        self.close_supported_formats(return_to_manage);
                    }
                    ActiveModal::WatchFolder => {
                        self.flush_watch_config_if_dirty(ctx);
                        self.modal = None;
                    }
                    ActiveModal::WatchFolderGuide => {
                        self.modal = Some(ActiveModal::WatchFolder);
                    }
                    ActiveModal::Export => {
                        self.export_draft = None;
                        self.modal = None;
                    }
                    _ => self.modal = None,
                }
                return;
            }
            if self.fullscreen {
                self.toggle_fullscreen(ctx);
                return;
            }
        }

        if self.modal.is_some()
            || !self.state.has_images()
            || ctx.wants_keyboard_input()
            || self.inline_rename.is_some()
        {
            return;
        }

        let can_compare = self.state.can_compare();
        let effective_mode = if can_compare {
            self.state.config.mode
        } else {
            CompareMode::Split
        };
        let dpr = ctx.pixels_per_point() as f64;
        let stage_size = Size::new(
            self.last_stage_rect.width() as f64,
            self.last_stage_rect.height() as f64,
        );
        let panel =
            panel_size_for_panes(stage_size, effective_mode, self.state.active_pane_count());

        let mut actions = Vec::new();
        ctx.input(|i| {
            if i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command {
                return;
            }
            for ev in &i.events {
                if let egui::Event::Text(text) = ev {
                    match text.as_str() {
                        "0" => actions.push(Shortcut::Fit),
                        "1" => actions.push(Shortcut::Zoom(1.0)),
                        "2" => actions.push(Shortcut::Zoom(2.0)),
                        "4" => actions.push(Shortcut::Zoom(4.0)),
                        "+" | "=" => actions.push(Shortcut::ZoomStep(1.25)),
                        "-" => actions.push(Shortcut::ZoomStep(1.0 / 1.25)),
                        "s" | "S" if can_compare => {
                            actions.push(Shortcut::Mode(CompareMode::Split))
                        }
                        "v" | "V" if can_compare => actions.push(Shortcut::Mode(CompareMode::Side)),
                        "x" | "X" if can_compare => actions.push(Shortcut::Swap),
                        "f" | "F" => actions.push(Shortcut::Fullscreen),
                        "?" => actions.push(Shortcut::Help),
                        "[" if can_compare => actions.push(Shortcut::CycleA(false)),
                        "]" if can_compare => actions.push(Shortcut::CycleA(true)),
                        _ => {}
                    }
                }
            }
            if i.key_pressed(Key::ArrowLeft) {
                if can_compare && i.modifiers.shift && self.state.config.mode == CompareMode::Split
                {
                    actions.push(Shortcut::NudgeDivider(-0.02));
                } else {
                    actions.push(Shortcut::Pan(Point::new(50.0, 0.0)));
                }
            }
            if i.key_pressed(Key::ArrowRight) {
                if can_compare && i.modifiers.shift && self.state.config.mode == CompareMode::Split
                {
                    actions.push(Shortcut::NudgeDivider(0.02));
                } else {
                    actions.push(Shortcut::Pan(Point::new(-50.0, 0.0)));
                }
            }
            if i.key_pressed(Key::ArrowUp) {
                actions.push(Shortcut::Pan(Point::new(0.0, 50.0)));
            }
            if i.key_pressed(Key::ArrowDown) {
                actions.push(Shortcut::Pan(Point::new(0.0, -50.0)));
            }
            if can_compare && self.state.config.mode == CompareMode::Split {
                if i.key_pressed(Key::Home) {
                    actions.push(Shortcut::SetDivider(0.0));
                }
                if i.key_pressed(Key::End) {
                    actions.push(Shortcut::SetDivider(1.0));
                }
            }
        });

        for action in actions {
            match action {
                Shortcut::Fit => self.state.set_zoom(None),
                Shortcut::Zoom(z) => self.state.set_zoom(Some(z)),
                Shortcut::ZoomStep(f) => self.state.step_zoom(f, panel, dpr),
                Shortcut::Mode(m) => {
                    self.open_pane_menu = false;
                    self.last_pane_menu_rect = None;
                    self.open_slot_menu = None;
                    self.inline_rename = None;
                    self.state.set_mode(m);
                }
                Shortcut::Swap => self.state.swap(),
                Shortcut::Fullscreen => self.toggle_fullscreen(ctx),
                Shortcut::Help => self.modal = Some(ActiveModal::Help),
                Shortcut::CycleA(forward) => self.state.cycle_slot_a(forward),
                Shortcut::Pan(delta) => self.state.pan(delta, panel, dpr),
                Shortcut::NudgeDivider(delta) => self.state.nudge_divider(delta),
                Shortcut::SetDivider(pos) => self.state.set_divider(pos),
            }
        }
    }

    fn handle_file_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        if dropped.len() == 1 && is_comparison_json_path(&dropped[0]) {
            if let Some(path) = dropped.into_iter().next() {
                self.begin_import_comparison(path);
            }
            return;
        }
        let action =
            if self.state.has_images() || matches!(self.modal, Some(ActiveModal::ManageImages)) {
                LoadAction::Add
            } else {
                LoadAction::ReplaceAll
            };
        self.enqueue_paths(dropped, action);
    }

    fn render_header(&mut self, ctx: &egui::Context) {
        if !self.state.can_select_side_panes() {
            self.open_pane_menu = false;
            self.last_pane_menu_rect = None;
        }
        let has_images = self.state.has_images();
        let can_compare = self.state.can_compare();
        let screen = ctx.content_rect();
        let is_wide_screen = screen.width() >= 1600.0;
        let btn_font_size = if is_wide_screen { 12.0 } else { 11.0 };
        let title_font_size = if is_wide_screen { 18.0 } else { 17.0 };

        egui::TopBottomPanel::top("app_header")
            .exact_height(68.0)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(BG_HEADER)
                    .inner_margin(Margin::symmetric(20, 0))
                    .stroke(Stroke::NONE),
            )
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                // Bottom 1px border spanning full viewport width matching var(--border)
                let border_y = rect.bottom() - 0.5;
                ui.painter().line_segment(
                    [
                        Pos2::new(screen.left(), border_y),
                        Pos2::new(screen.right(), border_y),
                    ],
                    Stroke::new(1.0_f32, BORDER_DEFAULT),
                );

                // Measure centered Brand mark + "Upscale Compare" first so left/right controls never collide.
                let brand_galley = ui.painter().layout_no_wrap(
                    "Upscale Compare".to_string(),
                    font_semibold(title_font_size),
                    TEXT_PRIMARY,
                );
                let brand_total_w = 19.0 + 9.0 + brand_galley.size().x;
                let brand_left = rect.center().x - brand_total_w * 0.5;
                let brand_right = brand_left + brand_total_w;

                // Left: MODE eyebrow + compact 38px-tall Segmented control + optional Side-by-Side pane count selector
                if has_images {
                    let cy = rect.center().y;
                    let eyebrow_w = draw_tracked_text(
                        ui.painter(),
                        Pos2::new(rect.left(), cy),
                        "MODE",
                        font_semibold(9.0),
                        TEXT_EYEBROW,
                        1.8,
                    );
                    let seg_left = rect.left() + eyebrow_w + 12.0;
                    let seg_right =
                        self.render_mode_segmented(ui, seg_left, cy, btn_font_size, can_compare);

                    if self.state.can_select_side_panes() {
                        self.render_pane_count_selector(
                            ui,
                            seg_right + 14.0,
                            brand_left - 14.0,
                            cy,
                            btn_font_size,
                        );
                    }
                }

                // Center: Brand mark + "Upscale Compare" centered strictly as a single group
                let mark_rect = Rect::from_center_size(
                    Pos2::new(brand_left + 9.5, rect.center().y),
                    Vec2::splat(19.0),
                );
                draw_brand_mark(ui.painter(), mark_rect, ACCENT);
                ui.painter().galley(
                    Pos2::new(
                        brand_left + 19.0 + 9.0,
                        rect.center().y - brand_galley.size().y * 0.5,
                    ),
                    brand_galley,
                    TEXT_PRIMARY,
                );

                // Right: Optional active Watch Folder pill + Secondary "Export" + Primary "Manage Images".
                // Export remains enabled even when only 1 image is loaded.
                let watch_right_anchor = if has_images {
                    let manage_w = measure_icon_button_width(
                        ui.painter(),
                        "Manage Images",
                        font_semibold(btn_font_size),
                        17.0,
                        8.0,
                        12.0,
                    );
                    let export_w = measure_text_button_width(
                        ui.painter(),
                        "Export",
                        font_semibold(btn_font_size),
                        13.0,
                    );
                    let right_layout =
                        compute_header_right_buttons_layout(rect, brand_right, manage_w, export_w);
                    let export_enabled = !self.loading && !self.picker_open;
                    let export_resp = if right_layout.export_show_label {
                        paint_secondary_text_button(
                            ui,
                            right_layout.export_rect,
                            "Export",
                            btn_font_size,
                            export_enabled,
                        )
                    } else {
                        paint_secondary_icon_button(
                            ui,
                            right_layout.export_rect,
                            Icon::Download,
                            15.0,
                            "",
                            btn_font_size,
                            export_enabled,
                        )
                    };
                    if export_resp
                        .on_hover_tooltip("Export comparison or screenshots")
                        .clicked()
                    {
                        self.open_export_modal();
                    }

                    if paint_primary_icon_button(
                        ui,
                        right_layout.manage_rect,
                        Icon::ImagePlus,
                        17.0,
                        "Manage Images",
                        btn_font_size,
                        !self.loading,
                    )
                    .clicked()
                    {
                        self.open_slot_menu = None;
                        self.open_pane_menu = false;
                        self.last_pane_menu_rect = None;
                        self.modal = Some(ActiveModal::ManageImages);
                    }
                    right_layout.export_rect.left() - 8.0
                } else {
                    rect.right()
                };

                if self.is_watching() {
                    let min_left_x = brand_right + 12.0;
                    let avail_w = (watch_right_anchor - min_left_x).max(0.0);
                    let pill_h = 30.0f32;
                    let pill_font = font_semibold(11.0);
                    let full_text = "Watching";
                    let full_galley = ui.painter().layout_no_wrap(
                        full_text.to_string(),
                        pill_font.clone(),
                        LOADING_TEXT,
                    );
                    let full_w = (10.0 + 7.0 + 6.0 + full_galley.size().x + 11.0).ceil();
                    let compact_w = 30.0f32;

                    let (pill_w, show_label) = if avail_w >= full_w {
                        (full_w, true)
                    } else if avail_w >= compact_w {
                        (compact_w, false)
                    } else {
                        (0.0, false)
                    };

                    if pill_w > 0.0 {
                        let pill_rect = Rect::from_min_size(
                            Pos2::new(watch_right_anchor - pill_w, rect.center().y - pill_h * 0.5),
                            Vec2::new(pill_w, pill_h),
                        );
                        let enabled_entries: Vec<&WatchEntry> =
                            self.watch_entries.iter().filter(|e| e.enabled).collect();
                        let hover_text = if enabled_entries.len() == 1 {
                            let only = enabled_entries[0];
                            let title = only.display_title();
                            if only.optiscaler_folder.is_some() {
                                format!(
                                    "Watching {title} with OptiScaler — click to manage or stop"
                                )
                            } else {
                                format!("Watching {title} — click to manage or stop")
                            }
                        } else {
                            let n = enabled_entries.len().max(1);
                            format!("Watching {n} folders — click to manage or stop")
                        };
                        let resp = ui
                            .allocate_rect(pill_rect, Sense::click())
                            .on_hover_tooltip(hover_text);
                        let bg = if resp.hovered() {
                            Color32::from_rgb(0x1f, 0x2a, 0x1e)
                        } else {
                            LOADING_BG
                        };
                        let border = if resp.hovered() {
                            ACCENT
                        } else {
                            LOADING_BORDER
                        };
                        ui.painter().rect(
                            pill_rect,
                            CornerRadius::same(7),
                            bg,
                            Stroke::new(1.0_f32, border),
                            StrokeKind::Inside,
                        );
                        let dot_x = if show_label {
                            pill_rect.left() + 13.5
                        } else {
                            pill_rect.center().x
                        };
                        ui.painter().circle_filled(
                            Pos2::new(dot_x, pill_rect.center().y),
                            3.5,
                            ACCENT,
                        );
                        if show_label {
                            ui.painter().galley(
                                Pos2::new(
                                    dot_x + 9.5,
                                    pill_rect.center().y - full_galley.size().y * 0.5,
                                ),
                                full_galley,
                                LOADING_TEXT,
                            );
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            self.open_watch_folder_modal();
                        }
                    }
                }
            });
    }

    fn render_pane_count_selector(
        &mut self,
        ui: &mut Ui,
        left_x: f32,
        max_right_x: f32,
        center_y: f32,
        font_size: f32,
    ) {
        let available_w = (max_right_x - left_x).max(0.0);
        let tier = compute_pane_selector_tier(available_w);
        if tier == PaneSelectorTier::Hidden {
            self.open_pane_menu = false;
            self.last_pane_menu_rect = None;
            return;
        }

        let current = self.state.active_pane_count();
        let max_panes = self.state.max_side_panes();
        let can_dec = current > MIN_SIDE_PANES;
        let can_inc = current < max_panes;

        let mut cursor_x = left_x;
        if tier == PaneSelectorTier::EyebrowAndFull {
            let eyebrow_w = draw_tracked_text(
                ui.painter(),
                Pos2::new(cursor_x, center_y),
                "PANES",
                font_semibold(9.0),
                TEXT_EYEBROW,
                1.8,
            );
            cursor_x += eyebrow_w + 10.0;
        }

        let show_stepper = !matches!(tier, PaneSelectorTier::DropdownOnly);
        let full_label = matches!(
            tier,
            PaneSelectorTier::EyebrowAndFull | PaneSelectorTier::FullNoEyebrow
        );
        let count_text = if full_label {
            format!("{current} panes")
        } else {
            format!("{current}")
        };
        let font = font_semibold(font_size);
        let max_text_sample = if full_label { "10 panes" } else { "10" };
        let count_text_w = ui
            .painter()
            .layout_no_wrap(max_text_sample.to_string(), font.clone(), TEXT_ACTIVE_SEG)
            .size()
            .x;
        let center_w = (8.0 + count_text_w + 5.0 + 12.0 + 7.0).ceil();
        let step_w = 26.0f32;
        let frame_inset = 4.0f32;
        let gap = 2.0f32;
        let btn_h = 30.0f32;
        let pill_w = if show_stepper {
            step_w + gap + center_w + gap + step_w + frame_inset * 2.0
        } else {
            center_w + frame_inset * 2.0
        };
        let pill_h = btn_h + frame_inset * 2.0;
        let pill_rect = Rect::from_min_size(
            Pos2::new(cursor_x, center_y - pill_h * 0.5),
            Vec2::new(pill_w, pill_h),
        );

        ui.painter().rect(
            pill_rect,
            CornerRadius::same(7),
            BG_SEGMENTED,
            Stroke::new(1.0_f32, BORDER_SEGMENTED),
            StrokeKind::Inside,
        );

        let mut inner_x = pill_rect.left() + frame_inset;
        let mut next_panes: Option<usize> = None;

        // Decrement button (−)
        if show_stepper {
            let dec_rect = Rect::from_min_size(
                Pos2::new(inner_x, pill_rect.top() + frame_inset),
                Vec2::new(step_w, btn_h),
            );
            inner_x += step_w + gap;
            let dec_resp = ui
                .allocate_rect(
                    dec_rect,
                    if can_dec {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                )
                .on_hover_tooltip("Fewer side-by-side panes");
            if can_dec && dec_resp.hovered() {
                ui.painter()
                    .rect_filled(dec_rect, CornerRadius::same(6), BG_BUTTON_HOVER);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let dec_col = if !can_dec {
                dim_color_over(TEXT_INACTIVE_SEG, BG_SEGMENTED, 0.35)
            } else if dec_resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_INACTIVE_SEG
            };
            draw_icon(
                ui.painter(),
                Rect::from_center_size(dec_rect.center(), Vec2::splat(13.0)),
                Icon::Minus,
                dec_col,
            );
            if can_dec && dec_resp.clicked() {
                next_panes = Some(current - 1);
            }
        }

        // Center count dropdown trigger (`N panes ▾` or `N ▾`)
        let trigger_rect = Rect::from_min_size(
            Pos2::new(inner_x, pill_rect.top() + frame_inset),
            Vec2::new(center_w, btn_h),
        );
        inner_x += center_w + gap;
        let trigger_resp = ui
            .allocate_rect(trigger_rect, Sense::click())
            .on_hover_tooltip(format!(
                "Choose side-by-side panes ({MIN_SIDE_PANES}–{max_panes})"
            ));
        let trigger_active = self.open_pane_menu || current > MIN_SIDE_PANES;
        let trigger_bg = if trigger_active {
            if trigger_resp.hovered() {
                BG_TOOLBAR_SELECTED
            } else {
                BG_SEGMENTED_ACTIVE
            }
        } else if trigger_resp.hovered() {
            BG_BUTTON_HOVER
        } else {
            Color32::TRANSPARENT
        };
        let trigger_border = if trigger_active {
            Stroke::new(1.0_f32, BORDER_SEGMENTED_ACTIVE)
        } else if trigger_resp.hovered() {
            Stroke::new(1.0_f32, BORDER_HOVER)
        } else {
            Stroke::NONE
        };
        ui.painter().rect(
            trigger_rect,
            CornerRadius::same(6),
            trigger_bg,
            trigger_border,
            StrokeKind::Inside,
        );
        let text_col = if trigger_active {
            ACCENT
        } else if trigger_resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_ACTIVE_SEG
        };
        let galley = ui
            .painter()
            .layout_no_wrap(count_text, font.clone(), text_col);
        let content_w = galley.size().x + 5.0 + 12.0;
        let content_left = trigger_rect.center().x - content_w * 0.5;
        let text_w = galley.size().x;
        ui.painter().galley(
            Pos2::new(
                content_left,
                trigger_rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            text_col,
        );
        draw_icon(
            ui.painter(),
            Rect::from_center_size(
                Pos2::new(content_left + text_w + 5.0 + 6.0, trigger_rect.center().y),
                Vec2::splat(12.0),
            ),
            Icon::ChevronDown,
            if trigger_active {
                ACCENT
            } else if trigger_resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            },
        );
        if trigger_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if trigger_resp.clicked() {
            self.open_slot_menu = None;
            self.open_pane_menu = !self.open_pane_menu;
            if !self.open_pane_menu {
                self.last_pane_menu_rect = None;
            }
        }

        // Increment button (+)
        if show_stepper {
            let inc_rect = Rect::from_min_size(
                Pos2::new(inner_x, pill_rect.top() + frame_inset),
                Vec2::new(step_w, btn_h),
            );
            let inc_resp = ui
                .allocate_rect(
                    inc_rect,
                    if can_inc {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                )
                .on_hover_tooltip("More side-by-side panes");
            if can_inc && inc_resp.hovered() {
                ui.painter()
                    .rect_filled(inc_rect, CornerRadius::same(6), BG_BUTTON_HOVER);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let inc_col = if !can_inc {
                dim_color_over(TEXT_INACTIVE_SEG, BG_SEGMENTED, 0.35)
            } else if inc_resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_INACTIVE_SEG
            };
            draw_icon(
                ui.painter(),
                Rect::from_center_size(inc_rect.center(), Vec2::splat(13.0)),
                Icon::Plus,
                inc_col,
            );
            if can_inc && inc_resp.clicked() {
                next_panes = Some(current + 1);
            }
        }

        // Dropdown menu for direct 2..=max_panes selection
        if self.open_pane_menu {
            let options_count = max_panes.saturating_sub(MIN_SIDE_PANES) + 1;
            let mut max_option_label_w = 0.0f32;
            for count in MIN_SIDE_PANES..=max_panes {
                let w = ui
                    .painter()
                    .layout_no_wrap(format!("{count} panes"), font.clone(), TEXT_PRIMARY)
                    .size()
                    .x;
                max_option_label_w = max_option_label_w.max(w);
            }
            let menu_rect = compute_pane_menu_rect(
                trigger_rect,
                max_option_label_w,
                options_count,
                ui.ctx().content_rect(),
            );
            self.last_pane_menu_rect = Some(menu_rect);
            let shell_w = (menu_rect.width() - 8.0).max(40.0);
            let menu_id = Id::new("side_pane_count_menu");
            let menu_was_sized = ui.ctx().memory(|m| m.area_rect(menu_id).is_some());

            let area_resp = egui::Area::new(menu_id)
                .fixed_pos(menu_rect.min)
                .order(Order::Foreground)
                .fade_in(false)
                .show(ui.ctx(), |ui| {
                    Frame::new()
                        .fill(BG_SURFACE)
                        .stroke(Stroke::new(1.0_f32, BORDER_DEFAULT))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(3))
                        .shadow(Shadow {
                            offset: [0, 3],
                            blur: 12,
                            spread: 0,
                            color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x66),
                        })
                        .show(ui, |ui| {
                            ui.set_width(shell_w);
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for count in MIN_SIDE_PANES..=max_panes {
                                let is_selected = count == current;
                                let (row_rect, row_resp) = ui
                                    .allocate_exact_size(Vec2::new(shell_w, 30.0), Sense::click());
                                let row_bg = if is_selected {
                                    BG_TOOLBAR_SELECTED
                                } else if row_resp.hovered() {
                                    BG_BUTTON_HOVER
                                } else {
                                    Color32::TRANSPARENT
                                };
                                ui.painter()
                                    .rect_filled(row_rect, CornerRadius::same(6), row_bg);
                                let row_col = if is_selected { ACCENT } else { TEXT_PRIMARY };
                                let label = format!("{count} panes");
                                let row_galley =
                                    ui.painter().layout_no_wrap(label, font.clone(), row_col);
                                ui.painter().galley(
                                    Pos2::new(
                                        row_rect.left() + 10.0,
                                        row_rect.center().y - row_galley.size().y * 0.5,
                                    ),
                                    row_galley,
                                    row_col,
                                );
                                if row_resp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                }
                                if row_resp.clicked() {
                                    next_panes = Some(count);
                                    self.open_pane_menu = false;
                                    self.last_pane_menu_rect = None;
                                }
                            }
                        });
                });

            if !menu_was_sized {
                ui.ctx().request_discard("pane menu sizing pass");
            }
            let press_in_menu = ui.ctx().input(|i| {
                i.pointer
                    .press_origin()
                    .is_some_and(|p| menu_rect.contains(p))
            });
            if ui.ctx().input(|i| i.pointer.any_click())
                && !press_in_menu
                && !area_resp.response.hovered()
                && !trigger_resp.hovered()
            {
                self.open_pane_menu = false;
                self.last_pane_menu_rect = None;
            }
        } else {
            self.last_pane_menu_rect = None;
        }

        if let Some(target) = next_panes {
            self.open_slot_menu = None;
            self.inline_rename = None;
            self.open_pane_menu = false;
            self.last_pane_menu_rect = None;
            self.state.set_side_panes(target);
            self.sync_gpu_cache();
        }
    }

    fn render_mode_segmented(
        &mut self,
        ui: &mut Ui,
        left_x: f32,
        center_y: f32,
        font_size: f32,
        enabled: bool,
    ) -> f32 {
        let items = [
            (CompareMode::Split, Icon::SplitScreen, "Split Screen"),
            (CompareMode::Side, Icon::SideBySide, "Side-by-Side"),
        ];
        let font = font_semibold(font_size);
        let widths: [f32; 2] = [
            measure_icon_button_width(ui.painter(), items[0].2, font.clone(), 16.0, 8.0, 10.0),
            measure_icon_button_width(ui.painter(), items[1].2, font.clone(), 16.0, 8.0, 10.0),
        ];

        // Exact CSS geometry: 1px border + 3px padding around 30px buttons = 38px total height.
        let frame_inset = 4.0f32;
        let gap = 2.0f32;
        let btn_h = 30.0f32;
        let seg_w = widths[0] + gap + widths[1] + frame_inset * 2.0;
        let seg_h = btn_h + frame_inset * 2.0;
        let seg_rect = Rect::from_min_size(
            Pos2::new(left_x, center_y - seg_h * 0.5),
            Vec2::new(seg_w, seg_h),
        );

        ui.painter().rect(
            seg_rect,
            CornerRadius::same(7),
            BG_SEGMENTED,
            Stroke::new(1.0_f32, BORDER_SEGMENTED),
            StrokeKind::Inside,
        );

        let mut cursor_x = seg_rect.left() + frame_inset;
        for (idx, (mode, icon, label)) in items.into_iter().enumerate() {
            let active = self.state.config.mode == mode;
            let btn_rect = Rect::from_min_size(
                Pos2::new(cursor_x, seg_rect.top() + frame_inset),
                Vec2::new(widths[idx], btn_h),
            );
            cursor_x += widths[idx] + gap;

            let sense = if enabled {
                Sense::click()
            } else {
                Sense::hover()
            };
            let resp = ui.allocate_rect(btn_rect, sense);
            let bg = if !enabled {
                if active {
                    dim_color_over(BG_SEGMENTED_ACTIVE, BG_SEGMENTED, 0.45)
                } else {
                    Color32::TRANSPARENT
                }
            } else if active {
                BG_SEGMENTED_ACTIVE
            } else if resp.hovered() {
                BG_BUTTON_HOVER
            } else {
                Color32::TRANSPARENT
            };
            let border = if !enabled {
                if active {
                    Stroke::new(
                        1.0_f32,
                        dim_color_over(BORDER_SEGMENTED_ACTIVE, BG_SEGMENTED, 0.45),
                    )
                } else {
                    Stroke::NONE
                }
            } else if active {
                Stroke::new(1.0_f32, BORDER_SEGMENTED_ACTIVE)
            } else if resp.hovered() {
                Stroke::new(1.0_f32, BORDER_HOVER)
            } else {
                Stroke::NONE
            };

            if enabled && active {
                let shadow = Shadow {
                    offset: [0, 1],
                    blur: 3,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x33),
                };
                ui.painter()
                    .add(shadow.as_shape(btn_rect, CornerRadius::same(6)));
            }
            ui.painter().rect(
                btn_rect,
                CornerRadius::same(6),
                bg,
                border,
                StrokeKind::Inside,
            );

            let icon_color = if !enabled {
                let base_bg = if active { bg } else { BG_SEGMENTED };
                dim_color_over(
                    if active { ACCENT } else { TEXT_INACTIVE_SEG },
                    base_bg,
                    0.45,
                )
            } else if active {
                ACCENT
            } else if resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_INACTIVE_SEG
            };
            let text_color = if !enabled {
                let base_bg = if active { bg } else { BG_SEGMENTED };
                dim_color_over(
                    if active {
                        TEXT_ACTIVE_SEG
                    } else {
                        TEXT_INACTIVE_SEG
                    },
                    base_bg,
                    0.45,
                )
            } else if active {
                TEXT_ACTIVE_SEG
            } else if resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_INACTIVE_SEG
            };

            let galley = ui
                .painter()
                .layout_no_wrap(label.to_string(), font.clone(), text_color);
            let content_w = 16.0 + 8.0 + galley.size().x;
            let content_left = btn_rect.center().x - content_w * 0.5;
            let icon_rect = Rect::from_center_size(
                Pos2::new(content_left + 8.0, btn_rect.center().y),
                Vec2::splat(16.0),
            );
            draw_icon(ui.painter(), icon_rect, icon, icon_color);
            ui.painter().galley(
                Pos2::new(
                    content_left + 16.0 + 8.0,
                    btn_rect.center().y - galley.size().y * 0.5,
                ),
                galley,
                text_color,
            );

            if enabled && resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if enabled && resp.clicked() {
                self.open_pane_menu = false;
                self.last_pane_menu_rect = None;
                self.open_slot_menu = None;
                self.inline_rename = None;
                self.state.set_mode(mode);
            }
        }
        seg_rect.right()
    }

    fn render_landing(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_ROOT).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                // CSS `.upload-center { top: 50%; transform: translate(-50%, -33px); }`
                // puts the 66px-tall hero button centered vertically at `rect.center().y`.
                let center = rect.center();

                let label_galley = ui.painter().layout_no_wrap(
                    "Open Images".to_string(),
                    font_semibold(18.0),
                    ACCENT_INK,
                );
                let hero_w = (23.0 + 8.0 + label_galley.size().x + 74.0).max(292.0);
                let hero_rect = Rect::from_center_size(center, Vec2::new(hero_w, 66.0));
                let resp = ui.allocate_rect(hero_rect, Sense::click());
                let enabled = !self.loading && !self.picker_open;
                let (bg, top_highlight) = hero_button_colors(enabled, resp.hovered());

                let hero_shadow = Shadow {
                    offset: [0, 7],
                    blur: 26,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x33),
                };
                ui.painter()
                    .add(hero_shadow.as_shape(hero_rect, CornerRadius::same(9)));
                ui.painter()
                    .rect_filled(hero_rect, CornerRadius::same(9), bg);
                // Subtle 1px top inset highlight matching `0 1px 0 #d2f7b645 inset`, dimmed
                // cohesively with the button fill when the file picker or loader is active.
                ui.painter().line_segment(
                    [
                        Pos2::new(hero_rect.left() + 9.0, hero_rect.top() + 0.5),
                        Pos2::new(hero_rect.right() - 9.0, hero_rect.top() + 0.5),
                    ],
                    Stroke::new(1.0_f32, top_highlight),
                );

                let content_w = 23.0 + 8.0 + label_galley.size().x;
                let content_left = hero_rect.center().x - content_w * 0.5;
                let icon_rect = Rect::from_center_size(
                    Pos2::new(content_left + 11.5, hero_rect.center().y),
                    Vec2::splat(23.0),
                );
                draw_icon_with_stroke(ui.painter(), icon_rect, Icon::Upload, ACCENT_INK, 1.6);
                ui.painter().galley(
                    Pos2::new(
                        content_left + 23.0 + 8.0,
                        hero_rect.center().y - label_galley.size().y * 0.5,
                    ),
                    label_galley,
                    ACCENT_INK,
                );
                if enabled && resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if enabled && resp.clicked() {
                    self.request_file_dialog(ctx, LoadAction::ReplaceAll);
                }

                // Subtitle & hint below hero (`margin: 20px 0 7px`)
                let sub_galley = ui.painter().layout_no_wrap(
                    format!("Drop up to {MAX_IMAGES} screenshots here to compare"),
                    font_regular(13.0),
                    Color32::from_rgb(0x9b, 0xa0, 0xaa),
                );
                let sub_top = hero_rect.bottom() + 20.0;
                let sub_h = sub_galley.size().y;
                ui.painter().galley(
                    Pos2::new(center.x - sub_galley.size().x * 0.5, sub_top),
                    sub_galley,
                    Color32::from_rgb(0x9b, 0xa0, 0xaa),
                );

                let hint_prefix = ui.painter().layout_no_wrap(
                    "Original quality · ".to_string(),
                    font_regular(10.0),
                    TEXT_HINT,
                );
                let link_rest_color = Color32::from_rgb(0x88, 0x90, 0x9e);
                let link_hover_color = Color32::from_rgb(0xb3, 0xb8, 0xc3);
                let link_measure = ui.painter().layout_no_wrap(
                    "Supported formats".to_string(),
                    font_regular(10.0),
                    link_rest_color,
                );
                let hint_top = sub_top + sub_h + 7.0;
                let total_hint_w = hint_prefix.size().x + link_measure.size().x;
                let hint_left = center.x - total_hint_w * 0.5;
                let link_left = hint_left + hint_prefix.size().x;
                let link_w = link_measure.size().x;
                let link_h = link_measure.size().y;

                ui.painter()
                    .galley(Pos2::new(hint_left, hint_top), hint_prefix, TEXT_HINT);

                let link_hit_rect = Rect::from_min_size(
                    Pos2::new(link_left - 2.0, hint_top - 4.0),
                    Vec2::new(link_w + 4.0, (link_h + 8.0).max(20.0)),
                );
                let link_resp = ui.allocate_rect(link_hit_rect, Sense::click());
                let link_color = if link_resp.hovered() {
                    link_hover_color
                } else {
                    link_rest_color
                };
                let link_galley = ui.painter().layout_no_wrap(
                    "Supported formats".to_string(),
                    font_regular(10.0),
                    link_color,
                );
                ui.painter()
                    .galley(Pos2::new(link_left, hint_top), link_galley, link_color);
                let underline_color = if link_resp.hovered() {
                    link_hover_color
                } else {
                    Color32::from_rgba_unmultiplied(0x88, 0x90, 0x9e, 0x66)
                };
                ui.painter().line_segment(
                    [
                        Pos2::new(link_left, hint_top + link_h + 0.5),
                        Pos2::new(link_left + link_w, hint_top + link_h + 0.5),
                    ],
                    Stroke::new(1.0_f32, underline_color),
                );
                if link_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if link_resp.clicked() {
                    self.open_supported_formats(false);
                }

                // Subtle, unobtrusive secondary action row below the landing hint:
                // "Import comparison" + "Watch folder"
                let btn_font_size = 11.0;
                let btn_icon_size = 13.5;
                let btn_gap = 7.0;
                let import_label = "Import comparison";
                let watching = self.is_watching();
                let watch_label = if watching {
                    "Watching folder"
                } else {
                    "Watch folder"
                };
                let import_w = measure_icon_button_width(
                    ui.painter(),
                    import_label,
                    font_semibold(btn_font_size),
                    btn_icon_size,
                    btn_gap,
                    12.0,
                );
                let watch_w = measure_icon_button_width(
                    ui.painter(),
                    watch_label,
                    font_semibold(btn_font_size),
                    btn_icon_size,
                    btn_gap,
                    12.0,
                );
                let row_gap = 8.0;
                let total_row_w = import_w + row_gap + watch_w;
                let row_h = 30.0;
                let row_top = hint_top + link_h + 18.0;
                let row_left = center.x - total_row_w * 0.5;

                let import_rect =
                    Rect::from_min_size(Pos2::new(row_left, row_top), Vec2::new(import_w, row_h));
                let import_sense = if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let import_resp = ui
                    .allocate_rect(import_rect, import_sense)
                    .on_hover_tooltip("Load a saved comparison (.json)");
                let (import_bg, import_border, import_fg) = if !enabled {
                    (Color32::TRANSPARENT, BORDER_DEFAULT, TEXT_HINT)
                } else if import_resp.hovered() {
                    (BG_BUTTON, BORDER_HOVER, TEXT_PRIMARY)
                } else {
                    (
                        BG_HEADER,
                        BORDER_DEFAULT,
                        Color32::from_rgb(0x9b, 0xa0, 0xaa),
                    )
                };
                ui.painter().rect(
                    import_rect,
                    CornerRadius::same(6),
                    import_bg,
                    Stroke::new(1.0_f32, import_border),
                    StrokeKind::Inside,
                );
                let import_galley = ui.painter().layout_no_wrap(
                    import_label.to_string(),
                    font_semibold(btn_font_size),
                    import_fg,
                );
                let import_content_w = btn_icon_size + btn_gap + import_galley.size().x;
                let import_content_left = import_rect.center().x - import_content_w * 0.5;
                draw_icon(
                    ui.painter(),
                    Rect::from_center_size(
                        Pos2::new(
                            import_content_left + btn_icon_size * 0.5,
                            import_rect.center().y,
                        ),
                        Vec2::splat(btn_icon_size),
                    ),
                    Icon::FolderOpen,
                    import_fg,
                );
                ui.painter().galley(
                    Pos2::new(
                        import_content_left + btn_icon_size + btn_gap,
                        import_rect.center().y - import_galley.size().y * 0.5,
                    ),
                    import_galley,
                    import_fg,
                );
                if enabled && import_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if enabled && import_resp.clicked() {
                    self.request_import_dialog(ctx);
                }

                let watch_rect = Rect::from_min_size(
                    Pos2::new(import_rect.right() + row_gap, row_top),
                    Vec2::new(watch_w, row_h),
                );
                let watch_resp = ui
                    .allocate_rect(watch_rect, Sense::click())
                    .on_hover_tooltip(
                        "Automatically import new screenshots (optional OptiScaler folder)",
                    );
                let (watch_bg, watch_border, watch_fg) = if watching {
                    if watch_resp.hovered() {
                        (Color32::from_rgb(0x1f, 0x2a, 0x1e), ACCENT, LOADING_TEXT)
                    } else {
                        (LOADING_BG, LOADING_BORDER, LOADING_TEXT)
                    }
                } else if watch_resp.hovered() {
                    (BG_BUTTON, BORDER_HOVER, TEXT_PRIMARY)
                } else {
                    (
                        BG_HEADER,
                        BORDER_DEFAULT,
                        Color32::from_rgb(0x9b, 0xa0, 0xaa),
                    )
                };
                ui.painter().rect(
                    watch_rect,
                    CornerRadius::same(6),
                    watch_bg,
                    Stroke::new(1.0_f32, watch_border),
                    StrokeKind::Inside,
                );
                let watch_galley = ui.painter().layout_no_wrap(
                    watch_label.to_string(),
                    font_semibold(btn_font_size),
                    watch_fg,
                );
                let watch_content_w = btn_icon_size + btn_gap + watch_galley.size().x;
                let watch_content_left = watch_rect.center().x - watch_content_w * 0.5;
                if watching {
                    ui.painter().circle_filled(
                        Pos2::new(
                            watch_content_left + btn_icon_size * 0.5,
                            watch_rect.center().y,
                        ),
                        3.5,
                        ACCENT,
                    );
                } else {
                    draw_icon(
                        ui.painter(),
                        Rect::from_center_size(
                            Pos2::new(
                                watch_content_left + btn_icon_size * 0.5,
                                watch_rect.center().y,
                            ),
                            Vec2::splat(btn_icon_size),
                        ),
                        Icon::Eye,
                        watch_fg,
                    );
                }
                ui.painter().galley(
                    Pos2::new(
                        watch_content_left + btn_icon_size + btn_gap,
                        watch_rect.center().y - watch_galley.size().y * 0.5,
                    ),
                    watch_galley,
                    watch_fg,
                );
                if watch_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if watch_resp.clicked() {
                    self.open_watch_folder_modal();
                }

                // Landing footer (bottom: 21px, right: 24px)
                let footer_y = rect.bottom() - 21.0 - 12.0;

                // Right footer link: Github icon (14px) + 7px gap + "Open source · AGPL-3.0"
                let oss_color = Color32::from_rgb(0x82, 0x89, 0x96);
                let oss_galley = ui.painter().layout_no_wrap(
                    "Open source · AGPL-3.0".to_string(),
                    font_regular(10.0),
                    oss_color,
                );
                let oss_total_w = 14.0 + 7.0 + oss_galley.size().x;
                let oss_rect = Rect::from_min_size(
                    Pos2::new(rect.right() - 24.0 - oss_total_w, footer_y - 12.0),
                    Vec2::new(oss_total_w, 24.0),
                );
                let oss_resp = ui.allocate_rect(oss_rect, Sense::click());
                let link_col = if oss_resp.hovered() {
                    Color32::from_rgb(0xb3, 0xb8, 0xc3)
                } else {
                    oss_color
                };
                draw_icon(
                    ui.painter(),
                    Rect::from_center_size(
                        Pos2::new(oss_rect.left() + 7.0, footer_y),
                        Vec2::splat(14.0),
                    ),
                    Icon::Github,
                    link_col,
                );
                let text_pos = Pos2::new(
                    oss_rect.left() + 14.0 + 7.0,
                    footer_y - oss_galley.size().y * 0.5,
                );
                let text_w = oss_galley.size().x;
                let text_h = oss_galley.size().y;
                let oss_galley = ui.painter().layout_no_wrap(
                    "Open source · AGPL-3.0".to_string(),
                    font_regular(10.0),
                    link_col,
                );
                ui.painter().galley(text_pos, oss_galley, link_col);
                if oss_resp.hovered() {
                    ui.painter().line_segment(
                        [
                            Pos2::new(text_pos.x, text_pos.y + text_h),
                            Pos2::new(text_pos.x + text_w, text_pos.y + text_h),
                        ],
                        Stroke::new(1.0_f32, link_col),
                    );
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if oss_resp.clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(SOURCE_URL));
                }
            });
    }

    fn render_comparison(&mut self, ctx: &egui::Context) {
        // Bottom Image Selection Bar — disable egui's default full-viewport separator line
        // so the divider never overflows past the 8px left/right gutters and container border.
        egui::TopBottomPanel::bottom("image_selection_bar")
            .exact_height(71.0) // 63px bar + 8px bottom gutter
            .show_separator_line(false)
            .frame(Frame::new().fill(BG_GUTTER).inner_margin(Margin {
                left: 8,
                right: 8,
                top: 0,
                bottom: 8,
            }))
            .show(ctx, |ui| {
                self.render_image_selection_bar(ctx, ui);
            });

        // Main Stage
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_GUTTER).inner_margin(Margin {
                left: 8,
                right: 8,
                top: 8,
                bottom: 0,
            }))
            .show(ctx, |ui| {
                self.render_stage(ui);
            });
    }

    fn render_stage(&mut self, ui: &mut Ui) {
        let active_slots = self.state.active_slots();
        let Some(&slot_a_idx) = active_slots.first() else {
            return;
        };
        let Some(img_a) = self.state.images.get(slot_a_idx).cloned() else {
            return;
        };
        let active_images: Vec<ImageEntry> = active_slots
            .iter()
            .filter_map(|&idx| self.state.images.get(idx).cloned())
            .collect();
        let pane_count = active_images.len();
        let single_image = pane_count < 2;
        let Some(multi_geom) = self.state.active_multi_geometry() else {
            return;
        };
        let bounds = multi_geom.bounds;

        let outer_rect = ui.available_rect_before_wrap();
        // Match CSS `.viewer-content { border: 1px solid #24272e; border-bottom: 0; border-radius: 5px 5px 0 0; }`
        // so the stage has NO separate bottom border and connects cleanly to the bottom bar's top border.
        let stage_rect = Rect::from_min_max(
            Pos2::new(outer_rect.left() + 1.0, outer_rect.top() + 1.0),
            Pos2::new(outer_rect.right() - 1.0, outer_rect.bottom()),
        );
        self.last_stage_rect = stage_rect;

        let stage_corners = CornerRadius {
            nw: 5,
            ne: 5,
            sw: 0,
            se: 0,
        };
        ui.painter()
            .rect_filled(outer_rect, stage_corners, BG_STAGE);

        let dpr = ui.ctx().pixels_per_point() as f64;
        let stage_size = Size::new(stage_rect.width() as f64, stage_rect.height() as f64);
        let mode = self.state.config.mode;
        let effective_split = !single_image && mode == CompareMode::Split;
        let effective_side = !single_image && mode == CompareMode::Side;
        let panel = panel_size_for_panes(
            stage_size,
            if effective_side {
                CompareMode::Side
            } else {
                CompareMode::Split
            },
            pane_count,
        );

        let initial_split_x =
            stage_rect.left() + stage_rect.width() * (self.state.config.divider as f32);
        let divider_hit_rect = Rect::from_min_max(
            Pos2::new(initial_split_x - 15.0, stage_rect.top()),
            Pos2::new(initial_split_x + 15.0, stage_rect.bottom()),
        );
        let initial_handle_center = Pos2::new(initial_split_x, stage_rect.center().y);
        let handle_radius = 20.0f32;

        // Compute dynamic toolbar dimensions ahead of time so pointer input avoids stealing clicks.
        let scale_preview = scale_for(self.state.config.view, panel, bounds, dpr);
        let scaled_hint_preview = multi_geom
            .relative_scales
            .iter()
            .skip(1)
            .any(|&s| (s - 1.0).abs() > 1e-6);
        let readout_preview = format_zoom_readout(
            self.state.config.view.zoom,
            scale_preview,
            dpr,
            scaled_hint_preview,
        );
        let toolbar_metrics = measure_inspection_toolbar(ui.painter(), &readout_preview);
        let toolbar_width = toolbar_metrics
            .total_width
            .min((stage_rect.width() - 16.0).max(120.0));
        let toolbar_height = 39.0f32; // 29px buttons + 4px*2 padding + 1px*2 border
        let toolbar_rect = Rect::from_center_size(
            Pos2::new(
                stage_rect.center().x,
                stage_rect.bottom() - 14.0 - toolbar_height * 0.5,
            ),
            Vec2::new(toolbar_width, toolbar_height),
        );

        // Handle ALL stage pointer input BEFORE building transforms & queueing GPU draws so
        // panning, zooming, and divider dragging render on the exact same frame (zero 1-frame lag).
        let modal_open = self.modal.is_some();
        let stage_resp = ui.interact(
            stage_rect,
            Id::new("comparison_stage_interact"),
            Sense::click_and_drag(),
        );

        let pointer_pos = ui.ctx().input(|i| i.pointer.hover_pos());
        let open_slot_menu_rect = self.open_slot_menu.and_then(|slot| {
            self.last_slot_menu_rect.or_else(|| {
                ui.ctx()
                    .memory(|m| m.area_rect(Id::new(("slot_choice_menu", slot))))
            })
        });
        let open_pane_menu_rect = if self.open_pane_menu {
            self.last_pane_menu_rect.or_else(|| {
                ui.ctx()
                    .memory(|m| m.area_rect(Id::new("side_pane_count_menu")))
            })
        } else {
            None
        };
        let open_popup_rect = match (open_slot_menu_rect, open_pane_menu_rect) {
            (Some(r), _) if pointer_pos.is_some_and(|p| r.contains(p)) => Some(r),
            (_, Some(r)) if pointer_pos.is_some_and(|p| r.contains(p)) => Some(r),
            (Some(r), _) => Some(r),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        };
        let over_popup_menu = pointer_pos.is_some_and(|p| {
            open_slot_menu_rect.is_some_and(|r| r.contains(p))
                || open_pane_menu_rect.is_some_and(|r| r.contains(p))
        });
        let over_toolbar = pointer_pos.is_some_and(|p| toolbar_rect.contains(p));
        let over_divider = effective_split
            && !over_toolbar
            && !over_popup_menu
            && pointer_pos.is_some_and(|p| {
                divider_hit_rect.contains(p)
                    || p.distance(initial_handle_center) <= handle_radius + 2.0
            });

        if !modal_open {
            // Divider drag start / move / end (only when 2+ images in Split mode)
            if effective_split {
                let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
                let primary_pressed = ui.ctx().input(|i| i.pointer.primary_pressed());
                let press_pos = ui.ctx().input(|i| i.pointer.press_origin());

                if primary_pressed && over_divider {
                    if let Some(p) = press_pos {
                        let grab = ((p.x - stage_rect.left()) / stage_rect.width().max(1.0)) as f64;
                        let on_handle = p.distance(initial_handle_center) <= handle_radius + 2.0;
                        let initial_split = if on_handle {
                            self.state.config.divider
                        } else {
                            grab.clamp(0.0, 1.0)
                        };
                        self.divider_drag = Some(DividerDrag {
                            grab: grab.clamp(0.0, 1.0),
                            initial_split,
                        });
                        if !on_handle {
                            self.state.set_divider(initial_split);
                            self.last_session_dirty = Some(Instant::now());
                        }
                    }
                } else if !primary_down {
                    self.divider_drag = None;
                }

                if let Some(drag) = &self.divider_drag {
                    if let Some(p) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                        let pos = ((p.x - stage_rect.left()) / stage_rect.width().max(1.0)) as f64;
                        let next = interpolate_divider(pos, drag.grab, drag.initial_split);
                        self.state.set_divider(next);
                        self.last_session_dirty = Some(Instant::now());
                    }
                }
            } else {
                self.divider_drag = None;
            }

            // Stage pan & double-click (when not dragging divider, clicking toolbar, or interacting with dropdowns)
            if self.divider_drag.is_none() {
                let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
                let press_on_toolbar = ui.ctx().input(|i| {
                    i.pointer
                        .press_origin()
                        .is_some_and(|p| toolbar_rect.contains(p))
                });
                let press_on_popup_menu = ui.ctx().input(|i| {
                    i.pointer.press_origin().is_some_and(|p| {
                        open_slot_menu_rect.is_some_and(|r| r.contains(p))
                            || open_pane_menu_rect.is_some_and(|r| r.contains(p))
                    })
                });
                let stage_pan_active = !press_on_toolbar
                    && !press_on_popup_menu
                    && (stage_resp.dragged_by(egui::PointerButton::Primary)
                        || (stage_resp.is_pointer_button_down_on() && primary_down));

                if stage_pan_active {
                    if stage_resp.dragged_by(egui::PointerButton::Primary) {
                        let delta = stage_resp.drag_delta();
                        if delta != Vec2::ZERO {
                            self.state
                                .pan(Point::new(delta.x as f64, delta.y as f64), panel, dpr);
                            self.last_session_dirty = Some(Instant::now());
                        }
                    }
                    #[cfg(target_os = "windows")]
                    {
                        self.desired_pan_cursor = PanCursor::Grabbing;
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    }
                } else if !over_toolbar && !over_popup_menu {
                    if over_divider {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                    } else if stage_resp.hovered() {
                        #[cfg(target_os = "windows")]
                        {
                            self.desired_pan_cursor = PanCursor::Grab;
                        }
                        #[cfg(not(target_os = "windows"))]
                        {
                            ui.ctx().set_cursor_icon(CursorIcon::Grab);
                        }
                    }

                    if stage_resp.double_clicked() && !over_divider {
                        let next = if self
                            .state
                            .config
                            .view
                            .zoom
                            .is_some_and(|z| (z - 1.0).abs() < 1e-6)
                        {
                            None
                        } else {
                            Some(1.0)
                        };
                        self.state.set_zoom(next);
                        self.last_session_dirty = Some(Instant::now());
                    }

                    // Smooth cursor-anchored mouse wheel & trackpad pinch zoom (blocked over open dropdowns)
                    if should_stage_handle_wheel_zoom(
                        modal_open,
                        stage_rect,
                        toolbar_rect,
                        open_popup_rect,
                        pointer_pos,
                    ) {
                        if let Some(pos) = pointer_pos {
                            let (scroll_y, pinch_zoom) = ui
                                .ctx()
                                .input(|i| (i.raw_scroll_delta.y as f64, i.zoom_delta() as f64));
                            let zoom_mul = if (pinch_zoom - 1.0).abs() > 1e-4 {
                                pinch_zoom
                            } else if scroll_y.abs() > 1e-4 {
                                (scroll_y * 0.0028).exp()
                            } else {
                                1.0
                            };
                            if (zoom_mul - 1.0).abs() > 1e-4 {
                                let mut local_x = (pos.x - stage_rect.left()) as f64;
                                let pane_idx = if effective_side {
                                    side_pane_index_at_x(local_x, panel.width, pane_count)
                                } else {
                                    0
                                };
                                let pane_offset_x = if effective_side {
                                    pane_idx as f64 * (panel.width + 1.0)
                                } else {
                                    0.0
                                };
                                local_x -= pane_offset_x;
                                let offset = Point::new(
                                    local_x - panel.width / 2.0,
                                    (pos.y - stage_rect.top()) as f64 - panel.height / 2.0,
                                );
                                let panel_pos = Point::new(
                                    stage_rect.left() as f64 + pane_offset_x,
                                    stage_rect.top() as f64,
                                );
                                self.state
                                    .wheel_zoom(zoom_mul, offset, panel, panel_pos, dpr);
                                self.last_session_dirty = Some(Instant::now());
                            }
                        }
                    }
                }
            } else {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
        }

        // Compute freshly updated scale, split position, and GPU transforms for this frame.
        let scale = scale_for(self.state.config.view, panel, bounds, dpr);
        let split_x = (stage_rect.left() + stage_rect.width() * (self.state.config.divider as f32))
            .clamp(stage_rect.left(), stage_rect.right());

        // Paint GPU image layers via custom wgpu callback (with GPU Gaussian blur while a modal is open).
        let layers = if !single_image {
            match mode {
                CompareMode::Split => {
                    let img_b = &active_images[1];
                    let rel_b = multi_geom.relative_scales.get(1).copied().unwrap_or(1.0);
                    let panel_pos = Point::new(stage_rect.left() as f64, stage_rect.top() as f64);
                    let transform_a = physical_image_transform(
                        self.state.config.view,
                        panel,
                        scale,
                        dpr,
                        panel_pos,
                        1.0,
                    );
                    let transform_b = physical_image_transform(
                        self.state.config.view,
                        panel,
                        scale,
                        dpr,
                        panel_pos,
                        rel_b,
                    );
                    let left_clip =
                        Rect::from_min_max(stage_rect.min, Pos2::new(split_x, stage_rect.bottom()));
                    let right_clip =
                        Rect::from_min_max(Pos2::new(split_x, stage_rect.top()), stage_rect.max);
                    vec![
                        ImageLayerDraw {
                            image_id: img_a.id.clone(),
                            expected_size: [img_a.width, img_a.height],
                            transform: transform_a,
                            clip_rect: left_clip,
                        },
                        ImageLayerDraw {
                            image_id: img_b.id.clone(),
                            expected_size: [img_b.width, img_b.height],
                            transform: transform_b,
                            clip_rect: right_clip,
                        },
                    ]
                }
                CompareMode::Side => {
                    let mut side_layers = Vec::with_capacity(pane_count);
                    for (pane_idx, img) in active_images.iter().enumerate() {
                        let (left_x, right_x) = side_pane_bounds_x(
                            stage_rect.left() as f64,
                            stage_rect.width() as f64,
                            pane_count,
                            pane_idx,
                        );
                        let clip_rect = Rect::from_min_max(
                            Pos2::new(left_x as f32, stage_rect.top()),
                            Pos2::new(right_x as f32, stage_rect.bottom()),
                        );
                        let rel_scale = multi_geom
                            .relative_scales
                            .get(pane_idx)
                            .copied()
                            .unwrap_or(1.0);
                        let pane_pos = Point::new(left_x, stage_rect.top() as f64);
                        let transform = physical_image_transform(
                            self.state.config.view,
                            panel,
                            scale,
                            dpr,
                            pane_pos,
                            rel_scale,
                        );
                        side_layers.push(ImageLayerDraw {
                            image_id: img.id.clone(),
                            expected_size: [img.width, img.height],
                            transform,
                            clip_rect,
                        });
                    }
                    side_layers
                }
            }
        } else {
            // Single-image view: full stage without split divider or empty second pane.
            let panel_pos = Point::new(stage_rect.left() as f64, stage_rect.top() as f64);
            let transform_a =
                physical_image_transform(self.state.config.view, panel, scale, dpr, panel_pos, 1.0);
            vec![ImageLayerDraw {
                image_id: img_a.id.clone(),
                expected_size: [img_a.width, img_a.height],
                transform: transform_a,
                clip_rect: stage_rect,
            }]
        };

        if modal_open {
            self.pending_backdrop_stage_layers = Some(layers);
            ui.painter().add(egui::Shape::Callback(egui::PaintCallback {
                rect: stage_rect,
                callback: Arc::new(BackdropStageSlot),
            }));
        } else {
            // Keep a lightweight copy (at most 10 layers) so if a toolbar button opens a modal
            // later in this same frame, render_modals can blur the full UI immediately with zero
            // 1-frame flicker.
            self.pending_backdrop_stage_layers = Some(layers.clone());
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(
                stage_rect,
                ComparisonPaintCallback {
                    layers,
                    stage_rect,
                    top_corner_radius: STAGE_TOP_CORNER_RADIUS,
                },
            ));
        }

        // Draw crisp 1px #555a65 vertical dividers between adjacent Side-by-Side panes.
        if effective_side {
            let seam_painter = ui.painter_at(stage_rect);
            for pane_idx in 0..pane_count.saturating_sub(1) {
                let (_, right_x) = side_pane_bounds_x(
                    stage_rect.left() as f64,
                    stage_rect.width() as f64,
                    pane_count,
                    pane_idx,
                );
                let seam_x = right_x as f32 + 0.5;
                seam_painter.line_segment(
                    [
                        Pos2::new(seam_x, stage_rect.top()),
                        Pos2::new(seam_x, stage_rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, SIDE_SEAM),
                );
            }
        }

        // Draw the 1px rounded stage border AFTER the image callback so it wraps cleanly
        // around the shader-clipped top-left and top-right rounded corners (border-bottom: 0).
        let stroke_rect = Rect::from_min_max(
            outer_rect.min,
            Pos2::new(outer_rect.right(), outer_rect.bottom() + 2.0),
        );
        ui.painter_at(outer_rect).rect_stroke(
            stroke_rect,
            stage_corners,
            Stroke::new(1.0_f32, BORDER_STAGE),
            StrokeKind::Inside,
        );

        // Draw Split Divider line & circular handle on top of images using the exact same split_x
        if effective_split {
            let ppp = dpr as f32;
            let divider_layout =
                compute_divider_line_layout(split_x, stage_rect.left(), stage_rect.right(), ppp);
            let painter = ui.painter_at(stage_rect);
            let hc = Pos2::new(divider_layout.line_center_x, stage_rect.center().y);

            // Paint the crisp vertical divider line and its symmetrical 1D Gaussian shadow
            // (`.divider:before { width: 1px; background: #eff7e5; box-shadow: 0 0 2px #0009; }`)
            // snapped to exact integer physical pixel columns and clipped cleanly to the handle rim.
            paint_divider_line_and_shadow(
                &painter,
                stage_rect,
                hc,
                handle_radius,
                &divider_layout,
                ppp,
            );

            let handle_bg = if !modal_open && (self.divider_drag.is_some() || over_divider) {
                BG_HANDLE_HOVER
            } else {
                BG_HANDLE
            };
            // Paint exact analytical 2D Gaussian drop shadow matching CSS
            // `.divider-handle { box-shadow: 0 2px 12px #0007; }` clipped outside the handle rim.
            paint_handle_shadow(&painter, hc);
            // Match CSS `.divider-handle` (`width: 40px; height: 40px; box-sizing: border-box;
            // border: 1.5px solid #eef6e5; background: #1c211bd9;`). Because epaint strokes
            // circles outside `radius`, inset the stroke radius so the outer rim stays strictly
            // at 40px diameter with a crisp, subtle ring matching the desktop web render.
            let ring_stroke_w = 1.15_f32;
            painter.circle_filled(hc, handle_radius - 0.5, handle_bg);
            painter.circle_stroke(
                hc,
                handle_radius - ring_stroke_w,
                Stroke::new(
                    ring_stroke_w,
                    Color32::from_rgba_unmultiplied(0xee, 0xf6, 0xe5, 0xdd),
                ),
            );
            // Match Viewer.tsx `<ChevronLeft size={16} />` + `gap: 2px` + `<ChevronRight size={16} />`
            let left_chev = Rect::from_center_size(hc - Vec2::new(9.25, 0.0), Vec2::splat(16.0));
            let right_chev = Rect::from_center_size(hc + Vec2::new(9.25, 0.0), Vec2::splat(16.0));
            let chev_col = Color32::from_rgb(0xee, 0xf6, 0xe5);
            draw_icon(&painter, left_chev, Icon::ChevronLeft, chev_col);
            draw_icon(&painter, right_chev, Icon::ChevronRight, chev_col);
        }

        // Overlay Image Badges:
        // - 1 or 2 panes: preserve exact existing placement (A top-left, B top-right).
        // - 3..=10 panes: consistent top-left badge per pane, strictly clipped to pane bounds.
        if pane_count <= 2 {
            let badge_max_w = (stage_rect.width() * 0.34).max(120.0);
            draw_image_badge(
                ui.painter_at(stage_rect),
                Pos2::new(stage_rect.left() + 13.0, stage_rect.top() + 14.0),
                false,
                "A",
                img_a.display_label(),
                badge_max_w,
                BADGE_A_BG,
                BADGE_A_TEXT,
            );
            if let Some(img_b) = active_images.get(1) {
                draw_image_badge(
                    ui.painter_at(stage_rect),
                    Pos2::new(stage_rect.right() - 13.0, stage_rect.top() + 14.0),
                    true,
                    "B",
                    img_b.display_label(),
                    badge_max_w,
                    BADGE_B_BG,
                    BADGE_B_TEXT,
                );
            }
        } else {
            for (pane_idx, img) in active_images.iter().enumerate() {
                let (left_x, right_x) = side_pane_bounds_x(
                    stage_rect.left() as f64,
                    stage_rect.width() as f64,
                    pane_count,
                    pane_idx,
                );
                let pane_rect = Rect::from_min_max(
                    Pos2::new(left_x as f32, stage_rect.top()),
                    Pos2::new(right_x as f32, stage_rect.bottom()),
                );
                let pal = slot_badge_palette(pane_idx);
                draw_pane_image_badge(
                    ui.painter_at(pane_rect),
                    pane_rect,
                    slot_label(pane_idx),
                    img.display_label(),
                    pal.overlay_chip_bg,
                    pal.overlay_chip_text,
                );
            }
        }

        // Floating Inspection Toolbar (bottom center)
        self.render_inspection_toolbar(
            ui,
            toolbar_rect,
            panel,
            dpr,
            scale,
            &multi_geom.relative_scales,
            pane_count,
            &toolbar_metrics,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inspection_toolbar(
        &mut self,
        ui: &mut Ui,
        toolbar_rect: Rect,
        panel: Size,
        dpr: f64,
        scale: f64,
        relative_scales: &[f64],
        pane_count: usize,
        metrics: &ToolbarMetrics,
    ) {
        let any_scaled = relative_scales
            .iter()
            .skip(1)
            .any(|&s| (s - 1.0).abs() > 1e-6);
        let format_scaled_summary = |base_zoom: f64| -> String {
            if relative_scales.len() <= 2 {
                let rel_b = relative_scales.get(1).copied().unwrap_or(1.0);
                format!(
                    "Image A: {}. Image B: {}.",
                    format_physical_zoom(base_zoom),
                    format_physical_zoom(base_zoom * rel_b)
                )
            } else {
                relative_scales
                    .iter()
                    .enumerate()
                    .map(|(idx, &rel)| {
                        format!(
                            "{}: {}",
                            slot_label(idx),
                            format_physical_zoom(base_zoom * rel)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" · ")
            }
        };
        let scaled_hint = if any_scaled {
            Some(format_scaled_summary(scale * dpr))
        } else {
            None
        };

        let mut toolbar_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(toolbar_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );

        Frame::new()
            .fill(BG_TOOLBAR)
            .stroke(Stroke::new(1.0_f32, BORDER_TOOLBAR))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(4))
            .shadow(Shadow {
                offset: [0, 3],
                blur: 12,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x44),
            })
            .show(&mut toolbar_ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;

                // Fit preset (0)
                let fit_selected = self.state.config.view.zoom.is_none();
                let fit_tip = if pane_count <= 1 {
                    "Fit image (0)"
                } else if pane_count == 2 {
                    "Fit both images (0)"
                } else {
                    "Fit all images (0)"
                };
                if toolbar_text_button(ui, "Fit", fit_selected, metrics.fit_w)
                    .on_hover_tooltip(fit_tip)
                    .clicked()
                {
                    self.state.set_zoom(None);
                }

                // Desktop zoom presets: 100%, 200%, 400% (1, 2, 4) — 600% is mobile-only.
                for (idx, zoom) in ZOOM_PRESETS.into_iter().enumerate() {
                    let selected = self
                        .state
                        .config
                        .view
                        .zoom
                        .is_some_and(|z| (z - zoom).abs() < 1e-6);
                    let label = format!("{}%", (zoom * 100.0).round() as i64);
                    let key_num = zoom.round() as i64;
                    let tip = if any_scaled {
                        format!("{} ({key_num})", format_scaled_summary(zoom))
                    } else if (zoom - 1.0).abs() < 1e-6 {
                        "One source pixel per physical screen pixel (1)".to_string()
                    } else {
                        format!("{label} source-pixel zoom ({key_num})")
                    };
                    if toolbar_text_button(ui, &label, selected, metrics.preset_widths[idx])
                        .on_hover_tooltip(tip)
                        .clicked()
                    {
                        self.state.set_zoom(Some(zoom));
                    }
                }

                draw_toolbar_separator(ui);

                if toolbar_icon_button(ui, Icon::Minus, 15.0)
                    .on_hover_tooltip("Zoom out (-)")
                    .clicked()
                {
                    self.state.step_zoom(1.0 / 1.25, panel, dpr);
                }

                // Zoom readout (min-width: 57px, 9.5px tabular)
                let readout = format_zoom_readout(
                    self.state.config.view.zoom,
                    scale,
                    dpr,
                    scaled_hint.is_some(),
                );
                let (readout_rect, readout_resp) =
                    ui.allocate_exact_size(Vec2::new(metrics.readout_w, 29.0), Sense::hover());
                ui.painter().text(
                    readout_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    readout,
                    font_regular(9.5),
                    Color32::from_rgb(0xa1, 0xa8, 0xb4),
                );
                if let Some(hint) = &scaled_hint {
                    readout_resp.on_hover_tooltip(hint);
                }

                if toolbar_icon_button(ui, Icon::Plus, 15.0)
                    .on_hover_tooltip("Zoom in (+)")
                    .clicked()
                {
                    self.state.step_zoom(1.25, panel, dpr);
                }

                draw_toolbar_separator(ui);

                let fs_icon = if self.fullscreen {
                    Icon::Shrink
                } else {
                    Icon::Expand
                };
                if toolbar_icon_button(ui, fs_icon, 16.0)
                    .on_hover_tooltip("Fullscreen (F)")
                    .clicked()
                {
                    self.toggle_fullscreen(ui.ctx());
                }

                if toolbar_icon_button(ui, Icon::Info, 16.0)
                    .on_hover_tooltip("Comparison details")
                    .clicked()
                {
                    let entries = self
                        .state
                        .details_display_order()
                        .into_iter()
                        .filter_map(|item| {
                            self.state
                                .images
                                .get(item.image_index)
                                .cloned()
                                .map(|image| MetadataDraftEntry {
                                    image,
                                    active_slot: item.active_slot,
                                })
                        })
                        .collect();
                    self.metadata_draft = Some(MetadataDraft {
                        metadata: self.state.metadata.clone(),
                        entries,
                        error: String::new(),
                    });
                    self.modal = Some(ActiveModal::Metadata);
                }

                if toolbar_icon_button(ui, Icon::Keyboard, 17.0)
                    .on_hover_tooltip("Keyboard shortcuts (?)")
                    .clicked()
                {
                    self.modal = Some(ActiveModal::Help);
                }
            });
    }

    fn render_image_selection_bar(&mut self, ctx: &egui::Context, ui: &mut Ui) {
        if self.open_slot_menu.is_none() {
            self.last_slot_menu_rect = None;
        }
        let can_compare = self.state.can_compare();
        let bar_rect = ui.available_rect_before_wrap();
        ui.painter().rect(
            bar_rect,
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: 5,
                se: 5,
            },
            BG_SURFACE,
            Stroke::new(1.0_f32, BORDER_BAR),
            StrokeKind::Inside,
        );

        // 3–10 pane Side-by-Side mode: N equal columns aligned beneath their stage panes, no Swap button.
        if self.state.is_multi_pane_side() {
            let pane_count = self.state.active_pane_count();
            let inner_left = (bar_rect.left() + 1.0) as f64;
            let inner_w = (bar_rect.width() - 2.0).max(1.0) as f64;
            for slot in 0..pane_count {
                let (left_x, right_x) = side_pane_bounds_x(inner_left, inner_w, pane_count, slot);
                let col_rect = Rect::from_min_max(
                    Pos2::new(left_x as f32, bar_rect.top()),
                    Pos2::new(right_x as f32, bar_rect.bottom()),
                );
                self.render_multi_pane_slot(ui, col_rect, slot);
                if slot + 1 < pane_count {
                    let sep_x = right_x as f32 + 0.5;
                    ui.painter().line_segment(
                        [
                            Pos2::new(sep_x, bar_rect.top() + 1.0),
                            Pos2::new(sep_x, bar_rect.bottom() - 1.0),
                        ],
                        Stroke::new(1.0_f32, BORDER_STAGE),
                    );
                }
            }
            return;
        }

        let center_w = 40.0f32;
        let side_w = ((bar_rect.width() - center_w) * 0.5).max(80.0);

        let rect_a = Rect::from_min_size(bar_rect.min, Vec2::new(side_w, bar_rect.height()));
        let rect_swap = Rect::from_min_size(
            Pos2::new(bar_rect.left() + side_w, bar_rect.top()),
            Vec2::new(center_w, bar_rect.height()),
        );
        let rect_b = Rect::from_min_size(
            Pos2::new(bar_rect.left() + side_w + center_w, bar_rect.top()),
            Vec2::new(side_w, bar_rect.height()),
        );

        self.render_image_slot(ui, rect_a, 0);
        if can_compare {
            self.render_image_slot(ui, rect_b, 1);
        } else {
            self.render_quick_add_slot_b(ctx, ui, rect_b);
        }

        // Center Swap button (29x29) — visible but disabled when only 1 image is loaded.
        let swap_btn_rect = Rect::from_center_size(rect_swap.center(), Vec2::splat(29.0));
        let swap_sense = if can_compare {
            Sense::click()
        } else {
            Sense::hover()
        };
        let swap_tip = if can_compare {
            "Swap A and B (X)"
        } else {
            "Add a second image to swap"
        };
        let swap_resp = ui
            .allocate_rect(swap_btn_rect, swap_sense)
            .on_hover_tooltip(swap_tip);
        let swap_bg = if can_compare && swap_resp.hovered() {
            BG_BUTTON_HOVER
        } else {
            Color32::TRANSPARENT
        };
        let swap_border = if !can_compare {
            dim_color_over(Color32::from_rgb(0x36, 0x3b, 0x45), BG_SURFACE, 0.45)
        } else if swap_resp.hovered() {
            BORDER_HOVER
        } else {
            Color32::from_rgb(0x36, 0x3b, 0x45)
        };
        let swap_icon_col = if !can_compare {
            dim_color_over(TEXT_TOOLBAR_ICON, BG_SURFACE, 0.45)
        } else if swap_resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_TOOLBAR_ICON
        };
        ui.painter().rect(
            swap_btn_rect,
            CornerRadius::same(5),
            swap_bg,
            Stroke::new(1.0_f32, swap_border),
            StrokeKind::Inside,
        );
        draw_icon(
            ui.painter(),
            Rect::from_center_size(swap_btn_rect.center(), Vec2::splat(16.0)),
            Icon::Swap,
            swap_icon_col,
        );
        if can_compare && swap_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if can_compare && swap_resp.clicked() {
            self.open_slot_menu = None;
            self.inline_rename = None;
            self.state.swap();
        }
    }

    /// Renders Slot B's dark quick-add "+ Add image" control when only 1 image is loaded,
    /// matching Desktop WWW (`.image-selector.slot-add` + `.quick-add-button`).
    fn render_quick_add_slot_b(&mut self, ctx: &egui::Context, ui: &mut Ui, rect: Rect) {
        let inner = rect.shrink2(Vec2::new(15.0, 9.0));
        let cy = rect.center().y;
        let badge_rect = Rect::from_min_size(Pos2::new(inner.left(), cy - 14.0), Vec2::splat(28.0));
        ui.painter().rect(
            badge_rect,
            CornerRadius::same(5),
            SLOT_B_BG,
            Stroke::new(1.0_f32, SLOT_B_BORDER),
            StrokeKind::Inside,
        );
        ui.painter().text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            "B",
            font_semibold(11.0),
            SLOT_B_TEXT,
        );

        let enabled = !self.loading && !self.picker_open;
        let font = font_semibold(12.0);
        let icon_size = 15.0f32;
        let gap = 8.0f32;
        let btn_w = measure_icon_button_width(
            ui.painter(),
            "Add image",
            font.clone(),
            icon_size,
            gap,
            12.0,
        )
        .min((inner.right() - (badge_rect.right() + 11.0)).max(80.0));
        let btn_h = 34.0f32;
        let btn_rect = Rect::from_min_size(
            Pos2::new(badge_rect.right() + 11.0, cy - btn_h * 0.5),
            Vec2::new(btn_w, btn_h),
        );
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let resp = ui.allocate_rect(btn_rect, sense);
        let hovered = enabled && resp.hovered();

        let bg = if hovered {
            BG_QUICK_ADD_HOVER
        } else {
            BG_INLINE_INPUT
        };
        let border_col = if !enabled {
            dim_color_over(BORDER_QUICK_ADD, BG_SURFACE, 0.45)
        } else if hovered {
            BORDER_QUICK_ADD_HOVER
        } else {
            BORDER_QUICK_ADD
        };
        let icon_col = if !enabled {
            dim_color_over(ACCENT, bg, 0.45)
        } else {
            ACCENT
        };
        let text_col = if !enabled {
            dim_color_over(TEXT_SELECTOR_NAME, bg, 0.45)
        } else if hovered {
            TEXT_QUICK_ADD_HOVER
        } else {
            TEXT_SELECTOR_NAME
        };

        ui.painter()
            .rect_filled(btn_rect, CornerRadius::same(6), bg);
        draw_dashed_rounded_rect(
            ui.painter(),
            btn_rect.shrink(0.5),
            6.0,
            Stroke::new(1.0_f32, border_col),
            4.0,
            3.0,
        );

        let galley = ui
            .painter()
            .layout_no_wrap("Add image".to_string(), font, text_col);
        let content_w = icon_size + gap + galley.size().x;
        let content_left = btn_rect.center().x - content_w * 0.5;
        let icon_rect = Rect::from_center_size(
            Pos2::new(content_left + icon_size * 0.5, btn_rect.center().y),
            Vec2::splat(icon_size),
        );
        draw_icon(ui.painter(), icon_rect, Icon::Plus, icon_col);
        ui.painter().galley(
            Pos2::new(
                content_left + icon_size + gap,
                btn_rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            text_col,
        );

        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if enabled && resp.clicked() {
            self.open_slot_menu = None;
            self.inline_rename = None;
            self.request_file_dialog(ctx, LoadAction::Add);
        }
    }

    fn render_inline_rename_editor(
        &mut self,
        ui: &mut Ui,
        top_row: Rect,
        slot: usize,
        index: usize,
    ) {
        let mut commit = false;
        let mut cancel = false;
        let floating = self.inline_rename.as_ref().is_some_and(|r| r.floating);
        let stored_w = self
            .inline_rename
            .as_ref()
            .map(|r| r.width)
            .unwrap_or(160.0);

        let mut draw_editor = |target_ui: &mut Ui, edit_w: f32| {
            {
                let v = target_ui.visuals_mut();
                v.extreme_bg_color = BG_INLINE_INPUT;
                // Keep selected text and cursor clearly visible without a bright green focus ring.
                v.selection.stroke = Stroke::new(1.0_f32, TEXT_INLINE_INPUT);
                v.widgets.inactive.bg_stroke = Stroke::NONE;
                v.widgets.hovered.bg_stroke = Stroke::NONE;
                v.widgets.active.bg_stroke = Stroke::NONE;
            }
            if let Some(rename) = self.inline_rename.as_mut() {
                let frame_rect =
                    Rect::from_min_size(target_ui.cursor().min, Vec2::new(edit_w, 29.0));
                let frame_hovered = target_ui.rect_contains_pointer(frame_rect);
                let border_col = if frame_hovered {
                    BORDER_HOVER
                } else {
                    BORDER_INLINE_INPUT
                };
                target_ui.painter().rect(
                    frame_rect,
                    CornerRadius::same(5),
                    BG_INLINE_INPUT,
                    Stroke::new(1.0_f32, border_col),
                    StrokeKind::Inside,
                );
                let inner_rect = frame_rect.shrink2(Vec2::new(7.0, 0.0));
                let mut text_ui = target_ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                let mut output = egui::TextEdit::singleline(&mut rename.draft)
                    .id_salt(("inline_rename_input", slot, index))
                    .frame(false)
                    .char_limit(MAX_LABEL_CHARS)
                    .hint_text(RichText::new("Screenshot label").color(TEXT_PLACEHOLDER))
                    .font(font_regular(12.0))
                    .text_color(TEXT_INLINE_INPUT)
                    .background_color(Color32::TRANSPARENT)
                    .margin(Margin::ZERO)
                    .min_size(Vec2::new(inner_rect.width(), 29.0))
                    .desired_width(inner_rect.width())
                    .vertical_align(Align::Center)
                    .cursor_at_end(false)
                    .show(&mut text_ui);
                target_ui.advance_cursor_after_rect(frame_rect);
                if rename.just_opened {
                    rename.just_opened = false;
                    let char_count = rename.draft.chars().count();
                    // Select all with primary cursor at index 0 so long filenames never scroll
                    // their beginning out of view on open.
                    output.state.cursor.set_char_range(Some(CCursorRange::two(
                        CCursor::new(char_count),
                        CCursor::new(0),
                    )));
                    output.state.store(target_ui.ctx(), output.response.id);
                    output.response.request_focus();
                    target_ui.ctx().request_repaint();
                }
                if output.response.lost_focus() {
                    if target_ui.ctx().input(|i| i.key_pressed(Key::Escape)) {
                        cancel = true;
                    } else {
                        commit = true;
                    }
                } else if target_ui.ctx().input(|i| i.key_pressed(Key::Enter)) {
                    commit = true;
                }
            }
        };

        if floating {
            let viewport = ui.ctx().content_rect();
            let margin = 6.0f32;
            let max_w = (viewport.width() - margin * 2.0).max(120.0);
            let edit_w = stored_w.clamp(120.0, max_w);
            let min_x = viewport.left() + margin;
            let max_x = (viewport.right() - margin - edit_w).max(min_x);
            let left = top_row.left().clamp(min_x, max_x);
            let edit_pos = Pos2::new(left, top_row.top());

            egui::Area::new(Id::new(("inline_rename_floating", slot, index)))
                .fixed_pos(edit_pos)
                .order(Order::Foreground)
                .fade_in(false)
                .show(ui.ctx(), |ui| {
                    Frame::new()
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .inner_margin(Margin::ZERO)
                        .shadow(Shadow {
                            offset: [0, 3],
                            blur: 12,
                            spread: 0,
                            color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x66),
                        })
                        .show(ui, |ui| {
                            draw_editor(ui, edit_w);
                        });
                });
        } else {
            let edit_w = stored_w.min(top_row.width()).max(60.0);
            let edit_rect = Rect::from_min_size(top_row.min, Vec2::new(edit_w, 29.0));
            let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
            draw_editor(&mut child_ui, edit_w);
        }

        if commit {
            if let Some(rename) = self.inline_rename.take() {
                self.state.rename_image(rename.image_index, &rename.draft);
                self.save_session_now();
            }
        } else if cancel {
            self.inline_rename = None;
        }
    }

    fn render_slot_choice_menu(
        &mut self,
        ui: &mut Ui,
        slot: usize,
        index: usize,
        trigger_rect: Rect,
        trigger_hovered: bool,
    ) {
        let images_snapshot = self.state.images.clone();
        let palette = slot_badge_palette(slot);
        let max_choice_label_w = images_snapshot
            .iter()
            .map(|item| {
                ui.painter()
                    .layout_no_wrap(
                        item.display_label().to_string(),
                        font_semibold(13.0),
                        TEXT_PRIMARY,
                    )
                    .size()
                    .x
            })
            .fold(0.0f32, f32::max);
        let menu_rect = compute_dropdown_menu_rect(
            trigger_rect,
            max_choice_label_w,
            images_snapshot.len(),
            ui.ctx().content_rect(),
        );
        self.last_slot_menu_rect = Some(menu_rect);
        let shell_w = (menu_rect.width() - 8.0).max(80.0); // 3px padding + 1px border per side
        let max_list_h = (menu_rect.height() - 8.0).max(34.0);
        let just_opened = std::mem::take(&mut self.slot_menu_just_opened);
        let initial_scroll_y = if just_opened {
            let row_h = 34.0f32;
            let total_h = images_snapshot.len() as f32 * row_h;
            let max_scroll = (total_h - max_list_h).max(0.0);
            let selected_bottom = (index + 1) as f32 * row_h;
            if selected_bottom > max_list_h {
                Some((selected_bottom - max_list_h).clamp(0.0, max_scroll))
            } else {
                Some(0.0)
            }
        } else {
            None
        };

        let menu_id = Id::new(("slot_choice_menu", slot));
        let menu_was_sized = ui.ctx().memory(|m| m.area_rect(menu_id).is_some());
        let mut scrollbar_dragging = false;
        let mut picked_index: Option<usize> = None;

        let area_resp = egui::Area::new(menu_id)
            .fixed_pos(menu_rect.min)
            .order(Order::Foreground)
            .fade_in(false)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(BG_SURFACE)
                    .stroke(Stroke::new(1.0_f32, BORDER_DEFAULT))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(3))
                    .shadow(Shadow {
                        offset: [0, 3],
                        blur: 12,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x66),
                    })
                    .show(ui, |ui| {
                        ui.set_width(shell_w);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let scroll_resp = show_custom_scroll_area(
                            ui,
                            menu_id.with("scroll"),
                            shell_w,
                            max_list_h,
                            max_list_h,
                            6.0,
                            3.0,
                            initial_scroll_y,
                            |ui, row_w| {
                                for (i, item) in images_snapshot.iter().enumerate() {
                                    let is_selected = i == index;
                                    let (row_rect, row_resp) = ui.allocate_exact_size(
                                        Vec2::new(row_w, 34.0),
                                        Sense::click(),
                                    );
                                    let row_bg = if is_selected {
                                        palette.menu_selected_bg
                                    } else if row_resp.hovered() {
                                        BG_BUTTON_HOVER
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    ui.painter().rect_filled(
                                        row_rect,
                                        CornerRadius::same(6),
                                        row_bg,
                                    );
                                    let text_col = if is_selected {
                                        palette.menu_selected_text
                                    } else {
                                        TEXT_PRIMARY
                                    };
                                    let text_galley = layout_truncated(
                                        ui.painter(),
                                        item.display_label(),
                                        font_semibold(13.0),
                                        text_col,
                                        (row_w - 20.0).max(40.0),
                                    );
                                    ui.painter().galley(
                                        Pos2::new(
                                            row_rect.left() + 10.0,
                                            row_rect.center().y - text_galley.size().y * 0.5,
                                        ),
                                        text_galley,
                                        text_col,
                                    );
                                    if row_resp.hovered() {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    }
                                    if row_resp.clicked() {
                                        picked_index = Some(i);
                                    }
                                }
                            },
                        );
                        scrollbar_dragging = scroll_resp.dragging;
                    });
            });
        if let Some(i) = picked_index {
            self.state.select_slot(slot, i);
            self.open_slot_menu = None;
            ui.ctx().request_repaint();
        }
        if !menu_was_sized {
            ui.ctx().request_discard("slot menu sizing pass");
        }

        let press_in_menu = ui.ctx().input(|i| {
            i.pointer
                .press_origin()
                .is_some_and(|p| menu_rect.contains(p))
        });
        if ui.ctx().input(|i| i.pointer.any_click())
            && !scrollbar_dragging
            && !press_in_menu
            && !area_resp.response.hovered()
            && !trigger_hovered
        {
            self.open_slot_menu = None;
        }
    }

    fn render_multi_pane_slot(&mut self, ui: &mut Ui, col_rect: Rect, slot: usize) {
        let Some(index) = self.state.slot_image_index(slot) else {
            return;
        };
        let Some(image) = self.state.images.get(index).cloned() else {
            return;
        };
        let letter = slot_label(slot);
        let pal = slot_badge_palette(slot);
        let label = image.display_label();
        let font_size = if col_rect.width() >= 150.0 {
            11.5
        } else {
            11.0
        };
        let full_label_w = ui
            .painter()
            .layout_no_wrap(
                label.to_string(),
                font_semibold(font_size),
                TEXT_SELECTOR_NAME,
            )
            .size()
            .x;
        let layout = compute_multi_slot_layout(col_rect, full_label_w);
        let painter = ui.painter_at(col_rect);

        // Letter badge (always visible inside column bounds)
        painter.rect(
            layout.badge_rect,
            CornerRadius::same(5),
            pal.slot_bg,
            Stroke::new(1.0_f32, pal.slot_border),
            StrokeKind::Inside,
        );
        painter.text(
            layout.badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            letter,
            font_semibold(layout.badge_font_size),
            pal.slot_text,
        );

        let info_text = format!(
            "{} × {} · {} · {}",
            image.width,
            image.height,
            format_bytes(image.file_size),
            image.format_badge_name()
        );

        let is_editing = self
            .inline_rename
            .as_ref()
            .is_some_and(|r| r.slot == slot && r.image_index == index);

        if is_editing {
            self.render_inline_rename_editor(ui, layout.top_row, slot, index);
        } else {
            let trigger_resp = ui.allocate_rect(layout.trigger_rect, Sense::click());
            let trigger_hovered = trigger_resp.hovered();
            let truncated = full_label_w > layout.max_label_width + 0.5;
            if trigger_hovered {
                painter.rect_filled(layout.trigger_rect, CornerRadius::same(5), BG_BUTTON_HOVER);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if truncated {
                trigger_resp
                    .clone()
                    .on_hover_tooltip(format!("{label}\n{info_text}"));
            }

            let label_col = if trigger_hovered {
                TEXT_PRIMARY
            } else {
                TEXT_SELECTOR_NAME
            };
            if layout.max_label_width >= 8.0 {
                let draw_galley = layout_truncated(
                    &painter,
                    label,
                    font_semibold(font_size),
                    label_col,
                    layout.max_label_width,
                );
                let text_clip = Rect::from_min_max(
                    layout.trigger_rect.min,
                    Pos2::new(
                        (layout.trigger_rect.right() - layout.chevron_size - 4.0)
                            .max(layout.trigger_rect.left()),
                        layout.trigger_rect.bottom(),
                    ),
                );
                ui.painter_at(text_clip).galley(
                    Pos2::new(
                        layout.trigger_rect.left() + 2.0,
                        layout.trigger_rect.center().y - draw_galley.size().y * 0.5,
                    ),
                    draw_galley,
                    label_col,
                );
            }
            let chev_center_x = if layout.max_label_width >= 8.0 {
                layout.trigger_rect.right() - layout.chevron_size * 0.5 - 2.0
            } else {
                layout.trigger_rect.center().x
            };
            draw_icon(
                &painter,
                Rect::from_center_size(
                    Pos2::new(chev_center_x, layout.trigger_rect.center().y),
                    Vec2::splat(layout.chevron_size),
                ),
                Icon::ChevronDown,
                if trigger_hovered {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                },
            );
            if trigger_resp.clicked() {
                self.open_pane_menu = false;
                self.last_pane_menu_rect = None;
                if self.open_slot_menu == Some(slot) {
                    self.open_slot_menu = None;
                } else {
                    self.open_slot_menu = Some(slot);
                    self.slot_menu_just_opened = true;
                }
            }

            // Pencil inline-rename button (always visible and clickable inside col_rect)
            let pencil_resp = ui
                .allocate_rect(layout.pencil_rect, Sense::click())
                .on_hover_tooltip("Edit screenshot label");
            if pencil_resp.hovered() {
                painter.rect_filled(layout.pencil_rect, CornerRadius::same(5), BG_BUTTON_HOVER);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let pencil_icon_sz = (layout.pencil_rect.width() - 8.0).clamp(10.0, 13.0);
            draw_icon(
                &painter,
                Rect::from_center_size(layout.pencil_rect.center(), Vec2::splat(pencil_icon_sz)),
                Icon::Pencil,
                if pencil_resp.hovered() {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                },
            );
            if pencil_resp.clicked() {
                self.open_slot_menu = None;
                self.open_pane_menu = false;
                self.last_pane_menu_rect = None;
                let initial_label = image.display_label().to_string();
                let full_edit_w = ui
                    .painter()
                    .layout_no_wrap(initial_label.clone(), font_regular(12.0), TEXT_INLINE_INPUT)
                    .size()
                    .x;
                let needs_floating =
                    layout.top_row.width() < 220.0 || (full_edit_w + 22.0) > layout.top_row.width();
                let stable_w = if needs_floating {
                    compute_floating_inline_editor_rect(
                        layout.top_row,
                        full_edit_w,
                        ui.ctx().content_rect(),
                    )
                    .width()
                } else {
                    compute_inline_editor_width(
                        full_edit_w,
                        full_label_w.min(layout.max_label_width) + 18.0,
                        layout.top_row.width(),
                    )
                };
                self.inline_rename = Some(InlineRename {
                    slot,
                    image_index: index,
                    draft: initial_label,
                    width: stable_w,
                    floating: needs_floating,
                    just_opened: true,
                });
            }

            if self.open_slot_menu == Some(slot) {
                self.render_slot_choice_menu(ui, slot, index, layout.trigger_rect, trigger_hovered);
            }
        }

        // Secondary file info subtitle truncated cleanly within column bounds.
        let info_galley = layout_truncated(
            &painter,
            &info_text,
            font_regular(9.0),
            TEXT_FILE_INFO,
            layout.info_max_width,
        );
        painter.galley(
            Pos2::new(layout.info_left, layout.top_row.bottom() + 4.0),
            info_galley,
            TEXT_FILE_INFO,
        );
    }

    fn render_image_slot(&mut self, ui: &mut Ui, rect: Rect, slot: usize) {
        let index = self.state.config.selected[slot];
        let Some(image) = self.state.images.get(index).cloned() else {
            return;
        };
        let letter = slot_label(slot);
        let pal = slot_badge_palette(slot);

        let inner = rect.shrink2(Vec2::new(15.0, 9.0));
        let badge_rect = Rect::from_min_size(
            Pos2::new(inner.left(), rect.center().y - 14.0),
            Vec2::splat(28.0),
        );
        ui.painter().rect(
            badge_rect,
            CornerRadius::same(5),
            pal.slot_bg,
            Stroke::new(1.0_f32, pal.slot_border),
            StrokeKind::Inside,
        );
        ui.painter().text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            letter,
            font_semibold(11.0),
            pal.slot_text,
        );

        let fields_left = badge_rect.right() + 11.0;
        let fields_right = inner.right();
        // Exact CSS `.desktop-image-name { height: 29px; }`
        let top_row = Rect::from_min_max(
            Pos2::new(fields_left, inner.top()),
            Pos2::new(fields_right, inner.top() + 29.0),
        );

        let is_editing = self
            .inline_rename
            .as_ref()
            .is_some_and(|r| r.slot == slot && r.image_index == index);

        if is_editing {
            self.render_inline_rename_editor(ui, top_row, slot, index);
        } else {
            let label = image.display_label();
            // Reserve 26px pencil + 4px gap + trigger padding (2+2) + gap (4) + chevron (14) = 52px
            let max_label_w = (top_row.width() - 52.0).max(24.0);
            let measured_galley = layout_truncated(
                ui.painter(),
                label,
                font_semibold(12.0),
                TEXT_SELECTOR_NAME,
                max_label_w,
            );
            let displayed_label_w = measured_galley.size().x;
            let trigger_w = (2.0 + displayed_label_w + 4.0 + 14.0 + 2.0)
                .min((top_row.width() - 30.0).max(28.0));
            let trigger_rect =
                Rect::from_min_size(top_row.min, Vec2::new(trigger_w, top_row.height()));
            let trigger_resp = ui.allocate_rect(trigger_rect, Sense::click());

            if trigger_resp.hovered() {
                ui.painter()
                    .rect_filled(trigger_rect, CornerRadius::same(6), BG_BUTTON_HOVER);
            }
            let label_col = if trigger_resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_SELECTOR_NAME
            };
            let draw_galley = layout_truncated(
                ui.painter(),
                label,
                font_semibold(12.0),
                label_col,
                max_label_w,
            );
            ui.painter().galley(
                Pos2::new(
                    trigger_rect.left() + 2.0,
                    trigger_rect.center().y - draw_galley.size().y * 0.5,
                ),
                draw_galley,
                label_col,
            );
            let chev_rect = Rect::from_center_size(
                Pos2::new(trigger_rect.right() - 9.0, trigger_rect.center().y),
                Vec2::splat(14.0),
            );
            draw_icon(
                ui.painter(),
                chev_rect,
                Icon::ChevronDown,
                if trigger_resp.hovered() {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                },
            );
            if trigger_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if trigger_resp.clicked() {
                self.open_pane_menu = false;
                self.last_pane_menu_rect = None;
                if self.open_slot_menu == Some(slot) {
                    self.open_slot_menu = None;
                } else {
                    self.open_slot_menu = Some(slot);
                    self.slot_menu_just_opened = true;
                }
            }

            // Pencil inline-rename button right beside dropdown trigger (26x29, 13px Pencil)
            let pencil_rect = Rect::from_min_size(
                Pos2::new(trigger_rect.right() + 4.0, top_row.top()),
                Vec2::new(26.0, top_row.height()),
            );
            let pencil_resp = ui
                .allocate_rect(pencil_rect, Sense::click())
                .on_hover_tooltip("Edit screenshot label");
            if pencil_resp.hovered() {
                ui.painter()
                    .rect_filled(pencil_rect, CornerRadius::same(6), BG_BUTTON_HOVER);
            }
            draw_icon(
                ui.painter(),
                Rect::from_center_size(pencil_rect.center(), Vec2::splat(13.0)),
                Icon::Pencil,
                if pencil_resp.hovered() {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                },
            );
            if pencil_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if pencil_resp.clicked() {
                self.open_slot_menu = None;
                self.open_pane_menu = false;
                self.last_pane_menu_rect = None;
                let initial_label = image.display_label().to_string();
                let full_edit_w = ui
                    .painter()
                    .layout_no_wrap(initial_label.clone(), font_regular(12.0), TEXT_INLINE_INPUT)
                    .size()
                    .x;
                // Keep width stable while typing, never shrink narrower than the displayed trigger label,
                // and expand smoothly up to top_row.width() so the full filename fits when space allows.
                let stable_w = compute_inline_editor_width(
                    full_edit_w,
                    displayed_label_w + 18.0,
                    top_row.width(),
                );
                self.inline_rename = Some(InlineRename {
                    slot,
                    image_index: index,
                    draft: initial_label,
                    width: stable_w,
                    floating: false,
                    just_opened: true,
                });
            }

            // Adaptive choice popup menu anchored above the trigger (matches `.desktop-image-choices`)
            if self.open_slot_menu == Some(slot) {
                self.render_slot_choice_menu(ui, slot, index, trigger_rect, trigger_resp.hovered());
            }
        }

        // File info subtitle (`margin-top: 4px; font-size: 9px; color: #777f8e`)
        let info_text = format!(
            "{} × {} · {} · {}",
            image.width,
            image.height,
            format_bytes(image.file_size),
            image.format_badge_name()
        );
        let info_galley = layout_truncated(
            ui.painter(),
            &info_text,
            font_regular(9.5),
            TEXT_FILE_INFO,
            top_row.width(),
        );
        ui.painter().galley(
            Pos2::new(fields_left, top_row.bottom() + 4.0),
            info_galley,
            TEXT_FILE_INFO,
        );
    }

    fn render_modals(&mut self, ctx: &egui::Context) {
        let Some(active_modal) = self.modal.clone() else {
            if self.last_modal_key.take().is_some() {
                GpuImageStore::release_backdrop_blur(&self.render_state);
            }
            return;
        };

        // Drain EVERY background shape painted so far (top bar, comparison stage frame,
        // split divider & handle, A/B badges, floating zoom bar, bottom bar, or landing screen)
        // so the entire interface blurs cohesively on the GPU behind the modal, matching CSS
        // `.modal::backdrop { background: #050609b3; backdrop-filter: blur(5px); }`.
        let area_order: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
        let bg_shapes = ctx.graphics_mut(|g| g.drain(&area_order, &Default::default()));
        let bg_primitives = ctx.tessellate(bg_shapes, ctx.pixels_per_point());

        let mut before_stage = Vec::with_capacity(bg_primitives.len());
        let mut after_stage = Vec::new();
        let mut saw_stage = false;
        for prim in bg_primitives {
            if !saw_stage && matches!(prim.primitive, egui::epaint::Primitive::Callback(_)) {
                saw_stage = true;
                continue;
            }
            if saw_stage {
                after_stage.push(prim);
            } else {
                before_stage.push(prim);
            }
        }
        let stage_layers = if saw_stage {
            self.pending_backdrop_stage_layers
                .take()
                .unwrap_or_default()
        } else {
            self.pending_backdrop_stage_layers = None;
            Vec::new()
        };

        let font_size = ctx.fonts(|f| f.font_image_size());
        let font_image = if GpuImageStore::needs_backdrop_font_sync(
            &self.render_state,
            font_size,
            self.backdrop_font_gen,
        ) {
            Some(ctx.fonts(|f| f.image()))
        } else {
            None
        };

        let modal_before = self.modal.clone();
        let screen = ctx.content_rect();
        let stage_rect = self.last_stage_rect.intersect(screen);
        let backdrop_id = Id::new("modal_backdrop");
        let backdrop_was_sized = ctx.memory(|m| m.area_rect(backdrop_id).is_some());
        let backdrop_resp = egui::Area::new(backdrop_id)
            .fixed_pos(screen.min)
            .order(Order::Middle)
            .fade_in(false)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().add(egui_wgpu::Callback::new_paint_callback(
                    rect,
                    FullUiBackdropBlurCallback {
                        before_stage,
                        stage_layers,
                        stage_rect,
                        top_corner_radius: STAGE_TOP_CORNER_RADIUS,
                        after_stage,
                        font_image,
                        font_gen: self.backdrop_font_gen,
                    },
                ));
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0x05, 0x06, 0x09, 0xb3),
                );
                resp
            })
            .inner;
        if !backdrop_was_sized {
            ctx.request_discard("modal backdrop sizing pass");
        }

        let modal_key = active_modal.key();
        let reset_scroll = self.last_modal_key != Some(modal_key);
        let modal_resp = match active_modal {
            ActiveModal::ManageImages => {
                let list_cap = (screen.height() * 0.44).clamp(120.0, 360.0);
                show_modal_card_with_sections(
                    ctx,
                    modal_key,
                    active_modal.title(),
                    active_modal.is_wide(),
                    !self.loading,
                    reset_scroll,
                    Some(list_cap),
                    |section, ui, w| match section {
                        ModalSection::Top => self.render_manage_images_top(ui, w),
                        ModalSection::Body => self.render_manage_images_list(ctx, ui, w),
                        ModalSection::Footer => self.render_manage_images_footer(ctx, ui, w),
                    },
                )
            }
            ActiveModal::AlignmentMismatch(mut draft) => {
                let resp = show_modal_card_with_sections(
                    ctx,
                    modal_key,
                    active_modal.title(),
                    active_modal.is_wide(),
                    !self.loading,
                    reset_scroll,
                    None,
                    |section, ui, w| match section {
                        ModalSection::Top => {}
                        ModalSection::Body => self.render_alignment_modal_body(ui, &mut draft, w),
                        ModalSection::Footer => self.render_alignment_modal_footer(ui, draft, w),
                    },
                );
                if matches!(self.modal, Some(ActiveModal::AlignmentMismatch(_))) {
                    self.modal = Some(ActiveModal::AlignmentMismatch(draft));
                }
                resp
            }
            ActiveModal::Metadata => show_modal_card_with_sections(
                ctx,
                modal_key,
                active_modal.title(),
                active_modal.is_wide(),
                !self.loading,
                reset_scroll,
                None,
                |section, ui, w| match section {
                    ModalSection::Top => {}
                    ModalSection::Body => self.render_metadata_modal_body(ui, w),
                    ModalSection::Footer => self.render_metadata_modal_footer(ui, w),
                },
            ),
            ActiveModal::Help => show_modal_card_with_sections(
                ctx,
                modal_key,
                active_modal.title(),
                active_modal.is_wide(),
                !self.loading,
                reset_scroll,
                None,
                |section, ui, w| match section {
                    ModalSection::Top => {}
                    ModalSection::Body => self.render_help_modal_body(ui, w),
                    ModalSection::Footer => self.render_help_modal_footer(ctx, ui, w),
                },
            ),
            ActiveModal::Privacy { return_to_help } => show_modal_card_with_sections(
                ctx,
                modal_key,
                active_modal.title(),
                active_modal.is_wide(),
                !self.loading,
                reset_scroll,
                None,
                |section, ui, w| match section {
                    ModalSection::Top => {}
                    ModalSection::Body => self.render_privacy_modal_body(ui, w),
                    ModalSection::Footer => {
                        self.render_privacy_modal_footer(ctx, ui, return_to_help, w)
                    }
                },
            ),
            ActiveModal::SupportedFormats { return_to_manage } => show_modal_card_with_sections(
                ctx,
                modal_key,
                active_modal.title(),
                active_modal.is_wide(),
                !self.loading,
                reset_scroll,
                None,
                |section, ui, w| match section {
                    ModalSection::Top => {}
                    ModalSection::Body => self.render_supported_formats_modal_body(ui, w),
                    ModalSection::Footer => {
                        self.render_supported_formats_modal_footer(ui, return_to_manage, w)
                    }
                },
            ),
            ActiveModal::WatchFolder => show_modal_card_with_sections(
                ctx,
                modal_key,
                active_modal.title(),
                active_modal.is_wide(),
                true,
                reset_scroll,
                None,
                |section, ui, w| match section {
                    ModalSection::Top => {}
                    ModalSection::Body => self.render_watch_folder_modal_body(ctx, ui, w),
                    ModalSection::Footer => self.render_watch_folder_modal_footer(ctx, ui, w),
                },
            ),
            ActiveModal::WatchFolderGuide => show_modal_card_with_sections(
                ctx,
                modal_key,
                active_modal.title(),
                active_modal.is_wide(),
                true,
                reset_scroll,
                None,
                |section, ui, w| match section {
                    ModalSection::Top => {}
                    ModalSection::Body => self.render_watch_folder_guide_modal_body(ui, w),
                    ModalSection::Footer => self.render_watch_folder_guide_modal_footer(ui, w),
                },
            ),
            ActiveModal::Export => show_modal_card_with_sections(
                ctx,
                modal_key,
                active_modal.title(),
                active_modal.is_wide(),
                !self.loading && !self.picker_open,
                reset_scroll,
                None,
                |section, ui, w| match section {
                    ModalSection::Top => {}
                    ModalSection::Body => self.render_export_modal_body(ctx, ui, w),
                    ModalSection::Footer => self.render_export_modal_footer(ctx, ui, w),
                },
            ),
        };

        if modal_resp.close_clicked || (backdrop_resp.clicked() && !modal_resp.hovered) {
            match self.modal.clone() {
                Some(ActiveModal::ManageImages) => self.close_manage_images(),
                Some(ActiveModal::AlignmentMismatch(_)) => {
                    let mode = self.state.active_alignment();
                    self.state.set_alignment(mode);
                    self.save_session_now();
                    self.modal = None;
                }
                Some(ActiveModal::Privacy { return_to_help }) => {
                    self.modal = if return_to_help {
                        Some(ActiveModal::Help)
                    } else {
                        None
                    };
                }
                Some(ActiveModal::SupportedFormats { return_to_manage }) => {
                    self.close_supported_formats(return_to_manage);
                }
                Some(ActiveModal::WatchFolder) => {
                    self.flush_watch_config_if_dirty(ctx);
                    self.modal = None;
                }
                Some(ActiveModal::WatchFolderGuide) => {
                    self.modal = Some(ActiveModal::WatchFolder);
                }
                Some(ActiveModal::Export) => {
                    self.export_draft = None;
                    self.modal = None;
                }
                _ => self.modal = None,
            }
        }

        if self.modal != modal_before {
            if self.modal.is_none() && self.last_modal_key.take().is_some() {
                GpuImageStore::release_backdrop_blur(&self.render_state);
            }
            ctx.request_discard("modal state transition");
            if !ctx.will_discard() {
                ctx.request_repaint();
            }
        } else if !ctx.will_discard() {
            self.last_modal_key = Some(modal_key);
        }
    }

    fn render_manage_images_top(&mut self, ui: &mut Ui, _inner_w: f32) {
        ui.label(
            RichText::new("Original files are read in place and never modified.")
                .font(font_regular(12.0))
                .color(TEXT_MUTED),
        );

        // Keep Image Alignment visible in its usual position when 1 image is loaded, disabled
        // until a second image is added (matching Desktop WWW `.image-alignment:disabled`).
        if self.state.has_images() {
            let busy = self.loading || self.picker_open;
            let alignment_enabled = !busy && self.state.can_compare();
            ui.add_space(14.0);
            ui.label(
                RichText::new("Image Alignment")
                    .font(font_semibold(12.0))
                    .color(if alignment_enabled {
                        TEXT_LABEL
                    } else {
                        dim_color_over(TEXT_LABEL, BG_MODAL, 0.45)
                    }),
            );
            ui.add_space(2.0);
            let current = self.state.active_alignment();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.spacing_mut().item_spacing.y = 4.0;
                for mode in AlignmentMode::ALL {
                    let selected = current == mode;
                    if alignment_radio_inline(ui, mode.label(), selected, alignment_enabled)
                        .clicked()
                        && alignment_enabled
                    {
                        self.state.set_alignment(mode);
                        self.backdrop_font_gen = self.backdrop_font_gen.wrapping_add(1);
                        self.save_session_now();
                    }
                }
            });
        }

        ui.add_space(14.0);
    }

    fn render_manage_images_list(&mut self, ctx: &egui::Context, ui: &mut Ui, inner_w: f32) {
        if self.state.images.is_empty() {
            ui.label(
                RichText::new("No images in this comparison.")
                    .font(font_regular(12.0))
                    .color(TEXT_MUTED),
            );
            return;
        }

        let busy = self.loading || self.picker_open;
        let images_snapshot = self.state.images.clone();
        let mut remove_idx = None;
        let mut replace_idx = None;
        let replace_w =
            measure_text_button_width(ui.painter(), "Replace", font_semibold(10.5), 9.0);
        let card_inner_w = (inner_w - 22.0).max(160.0); // 10px pad + 1px border per side

        for (idx, image) in images_snapshot.iter().enumerate() {
            if idx > 0 {
                ui.add_space(8.0);
            }
            Frame::new()
                .fill(BG_MODAL)
                .stroke(Stroke::new(1.0_f32, BORDER_ITEM))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(card_inner_w, 36.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;

                            // Thumbnail 60x36 (`object-fit: contain; background: #101216`)
                            let (thumb_rect, _) =
                                ui.allocate_exact_size(Vec2::new(60.0, 36.0), Sense::hover());
                            ui.painter().rect_filled(
                                thumb_rect,
                                CornerRadius::same(3),
                                Color32::from_rgb(0x10, 0x12, 0x16),
                            );
                            if let Some(tex) = self.thumbnails.get(&image.id) {
                                let tex_size = tex.size_vec2();
                                let fit_scale = (thumb_rect.width() / tex_size.x.max(1.0))
                                    .min(thumb_rect.height() / tex_size.y.max(1.0));
                                let draw_rect = Rect::from_center_size(
                                    thumb_rect.center(),
                                    tex_size * fit_scale,
                                );
                                ui.painter().image(
                                    tex.id(),
                                    draw_rect,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }

                            // Single-line ellipsized label + muted file info (matches `.upload-list-item > div`)
                            let text_col_w =
                                (card_inner_w - 60.0 - replace_w - 32.0 - 36.0).max(80.0);
                            let (text_rect, _) =
                                ui.allocate_exact_size(Vec2::new(text_col_w, 36.0), Sense::hover());
                            let title_galley = layout_truncated(
                                ui.painter(),
                                image.display_label(),
                                font_semibold(11.0),
                                TEXT_MODAL,
                                text_col_w,
                            );
                            let meta_text = format!(
                                "{} × {} · {} · {}",
                                image.width,
                                image.height,
                                format_bytes(image.file_size),
                                image.format_badge_name()
                            );
                            let meta_galley = layout_truncated(
                                ui.painter(),
                                &meta_text,
                                font_regular(9.5),
                                TEXT_MUTED,
                                text_col_w,
                            );
                            let block_h = title_galley.size().y + 4.0 + meta_galley.size().y;
                            let block_top = text_rect.center().y - block_h * 0.5;
                            let title_h = title_galley.size().y;
                            ui.painter().galley(
                                Pos2::new(text_rect.left(), block_top),
                                title_galley,
                                TEXT_MODAL,
                            );
                            ui.painter().galley(
                                Pos2::new(text_rect.left(), block_top + title_h + 4.0),
                                meta_galley,
                                TEXT_MUTED,
                            );

                            // Replace button (`font-size: 10px; min-height: 30px; padding: 5px 9px`)
                            if secondary_button_styled(
                                ui,
                                "Replace",
                                Vec2::new(replace_w, 30.0),
                                10.5,
                                !busy,
                            )
                            .clicked()
                            {
                                replace_idx = Some(idx);
                            }

                            // Remove icon button (`width: 32px; min-height: 30px; <X size={16} />`)
                            if icon_close_button_sized(ui, Vec2::new(32.0, 30.0), 16.0, !busy)
                                .on_hover_tooltip("Remove image")
                                .clicked()
                            {
                                remove_idx = Some(idx);
                            }
                        },
                    );
                });
        }

        if let Some(idx) = remove_idx {
            if self.state.remove_image(idx).is_some() {
                self.sync_gpu_cache();
                self.save_session_now();
                // Removing the last image (1 -> 0) returns cleanly to the landing screen.
                if self.state.images.is_empty() {
                    self.modal = None;
                }
            }
        }
        if let Some(idx) = replace_idx {
            self.request_file_dialog(ctx, LoadAction::ReplaceOne(idx));
        }
    }

    fn render_manage_images_footer(&mut self, ctx: &egui::Context, ui: &mut Ui, inner_w: f32) {
        ui.add_space(16.0);
        let hint_font = font_regular(10.0);
        let link_rest_color = Color32::from_rgb(0x88, 0x90, 0x9e);
        let link_hover_color = Color32::from_rgb(0xb3, 0xb8, 0xc3);
        let prefix_galley = ui.painter().layout_no_wrap(
            format!("Up to {MAX_IMAGES} images · "),
            hint_font.clone(),
            TEXT_MUTED,
        );
        let link_measure = ui.painter().layout_no_wrap(
            "Supported formats".to_string(),
            hint_font.clone(),
            link_rest_color,
        );
        let suffix_galley = ui.painter().layout_no_wrap(
            " · 64 MP / 16,384 px per side".to_string(),
            hint_font.clone(),
            TEXT_MUTED,
        );
        let line_h = prefix_galley
            .size()
            .y
            .max(link_measure.size().y)
            .max(suffix_galley.size().y);
        let (row_rect, _) =
            ui.allocate_exact_size(Vec2::new(inner_w, line_h.max(16.0)), Sense::hover());
        let text_y = row_rect.center().y - line_h * 0.5;
        let prefix_x = row_rect.left();
        let link_x = prefix_x + prefix_galley.size().x;
        let link_w = link_measure.size().x;
        let link_h = link_measure.size().y;
        let suffix_x = link_x + link_w;

        ui.painter()
            .galley(Pos2::new(prefix_x, text_y), prefix_galley, TEXT_MUTED);
        ui.painter()
            .galley(Pos2::new(suffix_x, text_y), suffix_galley, TEXT_MUTED);

        let link_hit_rect = Rect::from_min_size(
            Pos2::new(link_x - 2.0, row_rect.center().y - 10.0),
            Vec2::new(link_w + 4.0, 20.0),
        );
        let link_sense = if self.loading {
            Sense::hover()
        } else {
            Sense::click()
        };
        let link_resp = ui.interact(
            link_hit_rect,
            ui.id().with("manage_images_supported_formats_link"),
            link_sense,
        );
        let link_hovered = !self.loading && link_resp.hovered();
        let link_color = if link_hovered {
            link_hover_color
        } else {
            link_rest_color
        };
        let link_galley =
            ui.painter()
                .layout_no_wrap("Supported formats".to_string(), hint_font, link_color);
        ui.painter()
            .galley(Pos2::new(link_x, text_y), link_galley, link_color);
        let underline_color = if link_hovered {
            link_hover_color
        } else {
            Color32::from_rgba_unmultiplied(0x88, 0x90, 0x9e, 0x66)
        };
        ui.painter().line_segment(
            [
                Pos2::new(link_x, text_y + link_h + 0.5),
                Pos2::new(link_x + link_w, text_y + link_h + 0.5),
            ],
            Stroke::new(1.0_f32, underline_color),
        );
        if link_hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if !self.loading && link_resp.clicked() {
            self.open_supported_formats(true);
        }

        if self.loading {
            ui.add_space(10.0);
            let loading_label = if self.pending_import.is_some() {
                "Importing comparison…"
            } else {
                "Updating images…"
            };
            ui.label(
                RichText::new(loading_label)
                    .font(font_regular(12.0))
                    .color(ACCENT),
            );
        }
        if let Some(err) = &self.error_message {
            ui.add_space(10.0);
            ui.label(
                RichText::new(err)
                    .font(font_regular(12.0))
                    .color(Color32::from_rgb(0xff, 0xb1, 0xa5)),
            );
        }

        // Compact 36px modal actions row (`.modal-actions { gap: 9px; }`)
        ui.add_space(18.0);
        let add_w = measure_icon_button_width(
            ui.painter(),
            "Add images",
            font_semibold(12.0),
            16.0,
            8.0,
            13.0,
        );
        let replace_all_w = measure_text_button_width(
            ui.painter(),
            "Replace all images",
            font_semibold(12.0),
            13.0,
        );
        let clear_w =
            measure_text_button_width(ui.painter(), "Clear comparison", font_semibold(12.0), 13.0);

        let busy = self.loading || self.picker_open;
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 9.0;
                let can_add = !busy && self.state.images.len() < MAX_IMAGES;
                if primary_icon_button(
                    ui,
                    Icon::ImagePlus,
                    16.0,
                    "Add images",
                    Vec2::new(add_w, 36.0),
                    12.0,
                    can_add,
                )
                .clicked()
                {
                    self.request_file_dialog(ctx, LoadAction::Add);
                }
                if secondary_button(
                    ui,
                    "Replace all images",
                    Vec2::new(replace_all_w, 36.0),
                    !busy,
                )
                .clicked()
                {
                    self.request_file_dialog(ctx, LoadAction::ReplaceAll);
                }
                if secondary_button(
                    ui,
                    "Clear comparison",
                    Vec2::new(clear_w, 36.0),
                    !busy && !self.state.images.is_empty(),
                )
                .clicked()
                {
                    self.open_slot_menu = None;
                    self.open_pane_menu = false;
                    self.last_pane_menu_rect = None;
                    self.inline_rename = None;
                    self.state.clear();
                    self.sync_gpu_cache();
                    self.save_session_now();
                    self.modal = None;
                }
            },
        );

        // Subtle divider + Watch folder & Import comparison row
        ui.add_space(14.0);
        let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(inner_w, 1.0), Sense::hover());
        ui.painter().line_segment(
            [
                Pos2::new(sep_rect.left(), sep_rect.center().y),
                Pos2::new(sep_rect.right(), sep_rect.center().y),
            ],
            Stroke::new(1.0_f32, BORDER_ITEM),
        );
        ui.add_space(12.0);
        let watching = self.is_watching();
        let watch_label = if watching {
            "Watching folder"
        } else {
            "Watch folder"
        };
        let watch_w = measure_icon_button_width(
            ui.painter(),
            watch_label,
            font_semibold(11.5),
            14.0,
            7.0,
            12.0,
        );
        let import_w = measure_icon_button_width(
            ui.painter(),
            "Import comparison",
            font_semibold(11.5),
            14.0,
            7.0,
            12.0,
        );
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 32.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                let watch_resp = secondary_icon_button(
                    ui,
                    Icon::Eye,
                    14.0,
                    watch_label,
                    Vec2::new(watch_w, 32.0),
                    11.5,
                    !self.picker_open,
                )
                .on_hover_tooltip(
                    "Automatically import new screenshots (optional OptiScaler folder)",
                );
                if watching {
                    // Subtle green active dot at top-right corner of the Watch folder button.
                    ui.painter().circle_filled(
                        Pos2::new(watch_resp.rect.right() - 7.0, watch_resp.rect.top() + 7.0),
                        3.0,
                        ACCENT,
                    );
                }
                if watch_resp.clicked() {
                    self.open_watch_folder_modal();
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if secondary_icon_button(
                        ui,
                        Icon::FolderOpen,
                        14.0,
                        "Import comparison",
                        Vec2::new(import_w, 32.0),
                        11.5,
                        !busy,
                    )
                    .on_hover_tooltip("Load a saved comparison (.json)")
                    .clicked()
                    {
                        self.request_import_dialog(ctx);
                    }
                });
            },
        );
    }

    fn render_alignment_modal_body(
        &mut self,
        ui: &mut Ui,
        draft: &mut AlignmentMode,
        inner_w: f32,
    ) {
        let Some((other_slot, a, other)) = self
            .state
            .first_mismatched_active_slot()
            .or_else(|| self.state.active_pair().map(|(a, b)| (1usize, a, b)))
        else {
            self.modal = None;
            return;
        };
        let a_dims = format!("{} × {}", a.width, a.height);
        let other_dims = format!("{} × {}", other.width, other.height);
        let other_heading = format!("Image {} ", slot_label(other_slot));

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(
                RichText::new("Image A ")
                    .font(font_regular(13.0))
                    .color(TEXT_LABEL),
            );
            ui.label(
                RichText::new(a_dims)
                    .font(font_semibold(13.0))
                    .color(TEXT_MODAL),
            );
            ui.add_space(16.0);
            ui.label(
                RichText::new(other_heading)
                    .font(font_regular(13.0))
                    .color(TEXT_LABEL),
            );
            ui.label(
                RichText::new(other_dims)
                    .font(font_semibold(13.0))
                    .color(TEXT_MODAL),
            );
        });

        ui.add_space(14.0);
        ui.label(
            RichText::new("Image Alignment")
                .font(font_semibold(12.0))
                .color(TEXT_LABEL),
        );
        ui.add_space(8.0);

        for (idx, mode) in AlignmentMode::ALL.into_iter().enumerate() {
            if idx > 0 {
                ui.add_space(6.0);
            }
            let selected = *draft == mode;
            let border = if selected { ACCENT } else { BORDER_INPUT };
            let resp = Frame::new()
                .fill(BG_MODAL)
                .stroke(Stroke::new(1.0_f32, border))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width((inner_w - 22.0).max(160.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        draw_radio_dot(ui, selected);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new(mode.label())
                                    .font(font_semibold(12.0))
                                    .color(TEXT_MODAL),
                            );
                            ui.label(
                                RichText::new(mode.description())
                                    .font(font_regular(11.5))
                                    .color(TEXT_MUTED),
                            );
                        });
                    });
                })
                .response
                .interact(Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                *draft = mode;
            }
        }

        // Subtle helper note matching Desktop WWW `.image-alignment-note`
        ui.add_space(12.0);
        ui.label(
            RichText::new("You can change this anytime in Manage Images.")
                .font(font_regular(12.0))
                .color(TEXT_MUTED),
        );
    }

    fn render_alignment_modal_footer(&mut self, ui: &mut Ui, draft: AlignmentMode, inner_w: f32) {
        ui.add_space(16.0);
        let apply_w = measure_text_button_width(ui.painter(), "Apply", font_semibold(12.0), 13.0);
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if primary_button(ui, "Apply", Vec2::new(apply_w.max(72.0), 36.0), true).clicked() {
                    self.state.set_alignment(draft);
                    self.save_session_now();
                    self.modal = None;
                }
            },
        );
    }

    fn render_metadata_modal_body(&mut self, ui: &mut Ui, inner_w: f32) {
        let Some(draft) = self.metadata_draft.as_mut() else {
            self.modal = None;
            return;
        };

        ui.label(
            RichText::new(
                "All fields are optional. Image dimensions are read from the original files.",
            )
            .font(font_regular(12.0))
            .color(TEXT_MUTED),
        );
        ui.add_space(16.0);

        // Two-column top grid (`.form-grid { gap: 14px; }`)
        let prev_x_spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.columns(2, |cols| {
            labeled_input(
                &mut cols[0],
                "Game title",
                &mut draft.metadata.game,
                "e.g. Cyberpunk 2077",
                120,
            );
            labeled_input(
                &mut cols[1],
                "GPU / hardware",
                &mut draft.metadata.gpu,
                "e.g. GeForce RTX 5080",
                160,
            );
        });
        ui.spacing_mut().item_spacing.x = prev_x_spacing;

        ui.add_space(17.0);
        let session_game_trimmed = draft.metadata.game.trim().to_string();
        let show_per_image_game = {
            let mut first_game: Option<&str> = None;
            let mut mixed = false;
            for e in &draft.entries {
                let g = e.image.metadata.game.trim();
                if g.is_empty() {
                    continue;
                }
                if !session_game_trimmed.is_empty()
                    && !g.eq_ignore_ascii_case(&session_game_trimmed)
                {
                    mixed = true;
                    break;
                }
                if let Some(first) = first_game {
                    if !g.eq_ignore_ascii_case(first) {
                        mixed = true;
                        break;
                    }
                } else {
                    first_game = Some(g);
                }
            }
            mixed
        };
        let card_inner_w = (inner_w - 30.0).max(200.0); // 14px padding + 1px border per side
        for entry in &mut draft.entries {
            let active_slot = entry.active_slot;
            let image = &mut entry.image;
            let card_id = image.id.clone();
            ui.push_id(card_id, |ui| {
                Frame::new()
                    .fill(BG_MODAL)
                    .stroke(Stroke::new(1.0_f32, BORDER_ITEM))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(card_inner_w);
                        ui.spacing_mut().item_spacing.y = 0.0;

                        // Compact 20px screenshot heading row (`.metadata-image-heading { margin-bottom: 13px; }`)
                        let meta_summary = format!(
                            "{} × {} · {} · {}",
                            image.width,
                            image.height,
                            format_bytes(image.file_size),
                            image.format_badge_name()
                        );
                        let meta_w = ui
                            .painter()
                            .layout_no_wrap(meta_summary.clone(), font_regular(10.0), TEXT_MUTED)
                            .size()
                            .x;
                        let badge_reserved_w = if active_slot.is_some() { 28.0 } else { 0.0 };
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_inner_w, 20.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                if let Some(slot) = active_slot {
                                    let pal = slot_badge_palette(slot);
                                    let letter = slot_label(slot);
                                    let (badge_rect, _) =
                                        ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                                    ui.painter().rect(
                                        badge_rect,
                                        CornerRadius::same(5),
                                        pal.slot_bg,
                                        Stroke::new(1.0_f32, pal.slot_border),
                                        StrokeKind::Inside,
                                    );
                                    ui.painter().text(
                                        badge_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        letter,
                                        font_semibold(10.0),
                                        pal.slot_text,
                                    );
                                    ui.add_space(8.0);
                                }
                                let label_max_w =
                                    (card_inner_w - badge_reserved_w - meta_w - 16.0).max(80.0);
                                let (label_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(label_max_w, 20.0),
                                    Sense::hover(),
                                );
                                let label_galley = layout_truncated(
                                    ui.painter(),
                                    image.display_label(),
                                    font_semibold(12.0),
                                    TEXT_MODAL,
                                    label_max_w,
                                );
                                ui.painter().galley(
                                    Pos2::new(
                                        label_rect.left(),
                                        label_rect.center().y - label_galley.size().y * 0.5,
                                    ),
                                    label_galley,
                                    TEXT_MODAL,
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(meta_summary)
                                            .font(font_regular(10.0))
                                            .color(TEXT_MUTED),
                                    );
                                });
                            },
                        );
                        ui.add_space(13.0);

                        if show_per_image_game {
                            labeled_input(
                                ui,
                                "Game title",
                                &mut image.metadata.game,
                                "e.g. Cyberpunk 2077",
                                120,
                            );
                            ui.add_space(10.0);
                        }

                        let prev_x = ui.spacing().item_spacing.x;
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.columns(2, |cols| {
                            labeled_input(
                                &mut cols[0],
                                "Upscaling technology",
                                &mut image.metadata.technology,
                                "",
                                80,
                            );
                            labeled_input(&mut cols[1], "Input", &mut image.metadata.input, "", 80);
                        });
                        ui.add_space(10.0);
                        ui.columns(2, |cols| {
                            labeled_input(
                                &mut cols[0],
                                "Quality preset",
                                &mut image.metadata.preset,
                                "",
                                80,
                            );
                            labeled_input(
                                &mut cols[1],
                                "Rendering resolution",
                                &mut image.metadata.rendering_resolution,
                                "",
                                80,
                            );
                        });
                        ui.spacing_mut().item_spacing.x = prev_x;
                    });
            });
            ui.add_space(17.0);
        }

        labeled_multiline(ui, "Graphics settings", &mut draft.metadata.settings, 2000);
        ui.add_space(17.0);
        labeled_multiline(ui, "Description", &mut draft.metadata.description, 2000);
    }

    fn render_metadata_modal_footer(&mut self, ui: &mut Ui, inner_w: f32) {
        let error_text = self
            .metadata_draft
            .as_ref()
            .filter(|d| !d.error.is_empty())
            .map(|d| d.error.clone());

        ui.add_space(16.0);
        if let Some(err) = error_text {
            ui.label(
                RichText::new(err)
                    .font(font_regular(12.0))
                    .color(Color32::from_rgb(0xff, 0xb1, 0xa5)),
            );
            ui.add_space(10.0);
        }

        let save_w =
            measure_text_button_width(ui.painter(), "Save details", font_semibold(12.0), 13.0);
        let cancel_w = measure_text_button_width(ui.painter(), "Cancel", font_semibold(12.0), 13.0);
        let mut save = false;
        let mut cancel = false;
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 9.0;
                if primary_button(ui, "Save details", Vec2::new(save_w, 36.0), true).clicked() {
                    save = true;
                }
                if secondary_button(ui, "Cancel", Vec2::new(cancel_w, 36.0), true).clicked() {
                    cancel = true;
                }
            },
        );

        if save {
            if let Some(draft) = self.metadata_draft.take() {
                let updates: Vec<(String, crate::model::ImageMetadata)> = draft
                    .entries
                    .into_iter()
                    .map(|entry| (entry.image.id, entry.image.metadata))
                    .collect();
                self.state
                    .apply_comparison_details(draft.metadata, &updates);
                self.save_session_now();
            }
            self.modal = None;
        } else if cancel {
            self.metadata_draft = None;
            self.modal = None;
        }
    }

    fn render_help_modal_body(&mut self, ui: &mut Ui, _inner_w: f32) {
        ui.label(
            RichText::new("Drag the image to pan. Scroll to zoom at the cursor. Double-click to toggle Fit and 100%.")
                .font(font_regular(12.0))
                .color(TEXT_MUTED),
        );
        ui.add_space(20.0);

        let shortcuts = [
            ("0", "Fit the complete images"),
            ("1 / 2 / 4", "100% / 200% / 400% source-pixel zoom"),
            ("+ / −", "Zoom in / out"),
            ("Arrow keys", "Pan the images"),
            ("S / V", "Split Screen / Side-by-Side"),
            ("X", "Swap image A and B"),
            ("[ / ]", "Previous / next image for A"),
            ("F", "Toggle fullscreen"),
            ("?", "Show this guide"),
        ];

        egui::Grid::new("shortcuts_grid")
            .num_columns(2)
            .min_col_width(80.0)
            .spacing([12.0, 12.0])
            .show(ui, |ui| {
                for (keys, desc) in shortcuts {
                    ui.label(
                        RichText::new(keys)
                            .font(font_mono(11.0))
                            .color(Color32::from_rgb(0xc9, 0xd5, 0xbf)),
                    );
                    ui.label(
                        RichText::new(desc)
                            .font(font_regular(12.0))
                            .color(Color32::from_rgb(0xb3, 0xb9, 0xc6)),
                    );
                    ui.end_row();
                }
            });

        ui.add_space(20.0);
        #[cfg(target_os = "windows")]
        let dpi_note = "At 100%, one source pixel of image A maps to one physical display pixel on your monitor, accounting for Windows DPI scaling. In Original Size this applies to every active pane. Match Width and Match Height scale other panes proportionally to match A from the same top-left origin.";
        #[cfg(not(target_os = "windows"))]
        let dpi_note = "At 100%, one source pixel of image A maps to one physical display pixel on your monitor, accounting for display DPI scaling. In Original Size this applies to every active pane. Match Width and Match Height scale other panes proportionally to match A from the same top-left origin.";
        ui.label(
            RichText::new(dpi_note)
                .font(font_regular(10.5))
                .color(TEXT_MUTED),
        );
        ui.add_space(10.0);
        ui.label(
            RichText::new(crate::app_version_label())
                .font(font_regular(10.5))
                .color(TEXT_MUTED),
        );
    }

    fn render_help_modal_footer(&mut self, ctx: &egui::Context, ui: &mut Ui, inner_w: f32) {
        ui.add_space(16.0);
        let got_it_w = measure_text_button_width(ui.painter(), "Got it", font_semibold(12.0), 13.0);
        let privacy_w =
            measure_text_button_width(ui.painter(), "Privacy", font_semibold(12.0), 13.0);
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                if inline_text_link(ui, "Source code · AGPL-3.0 ↗", 11.0).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(SOURCE_URL));
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 9.0;
                    if primary_button(ui, "Got it", Vec2::new(got_it_w, 36.0), true).clicked() {
                        self.modal = None;
                    }
                    if secondary_button(ui, "Privacy", Vec2::new(privacy_w, 36.0), true).clicked() {
                        self.modal = Some(ActiveModal::Privacy {
                            return_to_help: true,
                        });
                    }
                });
            },
        );
    }

    fn render_privacy_modal_body(&mut self, ui: &mut Ui, _inner_w: f32) {
        ui.label(
            RichText::new("Compare privately")
                .font(font_semibold(13.0))
                .color(TEXT_MODAL),
        );
        ui.add_space(6.0);
        #[cfg(target_os = "windows")]
        let privacy_note = "This native Windows app reads your screenshots directly from disk in read-only mode. Original image bytes are never altered, recompressed, copied into cache folders, or uploaded anywhere. Only lightweight session metadata (file paths, labels, alignment, and view settings) is stored locally so your last comparison can reopen automatically. Use Clear comparison in Manage Images to remove the saved session.";
        #[cfg(not(target_os = "windows"))]
        let privacy_note = "This native Linux app reads your screenshots directly from disk in read-only mode. Original image bytes are never altered, recompressed, copied into cache folders, or uploaded anywhere. Only lightweight session metadata (file paths, labels, alignment, and view settings) is stored locally so your last comparison can reopen automatically. Use Clear comparison in Manage Images to remove the saved session.";
        ui.label(
            RichText::new(privacy_note)
                .font(font_regular(12.0))
                .color(Color32::from_rgb(0x96, 0x9e, 0xac)),
        );
    }

    fn render_privacy_modal_footer(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        return_to_help: bool,
        inner_w: f32,
    ) {
        ui.add_space(16.0);
        let close_w = measure_text_button_width(ui.painter(), "Close", font_semibold(12.0), 13.0);
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                if inline_text_link(ui, "Privacy documentation ↗", 11.0).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(format!(
                        "{SOURCE_URL}/blob/main/docs/PRIVACY.md"
                    )));
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, "Close", Vec2::new(close_w, 36.0), true).clicked() {
                        self.modal = if return_to_help {
                            Some(ActiveModal::Help)
                        } else {
                            None
                        };
                    }
                });
            },
        );
    }

    fn render_supported_formats_modal_body(&mut self, ui: &mut Ui, inner_w: f32) {
        ui.set_width(inner_w);
        ui.set_max_width(inner_w);

        let body_color = Color32::from_rgb(0x96, 0x9e, 0xac);
        let key_color = Color32::from_rgb(0xc9, 0xd5, 0xbf);
        let value_color = Color32::from_rgb(0xb3, 0xb9, 0xc6);

        ui.label(
            RichText::new("Image formats")
                .font(font_semibold(13.0))
                .color(TEXT_MODAL),
        );
        ui.add_space(9.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            let chip_font = font_mono(11.0);
            let cap_galley =
                ui.painter()
                    .layout_no_wrap("H".to_string(), chip_font.clone(), key_color);
            let cap_center_y = if cap_galley.mesh_bounds.is_positive() {
                cap_galley.mesh_bounds.center().y
            } else {
                cap_galley.size().y * 0.5
            };
            let chip_h = 24.0;
            for fmt in [
                "PNG", "JPEG", "WebP", "BMP", "TIFF", "AVIF", "HEIC", "HEIF", "JXL", "JXR",
            ] {
                let galley =
                    ui.painter()
                        .layout_no_wrap(fmt.to_string(), chip_font.clone(), key_color);
                let chip_w = (galley.size().x + 16.0).ceil();
                let (rect, _) = ui.allocate_exact_size(Vec2::new(chip_w, chip_h), Sense::hover());
                ui.painter().rect(
                    rect,
                    CornerRadius::same(6),
                    BG_BUTTON,
                    Stroke::new(1.0_f32, BORDER_DEFAULT),
                    StrokeKind::Inside,
                );
                let text_pos = compute_optical_chip_text_pos(rect, &galley, cap_center_y);
                ui.painter().galley(text_pos, galley, key_color);
            }
        });

        ui.add_space(16.0);
        ui.label(
            RichText::new("Limits")
                .font(font_semibold(13.0))
                .color(TEXT_MODAL),
        );
        ui.add_space(8.0);

        let max_file_mib = MAX_FILE_BYTES / (1024 * 1024);
        let max_mp = MAX_PIXELS / 1_000_000;
        let limits = [
            (
                "Comparison",
                format!("Up to {MAX_IMAGES} images · {MAX_SIDE_PANES} Side-by-Side panes"),
            ),
            ("File size", format!("Up to {max_file_mib} MiB per file")),
            (
                "Resolution",
                format!(
                    "Up to {max_mp} MP · {} px per side",
                    format_thousands(MAX_DIMENSION)
                ),
            ),
        ];
        egui::Grid::new("supported_formats_limits_grid")
            .num_columns(2)
            .min_col_width(88.0)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                for (label, value) in limits {
                    ui.label(RichText::new(label).font(font_mono(11.0)).color(key_color));
                    ui.label(
                        RichText::new(value)
                            .font(font_regular(12.0))
                            .color(value_color),
                    );
                    ui.end_row();
                }
            });

        ui.add_space(16.0);
        ui.label(
            RichText::new("HDR inputs & original files")
                .font(font_semibold(13.0))
                .color(TEXT_MODAL),
        );
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Source files are opened read-only and are never modified or recompressed on disk. HDR and wide-gamut inputs (16-bit/32-bit float scRGB JXR, floating-point HDR TIFF, or 10/12-bit PQ/HLG AVIF, HEIC/HEIF, and JXL) are converted on load to 8-bit sRGB for SDR display using a fixed BT.2408 (203-nit) tone curve with smooth highlight rolloff, keeping exposure consistent across compared pairs.",
                )
                .font(font_regular(11.5))
                .color(body_color),
            )
            .wrap(),
        );

        #[cfg(windows)]
        {
            ui.add_space(16.0);
            ui.label(
                RichText::new("System codecs (Windows WIC)")
                    .font(font_semibold(13.0))
                    .color(TEXT_MODAL),
            );
            ui.add_space(6.0);
            let wic_exts = crate::wic::display_wic_extensions();
            if wic_exts.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "No additional Windows Imaging Component (WIC) decoder extensions beyond the built-in formats were detected on this PC.",
                        )
                        .font(font_regular(11.5))
                        .color(body_color),
                    )
                    .wrap(),
                );
            } else {
                let count = wic_exts.len();
                let noun = if count == 1 {
                    "extra format"
                } else {
                    "extra formats"
                };
                let toggle_label = if self.supported_formats_show_wic {
                    "Hide".to_string()
                } else {
                    format!("Show all ({count})")
                };
                ui.allocate_ui_with_layout(
                    Vec2::new(inner_w, 24.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(
                            RichText::new(format!("{count} {noun} detected on this Windows PC · "))
                                .font(font_regular(11.5))
                                .color(value_color),
                        );
                        if inline_text_link(ui, &toggle_label, 11.5).clicked() {
                            self.supported_formats_show_wic = !self.supported_formats_show_wic;
                        }
                    },
                );

                if self.supported_formats_show_wic {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        let chip_font = font_mono(11.0);
                        let cap_galley = ui.painter().layout_no_wrap(
                            "H".to_string(),
                            chip_font.clone(),
                            key_color,
                        );
                        let cap_center_y = if cap_galley.mesh_bounds.is_positive() {
                            cap_galley.mesh_bounds.center().y
                        } else {
                            cap_galley.size().y * 0.5
                        };
                        let chip_h = 24.0;
                        for ext in &wic_exts {
                            let label = ext.to_ascii_uppercase();
                            let galley =
                                ui.painter()
                                    .layout_no_wrap(label, chip_font.clone(), key_color);
                            let chip_w = (galley.size().x + 16.0).ceil();
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::new(chip_w, chip_h), Sense::hover());
                            ui.painter().rect(
                                rect,
                                CornerRadius::same(6),
                                BG_BUTTON,
                                Stroke::new(1.0_f32, BORDER_DEFAULT),
                                StrokeKind::Inside,
                            );
                            let text_pos =
                                compute_optical_chip_text_pos(rect, &galley, cap_center_y);
                            ui.painter().galley(text_pos, galley, key_color);
                        }
                    });
                }

                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Detected from codecs installed on this Windows machine (including camera RAW such as NEF, CR3, ARW, or DNG when a Windows/OEM codec is installed). Opened read-only as a fallback; rendering reflects the installed Windows codec.",
                        )
                        .font(font_regular(11.0))
                        .color(body_color),
                    )
                    .wrap(),
                );
            }
        }
    }

    fn render_supported_formats_modal_footer(
        &mut self,
        ui: &mut Ui,
        return_to_manage: bool,
        inner_w: f32,
    ) {
        ui.add_space(16.0);
        let close_w = measure_text_button_width(ui.painter(), "Close", font_semibold(12.0), 13.0);
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if primary_button(ui, "Close", Vec2::new(close_w, 36.0), true).clicked() {
                    self.close_supported_formats(return_to_manage);
                }
            },
        );
    }

    fn render_watch_folder_modal_body(&mut self, ctx: &egui::Context, ui: &mut Ui, inner_w: f32) {
        ui.set_width(inner_w);
        ui.set_max_width(inner_w);

        let body_color = Color32::from_rgb(0xb4, 0xb9, 0xc3);
        let busy_picker = self.picker_open;

        ui.add(
            egui::Label::new(
                RichText::new(
                    "Save one or more screenshot folders and watch all enabled entries simultaneously. Folders are remembered across restarts; files are read in place and never modified.",
                )
                .font(font_regular(12.0))
                .color(body_color),
            )
            .wrap(),
        );

        ui.add_space(14.0);

        // Section header: Saved folders + Add folder button
        let add_label = "+ Add folder";
        let add_w = measure_text_button_width(ui.painter(), add_label, font_semibold(11.5), 11.0);
        let can_add = !busy_picker && self.watch_entries.len() < MAX_WATCH_ENTRIES;
        let mut trigger_add = false;

        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 30.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new("Watched folders")
                        .font(font_semibold(12.5))
                        .color(TEXT_MODAL),
                );
                if !self.watch_entries.is_empty() {
                    let enabled_n = self.enabled_watch_entry_count();
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "({enabled_n}/{} enabled)",
                            self.watch_entries.len()
                        ))
                        .font(font_regular(11.0))
                        .color(TEXT_MUTED),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if secondary_button(ui, add_label, Vec2::new(add_w, 28.0), can_add).clicked() {
                        trigger_add = true;
                    }
                });
            },
        );

        if trigger_add {
            self.flush_watch_config_if_dirty(ctx);
            self.request_watch_folder_dialog(ctx, None);
        }

        ui.add_space(8.0);

        let card_inner_w = (inner_w - 26.0).max(160.0); // 12px padding + 1px border per side
        let browse_w =
            measure_text_button_width(ui.painter(), "Browse…", font_semibold(11.5), 11.0);
        let clear_w = measure_text_button_width(ui.painter(), "Clear", font_semibold(11.5), 10.0);
        let edit_w = measure_text_button_width(ui.painter(), "Edit", font_semibold(11.0), 10.0);
        let done_w = measure_text_button_width(ui.painter(), "Done", font_semibold(11.0), 10.0);
        let row_gap = 8.0f32;

        if self.watch_entries.is_empty() {
            Frame::new()
                .fill(BG_SURFACE)
                .stroke(Stroke::new(1.0_f32, BORDER_ITEM))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(14, 14))
                .show(ui, |ui| {
                    ui.set_width((inner_w - 30.0).max(160.0));
                    ui.set_max_width((inner_w - 30.0).max(160.0));
                    #[cfg(target_os = "windows")]
                    let empty_hint = "No folders configured yet. Click + Add folder to select a game screenshot folder or a root folder with per-game subfolders (e.g. Videos\\NVIDIA).";
                    #[cfg(not(target_os = "windows"))]
                    let empty_hint = "No folders configured yet. Click + Add folder to select a game screenshot folder or a root folder with per-game subfolders (e.g. ~/Pictures/Screenshots).";
                    ui.add(
                        egui::Label::new(
                            RichText::new(empty_hint)
                                .font(font_regular(11.5))
                                .color(TEXT_MUTED),
                        )
                        .wrap(),
                    );
                });
        } else {
            // Collect deferred actions so we can mutate watch_entries cleanly after the loop.
            enum EntryAction {
                ToggleEnabled(String),
                ToggleEdit(String),
                Remove(String),
                PickScreenshot(String),
                PickOptiScaler(String),
                ClearOptiScaler(String),
            }
            let mut action: Option<EntryAction> = None;
            let mut title_changed = false;
            let mut title_lost_focus = false;

            // Pre-fetch OptiScaler preview for whichever entry is currently expanded (if any).
            let expanded_opti_preview: Option<(String, OptiScalerPreviewResult)> = self
                .watch_editing_entry_id
                .clone()
                .and_then(|edit_id| {
                    self.watch_entries
                        .iter()
                        .find(|e| e.id == edit_id)
                        .and_then(|e| e.optiscaler_folder.clone())
                        .map(|opti_path| (edit_id, opti_path))
                })
                .map(|(edit_id, opti_path)| {
                    let preview = self.optiscaler_folder_preview_for(&opti_path);
                    (edit_id, preview)
                });

            let editing_id_snapshot = self.watch_editing_entry_id.clone();

            for (idx, entry) in self.watch_entries.iter_mut().enumerate() {
                if idx > 0 {
                    ui.add_space(8.0);
                }
                let entry_id = entry.id.clone();
                let is_editing = editing_id_snapshot.as_deref() == Some(entry_id.as_str());
                let is_enabled = entry.enabled;
                let title = entry.display_title();
                let card_bg = if is_enabled { BG_SURFACE } else { BG_INPUT };
                let card_border = if is_editing {
                    BORDER_HOVER
                } else if is_enabled {
                    BORDER_SEGMENTED_ACTIVE
                } else {
                    BORDER_ITEM
                };

                ui.push_id(&entry_id, |ui| {
                    Frame::new()
                        .fill(card_bg)
                        .stroke(Stroke::new(1.0_f32, card_border))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(card_inner_w);
                            ui.set_max_width(card_inner_w);

                            // Header row: Checkbox + Title + Edit/Done + Remove (×)
                            let btn_w = if is_editing { done_w } else { edit_w };
                            let remove_w = 24.0f32;
                            ui.allocate_ui_with_layout(
                                Vec2::new(card_inner_w, 26.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    // Enable/disable checkbox
                                    let (cb_hit, cb_resp) =
                                        ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                                    if cb_resp.hovered() && !busy_picker {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    }
                                    if cb_resp.clicked() && !busy_picker {
                                        action = Some(EntryAction::ToggleEnabled(entry_id.clone()));
                                    }
                                    let cb_rect =
                                        Rect::from_center_size(cb_hit.center(), Vec2::splat(16.0));
                                    ui.painter().rect(
                                        cb_rect,
                                        CornerRadius::same(4),
                                        if is_enabled { ACCENT } else { BG_MODAL },
                                        Stroke::new(
                                            1.0_f32,
                                            if is_enabled {
                                                ACCENT
                                            } else if cb_resp.hovered() {
                                                BORDER_HOVER
                                            } else {
                                                BORDER_INPUT
                                            },
                                        ),
                                        StrokeKind::Inside,
                                    );
                                    if is_enabled {
                                        let c = cb_rect.center();
                                        let check_stroke = Stroke::new(1.8_f32, ACCENT_INK);
                                        ui.painter().line_segment(
                                            [
                                                Pos2::new(c.x - 4.0, c.y + 0.2),
                                                Pos2::new(c.x - 1.2, c.y + 3.0),
                                            ],
                                            check_stroke,
                                        );
                                        ui.painter().line_segment(
                                            [
                                                Pos2::new(c.x - 1.2, c.y + 3.0),
                                                Pos2::new(c.x + 4.2, c.y - 2.8),
                                            ],
                                            check_stroke,
                                        );
                                    }
                                    ui.add_space(8.0);

                                    // Entry title (click toggles edit)
                                    let title_max_w =
                                        (card_inner_w - 28.0 - btn_w - remove_w - 16.0).max(60.0);
                                    let (title_rect, title_resp) = ui.allocate_exact_size(
                                        Vec2::new(title_max_w, 24.0),
                                        Sense::click(),
                                    );
                                    if title_resp.hovered() && !busy_picker {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    }
                                    if title_resp.clicked() && !busy_picker {
                                        action = Some(EntryAction::ToggleEdit(entry_id.clone()));
                                    }
                                    let title_color = if is_enabled {
                                        TEXT_MODAL
                                    } else {
                                        TEXT_MUTED
                                    };
                                    let title_galley = layout_truncated(
                                        ui.painter(),
                                        &title,
                                        font_semibold(12.0),
                                        title_color,
                                        title_max_w,
                                    );
                                    ui.painter().galley(
                                        Pos2::new(
                                            title_rect.left(),
                                            title_rect.center().y - title_galley.size().y * 0.5,
                                        ),
                                        title_galley,
                                        title_color,
                                    );

                                    // Right controls: Edit/Done + Remove (×)
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let (rm_rect, rm_resp) = ui.allocate_exact_size(
                                            Vec2::splat(remove_w),
                                            Sense::click(),
                                        );
                                        let rm_hover = rm_resp.hovered() && !busy_picker;
                                        if rm_hover {
                                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                            ui.painter().rect_filled(
                                                rm_rect,
                                                CornerRadius::same(5),
                                                Color32::from_rgb(0x3a, 0x20, 0x24),
                                            );
                                        }
                                        draw_icon(
                                            ui.painter(),
                                            Rect::from_center_size(
                                                rm_rect.center(),
                                                Vec2::splat(13.0),
                                            ),
                                            Icon::Close,
                                            if rm_hover {
                                                Color32::from_rgb(0xff, 0x99, 0x99)
                                            } else {
                                                TEXT_MUTED
                                            },
                                        );
                                        if hover_tooltip(rm_resp, "Remove watch folder").clicked()
                                            && !busy_picker
                                        {
                                            action = Some(EntryAction::Remove(entry_id.clone()));
                                        }

                                        if secondary_button(
                                            ui,
                                            if is_editing { "Done" } else { "Edit" },
                                            Vec2::new(btn_w, 24.0),
                                            !busy_picker,
                                        )
                                        .clicked()
                                        {
                                            action =
                                                Some(EntryAction::ToggleEdit(entry_id.clone()));
                                        }
                                    });
                                },
                            );

                            if !is_editing {
                                // Compact summary view
                                ui.add_space(4.0);
                                let shot_summary = format!(
                                    "Screenshots: {}",
                                    entry.screenshot_folder.to_string_lossy()
                                );
                                let (r1, _) = ui.allocate_exact_size(
                                    Vec2::new(card_inner_w, 16.0),
                                    Sense::hover(),
                                );
                                let g1 = layout_truncated(
                                    ui.painter(),
                                    &shot_summary,
                                    font_regular(11.0),
                                    TEXT_MUTED,
                                    card_inner_w,
                                );
                                ui.painter().galley(
                                    Pos2::new(r1.left(), r1.center().y - g1.size().y * 0.5),
                                    g1,
                                    TEXT_MUTED,
                                );

                                let opti_summary = match &entry.optiscaler_folder {
                                    Some(p) => format!("OptiScaler: {}", p.to_string_lossy()),
                                    None => "OptiScaler: None (filenames only)".to_string(),
                                };
                                let (r2, _) = ui.allocate_exact_size(
                                    Vec2::new(card_inner_w, 16.0),
                                    Sense::hover(),
                                );
                                let g2 = layout_truncated(
                                    ui.painter(),
                                    &opti_summary,
                                    font_regular(11.0),
                                    if entry.optiscaler_folder.is_some() {
                                        TEXT_LABEL
                                    } else {
                                        TEXT_HINT
                                    },
                                    card_inner_w,
                                );
                                ui.painter().galley(
                                    Pos2::new(r2.left(), r2.center().y - g2.size().y * 0.5),
                                    g2,
                                    if entry.optiscaler_folder.is_some() {
                                        TEXT_LABEL
                                    } else {
                                        TEXT_HINT
                                    },
                                );
                            } else {
                                // Expanded editor view
                                ui.add_space(10.0);

                                // 1. Screenshot folder
                                ui.label(
                                    RichText::new("Screenshot folder")
                                        .font(font_semibold(11.5))
                                        .color(TEXT_LABEL),
                                );
                                ui.add_space(4.0);
                                let folder_box_w = (card_inner_w - browse_w - row_gap).max(100.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(card_inner_w, 32.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = row_gap;
                                        let path_text =
                                            entry.screenshot_folder.to_string_lossy().into_owned();
                                        render_readonly_path_box(
                                            ui,
                                            folder_box_w,
                                            32.0,
                                            &path_text,
                                            false,
                                        );
                                        if secondary_button(
                                            ui,
                                            "Browse…",
                                            Vec2::new(browse_w, 32.0),
                                            !busy_picker,
                                        )
                                        .clicked()
                                        {
                                            action =
                                                Some(EntryAction::PickScreenshot(entry_id.clone()));
                                        }
                                    },
                                );

                                // 2. OptiScaler folder (optional)
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new("OptiScaler folder (optional)")
                                        .font(font_semibold(11.5))
                                        .color(TEXT_LABEL),
                                );
                                ui.add_space(4.0);
                                let has_opti = entry.optiscaler_folder.is_some();
                                let opti_btns_w = if has_opti {
                                    browse_w + row_gap + clear_w + row_gap
                                } else {
                                    browse_w + row_gap
                                };
                                let opti_box_w = (card_inner_w - opti_btns_w).max(100.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(card_inner_w, 32.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = row_gap;
                                        let (folder_text, is_placeholder) =
                                            match &entry.optiscaler_folder {
                                                Some(p) => (p.to_string_lossy().into_owned(), false),
                                                None => (
                                                    "None — use screenshot filenames".to_string(),
                                                    true,
                                                ),
                                            };
                                        render_readonly_path_box(
                                            ui,
                                            opti_box_w,
                                            32.0,
                                            &folder_text,
                                            is_placeholder,
                                        );
                                        if secondary_button(
                                            ui,
                                            "Browse…",
                                            Vec2::new(browse_w, 32.0),
                                            !busy_picker,
                                        )
                                        .clicked()
                                        {
                                            action =
                                                Some(EntryAction::PickOptiScaler(entry_id.clone()));
                                        }
                                        if has_opti
                                            && secondary_button(
                                                ui,
                                                "Clear",
                                                Vec2::new(clear_w, 32.0),
                                                !busy_picker,
                                            )
                                            .clicked()
                                        {
                                            action = Some(EntryAction::ClearOptiScaler(
                                                entry_id.clone(),
                                            ));
                                        }
                                    },
                                );

                                // Live OptiScaler status preview for expanded entry
                                if let Some((_, preview)) = expanded_opti_preview
                                    .as_ref()
                                    .filter(|(id, _)| id == &entry_id)
                                {
                                    ui.add_space(5.0);
                                    let (preview_text, preview_color) = match preview {
                                        Ok(Some((log_path, opti_state))) => {
                                            let log_name = log_path
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("OptiScaler.log");
                                            if let Some(summary) = opti_state.preview_summary() {
                                                (format!("Detected ({log_name}): {summary}"), ACCENT)
                                            } else {
                                                (
                                                    format!(
                                                        "Found {log_name} — waiting for OptiScaler upscaler activity."
                                                    ),
                                                    TEXT_MUTED,
                                                )
                                            }
                                        }
                                        Ok(None) => (
                                            "No OptiScaler*.log found yet — will detect automatically once the game starts."
                                                .to_string(),
                                            TEXT_MUTED,
                                        ),
                                        Err(_) => (
                                            "OptiScaler log not readable yet — will retry automatically as screenshots arrive."
                                                .to_string(),
                                            TEXT_MUTED,
                                        ),
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(preview_text)
                                                .font(font_regular(11.0))
                                                .color(preview_color),
                                        )
                                        .wrap(),
                                    );
                                }

                                // 3. Custom game title (optional)
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new("Custom game title (optional)")
                                        .font(font_semibold(11.5))
                                        .color(TEXT_LABEL),
                                );
                                ui.add_space(4.0);
                                let edit_resp = ui.add(
                                    egui::TextEdit::singleline(&mut entry.custom_game_title)
                                        .font(font_regular(12.5))
                                        .text_color(TEXT_PRIMARY)
                                        .background_color(BG_INPUT)
                                        .margin(Margin::symmetric(10, 7))
                                        .min_size(Vec2::new(card_inner_w, 32.0))
                                        .vertical_align(Align::Center)
                                        .char_limit(120)
                                        .desired_width(card_inner_w)
                                        .hint_text(
                                            RichText::new("Auto-detect from folder / OptiScaler")
                                                .color(TEXT_PLACEHOLDER),
                                        ),
                                );
                                if edit_resp.changed() {
                                    title_changed = true;
                                }
                                if edit_resp.lost_focus() {
                                    title_lost_focus = true;
                                }
                            }
                        });
                });
            }

            if title_changed {
                self.watch_config_dirty = true;
            }
            if title_lost_focus {
                self.flush_watch_config_if_dirty(ctx);
            }

            if let Some(act) = action {
                match act {
                    EntryAction::ToggleEnabled(id) => {
                        if let Some(e) = self.watch_entries.iter_mut().find(|e| e.id == id) {
                            e.enabled = !e.enabled;
                        }
                        self.watch_modal_error = None;
                        self.save_watch_config_now();
                        self.sync_live_watcher(ctx, false);
                    }
                    EntryAction::ToggleEdit(id) => {
                        self.flush_watch_config_if_dirty(ctx);
                        if self.watch_editing_entry_id.as_deref() == Some(id.as_str()) {
                            self.watch_editing_entry_id = None;
                        } else {
                            self.watch_editing_entry_id = Some(id);
                            self.watch_preview_cache = None;
                        }
                    }
                    EntryAction::Remove(id) => {
                        self.watch_entries.retain(|e| e.id != id);
                        if self.watch_editing_entry_id.as_deref() == Some(id.as_str()) {
                            self.watch_editing_entry_id = None;
                        }
                        self.watch_preview_cache = None;
                        self.watch_modal_error = None;
                        self.save_watch_config_now();
                        self.sync_live_watcher(ctx, false);
                    }
                    EntryAction::PickScreenshot(id) => {
                        self.flush_watch_config_if_dirty(ctx);
                        self.request_watch_folder_dialog(ctx, Some(id));
                    }
                    EntryAction::PickOptiScaler(id) => {
                        self.flush_watch_config_if_dirty(ctx);
                        self.request_optiscaler_folder_dialog(ctx, id);
                    }
                    EntryAction::ClearOptiScaler(id) => {
                        if let Some(e) = self.watch_entries.iter_mut().find(|e| e.id == id) {
                            e.optiscaler_folder = None;
                        }
                        self.watch_preview_reader = None;
                        self.watch_preview_cache = None;
                        self.save_watch_config_now();
                        self.sync_live_watcher(ctx, false);
                    }
                }
            }
        }

        // Compact helper note + link to the full setup guide modal
        ui.add_space(12.0);
        Frame::new()
            .fill(BG_SURFACE)
            .stroke(Stroke::new(1.0_f32, BORDER_ITEM))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                let helper_w = (inner_w - 26.0).max(120.0);
                ui.set_width(helper_w);
                ui.set_max_width(helper_w);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Pick the game folder containing OptiScaler.ini to auto-name screenshots and fill Comparison details. Set LogToFile=true (use LogLevel=1 Debug for live DLSS presets and inactive-upscaler detection).",
                        )
                        .font(font_regular(11.0))
                        .color(TEXT_MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                if inline_text_link(ui, "Setup guide & limitations", 11.0).clicked() {
                    self.flush_watch_config_if_dirty(ctx);
                    self.modal = Some(ActiveModal::WatchFolderGuide);
                }
            });

        if let Some(err) = &self.watch_modal_error {
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    RichText::new(err)
                        .font(font_regular(11.5))
                        .color(TOAST_ERR_TEXT),
                )
                .wrap(),
            );
        }
    }

    fn render_watch_folder_modal_footer(&mut self, ctx: &egui::Context, ui: &mut Ui, inner_w: f32) {
        ui.add_space(16.0);
        let watching = self.is_watching();
        let enabled_count = self.enabled_watch_entry_count();
        let can_start = enabled_count > 0 && !self.picker_open;
        let toggle_label = if watching {
            "Stop watching"
        } else {
            "Start watching"
        };
        let toggle_w =
            measure_text_button_width(ui.painter(), toggle_label, font_semibold(12.0), 14.0);
        let close_w = measure_text_button_width(ui.painter(), "Close", font_semibold(12.0), 13.0);

        let mut stop_clicked = false;
        let mut start_clicked = false;
        let mut close_clicked = false;

        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                // Left: compact live status indicator
                let active_folders = self
                    .watch_watcher
                    .as_ref()
                    .map(|w| w.active_entry_count())
                    .unwrap_or(enabled_count);
                let status_text = if watching {
                    let noun = if active_folders == 1 {
                        "folder"
                    } else {
                        "folders"
                    };
                    format!(
                        "Watching {active_folders} {noun} · {}/{MAX_IMAGES}",
                        self.state.images.len()
                    )
                } else if enabled_count > 0 {
                    format!("{enabled_count} enabled · Not watching")
                } else {
                    "Not watching".to_string()
                };
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 36.0), Sense::hover());
                let dot_color = if watching { ACCENT } else { TEXT_HINT };
                ui.painter()
                    .circle_filled(dot_rect.center(), 3.5, dot_color);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(status_text)
                        .font(font_regular(11.5))
                        .color(if watching { LOADING_TEXT } else { TEXT_MUTED }),
                );

                // Right: Close + Start/Stop watching
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 9.0;
                    if watching {
                        if secondary_button(ui, toggle_label, Vec2::new(toggle_w, 36.0), true)
                            .clicked()
                        {
                            stop_clicked = true;
                        }
                    } else if primary_button(ui, toggle_label, Vec2::new(toggle_w, 36.0), can_start)
                        .clicked()
                    {
                        start_clicked = true;
                    }

                    if secondary_button(ui, "Close", Vec2::new(close_w, 36.0), true).clicked() {
                        close_clicked = true;
                    }
                });
            },
        );

        if stop_clicked {
            self.flush_watch_config_if_dirty(ctx);
            self.stop_watch_folder();
            self.notice_message = Some(("Stopped watching folders".to_string(), Instant::now()));
        } else if start_clicked {
            self.start_watch_folder(ctx, true);
            if self.is_watching() {
                self.modal = None;
            }
        } else if close_clicked {
            self.flush_watch_config_if_dirty(ctx);
            self.modal = None;
        }
    }

    fn render_watch_folder_guide_modal_body(&mut self, ui: &mut Ui, inner_w: f32) {
        let body_color = Color32::from_rgb(0x96, 0x9e, 0xac);
        let key_color = Color32::from_rgb(0xc9, 0xd5, 0xbf);
        let bullet_color = Color32::from_rgb(0xb3, 0xb9, 0xc6);

        ui.set_width(inner_w);
        ui.set_max_width(inner_w);

        let bullet_gutter = 14.0;
        let bullet_text_w = (inner_w - bullet_gutter).max(80.0);
        let draw_bullet = |ui: &mut Ui, text: &str| {
            ui.allocate_ui_with_layout(
                Vec2::new(inner_w, 0.0),
                Layout::left_to_right(Align::Min),
                |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let (dot_rect, _) =
                        ui.allocate_exact_size(Vec2::new(bullet_gutter, 16.0), Sense::hover());
                    ui.painter().text(
                        Pos2::new(dot_rect.left() + 3.0, dot_rect.top() + 8.0),
                        egui::Align2::CENTER_CENTER,
                        "•",
                        font_regular(11.5),
                        ACCENT,
                    );
                    ui.allocate_ui_with_layout(
                        Vec2::new(bullet_text_w, 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_width(bullet_text_w);
                            ui.set_max_width(bullet_text_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text)
                                        .font(font_regular(11.5))
                                        .color(bullet_color),
                                )
                                .wrap(),
                            );
                        },
                    );
                },
            );
            ui.add_space(5.0);
        };

        // 1. How Watch Folder works
        ui.label(
            RichText::new("How Watch folder works")
                .font(font_semibold(13.0))
                .color(TEXT_MODAL),
        );
        ui.add_space(6.0);
        #[cfg(target_os = "windows")]
        let tools_bullet = "Works with any screenshot tool (NVIDIA Overlay / Alt+F1, Steam, Special K, ReShade, HDR .jxr) and standalone without OptiScaler.";
        #[cfg(not(target_os = "windows"))]
        let tools_bullet = "Works with any screenshot tool (Steam, MangoHud, Gamescope, Spectacle, GNOME Screenshots, ReShade, HDR .jxr) and standalone without OptiScaler.";
        draw_bullet(ui, tools_bullet);
        draw_bullet(
            ui,
            "100% read-only: watches folders via standard directory polling, never modifies screenshots or OptiScaler.ini, and uses zero hooks or DLL injection.",
        );
        #[cfg(target_os = "windows")]
        let persistence_bullet = "Saved persistently in %APPDATA%\\UpscaleCompare\\watch_folders.json (never next to the .exe or in the registry). Entries stay off on launch until you click Start watching, which monitors all enabled entries simultaneously. Each screenshot matches the most specific enabled folder (or, if two entries share the exact same screenshot folder, the one with the most recently updated OptiScaler*.log).";
        #[cfg(not(target_os = "windows"))]
        let persistence_bullet = "Saved persistently in ~/.config/upscale-compare/watch_folders.json (or $XDG_CONFIG_HOME/upscale-compare/watch_folders.json; never next to the binary). Entries stay off on launch until you click Start watching, which monitors all enabled entries simultaneously. Each screenshot matches the most specific enabled folder (or, if two entries share the exact same screenshot folder, the one with the most recently updated OptiScaler*.log).";
        draw_bullet(ui, persistence_bullet);
        #[cfg(target_os = "windows")]
        let folder_bullet = "Select either a single game folder or a root folder containing per-game subfolders (e.g. Videos\\NVIDIA). Watch folder monitors immediate subfolders (including newly created ones) and automatically detects each screenshot's Game title from its subfolder name.";
        #[cfg(not(target_os = "windows"))]
        let folder_bullet = "Select either a single game folder or a root folder containing per-game subfolders (e.g. ~/Pictures/Screenshots). Watch folder monitors immediate subfolders (including newly created ones) and automatically detects each screenshot's Game title from its subfolder name.";
        draw_bullet(ui, folder_bullet);
        draw_bullet(
            ui,
            &format!(
                "Ignores screenshots that already existed before watching started. New supported images are added once writing finishes, up to the {MAX_IMAGES}-image session limit. Once Watch folder imports more than 2 screenshots, the view automatically switches to multi-pane Side-by-Side (up to {MAX_SIDE_PANES} panes)."
            ),
        );

        // 2. OptiScaler setup
        ui.add_space(12.0);
        ui.label(
            RichText::new("OptiScaler setup (OptiScaler.ini)")
                .font(font_semibold(13.0))
                .color(TEXT_MODAL),
        );
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Tested with OptiScaler v0.9.5-final (other versions may behave differently if log formats change). Select the game folder containing OptiScaler.ini (you can pick it before launching the game) — Upscale Compare automatically reads the newest OptiScaler*.log (both SingleFile=true and SingleFile=false). Enable file logging under [Log]:",
                )
                .font(font_regular(11.5))
                .color(body_color),
            )
            .wrap(),
        );
        ui.add_space(8.0);

        let card_w = (inner_w - 26.0).max(120.0); // 12px padding + 1px border per side

        // LogLevel=2 card
        Frame::new()
            .fill(BG_SURFACE)
            .stroke(Stroke::new(1.0_f32, BORDER_ITEM))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(card_w);
                ui.set_max_width(card_w);
                ui.add(
                    egui::Label::new(
                        RichText::new("LogToFile=true · LogLevel=2 (Info)")
                            .font(font_mono(11.0))
                            .color(key_color),
                    )
                    .wrap(),
                );
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("Recommended for tiny logs")
                            .font(font_semibold(11.5))
                            .color(TEXT_MODAL),
                    )
                    .wrap(),
                );
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Detects output upscaler and version (FSR/XeSS), input backend, quality preset, render/display resolution, GPU, and Game title (when not entered manually). Omits DLSS / DLSS RR preset letters (presets are read strictly from the active log, which requires LogLevel=1). Clears metadata only on explicit feature release/destroy.",
                        )
                        .font(font_regular(11.0))
                        .color(body_color),
                    )
                    .wrap(),
                );
            });

        ui.add_space(8.0);

        // LogLevel=1 card
        Frame::new()
            .fill(BG_SURFACE)
            .stroke(Stroke::new(1.0_f32, BORDER_ITEM))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(card_w);
                ui.set_max_width(card_w);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "LogToFile=true · LogLevel=1 (Debug) · LogAsync=true (optional)",
                        )
                        .font(font_mono(11.0))
                        .color(key_color),
                    )
                    .wrap(),
                );
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("Best accuracy — full live telemetry")
                            .font(font_semibold(11.5))
                            .color(TEXT_MODAL),
                    )
                    .wrap(),
                );
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Adds live DLSS/DLSS RR preset letters (A–O) when logged by the game, NVIDIA App, or OptiScaler, dynamic resolution (DRS) updates, and inactive-upscaler detection when per-frame evaluations stop. Debug logs can grow to tens of MB during gameplay, though Upscale Compare reads them incrementally.",
                        )
                        .font(font_regular(11.0))
                        .color(body_color),
                    )
                    .wrap(),
                );
            });

        // 3. Known limitations & edge cases
        ui.add_space(16.0);
        ui.label(
            RichText::new("Known limitations & edge cases")
                .font(font_semibold(13.0))
                .color(TEXT_MODAL),
        );
        ui.add_space(6.0);
        draw_bullet(
            ui,
            "DLSS preset Default (0) / Latest: when the game or OptiScaler logs 0 (Default, letting nvngx_dlss.dll choose internally — e.g. after switching from FSR/XeSS to DLSS without an override, or turning RenderPresetOverride ON then OFF when OptiScaler logs Restoring Preset_* 0) or Latest (0x00FFFFFF), Upscale Compare intentionally omits the preset letter rather than guessing.",
        );
        draw_bullet(
            ui,
            "Unhooked in-game upscalers (such as statically linked FSR 2/3 without Pattern Matching enabled in OptiScaler) are not seen by OptiScaler. With LogLevel=1, Watch folder detects stopped frame evaluations (~2.5 s) and falls back to the plain filename with empty per-image details. With LogLevel=2, a silent switch where the game keeps the old handle alive writes no log line, so stale labels can remain until the feature is released or switched.",
        );
        draw_bullet(
            ui,
            "Wait 2–3 seconds after changing upscalers, quality presets, or switching to native/unhooked mode before taking a screenshot so OptiScaler flushes the log and inactive detection settles.",
        );
        draw_bullet(
            ui,
            "Game title precedence: Custom game title (per entry) > watched root subfolder > OptiScaler.log / OptiScaler folder > known capture folder name (or edit manually in Comparison details). Graphics settings and Description stay manual. DLSS and DLSS RR omit DLL version numbers in Upscaling technology and show the preset letter there instead (e.g. DLSS (Preset K)).",
        );
        draw_bullet(
            ui,
            &format!(
                "Watch folder stops adding new screenshots once the session reaches {MAX_IMAGES} images. Remove images in Your images or start a new session to capture more."
            ),
        );
    }

    fn render_watch_folder_guide_modal_footer(&mut self, ui: &mut Ui, inner_w: f32) {
        ui.add_space(16.0);
        let close_w = measure_text_button_width(ui.painter(), "Close", font_semibold(12.0), 13.0);
        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if primary_button(ui, "Close", Vec2::new(close_w, 36.0), true).clicked() {
                    self.modal = Some(ActiveModal::WatchFolder);
                }
            },
        );
    }

    fn render_export_modal_body(&mut self, ctx: &egui::Context, ui: &mut Ui, inner_w: f32) {
        ui.set_width(inner_w);
        ui.set_max_width(inner_w);

        let busy = self.loading || self.picker_open;

        // Ensure draft exists and stays pruned to currently loaded images.
        let loaded_ids: HashSet<String> =
            self.state.images.iter().map(|img| img.id.clone()).collect();
        let draft = self.export_draft.get_or_insert_with(|| ExportDraft {
            selected_ids: loaded_ids.clone(),
            organize_by_game: true,
        });
        draft.selected_ids.retain(|id| loaded_ids.contains(id));

        // Section 1: Export comparison (.json)
        let card_inner_w = (inner_w - 28.0).max(120.0);
        let json_btn_label = "Export .json…";
        let json_btn_w =
            measure_text_button_width(ui.painter(), json_btn_label, font_semibold(12.0), 13.0);
        let mut trigger_json_export = false;

        Frame::new()
            .fill(BG_SURFACE)
            .stroke(Stroke::new(1.0_f32, BORDER_ITEM))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(card_inner_w);
                ui.set_max_width(card_inner_w);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let text_col_w = (card_inner_w - json_btn_w - 12.0).max(120.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_col_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(text_col_w);
                            ui.set_max_width(text_col_w);
                            ui.label(
                                RichText::new("Export comparison (.json)")
                                    .font(font_semibold(12.5))
                                    .color(TEXT_MODAL),
                            );
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Saves image paths, labels, details, and view layout to reopen later.",
                                    )
                                    .font(font_regular(11.5))
                                    .color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        },
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if secondary_button(
                            ui,
                            json_btn_label,
                            Vec2::new(json_btn_w, 32.0),
                            !busy,
                        )
                        .clicked()
                        {
                            trigger_json_export = true;
                        }
                    });
                });
            });

        if trigger_json_export {
            self.request_export_dialog(ctx);
        }

        ui.add_space(16.0);

        // Section 2: Save screenshots with metadata
        let total_count = self.state.images.len();
        let selected_count = self
            .export_draft
            .as_ref()
            .map(|d| d.selected_ids.len())
            .unwrap_or(0);
        let all_selected = selected_count == total_count && total_count > 0;
        let none_selected = selected_count == 0;

        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 20.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new("Save screenshots with metadata")
                        .font(font_semibold(12.5))
                        .color(TEXT_MODAL),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let clear_color = if none_selected || busy {
                        TEXT_HINT
                    } else {
                        ACCENT
                    };
                    let clear_resp = ui.add(
                        egui::Label::new(
                            RichText::new("Clear")
                                .font(font_semibold(11.5))
                                .color(clear_color),
                        )
                        .sense(Sense::click()),
                    );
                    if !none_selected && !busy {
                        if clear_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if clear_resp.clicked() {
                            if let Some(d) = self.export_draft.as_mut() {
                                d.selected_ids.clear();
                            }
                        }
                    }

                    ui.label(RichText::new("·").font(font_regular(11.5)).color(TEXT_HINT));

                    let select_all_color = if all_selected || busy {
                        TEXT_HINT
                    } else {
                        ACCENT
                    };
                    let select_all_resp = ui.add(
                        egui::Label::new(
                            RichText::new("Select all")
                                .font(font_semibold(11.5))
                                .color(select_all_color),
                        )
                        .sense(Sense::click()),
                    );
                    if !all_selected && !busy {
                        if select_all_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if select_all_resp.clicked() {
                            if let Some(d) = self.export_draft.as_mut() {
                                d.selected_ids =
                                    self.state.images.iter().map(|img| img.id.clone()).collect();
                            }
                        }
                    }
                });
            },
        );

        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Copies selected files into a folder using their current labels. PNG, JPEG, and WebP embed Comparison details losslessly; other formats are copied untouched.",
                )
                .font(font_regular(11.5))
                .color(TEXT_MUTED),
            )
            .wrap(),
        );

        ui.add_space(10.0);

        // Organize into `<Game title>` subfolders toggle (checked by default)
        let organize_by_game = self
            .export_draft
            .as_ref()
            .map(|d| d.organize_by_game)
            .unwrap_or(true);
        let (org_rect, org_resp) = ui.allocate_exact_size(Vec2::new(inner_w, 26.0), Sense::click());
        let org_hovered = org_resp.hovered() && !busy;
        if org_hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if org_resp.clicked() && !busy {
            if let Some(d) = self.export_draft.as_mut() {
                d.organize_by_game = !d.organize_by_game;
            }
        }
        let org_cy = org_rect.center().y;
        let org_cb =
            Rect::from_center_size(Pos2::new(org_rect.left() + 8.0, org_cy), Vec2::splat(16.0));
        ui.painter().rect(
            org_cb,
            CornerRadius::same(4),
            if organize_by_game { ACCENT } else { BG_MODAL },
            Stroke::new(
                1.0_f32,
                if organize_by_game {
                    ACCENT
                } else if org_hovered {
                    BORDER_HOVER
                } else {
                    BORDER_INPUT
                },
            ),
            StrokeKind::Inside,
        );
        if organize_by_game {
            let c = org_cb.center();
            let check_stroke = Stroke::new(1.8_f32, ACCENT_INK);
            ui.painter().line_segment(
                [
                    Pos2::new(c.x - 4.0, c.y + 0.2),
                    Pos2::new(c.x - 1.2, c.y + 3.0),
                ],
                check_stroke,
            );
            ui.painter().line_segment(
                [
                    Pos2::new(c.x - 1.2, c.y + 3.0),
                    Pos2::new(c.x + 4.2, c.y - 2.8),
                ],
                check_stroke,
            );
        }
        let org_label = ui.painter().layout_no_wrap(
            "Organize into game subfolders".to_string(),
            font_semibold(11.5),
            if organize_by_game {
                TEXT_MODAL
            } else {
                TEXT_LABEL
            },
        );
        let org_label_x = org_rect.left() + 25.0;
        ui.painter().galley(
            Pos2::new(org_label_x, org_cy - org_label.size().y * 0.5),
            org_label.clone(),
            if organize_by_game {
                TEXT_MODAL
            } else {
                TEXT_LABEL
            },
        );
        let org_hint_x = org_label_x + org_label.size().x + 8.0;
        let org_hint_max_w = (org_rect.right() - org_hint_x).max(0.0);
        if org_hint_max_w >= 60.0 {
            let hint_galley = layout_truncated(
                ui.painter(),
                "(uses Game title when set)",
                font_regular(11.0),
                TEXT_MUTED,
                org_hint_max_w,
            );
            ui.painter().galley(
                Pos2::new(org_hint_x, org_cy - hint_galley.size().y * 0.5),
                hint_galley,
                TEXT_MUTED,
            );
        }

        ui.add_space(8.0);

        let display_order = self.state.details_display_order();
        let mut toggled_id: Option<String> = None;

        for (row_idx, entry) in display_order.into_iter().enumerate() {
            let image_index = entry.image_index;
            let active_slot = entry.active_slot;
            let Some(image) = self.state.images.get(image_index) else {
                continue;
            };
            if row_idx > 0 {
                ui.add_space(6.0);
            }
            let is_selected = self
                .export_draft
                .as_ref()
                .map(|d| d.selected_ids.contains(&image.id))
                .unwrap_or(false);
            let supports_meta = format_supports_lossless_metadata(image.format);
            let tag_text = if supports_meta {
                format!("{} · Metadata", image.format_badge_name())
            } else {
                format!("{} · Copy only", image.format_badge_name())
            };
            let tag_color = if supports_meta {
                TEXT_LABEL
            } else {
                TEXT_MUTED
            };

            let (row_rect, row_resp) =
                ui.allocate_exact_size(Vec2::new(inner_w, 38.0), Sense::click());
            let hovered = row_resp.hovered() && !busy;
            if hovered {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if row_resp.clicked() && !busy {
                toggled_id = Some(image.id.clone());
            }

            let row_bg = if is_selected {
                if hovered {
                    BG_BUTTON_HOVER
                } else {
                    BG_SURFACE
                }
            } else if hovered {
                BG_BUTTON
            } else {
                BG_INPUT
            };
            let row_border = if hovered {
                BORDER_HOVER
            } else if is_selected {
                BORDER_SEGMENTED_ACTIVE
            } else {
                BORDER_ITEM
            };
            ui.painter().rect(
                row_rect,
                CornerRadius::same(6),
                row_bg,
                Stroke::new(1.0_f32, row_border),
                StrokeKind::Inside,
            );

            let mut x = row_rect.left() + 10.0;
            let cy = row_rect.center().y;

            // Custom crisp 16x16 checkbox
            let cb_rect = Rect::from_center_size(Pos2::new(x + 8.0, cy), Vec2::splat(16.0));
            ui.painter().rect(
                cb_rect,
                CornerRadius::same(4),
                if is_selected { ACCENT } else { BG_MODAL },
                Stroke::new(1.0_f32, if is_selected { ACCENT } else { BORDER_INPUT }),
                StrokeKind::Inside,
            );
            if is_selected {
                let c = cb_rect.center();
                let check_stroke = Stroke::new(1.8_f32, ACCENT_INK);
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x - 4.0, c.y + 0.2),
                        Pos2::new(c.x - 1.2, c.y + 3.0),
                    ],
                    check_stroke,
                );
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x - 1.2, c.y + 3.0),
                        Pos2::new(c.x + 4.2, c.y - 2.8),
                    ],
                    check_stroke,
                );
            }
            x += 16.0 + 10.0;

            // Optional active slot badge (A-J)
            if let Some(slot) = active_slot {
                let pal = slot_badge_palette(slot);
                let letter = slot_label(slot);
                let badge_rect = Rect::from_center_size(Pos2::new(x + 10.0, cy), Vec2::splat(20.0));
                ui.painter().rect(
                    badge_rect,
                    CornerRadius::same(5),
                    pal.slot_bg,
                    Stroke::new(1.0_f32, pal.slot_border),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    badge_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    letter,
                    font_semibold(10.0),
                    pal.slot_text,
                );
                x += 20.0 + 8.0;
            }

            // Right-aligned format + metadata tag
            let tag_galley = ui
                .painter()
                .layout_no_wrap(tag_text, font_regular(10.5), tag_color);
            let tag_w = tag_galley.size().x;
            let tag_pos = Pos2::new(
                row_rect.right() - 10.0 - tag_w,
                cy - tag_galley.size().y * 0.5,
            );
            ui.painter().galley(tag_pos, tag_galley, tag_color);

            // Truncated image display label
            let label_max_w = (tag_pos.x - 12.0 - x).max(40.0);
            let label_color = if is_selected { TEXT_MODAL } else { TEXT_MUTED };
            let label_galley = layout_truncated(
                ui.painter(),
                image.display_label(),
                font_semibold(12.0),
                label_color,
                label_max_w,
            );
            ui.painter().galley(
                Pos2::new(x, cy - label_galley.size().y * 0.5),
                label_galley,
                label_color,
            );
        }

        if let Some(id) = toggled_id {
            if let Some(draft) = self.export_draft.as_mut() {
                if !draft.selected_ids.remove(&id) {
                    draft.selected_ids.insert(id);
                }
            }
        }
    }

    fn render_export_modal_footer(&mut self, ctx: &egui::Context, ui: &mut Ui, inner_w: f32) {
        ui.add_space(16.0);
        let busy = self.loading || self.picker_open;
        let total_count = self.state.images.len();
        let selected_count = self
            .export_draft
            .as_ref()
            .map(|d| d.selected_ids.len())
            .unwrap_or(0);
        let save_label = if selected_count == 1 {
            "Save 1 screenshot…".to_string()
        } else {
            format!("Save {selected_count} screenshots…")
        };
        let save_w =
            measure_text_button_width(ui.painter(), &save_label, font_semibold(12.0), 14.0);
        let close_w = measure_text_button_width(ui.painter(), "Close", font_semibold(12.0), 13.0);

        let mut trigger_save = false;
        let mut close_clicked = false;

        ui.allocate_ui_with_layout(
            Vec2::new(inner_w, 36.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new(format!("{selected_count} of {total_count} selected"))
                        .font(font_regular(11.5))
                        .color(TEXT_MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 9.0;
                    if primary_button(
                        ui,
                        &save_label,
                        Vec2::new(save_w, 36.0),
                        selected_count > 0 && !busy,
                    )
                    .clicked()
                    {
                        trigger_save = true;
                    }
                    if secondary_button(ui, "Close", Vec2::new(close_w, 36.0), !busy).clicked() {
                        close_clicked = true;
                    }
                });
            },
        );

        if trigger_save {
            let selected_entries: Vec<ImageEntry> = self
                .state
                .details_display_order()
                .into_iter()
                .filter_map(|entry| self.state.images.get(entry.image_index))
                .filter(|img| {
                    self.export_draft
                        .as_ref()
                        .map(|d| d.selected_ids.contains(&img.id))
                        .unwrap_or(false)
                })
                .cloned()
                .collect();
            let organize_by_game = self
                .export_draft
                .as_ref()
                .map(|d| d.organize_by_game)
                .unwrap_or(true);
            self.request_export_screenshots_dialog(
                ctx,
                selected_entries,
                ScreenshotExportOptions { organize_by_game },
            );
        } else if close_clicked {
            self.export_draft = None;
            self.modal = None;
        }
    }

    fn render_overlays(&mut self, ctx: &egui::Context) {
        let managing = matches!(self.modal, Some(ActiveModal::ManageImages));

        // Loading indicator pill
        if self.loading && !managing {
            let loading_label = if self.pending_import.is_some() {
                "Importing comparison…"
            } else if self.watch_loading_active {
                "Adding watched screenshot…"
            } else {
                "Loading original images…"
            };
            egui::Area::new(Id::new("loading_pill"))
                .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 78.0))
                .order(Order::Foreground)
                .fade_in(false)
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(LOADING_BG)
                        .stroke(Stroke::new(1.0_f32, LOADING_BORDER))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(17, 11))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 9.0;
                                ui.spinner();
                                ui.label(
                                    RichText::new(loading_label)
                                        .font(font_regular(12.0))
                                        .color(LOADING_TEXT),
                                );
                            });
                        });
                });
        }

        // Error toast (`box-shadow: 0 6px 24px #0005`, `<X size={16} />`)
        if !managing {
            if let Some(err) = self.error_message.clone() {
                let mut dismiss = false;
                egui::Area::new(Id::new("error_toast"))
                    .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -96.0))
                    .order(Order::Foreground)
                    .fade_in(false)
                    .show(ctx, |ui| {
                        Frame::new()
                            .fill(TOAST_ERR_BG)
                            .stroke(Stroke::new(1.0_f32, TOAST_ERR_BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin {
                                left: 17,
                                right: 11,
                                top: 11,
                                bottom: 11,
                            })
                            .shadow(Shadow {
                                offset: [0, 6],
                                blur: 24,
                                spread: 0,
                                color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x55),
                            })
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 14.0;
                                    ui.label(
                                        RichText::new(err)
                                            .font(font_regular(12.0))
                                            .color(TOAST_ERR_TEXT),
                                    );
                                    if icon_close_button(ui, 16.0, true).clicked() {
                                        dismiss = true;
                                    }
                                });
                            });
                    });
                if dismiss {
                    self.error_message = None;
                }
            } else if let Some((notice, shown_at)) = self.notice_message.clone() {
                let notice_ttl = Duration::from_secs(4);
                let elapsed = shown_at.elapsed();
                if elapsed >= notice_ttl {
                    self.notice_message = None;
                } else {
                    ctx.request_repaint_after(notice_ttl - elapsed);
                    let mut dismiss = false;
                    egui::Area::new(Id::new("notice_toast"))
                        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 80.0))
                        .order(Order::Foreground)
                        .fade_in(false)
                        .show(ctx, |ui| {
                            Frame::new()
                                .fill(LOADING_BG)
                                .stroke(Stroke::new(1.0_f32, LOADING_BORDER))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin {
                                    left: 14,
                                    right: 8,
                                    top: 6,
                                    bottom: 6,
                                })
                                .shadow(Shadow {
                                    offset: [0, 6],
                                    blur: 24,
                                    spread: 0,
                                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x55),
                                })
                                .show(ui, |ui| {
                                    let row_h = 24.0f32;
                                    let galley = ui.painter().layout_no_wrap(
                                        notice.clone(),
                                        font_regular(12.0),
                                        LOADING_TEXT,
                                    );
                                    let text_size = galley.size();
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        let (text_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(text_size.x, row_h),
                                            Sense::hover(),
                                        );
                                        ui.painter().galley(
                                            Pos2::new(
                                                text_rect.left(),
                                                text_rect.center().y - text_size.y * 0.5,
                                            ),
                                            galley,
                                            LOADING_TEXT,
                                        );
                                        if icon_close_button_sized(
                                            ui,
                                            Vec2::splat(row_h),
                                            14.0,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            dismiss = true;
                                        }
                                    });
                                });
                        });
                    if dismiss {
                        self.notice_message = None;
                    }
                }
            }
        }

        // Drag-and-drop overlay (`border: 2px dashed #a7d986; border-radius: 10px`)
        let (hovering_files, hovering_single_json) = ctx.input(|i| {
            let hovered = &i.raw.hovered_files;
            let single_json = hovered.len() == 1
                && hovered[0]
                    .path
                    .as_deref()
                    .is_some_and(is_comparison_json_path);
            (!hovered.is_empty(), single_json)
        });
        if hovering_files {
            let screen = ctx.content_rect().shrink(10.0);
            egui::Area::new(Id::new("drop_overlay"))
                .fixed_pos(screen.min)
                .order(Order::Tooltip)
                .interactable(false)
                .fade_in(false)
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::hover());
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius::same(10),
                        Color32::from_rgba_unmultiplied(0x15, 0x1d, 0x14, 0xf5),
                    );
                    draw_dashed_rounded_rect(
                        ui.painter(),
                        rect.shrink(1.0),
                        10.0,
                        Stroke::new(2.0_f32, Color32::from_rgb(0xa7, 0xd9, 0x86)),
                        8.0,
                        6.0,
                    );
                    let c = rect.center();
                    draw_icon(
                        ui.painter(),
                        Rect::from_center_size(c - Vec2::new(0.0, 36.0), Vec2::splat(35.0)),
                        if hovering_single_json {
                            Icon::FolderOpen
                        } else {
                            Icon::Upload
                        },
                        ACCENT,
                    );
                    ui.painter().text(
                        c + Vec2::new(0.0, 8.0),
                        egui::Align2::CENTER_CENTER,
                        if hovering_single_json {
                            "Drop comparison file"
                        } else {
                            "Drop your screenshots"
                        },
                        font_semibold(23.0),
                        ACCENT,
                    );
                    let subtitle = if hovering_single_json {
                        "Import saved comparison (.json)".to_string()
                    } else if self.state.has_images() || managing {
                        format!("Add images to this comparison · Up to {MAX_IMAGES} total")
                    } else {
                        format!(
                            "Up to {MAX_IMAGES} images · PNG, JPEG, WebP, BMP, TIFF, AVIF, HEIC, HEIF, JXL, or JXR"
                        )
                    };
                    ui.painter().text(
                        c + Vec2::new(0.0, 36.0),
                        egui::Align2::CENTER_CENTER,
                        subtitle,
                        font_regular(12.0),
                        Color32::from_rgb(0x9d, 0xb5, 0x8c),
                    );
                });
        }
    }
}

impl eframe::App for UpscaleCompareApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(fs) = ctx.input(|i| i.viewport().fullscreen) {
            self.fullscreen = fs;
        }

        self.desired_pan_cursor = PanCursor::Default;
        self.pending_backdrop_stage_layers = None;
        let cur_ppp = ctx.pixels_per_point();
        if (cur_ppp - self.last_ppp).abs() > 1e-4 {
            self.last_ppp = cur_ppp;
            self.backdrop_font_gen = self.backdrop_font_gen.wrapping_add(1);
        }

        self.poll_async(ctx);
        self.handle_file_drops(ctx);
        self.handle_global_shortcuts(ctx);

        self.render_header(ctx);
        if self.modal.is_some() {
            self.open_slot_menu = None;
            self.open_pane_menu = false;
            self.last_pane_menu_rect = None;
        }
        if self.state.is_ready() {
            self.render_comparison(ctx);
        } else {
            self.render_landing(ctx);
        }

        self.render_modals(ctx);
        self.render_overlays(ctx);
        self.maybe_debounce_session_save(ctx);

        if !ctx.will_discard() {
            let pan_cursor = if self.modal.is_some() {
                PanCursor::Default
            } else {
                self.desired_pan_cursor
            };
            let pointer_in_window =
                ctx.input(|i| i.pointer.hover_pos().is_some() || i.pointer.primary_down());
            set_pan_cursor(pan_cursor, pointer_in_window);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        app_clear_color()
    }

    fn on_exit(&mut self) {
        self.stop_watch_folder();
        hide_window_for_exit();
        self.save_session_now();
        if let Some(writer) = &self.session_writer {
            writer.flush();
        }
    }
}

/// Renders a recessed, read-only path display box matching the app's input styling,
/// clipping long paths cleanly and showing the full path on hover.
fn render_readonly_path_box(
    ui: &mut Ui,
    width: f32,
    height: f32,
    text: &str,
    is_placeholder: bool,
) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        BG_INPUT,
        Stroke::new(1.0_f32, BORDER_INPUT),
        StrokeKind::Inside,
    );
    let color = if is_placeholder {
        TEXT_PLACEHOLDER
    } else {
        TEXT_MODAL
    };
    let max_text_w = (width - 20.0).max(20.0);
    let mut job = LayoutJob::single_section(
        text.to_string(),
        TextFormat {
            font_id: font_regular(11.5),
            color,
            ..Default::default()
        },
    );
    job.wrap = TextWrapping {
        max_width: max_text_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.painter().layout_job(job);
    let pos = Pos2::new(rect.left() + 10.0, rect.center().y - galley.size().y * 0.5);
    ui.painter()
        .with_clip_rect(rect.shrink2(Vec2::new(6.0, 2.0)))
        .galley(pos, galley, color);
    if !is_placeholder {
        resp.on_hover_tooltip(text);
    }
}

/// Geometry of a custom vertical scrollbar thumb, returned only when content overflows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollbarMetrics {
    pub max_scroll: f32,
    pub thumb_height: f32,
    pub max_thumb_top: f32,
    pub thumb_top: f32,
}

/// Computes overflow-only scrollbar geometry matching `CustomScrollArea.tsx`:
/// returns `None` when content fits without scrolling (`max_scroll <= 1.0`).
pub fn compute_scrollbar_metrics(
    scroll_y: f32,
    content_h: f32,
    viewport_h: f32,
    track_height: f32,
) -> Option<ScrollbarMetrics> {
    let max_scroll = content_h - viewport_h;
    if max_scroll <= 1.0 || viewport_h <= 0.0 || track_height <= 0.0 {
        return None;
    }
    let thumb_height = ((viewport_h / content_h) * track_height)
        .clamp(SCROLLBAR_THUMB_MIN_HEIGHT.min(track_height), track_height);
    let max_thumb_top = (track_height - thumb_height).max(0.0);
    let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
    Some(ScrollbarMetrics {
        max_scroll,
        thumb_height,
        max_thumb_top,
        thumb_top: ratio * max_thumb_top,
    })
}

/// Computes target vertical scroll offset when clicking on the scrollbar track outside the thumb.
pub fn scroll_offset_from_track_click(
    click_y: f32,
    track_top: f32,
    metrics: ScrollbarMetrics,
) -> f32 {
    if metrics.max_thumb_top <= 0.0 {
        return 0.0;
    }
    let local_y = click_y - track_top;
    let target_thumb_top = (local_y - metrics.thumb_height * 0.5).clamp(0.0, metrics.max_thumb_top);
    ((target_thumb_top / metrics.max_thumb_top) * metrics.max_scroll).clamp(0.0, metrics.max_scroll)
}

/// Computes target vertical scroll offset while dragging the scrollbar thumb by `delta_y` points.
pub fn scroll_offset_from_thumb_drag(
    start_scroll_y: f32,
    delta_y: f32,
    metrics: ScrollbarMetrics,
) -> f32 {
    if metrics.max_thumb_top <= 0.0 {
        return 0.0;
    }
    let next = start_scroll_y + (delta_y / metrics.max_thumb_top) * metrics.max_scroll;
    next.clamp(0.0, metrics.max_scroll)
}

#[derive(Debug, Clone, Copy)]
struct CustomScrollState {
    was_overflowing: bool,
    dragging: bool,
    drag_start_pointer_y: f32,
    drag_start_scroll_y: f32,
    last_content_h: f32,
    last_viewport_h: f32,
    last_scroll_y: f32,
    last_track_rect: Rect,
}

impl Default for CustomScrollState {
    fn default() -> Self {
        Self {
            was_overflowing: false,
            dragging: false,
            drag_start_pointer_y: 0.0,
            drag_start_scroll_y: 0.0,
            last_content_h: 0.0,
            last_viewport_h: 0.0,
            last_scroll_y: 0.0,
            last_track_rect: Rect::NOTHING,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CustomScrollResponse {
    pub overflow: bool,
    pub content_height: f32,
    pub viewport_height: f32,
    pub scroll_y: f32,
    pub scrollbar_rect: Option<Rect>,
    pub thumb_rect: Option<Rect>,
    pub dragging: bool,
}

/// Renders a vertical scrollable container paired with Desktop WWW's calm, dark, rounded,
/// overflow-only custom scrollbar (wheel scrolling + mouse drag on thumb + click-jump on track).
///
/// When all content fits without overflowing, zero horizontal space is reserved and the scrollbar
/// is completely hidden. When content overflows, `gap + 6px track + right_pad` is cleanly reserved
/// to the right of the scrollable content so cards, menu rows, and highlights never collide with
/// the scrollbar.
#[allow(clippy::too_many_arguments)]
pub fn show_custom_scroll_area(
    ui: &mut Ui,
    id: Id,
    shell_width: f32,
    max_height: f32,
    min_scrolled_height: f32,
    gap: f32,
    right_pad: f32,
    override_scroll_y: Option<f32>,
    add_contents: impl FnOnce(&mut Ui, f32),
) -> CustomScrollResponse {
    let mut state = ui
        .ctx()
        .data(|d| d.get_temp::<CustomScrollState>(id))
        .unwrap_or_default();

    let mut forced_scroll_y = override_scroll_y;
    if forced_scroll_y.is_some() {
        state.dragging = false;
    }

    // Handle active thumb drag or track click BEFORE laying out ScrollArea so both content and
    // thumb update on the exact same frame (zero 1-frame lag).
    let (primary_down, primary_pressed, press_origin, interact_pos) = ui.ctx().input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.primary_pressed(),
            i.pointer.press_origin(),
            i.pointer.interact_pos(),
        )
    });
    if !primary_down {
        state.dragging = false;
    }

    if state.was_overflowing && state.last_track_rect.is_positive() {
        if let Some(metrics) = compute_scrollbar_metrics(
            state.last_scroll_y,
            state.last_content_h,
            state.last_viewport_h,
            state.last_track_rect.height(),
        ) {
            let hit_rect = state
                .last_track_rect
                .expand2(Vec2::new(SCROLLBAR_HIT_EXPAND_X, 0.0));
            if primary_pressed {
                if let Some(press) = press_origin {
                    if hit_rect.contains(press) {
                        let thumb_top_y = state.last_track_rect.top() + metrics.thumb_top;
                        let thumb_bot_y = thumb_top_y + metrics.thumb_height;
                        if press.y >= thumb_top_y && press.y <= thumb_bot_y {
                            state.dragging = true;
                            state.drag_start_pointer_y = press.y;
                            state.drag_start_scroll_y = state.last_scroll_y;
                        } else {
                            let next = scroll_offset_from_track_click(
                                press.y,
                                state.last_track_rect.top(),
                                metrics,
                            );
                            forced_scroll_y = Some(next);
                            state.dragging = true;
                            state.drag_start_pointer_y = press.y;
                            state.drag_start_scroll_y = next;
                        }
                    }
                }
            }
            if state.dragging {
                if let Some(pos) = interact_pos {
                    let next = scroll_offset_from_thumb_drag(
                        state.drag_start_scroll_y,
                        pos.y - state.drag_start_pointer_y,
                        metrics,
                    );
                    forced_scroll_y = Some(next);
                }
            }
        }
    }

    let reserve = if state.was_overflowing {
        gap + SCROLLBAR_TRACK_WIDTH + right_pad
    } else {
        0.0
    };
    let content_w = (shell_width - reserve).max(40.0);
    let shell_left = ui.cursor().min.x;

    let mut scroll = egui::ScrollArea::vertical()
        .id_salt((id, "scroll"))
        .max_height(max_height)
        .min_scrolled_height(min_scrolled_height.min(max_height))
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .scroll_source(egui::scroll_area::ScrollSource::MOUSE_WHEEL);
    if let Some(y) = forced_scroll_y {
        scroll = scroll.vertical_scroll_offset(y.max(0.0));
    }

    let scroll_out = ui
        .allocate_ui_with_layout(
            Vec2::new(content_w, 0.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                scroll.show(ui, |ui| {
                    ui.set_width(content_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    add_contents(ui, content_w);
                })
            },
        )
        .inner;

    // Keep parent Ui's layout bounds spanning full `shell_width` even when `content_w` is narrower.
    ui.expand_to_include_x(shell_left + shell_width);

    let viewport_rect = scroll_out.inner_rect;
    let content_h = scroll_out.content_size.y;
    let viewport_h = viewport_rect.height();
    let scroll_y = scroll_out.state.offset.y;
    let now_overflowing = content_h > viewport_h + 1.0 && viewport_h > 0.0;

    if now_overflowing != state.was_overflowing {
        state.was_overflowing = now_overflowing;
        if !now_overflowing {
            state.dragging = false;
            state.last_track_rect = Rect::NOTHING;
        }
        ui.ctx()
            .request_discard("custom scrollbar overflow transition");
    }

    let mut scrollbar_rect = None;
    let mut thumb_rect = None;

    if state.was_overflowing {
        let track_left = shell_left + shell_width - right_pad - SCROLLBAR_TRACK_WIDTH;
        let track_top = viewport_rect.top() + SCROLLBAR_TRACK_MARGIN_Y;
        let track_bottom = (viewport_rect.bottom() - SCROLLBAR_TRACK_MARGIN_Y).max(track_top + 1.0);
        let track_rect = Rect::from_min_max(
            Pos2::new(track_left, track_top),
            Pos2::new(track_left + SCROLLBAR_TRACK_WIDTH, track_bottom),
        );
        let hit_rect = track_rect.expand2(Vec2::new(SCROLLBAR_HIT_EXPAND_X, 0.0));
        let track_resp = ui.interact(
            hit_rect,
            id.with("scrollbar_track"),
            Sense::click_and_drag(),
        );

        ui.painter().rect(
            track_rect,
            CornerRadius::same(3),
            SCROLLBAR_TRACK_BG,
            Stroke::new(1.0_f32, SCROLLBAR_TRACK_BORDER),
            StrokeKind::Inside,
        );

        if let Some(metrics) =
            compute_scrollbar_metrics(scroll_y, content_h, viewport_h, track_rect.height())
        {
            let t_rect = Rect::from_min_size(
                Pos2::new(track_rect.left(), track_rect.top() + metrics.thumb_top),
                Vec2::new(SCROLLBAR_TRACK_WIDTH, metrics.thumb_height),
            );
            let thumb_col = if state.dragging {
                SCROLLBAR_THUMB_DRAG
            } else if track_resp.hovered() {
                SCROLLBAR_THUMB_HOVER
            } else {
                SCROLLBAR_THUMB_BG
            };
            ui.painter()
                .rect_filled(t_rect, CornerRadius::same(3), thumb_col);
            thumb_rect = Some(t_rect);
        }

        if state.dragging {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if track_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        state.last_track_rect = track_rect;
        scrollbar_rect = Some(track_rect);
    }

    state.last_content_h = content_h;
    state.last_viewport_h = viewport_h;
    state.last_scroll_y = scroll_y;
    ui.ctx().data_mut(|d| d.insert_temp(id, state));

    CustomScrollResponse {
        overflow: now_overflowing,
        content_height: content_h,
        viewport_height: viewport_h,
        scroll_y,
        scrollbar_rect,
        thumb_rect,
        dragging: state.dragging,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalSection {
    Top,
    Body,
    Footer,
}

#[derive(Debug, Clone, Copy)]
pub struct ModalCardResponse {
    pub rect: Rect,
    pub hovered: bool,
    pub close_clicked: bool,
    pub scroll_overflow: bool,
    pub scrollbar_rect: Option<Rect>,
    pub thumb_rect: Option<Rect>,
    pub header_rect: Rect,
    pub footer_rect: Option<Rect>,
}

/// Renders a centered desktop modal card matching CSS `.modal` (`520px` / `.wide` `760px`,
/// `max-width: calc(100vw - 28px)`, `max-height: calc(100dvh - 40px)`) with pinned header,
/// optional pinned top controls, custom-scrollbar scrollable middle content, and pinned footer.
///
/// Key layout invariants:
/// - Each modal uses its own `Area` ID (`("modal_card", modal_key)`) so a compact modal
///   (e.g. Privacy) never persists a shrunk `AreaState.size` into another modal.
/// - `default_size` is initialized to `(modal_w, max_modal_h)` instead of egui's default
///   `(600, 400)` so tall modals are never clamped to 400px on first open.
/// - `ScrollArea::vertical()` sets both `max_height(max_scroll_h)` and
///   `min_scrolled_height(max_scroll_h)` with `auto_shrink([false, true])`. This breaks
///   `Area`'s previous-frame height ratchet so a modal can always expand up to `max_modal_h`
///   when its content grows, while `auto_shrink([false, true])` still collapses tightly to
///   `content_size.y` whenever the content fits without a scrollbar.
/// - `.fade_in(false)` plus `ctx.request_discard` on the initial sizing pass or dynamic size
///   change guarantees instant, 100%-opaque modal opens and switches in a single presented frame.
#[allow(clippy::too_many_arguments)]
pub fn show_modal_card_with_sections(
    ctx: &egui::Context,
    modal_key: &'static str,
    title: &str,
    wide: bool,
    close_enabled: bool,
    reset_scroll: bool,
    max_body_height_cap: Option<f32>,
    mut add_section: impl FnMut(ModalSection, &mut Ui, f32),
) -> ModalCardResponse {
    let screen = ctx.content_rect();
    let modal_w = compute_modal_outer_width(wide, screen.width());
    let max_modal_h = (screen.height() - 40.0).max(200.0);
    let inner_w = (modal_w - 50.0).max(200.0); // 24px padding + 1px border per side

    let area_id = Id::new(("modal_card", modal_key));
    let footer_cache_id = Id::new(("modal_footer_h", modal_key));
    let prev_size = ctx.memory(|m| m.area_rect(area_id).map(|r| r.size()));
    let cached_footer_h = ctx
        .data(|d| d.get_temp::<f32>(footer_cache_id))
        .unwrap_or(0.0);

    let mut close_clicked = false;
    let mut scroll_resp = CustomScrollResponse {
        overflow: false,
        content_height: 0.0,
        viewport_height: 0.0,
        scroll_y: 0.0,
        scrollbar_rect: None,
        thumb_rect: None,
        dragging: false,
    };
    let mut header_rect = Rect::NOTHING;
    let mut footer_rect = None;
    let mut measured_footer_h = 0.0f32;

    let window_resp = egui::Area::new(area_id)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_size(Vec2::new(modal_w, max_modal_h))
        .order(Order::Foreground)
        .fade_in(false)
        .show(ctx, |ui| {
            Frame::new()
                .fill(BG_MODAL)
                .stroke(Stroke::new(1.0_f32, BORDER_MODAL))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(24))
                .shadow(Shadow {
                    offset: [0, 25],
                    blur: 90,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 0x99),
                })
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 0.0;

                    // Pinned 30px modal heading row (`.modal-heading { margin-bottom: 17px; }`)
                    header_rect = ui
                        .allocate_ui_with_layout(
                            Vec2::new(inner_w, 30.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(title)
                                        .font(font_semibold(19.0))
                                        .color(TEXT_MODAL),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icon_close_button(ui, 20.0, close_enabled).clicked() {
                                        close_clicked = true;
                                    }
                                });
                            },
                        )
                        .response
                        .rect;
                    ui.add_space(17.0);

                    // Optional pinned top controls above the scrollable middle content.
                    let top_start_y = ui.cursor().min.y;
                    add_section(ModalSection::Top, ui, inner_w);
                    let top_h = (ui.cursor().min.y - top_start_y).max(0.0);

                    // 50px frame + 30px heading + 17px gap = 97px.
                    let avail_scroll_h = (max_modal_h - 97.0 - top_h - cached_footer_h).max(80.0);
                    let max_scroll_h = match max_body_height_cap {
                        Some(cap) => avail_scroll_h.min(cap).max(80.0),
                        None => avail_scroll_h,
                    };

                    scroll_resp = show_custom_scroll_area(
                        ui,
                        Id::new(("modal_scroll", modal_key)),
                        inner_w,
                        max_scroll_h,
                        max_scroll_h,
                        8.0,
                        0.0,
                        if reset_scroll { Some(0.0) } else { None },
                        |ui, body_w| add_section(ModalSection::Body, ui, body_w),
                    );

                    // Pinned footer below the scrollable middle content.
                    let footer_start = ui.cursor().min;
                    add_section(ModalSection::Footer, ui, inner_w);
                    let footer_end_y = ui.cursor().min.y;
                    measured_footer_h = (footer_end_y - footer_start.y).max(0.0);
                    if measured_footer_h > 0.5 {
                        footer_rect = Some(Rect::from_min_max(
                            footer_start,
                            Pos2::new(footer_start.x + inner_w, footer_end_y),
                        ));
                    }
                });
        });

    if (measured_footer_h - cached_footer_h).abs() > 0.5 {
        ctx.data_mut(|d| d.insert_temp(footer_cache_id, measured_footer_h));
        ctx.request_discard("modal footer sizing pass");
    }

    let cur_rect = window_resp.response.rect;
    let needs_layout_pass = match prev_size {
        None => true,
        Some(prev) => {
            (prev.x - cur_rect.width()).abs() > 0.5 || (prev.y - cur_rect.height()).abs() > 0.5
        }
    };
    if needs_layout_pass {
        // Complete the initial sizing pass or re-center after a dynamic height/viewport
        // change within the same frame so modals appear instantaneously with zero flicker.
        ctx.request_discard("modal layout pass");
        if !ctx.will_discard() {
            ctx.request_repaint();
        }
    }

    ModalCardResponse {
        rect: cur_rect,
        hovered: window_resp.response.hovered(),
        close_clicked,
        scroll_overflow: scroll_resp.overflow,
        scrollbar_rect: scroll_resp.scrollbar_rect,
        thumb_rect: scroll_resp.thumb_rect,
        header_rect,
        footer_rect,
    }
}

/// Convenience wrapper for centered modals without separate pinned top/footer closures.
pub fn show_modal_card(
    ctx: &egui::Context,
    modal_key: &'static str,
    title: &str,
    wide: bool,
    close_enabled: bool,
    reset_scroll: bool,
    add_body: impl FnOnce(&mut Ui, f32),
) -> ModalCardResponse {
    let mut add_body = Some(add_body);
    show_modal_card_with_sections(
        ctx,
        modal_key,
        title,
        wide,
        close_enabled,
        reset_scroll,
        None,
        |section, ui, w| {
            if section == ModalSection::Body {
                if let Some(f) = add_body.take() {
                    f(ui, w);
                }
            }
        },
    )
}

enum Shortcut {
    Fit,
    Zoom(f64),
    ZoomStep(f64),
    Mode(CompareMode),
    Swap,
    Fullscreen,
    Help,
    CycleA(bool),
    Pan(Point),
    NudgeDivider(f64),
    SetDivider(f64),
}

struct ToolbarMetrics {
    fit_w: f32,
    preset_widths: [f32; ZOOM_PRESETS.len()],
    readout_w: f32,
    total_width: f32,
}

fn format_zoom_readout(zoom: Option<f64>, scale: f64, dpr: f64, scaled_hint: bool) -> String {
    match zoom {
        None => {
            let pct = (scale * dpr * 100.0).round() as i64;
            if scaled_hint {
                format!("{pct}% fit · A")
            } else {
                format!("{pct}% fit")
            }
        }
        Some(z) => {
            let pct = (z * 100.0).round() as i64;
            if scaled_hint {
                format!("{pct}% · A")
            } else if (z - 1.0).abs() < 1e-6 {
                "100% · 1:1".to_string()
            } else {
                format!("{pct}%")
            }
        }
    }
}

fn measure_inspection_toolbar(painter: &egui::Painter, readout: &str) -> ToolbarMetrics {
    let preset_font = font_semibold(10.0);
    let fit_w = measure_text_button_width(painter, "Fit", preset_font.clone(), 9.0);
    let mut preset_widths = [0.0f32; ZOOM_PRESETS.len()];
    for (idx, zoom) in ZOOM_PRESETS.into_iter().enumerate() {
        let label = format!("{}%", (zoom * 100.0).round() as i64);
        preset_widths[idx] = measure_text_button_width(painter, &label, preset_font.clone(), 9.0);
    }
    let readout_w = painter
        .layout_no_wrap(readout.to_string(), font_regular(9.5), TEXT_TOOLBAR)
        .size()
        .x
        .ceil()
        .max(57.0);

    // Items: Fit + 3 presets + 2 separators (7px each) + 5 icon buttons (30px each) + readout
    let item_count = 1 + ZOOM_PRESETS.len() + 2 + 5 + 1;
    let items_sum = fit_w + preset_widths.iter().sum::<f32>() + 2.0 * 7.0 + 5.0 * 30.0 + readout_w;
    let gaps = (item_count.saturating_sub(1)) as f32 * 2.0;
    let frame_chrome = 10.0; // (4px padding + 1px border) * 2
    ToolbarMetrics {
        fit_w,
        preset_widths,
        readout_w,
        total_width: (items_sum + gaps + frame_chrome).ceil(),
    }
}

/// Loads native Windows UI typography (`Segoe UI` Regular, `Segoe UI Semibold`, `Consolas`)
/// with egui's bundled fonts kept as Unicode fallbacks so typography weights and proportions
/// match the desktop web UI (`font-family: Inter, system-ui, 'Segoe UI', sans-serif`).
pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let default_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    #[allow(unused_mut)]
    let mut semibold_chain = default_prop.clone();

    #[cfg(target_os = "windows")]
    {
        let fonts_dir = std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("Fonts"))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\Fonts"));

        if let Ok(bytes) = std::fs::read(fonts_dir.join("segoeui.ttf")) {
            fonts.font_data.insert(
                "segoe_ui_regular".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui_regular".to_owned());
            semibold_chain.insert(0, "segoe_ui_regular".to_owned());
        }

        let semibold_bytes = std::fs::read(fonts_dir.join("seguisb.ttf"))
            .or_else(|_| std::fs::read(fonts_dir.join("segoeuib.ttf")));
        if let Ok(bytes) = semibold_bytes {
            fonts.font_data.insert(
                "segoe_ui_semibold".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            semibold_chain.insert(0, "segoe_ui_semibold".to_owned());
        }

        if let Ok(bytes) = std::fs::read(fonts_dir.join("consola.ttf")) {
            fonts.font_data.insert(
                "consolas".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "consolas".to_owned());
        }
    }

    #[cfg(target_os = "linux")]
    {
        let read_first = |candidates: &[&str]| -> Option<Vec<u8>> {
            candidates.iter().find_map(|path| std::fs::read(path).ok())
        };

        const REGULAR_CANDIDATES: &[&str] = &[
            "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
            "/usr/share/fonts/inter/Inter-Regular.ttf",
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ];
        const SEMIBOLD_CANDIDATES: &[&str] = &[
            "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
            "/usr/share/fonts/inter/Inter-SemiBold.ttf",
            "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/google-noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/google-noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        ];
        const MONO_CANDIDATES: &[&str] = &[
            "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
            "/usr/share/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/liberation-mono/LiberationMono-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        ];

        if let Some(bytes) = read_first(REGULAR_CANDIDATES) {
            fonts.font_data.insert(
                "linux_ui_regular".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "linux_ui_regular".to_owned());
            semibold_chain.insert(0, "linux_ui_regular".to_owned());
        }

        if let Some(bytes) = read_first(SEMIBOLD_CANDIDATES) {
            fonts.font_data.insert(
                "linux_ui_semibold".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            semibold_chain.insert(0, "linux_ui_semibold".to_owned());
        }

        if let Some(bytes) = read_first(MONO_CANDIDATES) {
            fonts.font_data.insert(
                "linux_ui_mono".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "linux_ui_mono".to_owned());
        }
    }

    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD_FAMILY.into()), semibold_chain);
    ctx.set_fonts(fonts);
}

pub fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_ROOT;
    visuals.window_fill = BG_MODAL;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(0xb2, 0xe3, 0x8e, 0x44);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.inactive.bg_fill = BG_INPUT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_INPUT);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(5);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_HOVER);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(5);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.corner_radius = CornerRadius::same(5);
    ctx.set_visuals(visuals);
    // Allow up to 4 UI passes per frame so switching directly from one modal to a
    // never-before-opened overflowing modal with pinned footer completes state switch +
    // footer/scrollbar layout + centered render within a single presented frame.
    ctx.options_mut(|o| {
        o.max_passes = std::num::NonZeroUsize::new(4).expect("4 is non-zero");
    });
}

/// Lays out single-line text truncated cleanly with `…` when wider than `max_width`.
fn layout_truncated(
    painter: &egui::Painter,
    text: &str,
    font_id: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(text.to_string(), TextFormat::simple(font_id, color));
    job.wrap = TextWrapping::truncate_at_width(max_width.max(1.0));
    painter.layout_job(job)
}

/// Draws single-line text with explicit CSS `letter-spacing` centered vertically at `left_center.y`
/// and returns its total rendered width.
fn draw_tracked_text(
    painter: &egui::Painter,
    left_center: Pos2,
    text: &str,
    font_id: FontId,
    color: Color32,
    letter_spacing: f32,
) -> f32 {
    let mut x = left_center.x;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let galley = painter.layout_no_wrap(ch.to_string(), font_id.clone(), color);
        let w = galley.size().x;
        let h = galley.size().y;
        painter.galley(Pos2::new(x, left_center.y - h * 0.5), galley, color);
        x += w;
        if chars.peek().is_some() {
            x += letter_spacing;
        }
    }
    x - left_center.x
}

/// High-precision error function approximation (Abramowitz & Stegun 7.1.26, max error < 1.5e-7).
fn erf_f64(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
        + 0.254829592)
        * t;
    sign * (1.0 - poly * (-ax * ax).exp())
}

/// Exact 2D Gaussian convolution of a circular disk of `radius` with standard deviation `sigma`,
/// evaluated at radial distance `r` from the disk center.
fn disk_gaussian_2d(r: f64, radius: f64, sigma: f64) -> f64 {
    const STEPS: usize = 200;
    let dy = (2.0 * radius) / STEPS as f64;
    let s2 = sigma * std::f64::consts::SQRT_2;
    let norm_y = 1.0 / (sigma * (2.0 * std::f64::consts::PI).sqrt());
    let mut total = 0.0;
    for i in 0..STEPS {
        let y = -radius + (i as f64 + 0.5) * dy;
        let hx = (radius * radius - y * y).max(0.0).sqrt();
        let ix = 0.5 * (erf_f64((r + hx) / s2) - erf_f64((r - hx) / s2));
        let gy = norm_y * (-0.5 * (y / sigma).powi(2)).exp();
        total += ix * gy * dy;
    }
    total.clamp(0.0, 1.0)
}

/// Evaluates the exact CSS `.divider-handle { box-shadow: 0 2px 12px #0007; }` alpha at offset
/// `(dx_pt, dy_pt)` in logical points relative to the 40pt circular handle center (`R = 20pt`,
/// vertical offset `+2pt`, Gaussian `sigma = blur / 2 = 6pt`, shadow opacity `0x77 / 255`).
pub fn handle_shadow_alpha_at(dx_pt: f64, dy_pt: f64) -> f64 {
    const HANDLE_RADIUS_PT: f64 = 20.0;
    const SHADOW_OFFSET_Y_PT: f64 = 2.0;
    const SHADOW_SIGMA_PT: f64 = 6.0;
    const SHADOW_OPACITY: f64 = 0x77 as f64 / 255.0;

    let r = dx_pt.hypot(dy_pt - SHADOW_OFFSET_Y_PT);
    SHADOW_OPACITY * disk_gaussian_2d(r, HANDLE_RADIUS_PT, SHADOW_SIGMA_PT)
}

struct HandleShadowTemplate {
    offsets: Vec<Vec2>,
    colors: Vec<Color32>,
    indices: Vec<u32>,
}

fn handle_shadow_template() -> &'static HandleShadowTemplate {
    static TEMPLATE: OnceLock<HandleShadowTemplate> = OnceLock::new();
    TEMPLATE.get_or_init(|| {
        const SEGMENTS: usize = 64;
        // Concentric rings from just inside the 20pt handle rim (clipped out of the translucent
        // handle interior, matching CSS outer `box-shadow`) out to 42.5pt (~3.75 sigma beyond
        // the circle edge, where Gaussian alpha < 0.0002 -> 0/255 so no cutoff edge is visible).
        const RADII_PT: [f32; 12] = [
            19.85, 20.5, 21.5, 22.75, 24.25, 26.0, 28.0, 30.25, 32.75, 35.5, 38.75, 42.5,
        ];

        let mut offsets = Vec::with_capacity(RADII_PT.len() * SEGMENTS);
        let mut colors = Vec::with_capacity(RADII_PT.len() * SEGMENTS);
        for &radius in &RADII_PT {
            for seg in 0..SEGMENTS {
                let angle = (seg as f64 / SEGMENTS as f64) * std::f64::consts::TAU;
                let dx = radius as f64 * angle.cos();
                let dy = radius as f64 * angle.sin();
                let alpha = (handle_shadow_alpha_at(dx, dy) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                offsets.push(Vec2::new(dx as f32, dy as f32));
                colors.push(Color32::from_black_alpha(alpha));
            }
        }

        let mut indices = Vec::with_capacity((RADII_PT.len() - 1) * SEGMENTS * 6);
        for r_idx in 0..(RADII_PT.len() - 1) {
            let ring0 = (r_idx * SEGMENTS) as u32;
            let ring1 = ((r_idx + 1) * SEGMENTS) as u32;
            for seg in 0..SEGMENTS {
                let s0 = seg as u32;
                let s1 = ((seg + 1) % SEGMENTS) as u32;
                indices.extend_from_slice(&[
                    ring0 + s0,
                    ring1 + s0,
                    ring1 + s1,
                    ring0 + s0,
                    ring1 + s1,
                    ring0 + s1,
                ]);
            }
        }

        HandleShadowTemplate {
            offsets,
            colors,
            indices,
        }
    })
}

/// Builds the concentric-ring Gaussian drop-shadow mesh for the 40pt split handle centered at `center`.
pub fn build_handle_shadow_mesh(center: Pos2) -> egui::Mesh {
    let tpl = handle_shadow_template();
    let mut mesh = egui::Mesh::default();
    mesh.vertices.reserve(tpl.offsets.len());
    for (&offset, &color) in tpl.offsets.iter().zip(tpl.colors.iter()) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center + offset,
            uv: egui::epaint::WHITE_UV,
            color,
        });
    }
    mesh.indices.extend_from_slice(&tpl.indices);
    mesh
}

fn paint_handle_shadow(painter: &egui::Painter, center: Pos2) {
    painter.add(egui::Shape::mesh(build_handle_shadow_mesh(center)));
}

/// Physical-pixel-snapped geometry and symmetrical 1D Gaussian shadow profile for the split
/// divider line (`.divider:before { width: 1px; background: #eff7e5; box-shadow: 0 0 2px #0009; }`).
#[derive(Debug, Clone, PartialEq)]
pub struct DividerLineLayout {
    pub line_left_px: i32,
    pub line_right_px: i32,
    pub line_width_px: i32,
    pub line_center_x: f32,
    /// Premultiplied black alpha (`0..=255`) for each physical pixel column `k = 1, 2, ...`
    /// away from the left and right edges of the divider line.
    pub shadow_alphas: Vec<u8>,
}

pub fn compute_divider_line_layout(
    split_x: f32,
    stage_left: f32,
    stage_right: f32,
    ppp: f32,
) -> DividerLineLayout {
    let ppp_f64 = (ppp as f64).max(0.5);
    let line_width_px = (1.0 * ppp_f64).round().max(1.0) as i32;
    let stage_left_px = (stage_left as f64 * ppp_f64).round() as i32;
    let stage_right_px = (stage_right as f64 * ppp_f64).round() as i32;
    let split_px = (split_x as f64 * ppp_f64).round() as i32;
    let max_left_px = (stage_right_px - line_width_px).max(stage_left_px);
    let line_left_px = (split_px - line_width_px / 2).clamp(stage_left_px, max_left_px);
    let line_right_px = line_left_px + line_width_px;
    let line_center_x = ((line_left_px as f64 + 0.5 * line_width_px as f64) / ppp_f64) as f32;

    // CSS `box-shadow: 0 0 2px #0009` => sigma = blur / 2 = 1.0 logical px, opacity = 0x99 / 255.
    let sigma_px = 1.0 * ppp_f64;
    let s2 = sigma_px * std::f64::consts::SQRT_2;
    let source_half_w = 0.5 * (line_width_px as f64).min(ppp_f64);
    let max_cols = (3.5 * sigma_px).ceil().max(1.0) as i32;
    let mut shadow_alphas = Vec::with_capacity(max_cols as usize);
    for k in 1..=max_cols {
        let d = source_half_w + (k as f64 - 0.5);
        let cov = 0.5 * (erf_f64((d + source_half_w) / s2) - erf_f64((d - source_half_w) / s2));
        let alpha = ((0x99 as f64) * cov).round().clamp(0.0, 255.0) as u8;
        if alpha == 0 {
            break;
        }
        shadow_alphas.push(alpha);
    }

    DividerLineLayout {
        line_left_px,
        line_right_px,
        line_width_px,
        line_center_x,
        shadow_alphas,
    }
}

fn push_solid_quad(mesh: &mut egui::Mesh, rect: Rect, color: Color32) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let base = mesh.vertices.len() as u32;
    mesh.vertices.push(egui::epaint::Vertex {
        pos: rect.left_top(),
        uv: egui::epaint::WHITE_UV,
        color,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: rect.right_top(),
        uv: egui::epaint::WHITE_UV,
        color,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: rect.right_bottom(),
        uv: egui::epaint::WHITE_UV,
        color,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: rect.left_bottom(),
        uv: egui::epaint::WHITE_UV,
        color,
    });
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Builds a crisp, physical-pixel-aligned mesh for the vertical split divider line and its
/// strictly symmetrical feathered left/right Gaussian shadow strips, clipped cleanly to the
/// circular handle boundary so nothing leaks through the translucent handle fill.
pub fn build_divider_line_mesh(
    stage_rect: Rect,
    handle_center: Pos2,
    handle_radius: f32,
    layout: &DividerLineLayout,
    ppp: f32,
) -> egui::Mesh {
    let ppp = ppp.max(0.5);
    let mut mesh = egui::Mesh::default();
    let stage_left_px = (stage_rect.left() as f64 * ppp as f64).round() as i32;
    let stage_right_px = (stage_rect.right() as f64 * ppp as f64).round() as i32;

    let push_split_column =
        |mesh: &mut egui::Mesh, x0: f32, x1: f32, chord_y: f32, color: Color32| {
            let top_end = (handle_center.y - chord_y).clamp(stage_rect.top(), stage_rect.bottom());
            let bottom_start =
                (handle_center.y + chord_y).clamp(stage_rect.top(), stage_rect.bottom());
            if top_end > stage_rect.top() {
                push_solid_quad(
                    mesh,
                    Rect::from_min_max(Pos2::new(x0, stage_rect.top()), Pos2::new(x1, top_end)),
                    color,
                );
            }
            if bottom_start < stage_rect.bottom() {
                push_solid_quad(
                    mesh,
                    Rect::from_min_max(
                        Pos2::new(x0, bottom_start),
                        Pos2::new(x1, stage_rect.bottom()),
                    ),
                    color,
                );
            }
        };

    // Paint symmetrical 1-physical-pixel shadow strips outward on both sides of the divider line.
    for (idx, &alpha) in layout.shadow_alphas.iter().enumerate() {
        let k = (idx + 1) as i32;
        let dx_pt = (0.5 * layout.line_width_px as f32 + (k as f32 - 0.5)) / ppp;
        let chord_y = (handle_radius * handle_radius - dx_pt * dx_pt)
            .max(0.0)
            .sqrt();
        let color = Color32::from_black_alpha(alpha);

        let lx0 = layout.line_left_px - k;
        let lx1 = lx0 + 1;
        if lx1 > stage_left_px && lx0 < stage_right_px {
            push_split_column(
                &mut mesh,
                lx0 as f32 / ppp,
                lx1 as f32 / ppp,
                chord_y,
                color,
            );
        }

        let rx0 = layout.line_right_px + k - 1;
        let rx1 = rx0 + 1;
        if rx1 > stage_left_px && rx0 < stage_right_px {
            push_split_column(
                &mut mesh,
                rx0 as f32 / ppp,
                rx1 as f32 / ppp,
                chord_y,
                color,
            );
        }
    }

    // Paint the crisp center divider line itself, tucking 0.5pt under the opaque handle border
    // so there is never a hairline seam where the line meets the circular rim.
    let line_x0 = layout.line_left_px as f32 / ppp;
    let line_x1 = layout.line_right_px as f32 / ppp;
    push_split_column(
        &mut mesh,
        line_x0,
        line_x1,
        (handle_radius - 0.5).max(0.0),
        DIVIDER_LINE,
    );

    mesh
}

fn paint_divider_line_and_shadow(
    painter: &egui::Painter,
    stage_rect: Rect,
    handle_center: Pos2,
    handle_radius: f32,
    layout: &DividerLineLayout,
    ppp: f32,
) {
    painter.add(egui::Shape::mesh(build_divider_line_mesh(
        stage_rect,
        handle_center,
        handle_radius,
        layout,
        ppp,
    )));
}

/// Draws a dashed rounded rectangle matching CSS `border: 2px dashed #a7d986; border-radius: 10px`.
fn draw_dashed_rounded_rect(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    stroke: Stroke,
    dash_len: f32,
    gap_len: f32,
) {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    let mut pts = Vec::with_capacity(64);
    let corner_steps = 6usize;
    let corners = [
        (
            Pos2::new(rect.right() - r, rect.top() + r),
            -std::f32::consts::FRAC_PI_2,
            0.0_f32,
        ),
        (
            Pos2::new(rect.right() - r, rect.bottom() - r),
            0.0_f32,
            std::f32::consts::FRAC_PI_2,
        ),
        (
            Pos2::new(rect.left() + r, rect.bottom() - r),
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            Pos2::new(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
            std::f32::consts::PI * 1.5,
        ),
    ];
    for (center, start_a, end_a) in corners {
        for i in 0..=corner_steps {
            let t = i as f32 / corner_steps as f32;
            let a = start_a + (end_a - start_a) * t;
            pts.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
        }
    }
    if let Some(&first) = pts.first() {
        pts.push(first);
    }

    let period = dash_len + gap_len;
    let mut dist = 0.0f32;
    for pair in pts.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let seg_vec = b - a;
        let seg_len = seg_vec.length();
        if seg_len <= 1e-4 {
            continue;
        }
        let dir = seg_vec / seg_len;
        let mut s = 0.0f32;
        while s < seg_len {
            let phase = (dist + s) % period;
            if phase < dash_len {
                let run = (dash_len - phase).min(seg_len - s);
                painter.line_segment([a + dir * s, a + dir * (s + run)], stroke);
                s += run;
            } else {
                let skip = (period - phase).min(seg_len - s);
                s += skip;
            }
        }
        dist += seg_len;
    }
}

fn measure_text_button_width(
    painter: &egui::Painter,
    label: &str,
    font_id: FontId,
    pad_x: f32,
) -> f32 {
    let text_w = painter
        .layout_no_wrap(label.to_string(), font_id, TEXT_PRIMARY)
        .size()
        .x;
    (text_w + pad_x * 2.0 + 2.0).ceil()
}

fn measure_icon_button_width(
    painter: &egui::Painter,
    label: &str,
    font_id: FontId,
    icon_size: f32,
    gap: f32,
    pad_x: f32,
) -> f32 {
    let text_w = painter
        .layout_no_wrap(label.to_string(), font_id, TEXT_PRIMARY)
        .size()
        .x;
    (icon_size + gap + text_w + pad_x * 2.0 + 2.0).ceil()
}

fn paint_primary_icon_button(
    ui: &mut Ui,
    rect: Rect,
    icon: Icon,
    icon_size: f32,
    label: &str,
    font_size: f32,
    enabled: bool,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.allocate_rect(rect, sense);
    let bg = if !enabled {
        Color32::from_rgb(0x5a, 0x6f, 0x4b)
    } else if resp.hovered() {
        ACCENT_HOVER
    } else {
        ACCENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), font_semibold(font_size), ACCENT_INK);
    let gap = 8.0;
    let content_w = icon_size + gap + galley.size().x;
    let content_left = rect.center().x - content_w * 0.5;
    let icon_rect = Rect::from_center_size(
        Pos2::new(content_left + icon_size * 0.5, rect.center().y),
        Vec2::splat(icon_size),
    );
    draw_icon(ui.painter(), icon_rect, icon, ACCENT_INK);
    ui.painter().galley(
        Pos2::new(
            content_left + icon_size + gap,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        ACCENT_INK,
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

#[allow(clippy::too_many_arguments)]
fn draw_image_badge(
    painter: egui::Painter,
    anchor: Pos2,
    align_right: bool,
    letter: &str,
    label: &str,
    max_width: f32,
    chip_bg: Color32,
    chip_text: Color32,
) {
    let max_text_w = (max_width - 44.0).max(40.0);
    let galley = layout_truncated(
        &painter,
        label,
        font_regular(11.0),
        TEXT_PRIMARY,
        max_text_w,
    );
    let badge_w = 5.0 + 21.0 + 8.0 + galley.size().x + 10.0;
    let badge_h = 30.0;
    let rect = if align_right {
        Rect::from_min_size(
            Pos2::new(anchor.x - badge_w, anchor.y),
            Vec2::new(badge_w, badge_h),
        )
    } else {
        Rect::from_min_size(anchor, Vec2::new(badge_w, badge_h))
    };

    painter.rect(
        rect,
        CornerRadius::same(5),
        BG_BADGE,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
        StrokeKind::Inside,
    );

    let chip_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 5.0, rect.center().y - 10.0),
        Vec2::new(21.0, 20.0),
    );
    painter.rect_filled(chip_rect, CornerRadius::same(3), chip_bg);
    painter.text(
        chip_rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        font_semibold(10.0),
        chip_text,
    );

    painter.galley(
        Pos2::new(
            chip_rect.right() + 8.0,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        TEXT_PRIMARY,
    );
}

fn draw_pane_image_badge(
    painter: egui::Painter,
    pane_rect: Rect,
    letter: &str,
    label: &str,
    chip_bg: Color32,
    chip_text: Color32,
) {
    let pad_x = if pane_rect.width() >= 180.0 {
        10.0
    } else {
        6.0
    };
    let max_w = (pane_rect.width() - pad_x * 2.0).max(24.0);
    let max_text_w = (max_w - 44.0).max(8.0);
    let galley = layout_truncated(
        &painter,
        label,
        font_regular(11.0),
        TEXT_PRIMARY,
        max_text_w,
    );
    let (rect, show_label) = compute_pane_overlay_badge_layout(pane_rect, galley.size().x);

    painter.rect(
        rect,
        CornerRadius::same(5),
        BG_BADGE,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
        StrokeKind::Inside,
    );

    let chip_w = 21.0f32.min((rect.width() - 6.0).max(14.0));
    let chip_left = if show_label {
        rect.left() + 5.0
    } else {
        rect.center().x - chip_w * 0.5
    };
    let chip_rect = Rect::from_min_size(
        Pos2::new(chip_left, rect.center().y - 10.0),
        Vec2::new(chip_w, 20.0),
    );
    painter.rect_filled(chip_rect, CornerRadius::same(3), chip_bg);
    painter.text(
        chip_rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        font_semibold(10.0),
        chip_text,
    );

    if show_label {
        let text_left = chip_rect.right() + 8.0;
        let text_right = (rect.right() - 8.0).max(text_left);
        if text_right > text_left + 1.0 {
            let text_clip = Rect::from_min_max(
                Pos2::new(text_left, rect.top()),
                Pos2::new(text_right, rect.bottom()),
            );
            painter.with_clip_rect(text_clip).galley(
                Pos2::new(text_left, rect.center().y - galley.size().y * 0.5),
                galley,
                TEXT_PRIMARY,
            );
        }
    }
}

fn toolbar_text_button(ui: &mut Ui, label: &str, selected: bool, width: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 29.0), Sense::click());
    let bg = if selected {
        BG_TOOLBAR_SELECTED
    } else if resp.hovered() {
        BG_BUTTON_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let text_color = if selected {
        TEXT_TOOLBAR_SELECTED
    } else if resp.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_TOOLBAR
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font_semibold(10.0),
        text_color,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn toolbar_icon_button(ui: &mut Ui, icon: Icon, icon_size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 29.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), BG_BUTTON_HOVER);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    draw_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
        icon,
        if resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_TOOLBAR_ICON
        },
    );
    resp
}

fn draw_toolbar_separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(7.0, 29.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.center().y - 8.5),
            Pos2::new(rect.center().x, rect.center().y + 8.5),
        ],
        Stroke::new(1.0_f32, SEPARATOR_COLOR),
    );
}

fn primary_button(ui: &mut Ui, label: &str, size: Vec2, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let bg = if !enabled {
        Color32::from_rgb(0x5a, 0x6f, 0x4b)
    } else if resp.hovered() {
        ACCENT_HOVER
    } else {
        ACCENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font_semibold(12.0),
        ACCENT_INK,
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn primary_icon_button(
    ui: &mut Ui,
    icon: Icon,
    icon_size: f32,
    label: &str,
    size: Vec2,
    font_size: f32,
    enabled: bool,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_primary_icon_button(ui, rect, icon, icon_size, label, font_size, enabled)
}

fn secondary_button(ui: &mut Ui, label: &str, size: Vec2, enabled: bool) -> Response {
    secondary_button_styled(ui, label, size, 12.0, enabled)
}

fn secondary_button_styled(
    ui: &mut Ui,
    label: &str,
    size: Vec2,
    font_size: f32,
    enabled: bool,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_secondary_text_button(ui, rect, label, font_size, enabled)
}

fn paint_secondary_text_button(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    font_size: f32,
    enabled: bool,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.allocate_rect(rect, sense);
    let (bg, border, text_color) = if !enabled {
        (BG_BUTTON, BORDER_DEFAULT, TEXT_HINT)
    } else if resp.hovered() {
        (BG_BUTTON_HOVER, BORDER_HOVER, TEXT_PRIMARY)
    } else {
        (BG_BUTTON, BORDER_DEFAULT, TEXT_PRIMARY)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font_semibold(font_size),
        text_color,
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn paint_secondary_icon_button(
    ui: &mut Ui,
    rect: Rect,
    icon: Icon,
    icon_size: f32,
    label: &str,
    font_size: f32,
    enabled: bool,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.allocate_rect(rect, sense);
    let (bg, border, fg) = if !enabled {
        (BG_BUTTON, BORDER_DEFAULT, TEXT_HINT)
    } else if resp.hovered() {
        (BG_BUTTON_HOVER, BORDER_HOVER, TEXT_PRIMARY)
    } else {
        (BG_BUTTON, BORDER_DEFAULT, TEXT_PRIMARY)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    if label.is_empty() {
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
        draw_icon(ui.painter(), icon_rect, icon, fg);
    } else {
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), font_semibold(font_size), fg);
        let gap = 7.0;
        let content_w = icon_size + gap + galley.size().x;
        let content_left = rect.center().x - content_w * 0.5;
        let icon_rect = Rect::from_center_size(
            Pos2::new(content_left + icon_size * 0.5, rect.center().y),
            Vec2::splat(icon_size),
        );
        draw_icon(ui.painter(), icon_rect, icon, fg);
        ui.painter().galley(
            Pos2::new(
                content_left + icon_size + gap,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            fg,
        );
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn secondary_icon_button(
    ui: &mut Ui,
    icon: Icon,
    icon_size: f32,
    label: &str,
    size: Vec2,
    font_size: f32,
    enabled: bool,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_secondary_icon_button(ui, rect, icon, icon_size, label, font_size, enabled)
}

fn icon_close_button(ui: &mut Ui, icon_size: f32, enabled: bool) -> Response {
    icon_close_button_sized(ui, Vec2::splat(30.0), icon_size, enabled)
}

fn icon_close_button_sized(ui: &mut Ui, size: Vec2, icon_size: f32, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), BG_BUTTON_HOVER);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    draw_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
        Icon::Close,
        if enabled && resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_TOOLBAR_ICON
        },
    );
    resp
}

fn inline_text_link(ui: &mut Ui, label: &str, font_size: f32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_regular(font_size), ACCENT);
    let size = galley.size();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size.x, 24.0), Sense::click());
    let text_pos = Pos2::new(rect.left(), rect.center().y - size.y * 0.5);
    ui.painter().galley(text_pos, galley, ACCENT);
    if resp.hovered() {
        ui.painter().line_segment(
            [
                Pos2::new(text_pos.x, text_pos.y + size.y),
                Pos2::new(text_pos.x + size.x, text_pos.y + size.y),
            ],
            Stroke::new(1.0_f32, ACCENT),
        );
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn draw_radio_dot(ui: &mut Ui, selected: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let c = rect.center();
    ui.painter().circle_stroke(
        c,
        7.0,
        Stroke::new(1.5_f32, if selected { ACCENT } else { BORDER_HOVER }),
    );
    if selected {
        ui.painter().circle_filled(c, 3.8, ACCENT);
    }
}

fn alignment_radio_inline(ui: &mut Ui, label: &str, selected: bool, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_regular(12.0), TEXT_LABEL);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0 + galley.size().x, 32.0), sense);
    let c = Pos2::new(rect.left() + 8.0, rect.center().y);
    let ring_col = if selected { ACCENT } else { BORDER_HOVER };
    let ring_col = if enabled {
        ring_col
    } else {
        dim_color_over(ring_col, BG_MODAL, 0.45)
    };
    let dot_col = if enabled {
        ACCENT
    } else {
        dim_color_over(ACCENT, BG_MODAL, 0.45)
    };
    let text_col = if selected { TEXT_PRIMARY } else { TEXT_LABEL };
    let text_col = if enabled {
        text_col
    } else {
        dim_color_over(text_col, BG_MODAL, 0.45)
    };
    ui.painter()
        .circle_stroke(c, 7.0, Stroke::new(1.5_f32, ring_col));
    if selected {
        ui.painter().circle_filled(c, 3.8, dot_col);
    }
    ui.painter().text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font_regular(12.0),
        text_col,
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn labeled_input(ui: &mut Ui, label: &str, value: &mut String, hint: &str, max_chars: usize) {
    ui.label(
        RichText::new(label)
            .font(font_semibold(12.0))
            .color(TEXT_LABEL),
    );
    ui.add_space(7.0);
    // Exact CSS `input { border: 1px solid #383c45; background: #111318; border-radius: 5px; padding: 9px 10px; font-size: 13px; }`
    let mut edit = egui::TextEdit::singleline(value)
        .font(font_regular(13.0))
        .text_color(TEXT_PRIMARY)
        .background_color(BG_INPUT)
        .margin(Margin::symmetric(10, 9))
        .min_size(Vec2::new(0.0, 36.0))
        .vertical_align(Align::Center)
        .char_limit(max_chars)
        .desired_width(f32::INFINITY);
    if !hint.is_empty() {
        edit = edit.hint_text(RichText::new(hint).color(TEXT_PLACEHOLDER));
    }
    ui.add(edit);
}

fn labeled_multiline(ui: &mut Ui, label: &str, value: &mut String, max_chars: usize) {
    ui.label(
        RichText::new(label)
            .font(font_semibold(12.0))
            .color(TEXT_LABEL),
    );
    ui.add_space(7.0);
    // Exact CSS `textarea { border: 1px solid #383c45; background: #111318; border-radius: 5px; padding: 9px 10px; font-size: 13px; }` with rows=3
    ui.add(
        egui::TextEdit::multiline(value)
            .font(font_regular(13.0))
            .text_color(TEXT_PRIMARY)
            .background_color(BG_INPUT)
            .margin(Margin::symmetric(10, 9))
            .min_size(Vec2::new(0.0, 76.0))
            .char_limit(max_chars)
            .desired_rows(3)
            .desired_width(f32::INFINITY),
    );
}

fn format_thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// Computes the galley origin so uppercase badge/chip text is optically centered both
/// horizontally (using its own glyph `mesh_bounds`) and vertically (using a shared cap-height
/// `cap_center_y` so every chip in a row shares the exact same baseline).
pub fn compute_optical_chip_text_pos(rect: Rect, galley: &egui::Galley, cap_center_y: f32) -> Pos2 {
    let ink_center_x = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds.center().x
    } else {
        galley.size().x * 0.5
    };
    Pos2::new(
        rect.center().x - ink_center_x,
        rect.center().y - cap_center_y,
    )
}

/// Computes tooltip outer dimensions snugly wrapping the galley's rendered glyph `mesh_bounds`
/// with symmetric horizontal and vertical padding so fonts with asymmetric line boxes (e.g.
/// Segoe UI on Windows) still produce visually balanced top/bottom padding.
pub fn compute_centered_tooltip_size(galley: &egui::Galley, pad_x: f32, pad_y: f32) -> Vec2 {
    let ink_size = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds.size()
    } else {
        galley.size()
    };
    Vec2::new(
        (ink_size.x + pad_x * 2.0).ceil(),
        (ink_size.y + pad_y * 2.0).ceil(),
    )
}

/// Computes the galley origin that centers the rendered glyph `mesh_bounds` both horizontally
/// and vertically inside `rect`.
pub fn compute_centered_tooltip_text_pos(rect: Rect, galley: &egui::Galley) -> Pos2 {
    let ink_center = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds.center()
    } else {
        galley.size().to_pos2() * 0.5
    };
    Pos2::new(
        rect.center().x - ink_center.x,
        rect.center().y - ink_center.y,
    )
}

/// Shows a dark, rounded hover tooltip whose text ink is optically centered vertically and
/// horizontally inside symmetric padding.
fn hover_tooltip(resp: Response, text: impl Into<String>) -> Response {
    let text = text.into();
    let mut tooltip = egui::Tooltip::for_enabled(&resp);
    tooltip.popup = tooltip.popup.frame(Frame::new());
    tooltip.show(|ui| {
        let max_w = ui.spacing().tooltip_width;
        let pad_x = 9.0_f32;
        let pad_y = 6.0_f32;
        let wrap_w = (max_w - pad_x * 2.0).max(40.0);
        let text_color = ui
            .style()
            .visuals
            .override_text_color
            .unwrap_or(TEXT_PRIMARY);
        let galley = ui
            .painter()
            .layout(text, font_regular(12.0), text_color, wrap_w);
        let box_size = compute_centered_tooltip_size(&galley, pad_x, pad_y);
        let style = ui.style().clone();
        Frame::new()
            .fill(style.visuals.window_fill())
            .stroke(style.visuals.window_stroke())
            .corner_radius(style.visuals.menu_corner_radius)
            .shadow(style.visuals.popup_shadow)
            .show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(box_size, Sense::hover());
                let text_pos = compute_centered_tooltip_text_pos(rect, &galley);
                ui.painter().galley(text_pos, galley, text_color);
            });
    });
    resp
}

trait ResponseTooltipExt {
    fn on_hover_tooltip(self, text: impl Into<String>) -> Self;
}

impl ResponseTooltipExt for Response {
    fn on_hover_tooltip(self, text: impl Into<String>) -> Self {
        hover_tooltip(self, text)
    }
}
