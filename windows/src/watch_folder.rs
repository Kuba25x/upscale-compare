use crate::loader::detect_image_format;
use crate::model::sanitize_text;
use crate::optiscaler::{
    infer_game_title_from_game_path, resolve_latest_optiscaler_log, OptiScalerDirReader,
    OptiScalerState, DEFAULT_EVAL_STALE_TIMEOUT,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// Supported screenshot file extensions monitored by Watch Folder (case-insensitive).
pub const WATCH_SUPPORTED_EXTENSIONS: [&str; 12] = [
    "png", "jpg", "jpeg", "webp", "bmp", "avif", "jxl", "jxr", "heic", "heif", "tif", "tiff",
];

/// Current schema version for `watch_folders.json` in `%APPDATA%\UpscaleCompare`.
pub const WATCH_CONFIG_VERSION: u32 = 1;

/// Upper bound on persisted watch entries to guard against malformed config files.
pub const MAX_WATCH_ENTRIES: usize = 64;

static NEXT_WATCH_ENTRY_ID: AtomicU64 = AtomicU64::new(1);

fn next_watch_entry_id() -> String {
    let n = NEXT_WATCH_ENTRY_ID.fetch_add(1, Ordering::Relaxed);
    format!("watch-{n}")
}

fn advance_watch_entry_id_past(id: &str) {
    if let Some(num_str) = id.strip_prefix("watch-") {
        if let Ok(n) = num_str.parse::<u64>() {
            NEXT_WATCH_ENTRY_ID.fetch_max(n.saturating_add(1), Ordering::Relaxed);
        }
    }
}

fn default_watch_entry_enabled() -> bool {
    true
}

/// A single persistent Watch Folder configuration entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchEntry {
    #[serde(default = "next_watch_entry_id")]
    pub id: String,
    #[serde(default = "default_watch_entry_enabled")]
    pub enabled: bool,
    pub screenshot_folder: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optiscaler_folder: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_game_title: String,
}

impl WatchEntry {
    pub fn new(
        screenshot_folder: PathBuf,
        optiscaler_folder: Option<PathBuf>,
        custom_game_title: impl Into<String>,
    ) -> Self {
        Self {
            id: next_watch_entry_id(),
            enabled: true,
            screenshot_folder,
            optiscaler_folder: optiscaler_folder.filter(|p| !p.as_os_str().is_empty()),
            custom_game_title: sanitize_text(&custom_game_title.into(), 120),
        }
    }

    pub fn sanitized(mut self) -> Self {
        if self.id.trim().is_empty() {
            self.id = next_watch_entry_id();
        }
        self.optiscaler_folder = self.optiscaler_folder.filter(|p| !p.as_os_str().is_empty());
        self.custom_game_title = sanitize_text(&self.custom_game_title, 120);
        self
    }

    /// Concise human-readable title for the entry card header.
    pub fn display_title(&self) -> String {
        let custom = self.custom_game_title.trim();
        if !custom.is_empty() {
            return custom.to_string();
        }
        if let Some(inferred) = self
            .optiscaler_folder
            .as_deref()
            .and_then(|p| infer_game_title_from_game_path(&p.to_string_lossy()))
        {
            return inferred;
        }
        self.screenshot_folder
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| self.screenshot_folder.to_string_lossy().into_owned())
    }
}

/// Persisted on-disk Watch Folder configuration (`%APPDATA%\UpscaleCompare\watch_folders.json`
/// on Windows, `$XDG_CONFIG_HOME/upscale-compare/watch_folders.json` or
/// `~/.config/upscale-compare/watch_folders.json` on Linux).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWatchConfig {
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<WatchEntry>,
}

/// Returns the standard per-user config path for Watch Folder entries
/// (`%APPDATA%\UpscaleCompare\watch_folders.json` on Windows,
/// `$XDG_CONFIG_HOME/upscale-compare/watch_folders.json` or
/// `~/.config/upscale-compare/watch_folders.json` on Linux).
pub fn default_watch_config_path() -> Option<PathBuf> {
    Some(crate::app_config_dir()?.join("watch_folders.json"))
}

/// Loads saved Watch Folder entries from `path`. Returns `Ok(Vec::new())` if the file does not
/// exist yet; returns `Err` on unreadable or malformed JSON.
pub fn load_watch_config_from(path: &Path) -> Result<Vec<WatchEntry>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("Could not read watch folder config: {err}"))?;
    let saved: SavedWatchConfig = serde_json::from_str(&text)
        .map_err(|err| format!("Watch folder config could not be parsed: {err}"))?;
    if saved.version != WATCH_CONFIG_VERSION {
        return Ok(Vec::new());
    }
    let mut seen_ids = HashSet::new();
    let mut entries = Vec::new();
    for entry in saved.entries.into_iter().take(MAX_WATCH_ENTRIES) {
        if entry.screenshot_folder.as_os_str().is_empty() {
            continue;
        }
        let mut clean = entry.sanitized();
        if !seen_ids.insert(clean.id.clone()) {
            clean.id = next_watch_entry_id();
            seen_ids.insert(clean.id.clone());
        } else {
            advance_watch_entry_id_past(&clean.id);
        }
        entries.push(clean);
    }
    Ok(entries)
}

/// Loads saved Watch Folder entries gracefully, returning an empty list if the file is missing,
/// unreadable, or corrupt.
pub fn load_watch_config_or_default(path: &Path) -> Vec<WatchEntry> {
    load_watch_config_from(path).unwrap_or_default()
}

/// Atomically persists Watch Folder entries to `path` (creating parent directories as needed).
/// Never writes next to the executable or to the Windows registry.
pub fn save_watch_config_to(path: &Path, entries: &[WatchEntry]) -> Result<(), String> {
    let cleaned: Vec<WatchEntry> = entries
        .iter()
        .filter(|e| !e.screenshot_folder.as_os_str().is_empty())
        .take(MAX_WATCH_ENTRIES)
        .cloned()
        .map(WatchEntry::sanitized)
        .collect();

    if cleaned.is_empty() && !path.exists() {
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("Could not create watch config directory: {err}"))?;
    }

    let payload = SavedWatchConfig {
        version: WATCH_CONFIG_VERSION,
        entries: cleaned,
    };
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|err| format!("Could not serialize watch folder config: {err}"))?;

    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, json.as_bytes())
        .map_err(|err| format!("Could not write temporary watch config file: {err}"))?;

    if std::fs::rename(&tmp_path, path).is_err() {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp_path, path)
            .map_err(|err| format!("Could not commit watch config file: {err}"))?;
    }
    Ok(())
}

/// Returns `true` when `path` has a supported screenshot image extension (case-insensitive),
/// including built-in formats and any extra Windows WIC system-codec extensions.
pub fn is_supported_watch_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(crate::wic::is_supported_image_extension)
}

/// Splits a path into normalized lowercase segments (handling both `\` and `/` separators) for
/// cross-platform case-insensitive prefix matching and deduplication.
fn normalized_path_segments(path: &Path) -> Vec<String> {
    path.to_string_lossy()
        .trim()
        .trim_matches('"')
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .map(|s| s.to_ascii_lowercase())
        .collect()
}

fn normalized_path_key(path: &Path) -> String {
    normalized_path_segments(path).join("/")
}

/// Returns the specificity score (number of normalized path segments in `entry_folder`) if
/// `screenshot_path` is covered by `entry_folder` — either directly inside `entry_folder`
/// (`<entry>/<file>`) or inside an immediate child subfolder (`<entry>/<subdir>/<file>`).
pub fn watch_entry_specificity(entry_folder: &Path, screenshot_path: &Path) -> Option<usize> {
    let entry_segs = normalized_path_segments(entry_folder);
    let shot_segs = normalized_path_segments(screenshot_path);
    if entry_segs.is_empty() || shot_segs.len() <= entry_segs.len() {
        return None;
    }
    let remaining = shot_segs.len() - entry_segs.len();
    if remaining != 1 && remaining != 2 {
        return None;
    }
    if shot_segs[..entry_segs.len()] == entry_segs[..] {
        Some(entry_segs.len())
    } else {
        None
    }
}

fn optiscaler_log_mtime(optiscaler_folder: Option<&Path>) -> Option<SystemTime> {
    let folder = optiscaler_folder?;
    let log_path = resolve_latest_optiscaler_log(folder)?;
    std::fs::metadata(&log_path).ok()?.modified().ok()
}

/// Selects the best matching enabled [`WatchEntry`] for `screenshot_path`:
/// 1. Highest path specificity (e.g., `D:\Wideo\NVIDIA\The Witcher 3` beats `D:\Wideo\NVIDIA`).
/// 2. If multiple enabled entries share the exact same screenshot folder, prefers the one whose
///    latest `OptiScaler*.log` was most recently modified (then an entry with an OptiScaler folder
///    configured, then earlier entry order).
pub fn select_best_watch_entry_index(
    entries: &[WatchEntry],
    screenshot_path: &Path,
) -> Option<usize> {
    let mut matching: Vec<(usize, usize)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.enabled)
        .filter_map(|(idx, e)| {
            watch_entry_specificity(&e.screenshot_folder, screenshot_path).map(|spec| (idx, spec))
        })
        .collect();

    if matching.is_empty() {
        return None;
    }
    let max_spec = matching.iter().map(|&(_, spec)| spec).max().unwrap_or(0);
    matching.retain(|&(_, spec)| spec == max_spec);

    if matching.len() == 1 {
        return Some(matching[0].0);
    }

    // Shared screenshot folder tie-breaker: prefer the entry with the most recently modified
    // `OptiScaler*.log` (followed by entries that have an OptiScaler folder configured).
    let mut best_idx = matching[0].0;
    let mut best_key = (
        optiscaler_log_mtime(entries[best_idx].optiscaler_folder.as_deref()),
        entries[best_idx].optiscaler_folder.is_some(),
    );

    for &(idx, _) in &matching[1..] {
        let key = (
            optiscaler_log_mtime(entries[idx].optiscaler_folder.as_deref()),
            entries[idx].optiscaler_folder.is_some(),
        );
        if key > best_key {
            best_idx = idx;
            best_key = key;
        }
    }

    Some(best_idx)
}

/// Extracts a sanitized game title when `file_path` lives inside an immediate subfolder of
/// `watch_root` (e.g., `D:\Wideo\NVIDIA\Cyberpunk 2077\shot.png` -> `Some("Cyberpunk 2077")`).
/// Returns `None` when `file_path` is directly inside `watch_root` or outside it.
pub fn game_title_from_watch_path(watch_root: &Path, file_path: &Path) -> Option<String> {
    if let Ok(rel) = file_path.strip_prefix(watch_root) {
        let mut comps = rel.components();
        let first = comps.next()?;
        let second = comps.next()?;
        // Only immediate subfolders (`<root>/<Game>/<file>`), not root files or deeper paths.
        if comps.next().is_some() {
            return None;
        }
        let (Component::Normal(subdir), Component::Normal(_)) = (first, second) else {
            return None;
        };
        let title = sanitize_text(&subdir.to_string_lossy(), 120);
        return if title.is_empty() { None } else { Some(title) };
    }

    // Fallback for mixed path separators / casing on Windows (e.g. `\` vs `/`).
    let root_segs = normalized_path_segments(watch_root);
    let file_raw = file_path.to_string_lossy();
    let raw_file_segs: Vec<&str> = file_raw
        .trim()
        .trim_matches('"')
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if root_segs.is_empty() || raw_file_segs.len() != root_segs.len() + 2 {
        return None;
    }
    let prefix_matches = raw_file_segs[..root_segs.len()]
        .iter()
        .zip(root_segs.iter())
        .all(|(a, b)| a.eq_ignore_ascii_case(b));
    if !prefix_matches {
        return None;
    }
    let title = sanitize_text(raw_file_segs[root_segs.len()], 120);
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

fn game_title_from_known_screenshot_folder(watch_root: &Path) -> Option<String> {
    let raw = watch_root.to_string_lossy();
    let segments: Vec<&str> = raw
        .trim()
        .trim_matches('"')
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .collect();
    if segments.len() < 2 {
        return None;
    }
    let parent_lower = segments[segments.len() - 2].to_ascii_lowercase();
    let is_known_capture_root = matches!(
        parent_lower.as_str(),
        "nvidia"
            | "geforce experience"
            | "amd"
            | "radeon relive"
            | "specialk"
            | "special k"
            | "reshade"
            | "mangohud"
            | "gamescope"
            | "captures"
            | "screenshots"
    );
    if !is_known_capture_root {
        return None;
    }
    infer_game_title_from_game_path(segments[segments.len() - 1])
}

/// Resolves the auto-detected `Game title` for a Watch Folder screenshot using strict precedence:
/// 1. Immediate per-game subfolder under `watch_root` (highest priority for multi-game roots).
/// 2. OptiScaler-derived game title from `OptiScaler.log` (`Game Name:` or `Setting DllPath to`).
/// 3. Clean game-title inference from `optiscaler_folder` when no log line was available.
/// 4. Selected `watch_root` folder name when its parent is a known capture root (e.g., `NVIDIA\<Game>`).
pub fn resolve_watch_game_title(
    watch_root: &Path,
    screenshot_path: &Path,
    optiscaler: Option<&OptiScalerState>,
    optiscaler_folder: Option<&Path>,
) -> Option<String> {
    if let Some(subfolder_game) = game_title_from_watch_path(watch_root, screenshot_path) {
        return Some(subfolder_game);
    }
    if let Some(log_game) = optiscaler.and_then(|s| s.game_name.clone()) {
        return Some(log_game);
    }
    if let Some(opti_path_game) = optiscaler_folder
        .and_then(|folder| infer_game_title_from_game_path(&folder.to_string_lossy()))
    {
        return Some(opti_path_game);
    }
    game_title_from_known_screenshot_folder(watch_root)
}

/// Resolves the `Game title` for a screenshot matched to `entry`:
/// 1. Entry's optional `custom_game_title` (if non-empty, highest priority).
/// 2. Per-game subfolder under `entry.screenshot_folder`.
/// 3. OptiScaler log / OptiScaler folder / known capture-root fallback.
pub fn resolve_watch_entry_game_title(
    entry: &WatchEntry,
    screenshot_path: &Path,
    optiscaler: Option<&OptiScalerState>,
) -> Option<String> {
    let custom = sanitize_text(&entry.custom_game_title, 120);
    if !custom.is_empty() {
        return Some(custom);
    }
    resolve_watch_game_title(
        &entry.screenshot_folder,
        screenshot_path,
        optiscaler,
        entry.optiscaler_folder.as_deref(),
    )
}

/// Configuration for a Watch Folder session (supports 1 or many simultaneous entries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchConfig {
    pub entries: Vec<WatchEntry>,
    pub poll_interval: Duration,
    /// Minimum consecutive stable polls (unchanged file size & modified time) before reading.
    pub stable_polls_required: u32,
    /// Maximum time to wait for a newly appearing file to finish writing before giving up.
    pub write_timeout: Duration,
    /// Inactivity window for `LogLevel=1` OptiScaler evaluate-recency checks.
    pub optiscaler_eval_stale_timeout: Duration,
}

impl WatchConfig {
    /// Convenience constructor for a single enabled watch folder entry.
    pub fn new(folder: PathBuf, optiscaler_folder: Option<PathBuf>) -> Self {
        Self::from_entries(vec![WatchEntry::new(folder, optiscaler_folder, "")])
    }

    /// Constructor for watching multiple saved entries simultaneously.
    pub fn from_entries(entries: Vec<WatchEntry>) -> Self {
        Self {
            entries,
            poll_interval: Duration::from_millis(250),
            stable_polls_required: 2,
            write_timeout: Duration::from_secs(30),
            optiscaler_eval_stale_timeout: DEFAULT_EVAL_STALE_TIMEOUT,
        }
    }
}

/// Events emitted from the background folder watcher to the UI thread.
#[derive(Debug, Clone)]
pub enum WatchEvent {
    NewScreenshot {
        path: PathBuf,
        optiscaler: Option<OptiScalerState>,
        /// Resolved game title (custom entry title > subfolder > OptiScaler log/path).
        detected_game: Option<String>,
    },
    Error(String),
}

struct PendingFile {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    first_seen: Instant,
    stable_polls: u32,
}

/// Pure-Rust, read-only background folder watcher using `std::fs::read_dir` polling and
/// write-completion stabilization. Monitors all enabled entries simultaneously using zero Win32
/// hooks, zero screen-capture APIs, and never writes to watched directories or `OptiScaler*.log`.
pub struct FolderWatcher {
    stop_tx: Option<Sender<()>>,
    event_rx: Receiver<WatchEvent>,
    thread: Option<JoinHandle<()>>,
    config: WatchConfig,
    active_entry_count: usize,
}

impl FolderWatcher {
    /// Starts watching all enabled entries in `config.entries` on a background thread.
    /// Captures a baseline snapshot of existing files synchronously so only screenshots created
    /// *after* watching starts are imported.
    pub fn start(config: WatchConfig, repaint: impl Fn() + Send + 'static) -> Result<Self, String> {
        let active_entries: Vec<WatchEntry> = config
            .entries
            .iter()
            .filter(|e| e.enabled && !e.screenshot_folder.as_os_str().is_empty())
            .cloned()
            .map(WatchEntry::sanitized)
            .collect();

        if active_entries.is_empty() {
            return Err("Enable at least one watch folder entry first.".to_string());
        }

        // Deduplicate scanned screenshot directories while validating every enabled entry.
        let mut scan_folders: Vec<PathBuf> = Vec::new();
        let mut seen_folder_keys: HashSet<String> = HashSet::new();
        for entry in &active_entries {
            let meta = std::fs::metadata(&entry.screenshot_folder).map_err(|err| {
                format!(
                    "Cannot watch folder {}: {err}",
                    entry.screenshot_folder.to_string_lossy()
                )
            })?;
            if !meta.is_dir() {
                return Err(format!(
                    "{} is not a directory.",
                    entry.screenshot_folder.to_string_lossy()
                ));
            }
            let key = normalized_path_key(&entry.screenshot_folder);
            if seen_folder_keys.insert(key) {
                scan_folders.push(entry.screenshot_folder.clone());
            }
        }

        // Snapshot existing files across all watched folders immediately so pre-existing
        // screenshots are never imported (deduplicated by normalized path key to handle
        // overlapping root + subfolder entries cleanly).
        let mut known_keys: HashSet<String> = HashSet::new();
        for folder in &scan_folders {
            for path in scan_supported_files(folder)? {
                known_keys.insert(normalized_path_key(&path));
            }
        }

        let log_readers: Vec<Option<OptiScalerDirReader>> = active_entries
            .iter()
            .map(|entry| {
                entry.optiscaler_folder.clone().map(|folder| {
                    OptiScalerDirReader::new(folder)
                        .with_eval_stale_timeout(config.optiscaler_eval_stale_timeout)
                })
            })
            .collect();

        let active_entry_count = active_entries.len();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (event_tx, event_rx) = mpsc::channel::<WatchEvent>();
        let poll_interval = config.poll_interval;
        let stable_polls_required = config.stable_polls_required;
        let write_timeout = config.write_timeout;
        let eval_stale_timeout = config.optiscaler_eval_stale_timeout;

        let thread = std::thread::Builder::new()
            .name("watch-folder".to_string())
            .spawn(move || {
                watch_loop(
                    active_entries,
                    scan_folders,
                    known_keys,
                    log_readers,
                    poll_interval,
                    stable_polls_required,
                    write_timeout,
                    eval_stale_timeout,
                    stop_rx,
                    event_tx,
                    repaint,
                );
            })
            .map_err(|err| format!("Failed to start Watch Folder thread: {err}"))?;

        Ok(Self {
            stop_tx: Some(stop_tx),
            event_rx,
            thread: Some(thread),
            config,
            active_entry_count,
        })
    }

    pub fn config(&self) -> &WatchConfig {
        &self.config
    }

    pub fn active_entry_count(&self) -> usize {
        self.active_entry_count
    }

    pub fn poll(&self) -> Option<WatchEvent> {
        self.event_rx.try_recv().ok()
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn watch_loop(
    active_entries: Vec<WatchEntry>,
    scan_folders: Vec<PathBuf>,
    mut known_keys: HashSet<String>,
    mut log_readers: Vec<Option<OptiScalerDirReader>>,
    poll_interval: Duration,
    stable_polls_required: u32,
    write_timeout: Duration,
    eval_stale_timeout: Duration,
    stop_rx: Receiver<()>,
    event_tx: Sender<WatchEvent>,
    repaint: impl Fn() + Send + 'static,
) {
    // Prime every OptiScaler folder reader on the background thread so multi-tens-of-MB Debug logs
    // never stall the UI thread when Watch Folder starts.
    for reader in log_readers.iter_mut().flatten() {
        let _ = reader.refresh();
    }
    let log_poll_interval = (eval_stale_timeout / 2)
        .min(Duration::from_millis(500))
        .max(Duration::from_millis(20));
    let mut last_log_poll = Instant::now();

    let mut pending: HashMap<String, PendingFile> = HashMap::new();
    let mut reported_errors: HashSet<String> = HashSet::new();

    loop {
        match stop_rx.recv_timeout(poll_interval) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        // Scan all unique watched folders, deduplicating files that appear under overlapping
        // root + subfolder entries so each screenshot is tracked and imported at most once.
        let mut current_files: HashMap<String, PathBuf> = HashMap::new();
        for folder in &scan_folders {
            let folder_key = normalized_path_key(folder);
            match scan_supported_files(folder) {
                Ok(files) => {
                    reported_errors.remove(&folder_key);
                    for path in files {
                        let key = normalized_path_key(&path);
                        current_files.entry(key).or_insert(path);
                    }
                }
                Err(err) => {
                    if reported_errors.insert(folder_key) {
                        let _ = event_tx.send(WatchEvent::Error(err));
                        repaint();
                    }
                }
            }
        }

        // Clean up any pending entries whose temp/aborted file disappeared.
        pending.retain(|k, _| current_files.contains_key(k));

        let now = Instant::now();
        let mut ready: Vec<(Option<SystemTime>, String, PathBuf)> = Vec::new();

        for (key, path) in current_files {
            if known_keys.contains(&key) {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let size = meta.len();
            let modified = meta.modified().ok();

            let entry = pending.entry(key.clone()).or_insert_with(|| PendingFile {
                path: path.clone(),
                size,
                modified,
                first_seen: now,
                stable_polls: 0,
            });
            entry.path = path.clone();

            if size > 0 && entry.size == size && entry.modified == modified {
                entry.stable_polls = entry.stable_polls.saturating_add(1);
            } else {
                entry.size = size;
                entry.modified = modified;
                entry.stable_polls = 0;
            }

            if entry.stable_polls >= stable_polls_required && file_header_is_readable_image(&path) {
                ready.push((modified, key, path));
            } else if now.duration_since(entry.first_seen) >= write_timeout {
                // Stop retrying files that never finish writing or are not valid images.
                pending.remove(&key);
                known_keys.insert(key);
            }
        }

        if !ready.is_empty() {
            // Preserve chronological capture order if multiple files become ready together.
            ready.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));

            // Refresh all OptiScaler log readers once as the screenshot(s) settle.
            let snapshots: Vec<Option<OptiScalerState>> = log_readers
                .iter_mut()
                .map(|opt_reader| {
                    opt_reader
                        .as_mut()
                        .and_then(|reader| reader.refresh().ok().flatten())
                        .map(|(_, state)| state)
                })
                .collect();
            last_log_poll = Instant::now();

            for (_, key, path) in ready {
                pending.remove(&key);
                known_keys.insert(key);

                let matched_idx = select_best_watch_entry_index(&active_entries, &path);
                let (opti_snapshot, detected_game) = if let Some(idx) = matched_idx {
                    let opti = snapshots.get(idx).cloned().flatten();
                    let game =
                        resolve_watch_entry_game_title(&active_entries[idx], &path, opti.as_ref());
                    (opti, game)
                } else {
                    (None, None)
                };

                if event_tx
                    .send(WatchEvent::NewScreenshot {
                        path,
                        optiscaler: opti_snapshot,
                        detected_game,
                    })
                    .is_err()
                {
                    return;
                }
            }
            repaint();
        } else if now.duration_since(last_log_poll) >= log_poll_interval {
            // Periodically drain newly appended log bytes so `LogLevel=1` evaluate-recency
            // detects silent unhooked upscaler switches in real time across every enabled entry.
            for reader in log_readers.iter_mut().flatten() {
                let _ = reader.refresh();
            }
            last_log_poll = now;
        }
    }
}

fn scan_supported_files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(folder)
        .map_err(|err| format!("Could not read watched folder {}: {err}", folder.display()))?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_file() {
            if is_supported_watch_image_path(&path) {
                files.push(path);
            }
        } else if ft.is_dir() {
            // Also scan immediate child directories (1 level deep) so watching a root screenshot
            // directory (e.g. `D:\Wideo\NVIDIA`) automatically picks up captures inside per-game
            // subfolders, including newly created game folders.
            if let Ok(sub_entries) = std::fs::read_dir(&path) {
                for sub_entry in sub_entries.flatten() {
                    let sub_path = sub_entry.path();
                    if is_supported_watch_image_path(&sub_path)
                        && sub_entry
                            .file_type()
                            .map(|sft| sft.is_file())
                            .unwrap_or(false)
                    {
                        files.push(sub_path);
                    }
                }
            }
        }
    }
    Ok(files)
}

/// Checks read-only that the file can be opened without sharing violation and begins with a
/// recognized supported image header. Never mutates file bytes.
fn file_header_is_readable_image(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 64];
    let Ok(n) = file.read(&mut header) else {
        return false;
    };
    if n < 2 {
        return false;
    }
    if detect_image_format(&header[..n]).is_some() {
        return true;
    }
    #[cfg(windows)]
    {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(crate::wic::is_discovered_wic_extension)
    }
    #[cfg(not(windows))]
    {
        false
    }
}
