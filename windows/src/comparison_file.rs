use crate::model::{
    default_label_from_name, sanitize_text, AlignmentMode, CompareMode, ComparisonMetadata,
    ImageEntry, ImageFormatKind, ImageMetadata, MAX_IMAGES, MAX_LABEL_CHARS, MAX_SIDE_PANES,
    MIN_SIDE_PANES,
};
use crate::state::{normalize_side_slots, ComparisonState};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const COMPARISON_FILE_FORMAT: &str = "upscale-compare-comparison";
pub const COMPARISON_FILE_VERSION: u32 = 1;
pub const MAX_COMPARISON_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_EXPORT_FILENAME: &str = "upscale-compare-comparison.json";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExportedComparisonDetails {
    #[serde(default)]
    pub game: String,
    #[serde(default)]
    pub gpu: String,
    #[serde(default)]
    pub settings: String,
    #[serde(default)]
    pub description: String,
}

impl From<&ComparisonMetadata> for ExportedComparisonDetails {
    fn from(meta: &ComparisonMetadata) -> Self {
        Self {
            game: meta.game.clone(),
            gpu: meta.gpu.clone(),
            settings: meta.settings.clone(),
            description: meta.description.clone(),
        }
    }
}

impl ExportedComparisonDetails {
    pub fn into_sanitized_metadata(self) -> ComparisonMetadata {
        ComparisonMetadata {
            game: sanitize_text(&self.game, 120),
            gpu: sanitize_text(&self.gpu, 160),
            settings: sanitize_text(&self.settings, 2000),
            description: sanitize_text(&self.description, 2000),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExportedImageDetails {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub game: String,
    #[serde(default)]
    pub technology: String,
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub preset: String,
    #[serde(default)]
    pub rendering_resolution: String,
}

impl From<&ImageMetadata> for ExportedImageDetails {
    fn from(meta: &ImageMetadata) -> Self {
        Self {
            game: meta.game.clone(),
            technology: meta.technology.clone(),
            input: meta.input.clone(),
            preset: meta.preset.clone(),
            rendering_resolution: meta.rendering_resolution.clone(),
        }
    }
}

impl ExportedImageDetails {
    pub fn into_sanitized_metadata(self) -> ImageMetadata {
        ImageMetadata {
            game: sanitize_text(&self.game, 120),
            technology: sanitize_text(&self.technology, 80),
            input: sanitize_text(&self.input, 80),
            preset: sanitize_text(&self.preset, 80),
            rendering_resolution: sanitize_text(&self.rendering_resolution, 80),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedImage {
    pub path: PathBuf,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub details: ExportedImageDetails,
}

fn default_pane_count() -> usize {
    0
}

fn default_divider() -> f64 {
    0.5
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportedComparisonState {
    #[serde(default)]
    pub mode: CompareMode,
    #[serde(default = "default_pane_count")]
    pub pane_count: usize,
    #[serde(default)]
    pub slots: Vec<usize>,
    #[serde(default)]
    pub alignment: AlignmentMode,
    #[serde(default = "default_divider")]
    pub divider: f64,
}

impl Default for ExportedComparisonState {
    fn default() -> Self {
        Self {
            mode: CompareMode::Split,
            pane_count: MIN_SIDE_PANES,
            slots: Vec::new(),
            alignment: AlignmentMode::Original,
            divider: 0.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComparisonFile {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub details: ExportedComparisonDetails,
    pub images: Vec<ExportedImage>,
    #[serde(default)]
    pub state: ExportedComparisonState,
}

impl ComparisonFile {
    /// Captures the active comparison setup (without embedding any image bytes).
    pub fn from_state(state: &ComparisonState) -> Result<Self, String> {
        if state.images.is_empty() {
            return Err("Load at least one image before exporting.".to_string());
        }
        if state.images.len() > MAX_IMAGES {
            return Err(format!("Cannot export more than {MAX_IMAGES} images."));
        }

        let images: Vec<ExportedImage> = state
            .images
            .iter()
            .map(|entry| ExportedImage {
                path: entry.path.clone(),
                label: entry.label.clone(),
                details: ExportedImageDetails::from(&entry.metadata),
            })
            .collect();

        let (pane_count, slots) = if state.images.len() == 1 {
            (1, vec![0])
        } else {
            let mut normalized = state.config.clone();
            normalize_side_slots(&mut normalized, state.images.len());
            let mut slot_order = Vec::with_capacity(normalized.side_panes);
            slot_order.push(normalized.selected[0]);
            slot_order.push(normalized.selected[1]);
            slot_order.extend(normalized.extra_selected.iter().copied());
            (normalized.side_panes, slot_order)
        };

        let divider = if state.config.divider.is_finite() {
            state.config.divider.clamp(0.0, 1.0)
        } else {
            0.5
        };

        Ok(Self {
            format: COMPARISON_FILE_FORMAT.to_string(),
            version: COMPARISON_FILE_VERSION,
            details: ExportedComparisonDetails::from(&state.metadata),
            images,
            state: ExportedComparisonState {
                mode: state.config.mode,
                pane_count,
                slots,
                alignment: state.active_alignment(),
                divider,
            },
        })
    }

    /// Builds placeholder `ImageEntry` items (in exact exported order) with freshly generated
    /// unique IDs so background decoding preserves custom labels, per-image metadata, and exact
    /// slot remapping if some referenced files are missing on disk.
    pub fn build_import_plan<'a>(
        &self,
        existing_ids: impl IntoIterator<Item = &'a str>,
    ) -> Vec<ImageEntry> {
        let mut reserved: HashSet<String> = existing_ids.into_iter().map(str::to_string).collect();
        for id in &reserved {
            crate::loader::advance_image_id_past(id);
        }

        self.images
            .iter()
            .map(|item| {
                let id =
                    crate::loader::generate_unique_image_id(reserved.iter().map(String::as_str));
                reserved.insert(id.clone());

                let file_name = item
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Screenshot")
                    .to_string();

                let cleaned_label = sanitize_text(&item.label, MAX_LABEL_CHARS);
                let label = if cleaned_label.is_empty() {
                    default_label_from_name(&file_name)
                } else {
                    cleaned_label
                };

                ImageEntry {
                    id,
                    path: item.path.clone(),
                    name: file_name,
                    label,
                    width: 0,
                    height: 0,
                    file_size: 0,
                    format: ImageFormatKind::Png,
                    metadata: item.details.clone().into_sanitized_metadata(),
                }
            })
            .collect()
    }
}

/// Returns `true` when `path` has a `.json` extension (case-insensitive).
pub fn is_comparison_json_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
}

/// Formats the default `.json` export filename as `uc-export-DD-MM-YY_SS-MM-HH.json`.
pub fn format_export_filename(
    day: u16,
    month: u16,
    year_full: u16,
    second: u16,
    minute: u16,
    hour: u16,
) -> String {
    let year_2d = year_full % 100;
    format!("uc-export-{day:02}-{month:02}-{year_2d:02}_{second:02}-{minute:02}-{hour:02}.json")
}

#[cfg(windows)]
fn local_date_time_parts() -> (u16, u16, u16, u16, u16, u16) {
    #[repr(C)]
    struct SystemTime {
        w_year: u16,
        w_month: u16,
        w_day_of_week: u16,
        w_day: u16,
        w_hour: u16,
        w_minute: u16,
        w_second: u16,
        w_milliseconds: u16,
    }
    extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTime);
    }
    let mut st = SystemTime {
        w_year: 0,
        w_month: 0,
        w_day_of_week: 0,
        w_day: 0,
        w_hour: 0,
        w_minute: 0,
        w_second: 0,
        w_milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut st);
    }
    (
        st.w_day,
        st.w_month,
        st.w_year,
        st.w_second,
        st.w_minute,
        st.w_hour,
    )
}

#[cfg(not(windows))]
fn local_date_time_parts() -> (u16, u16, u16, u16, u16, u16) {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: i64,
        tm_zone: *const i8,
    }
    extern "C" {
        fn time(t: *mut i64) -> i64;
        fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
    }
    let mut now = 0i64;
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 1,
        tm_mon: 0,
        tm_year: 100,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: -1,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    unsafe {
        time(&mut now);
        localtime_r(&now, &mut tm);
    }
    (
        tm.tm_mday.clamp(1, 31) as u16,
        (tm.tm_mon + 1).clamp(1, 12) as u16,
        (tm.tm_year + 1900).max(0) as u16,
        tm.tm_sec.clamp(0, 59) as u16,
        tm.tm_min.clamp(0, 59) as u16,
        tm.tm_hour.clamp(0, 23) as u16,
    )
}

/// Returns the default `.json` filename for the Save dialog: `uc-export-DD-MM-YY_SS-MM-HH.json`
/// using the current local date and time.
pub fn default_export_filename() -> String {
    let (day, month, year, second, minute, hour) = local_date_time_parts();
    format_export_filename(day, month, year, second, minute, hour)
}

/// Parses and validates an exported comparison JSON document.
/// Resolves relative image paths against `base_dir` (the `.json` file's parent directory) when provided.
pub fn parse_comparison_file_str(
    raw_text: &str,
    base_dir: Option<&Path>,
) -> Result<ComparisonFile, String> {
    let text = raw_text.strip_prefix('\u{feff}').unwrap_or(raw_text);
    let mut file: ComparisonFile = serde_json::from_str(text)
        .map_err(|err| format!("Invalid comparison file: could not parse JSON ({err})."))?;

    if file.format != COMPARISON_FILE_FORMAT {
        return Err(
            "Invalid comparison file: this JSON file is not an Upscale Compare export.".to_string(),
        );
    }
    if file.version != COMPARISON_FILE_VERSION {
        return Err(format!(
            "Unsupported comparison file version {}. Update Upscale Compare to open this file.",
            file.version
        ));
    }
    if file.images.is_empty() {
        return Err("Invalid comparison file: no images listed.".to_string());
    }
    if file.images.len() > MAX_IMAGES {
        return Err(format!(
            "Invalid comparison file: contains {} images (maximum is {MAX_IMAGES}).",
            file.images.len()
        ));
    }

    for (idx, image) in file.images.iter_mut().enumerate() {
        let path_str = image.path.to_string_lossy();
        if path_str.trim().is_empty() {
            return Err(format!(
                "Invalid comparison file: image #{} has an empty file path.",
                idx + 1
            ));
        }
        if image.path.is_relative() {
            if let Some(dir) = base_dir.filter(|d| !d.as_os_str().is_empty()) {
                image.path = dir.join(&image.path);
            }
        }
        image.label = sanitize_text(&image.label, MAX_LABEL_CHARS);
        image.details =
            ExportedImageDetails::from(&image.details.clone().into_sanitized_metadata());
    }

    file.details = ExportedComparisonDetails::from(&file.details.clone().into_sanitized_metadata());

    if !file.state.divider.is_finite() {
        file.state.divider = 0.5;
    } else {
        file.state.divider = file.state.divider.clamp(0.0, 1.0);
    }

    if file.images.len() == 1 {
        file.state.pane_count = 1;
        file.state.slots = vec![0];
    } else {
        let max_panes = file.images.len().min(MAX_SIDE_PANES);
        let requested = if file.state.pane_count == 0 {
            file.state.slots.len()
        } else {
            file.state.pane_count
        };
        file.state.pane_count = requested.clamp(MIN_SIDE_PANES, max_panes);
    }

    Ok(file)
}

/// Reads and validates a comparison `.json` file from disk.
pub fn load_comparison_file(path: &Path) -> Result<ComparisonFile, String> {
    let meta = std::fs::metadata(path)
        .map_err(|err| format!("Could not open comparison file ({err})."))?;
    if !meta.is_file() {
        return Err("Selected comparison path is not a readable file.".to_string());
    }
    if meta.len() > MAX_COMPARISON_FILE_BYTES {
        return Err("Comparison file is too large to be a valid comparison setup.".to_string());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("Could not read comparison file ({err})."))?;
    parse_comparison_file_str(&text, path.parent())
}

/// Writes a `ComparisonFile` as formatted UTF-8 JSON using atomic temp-file replacement.
pub fn save_comparison_file(path: &Path, file: &ComparisonFile) -> Result<(), String> {
    if file.images.is_empty() {
        return Err("Load at least one image before exporting.".to_string());
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("Could not create export directory ({err})."))?;
    }
    let mut json = serde_json::to_string_pretty(file)
        .map_err(|err| format!("Could not serialize comparison ({err})."))?;
    json.push('\n');

    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("comparison.json"));
    tmp_name.push(".tmp");
    let tmp_path = path.with_file_name(tmp_name);

    std::fs::write(&tmp_path, json.as_bytes())
        .map_err(|err| format!("Could not write comparison file ({err})."))?;

    if std::fs::rename(&tmp_path, path).is_err() {
        let _ = std::fs::remove_file(path);
        if let Err(err) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("Could not save comparison file ({err})."));
        }
    }
    Ok(())
}

/// Formats a concise display name for a missing or unreadable path in import error messages.
fn display_failed_path(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| path.display().to_string())
}

/// Formats a user-facing error when none of the images referenced by an imported comparison could be loaded.
pub fn format_import_all_failed_message(failures: &[(PathBuf, String)]) -> String {
    match failures.len() {
        0 => "Could not import comparison: no images could be loaded.".to_string(),
        1 => {
            let name = display_failed_path(&failures[0].0);
            format!(
                "Could not import comparison: \"{name}\" could not be opened (file may be missing or moved)."
            )
        }
        n => {
            let first = display_failed_path(&failures[0].0);
            format!(
                "Could not import comparison: none of the {n} referenced images could be opened (including \"{first}\"). Files may have been moved or deleted."
            )
        }
    }
}

/// Formats a user-facing warning when some images in an imported comparison were missing or unreadable.
pub fn format_partial_import_warning(
    loaded: usize,
    total: usize,
    failures: &[(PathBuf, String)],
) -> String {
    let names: Vec<String> = failures
        .iter()
        .take(3)
        .map(|(p, _)| display_failed_path(p))
        .collect();
    let list = if failures.len() > 3 {
        format!("{}, +{} more", names.join(", "), failures.len() - 3)
    } else {
        names.join(", ")
    };
    format!("Imported {loaded} of {total} images. Missing or unreadable: {list}.")
}
