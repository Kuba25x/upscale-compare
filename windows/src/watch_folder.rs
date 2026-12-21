use crate::loader::detect_image_format;
use crate::model::sanitize_text;
use crate::optiscaler::{
    infer_game_title_from_game_path, OptiScalerDirReader, OptiScalerState,
    DEFAULT_EVAL_STALE_TIMEOUT,
};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// Supported screenshot file extensions monitored by Watch Folder (case-insensitive).
pub const WATCH_SUPPORTED_EXTENSIONS: [&str; 12] = [
    "png", "jpg", "jpeg", "webp", "bmp", "avif", "jxl", "jxr", "heic", "heif", "tif", "tiff",
];

/// Returns `true` when `path` has a supported screenshot image extension (case-insensitive).
pub fn is_supported_watch_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            WATCH_SUPPORTED_EXTENSIONS
                .iter()
                .any(|&supported| ext.eq_ignore_ascii_case(supported))
        })
}

/// Extracts a sanitized game title when `file_path` lives inside an immediate subfolder of
/// `watch_root` (e.g., `D:\Wideo\NVIDIA\Cyberpunk 2077\shot.png` -> `Some("Cyberpunk 2077")`).
/// Returns `None` when `file_path` is directly inside `watch_root` or outside it.
pub fn game_title_from_watch_path(watch_root: &Path, file_path: &Path) -> Option<String> {
    let rel = file_path.strip_prefix(watch_root).ok()?;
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

/// Configuration for a Watch Folder session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchConfig {
    pub folder: PathBuf,
    /// Optional game/OptiScaler folder where `OptiScaler.ini` and `OptiScaler*.log` live
    /// (also accepts a direct `.log` path if supplied programmatically).
    pub optiscaler_folder: Option<PathBuf>,
    pub poll_interval: Duration,
    /// Minimum consecutive stable polls (unchanged file size & modified time) before reading.
    pub stable_polls_required: u32,
    /// Maximum time to wait for a newly appearing file to finish writing before giving up.
    pub write_timeout: Duration,
    /// Inactivity window for `LogLevel=1` OptiScaler evaluate-recency checks.
    pub optiscaler_eval_stale_timeout: Duration,
}

impl WatchConfig {
    pub fn new(folder: PathBuf, optiscaler_folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            optiscaler_folder,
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
        /// Auto-detected game title when the screenshot arrived inside an immediate subfolder
        /// of the watched root directory.
        detected_game: Option<String>,
    },
    Error(String),
}

struct PendingFile {
    size: u64,
    modified: Option<SystemTime>,
    first_seen: Instant,
    stable_polls: u32,
}

/// Pure-Rust, read-only background folder watcher using `std::fs::read_dir` polling and
/// write-completion stabilization. Uses zero Win32 hooks, zero screen-capture APIs, and never
/// writes to the watched directory or `OptiScaler*.log`.
pub struct FolderWatcher {
    stop_tx: Option<Sender<()>>,
    event_rx: Receiver<WatchEvent>,
    thread: Option<JoinHandle<()>>,
    config: WatchConfig,
}

impl FolderWatcher {
    /// Starts watching `config.folder` on a background thread.
    /// Captures a baseline snapshot of existing files synchronously so only screenshots created
    /// *after* watching starts are imported.
    pub fn start(config: WatchConfig, repaint: impl Fn() + Send + 'static) -> Result<Self, String> {
        let meta = std::fs::metadata(&config.folder).map_err(|err| {
            format!(
                "Cannot watch folder {}: {err}",
                config.folder.to_string_lossy()
            )
        })?;
        if !meta.is_dir() {
            return Err(format!(
                "{} is not a directory.",
                config.folder.to_string_lossy()
            ));
        }

        // Snapshot existing files immediately so pre-existing screenshots are never imported.
        let mut known_files = HashSet::new();
        for path in scan_supported_files(&config.folder)? {
            known_files.insert(path);
        }

        let log_reader = config.optiscaler_folder.clone().map(|folder| {
            OptiScalerDirReader::new(folder)
                .with_eval_stale_timeout(config.optiscaler_eval_stale_timeout)
        });

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (event_tx, event_rx) = mpsc::channel::<WatchEvent>();
        let worker_cfg = config.clone();

        let thread = std::thread::Builder::new()
            .name("watch-folder".to_string())
            .spawn(move || {
                watch_loop(
                    worker_cfg,
                    known_files,
                    log_reader,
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
        })
    }

    pub fn config(&self) -> &WatchConfig {
        &self.config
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

fn watch_loop(
    config: WatchConfig,
    mut known_files: HashSet<PathBuf>,
    mut log_reader: Option<OptiScalerDirReader>,
    stop_rx: Receiver<()>,
    event_tx: Sender<WatchEvent>,
    repaint: impl Fn() + Send + 'static,
) {
    // Prime the OptiScaler folder reader on the background thread so multi-tens-of-MB Debug logs
    // never stall the UI thread when Watch Folder starts.
    if let Some(reader) = log_reader.as_mut() {
        let _ = reader.refresh();
    }
    let log_poll_interval = (config.optiscaler_eval_stale_timeout / 2)
        .min(Duration::from_millis(500))
        .max(Duration::from_millis(20));
    let mut last_log_poll = Instant::now();

    let mut pending: HashMap<PathBuf, PendingFile> = HashMap::new();
    let mut reported_read_error = false;

    loop {
        match stop_rx.recv_timeout(config.poll_interval) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        let current_files = match scan_supported_files(&config.folder) {
            Ok(files) => {
                reported_read_error = false;
                files
            }
            Err(err) => {
                if !reported_read_error {
                    reported_read_error = true;
                    let _ = event_tx.send(WatchEvent::Error(err));
                    repaint();
                }
                continue;
            }
        };

        let current_set: HashSet<PathBuf> = current_files.iter().cloned().collect();
        // Clean up any pending entries whose temp/aborted file disappeared.
        pending.retain(|p, _| current_set.contains(p));

        let now = Instant::now();
        let mut ready: Vec<(Option<SystemTime>, PathBuf)> = Vec::new();

        for path in current_files {
            if known_files.contains(&path) {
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

            let entry = pending.entry(path.clone()).or_insert_with(|| PendingFile {
                size,
                modified,
                first_seen: now,
                stable_polls: 0,
            });

            if size > 0 && entry.size == size && entry.modified == modified {
                entry.stable_polls = entry.stable_polls.saturating_add(1);
            } else {
                entry.size = size;
                entry.modified = modified;
                entry.stable_polls = 0;
            }

            if entry.stable_polls >= config.stable_polls_required
                && file_header_is_readable_image(&path)
            {
                ready.push((modified, path));
            } else if now.duration_since(entry.first_seen) >= config.write_timeout {
                // Stop retrying files that never finish writing or are not valid images.
                pending.remove(&path);
                known_files.insert(path);
            }
        }

        if !ready.is_empty() {
            // Preserve chronological capture order if multiple files become ready together.
            ready.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

            // Snapshot the latest OptiScaler*.log inside the configured folder right as the
            // screenshot(s) settle.
            let opti_snapshot = log_reader
                .as_mut()
                .and_then(|reader| reader.refresh().ok().flatten())
                .map(|(_, state)| state);
            last_log_poll = Instant::now();

            for (_, path) in ready {
                pending.remove(&path);
                known_files.insert(path.clone());
                let detected_game = resolve_watch_game_title(
                    &config.folder,
                    &path,
                    opti_snapshot.as_ref(),
                    config.optiscaler_folder.as_deref(),
                );
                if event_tx
                    .send(WatchEvent::NewScreenshot {
                        path,
                        optiscaler: opti_snapshot.clone(),
                        detected_game,
                    })
                    .is_err()
                {
                    return;
                }
            }
            repaint();
        } else if let Some(reader) = log_reader.as_mut() {
            // Periodically drain newly appended log bytes so `LogLevel=1` evaluate-recency
            // detects silent unhooked upscaler switches in real time rather than reading old
            // evaluate lines in bulk only when a screenshot arrives.
            if now.duration_since(last_log_poll) >= log_poll_interval {
                let _ = reader.refresh();
                last_log_poll = now;
            }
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
    let mut total = 0usize;
    while total < header.len() {
        match file.read(&mut header[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(_) => return false,
        }
    }
    total > 0 && detect_image_format(&header[..total]).is_some()
}
