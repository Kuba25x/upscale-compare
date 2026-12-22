use crate::model::{sanitize_text, ComparisonMetadata, ImageEntry, ImageMetadata, MAX_LABEL_CHARS};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Default inactivity window after which a `LogLevel=1` Debug upscaler session with no new
/// per-frame evaluation logs is treated as inactive / unused by the game (`IFeature::IsFrozen`).
pub const DEFAULT_EVAL_STALE_TIMEOUT: Duration = Duration::from_millis(2500);

/// OptiScaler upscaler NGX handle range (`DLSS_MOD_ID_OFFSET`..`NVNGX_PROVIDER_ID_OFFSET`).
/// Handles `< 1_000_000` belong to native NGX; handles `>= 2_000_000` belong to modded DLSSG FG.
const OPTISCALER_HANDLE_RANGE: Range<u32> = 1_000_000..2_000_000;

/// `NVSDK_NGX_PerfQuality_Value` quality presets logged by `IFeature::SetInitParameters`
/// in `OptiScaler/upscalers/IFeature.cpp` (`Quality: {0..=5}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptiQualityPreset {
    /// `NVSDK_NGX_PerfQuality_Value_MaxPerf` (`0`)
    Performance,
    /// `NVSDK_NGX_PerfQuality_Value_Balanced` (`1`)
    Balanced,
    /// `NVSDK_NGX_PerfQuality_Value_MaxQuality` (`2`)
    Quality,
    /// `NVSDK_NGX_PerfQuality_Value_UltraPerformance` (`3`)
    UltraPerformance,
    /// `NVSDK_NGX_PerfQuality_Value_UltraQuality` (`4`)
    UltraQuality,
    /// `NVSDK_NGX_PerfQuality_Value_DLAA` (`5`)
    NativeAa,
}

impl OptiQualityPreset {
    pub fn from_ngx_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Performance),
            1 => Some(Self::Balanced),
            2 => Some(Self::Quality),
            3 => Some(Self::UltraPerformance),
            4 => Some(Self::UltraQuality),
            5 => Some(Self::NativeAa),
            _ => None,
        }
    }

    pub fn display_name(self, is_dlss: bool) -> &'static str {
        match self {
            Self::UltraPerformance => "Ultra Performance",
            Self::Performance => "Performance",
            Self::Balanced => "Balanced",
            Self::Quality => "Quality",
            Self::UltraQuality => "Ultra Quality",
            Self::NativeAa => {
                if is_dlss {
                    "DLAA"
                } else {
                    "Native AA"
                }
            }
        }
    }
}

/// Latest active upscaler and hardware state parsed from `OptiScaler.log`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OptiScalerState {
    /// Normalized active output upscaler name (e.g. `"XeSS"`, `"DLSS"`, `"DLSSD"`, `"FSR 3.X/4"`, `"FSR 2.2.1"`).
    pub upscaler: Option<String>,
    /// Loaded DLSS version if reported (`DLSS v3.10.2 loaded.` / `Custom DLSS v... loaded.`).
    pub dlss_version: Option<String>,
    /// Loaded XeSS version if reported (`XeSS Version: v2.0.1`).
    pub xess_version: Option<String>,
    /// Loaded FfxApi version if reported (`FfxApi Dx12 version: 3.1.3`).
    pub ffx_version: Option<String>,
    /// True when runtime logs confirm FSR 4 is active on the current FFX upscaler instance.
    pub fsr4_active: bool,
    /// Detected game-side upscaler input API when observed in logs (e.g. `"DLSS"`, `"FSR 3.1"`, `"XeSS"`).
    pub input_api: Option<String>,
    /// Active internal render resolution `(width, height)`.
    pub render_resolution: Option<(u32, u32)>,
    /// Active display/output resolution `(width, height)`.
    pub display_resolution: Option<(u32, u32)>,
    /// Active `NVSDK_NGX_PerfQuality_Value` quality preset.
    pub quality_preset: Option<OptiQualityPreset>,
    /// Active DLSS render preset letter (e.g. `"M"`, `"K"`, `"J"`, `"E"`) parsed from active,
    /// external-override, or OptiScaler-override Debug log lines.
    pub dlss_preset_letter: Option<String>,
    /// Primary hardware GPU adapter name parsed from `Detected GPUs:`.
    pub gpu_name: Option<String>,
    /// Game title detected from `OptiScaler.log` (`Game Name:` or inferred from `Setting DllPath to`).
    pub game_name: Option<String>,
}

impl OptiScalerState {
    /// Returns `true` if the parsed log contains enough upscaler state to auto-label/populate details.
    pub fn has_upscaler_info(&self) -> bool {
        self.upscaler.is_some() || self.render_resolution.is_some() || self.quality_preset.is_some()
    }

    /// Clears all active upscaler/input/preset/resolution state while preserving persistent
    /// session facts (GPU adapter name and loaded DLL versions).
    pub fn clear_upscaler_info(&mut self) {
        self.upscaler = None;
        self.fsr4_active = false;
        self.input_api = None;
        self.render_resolution = None;
        self.display_resolution = None;
        self.quality_preset = None;
        self.dlss_preset_letter = None;
    }

    /// Returns a clone with all active upscaler/input/preset/resolution state cleared, preserving
    /// persistent session facts (GPU adapter name and loaded DLL versions).
    pub fn without_upscaler_info(&self) -> Self {
        let mut cleared = self.clone();
        cleared.clear_upscaler_info();
        cleared
    }

    /// Returns `true` when the active upscaler is DLSS or DLSS Ray Reconstruction (`DLSSD`).
    pub fn is_dlss_family(&self) -> bool {
        self.upscaler
            .as_deref()
            .is_some_and(|u| u.starts_with("DLSS"))
    }

    /// Short upscaler name suitable for concise image labels (e.g. `"XeSS"`, `"DLSS"`, `"FSR 4"`).
    pub fn short_upscaler_name(&self) -> Option<String> {
        let raw = self.upscaler.as_deref()?;
        if raw == "DLSSD" {
            return Some("DLSS RR".to_string());
        }
        if raw.starts_with("FSR 3") || raw == "FFX" {
            if self.fsr4_active
                || self
                    .ffx_version
                    .as_deref()
                    .is_some_and(|v| v.starts_with("4."))
            {
                return Some("FSR 4".to_string());
            }
            if self
                .ffx_version
                .as_deref()
                .is_some_and(|v| v.starts_with("3.1"))
            {
                return Some("FSR 3.1".to_string());
            }
        }
        Some(raw.to_string())
    }

    /// Detailed upscaler technology string for `Comparison details` (`ImageMetadata.technology`).
    pub fn detailed_technology(&self) -> Option<String> {
        let raw = self.upscaler.as_deref()?;
        let base = match raw {
            "DLSS" => match &self.dlss_preset_letter {
                Some(letter) => format!("DLSS (Preset {letter})"),
                None => "DLSS".to_string(),
            },
            "DLSSD" => match &self.dlss_preset_letter {
                Some(letter) => format!("DLSS RR (Preset {letter})"),
                None => "DLSS RR".to_string(),
            },
            "XeSS" => match &self.xess_version {
                Some(v) => format!("XeSS {v}"),
                None => "XeSS".to_string(),
            },
            r if r.starts_with("FSR 3") || r == "FFX" => {
                if self.fsr4_active {
                    match &self.ffx_version {
                        Some(v) if v.starts_with("4.") => format!("FSR {v}"),
                        _ => "FSR 4".to_string(),
                    }
                } else if let Some(v) = &self.ffx_version {
                    format!("FSR {v}")
                } else {
                    r.to_string()
                }
            }
            other => other.to_string(),
        };
        Some(base)
    }

    /// Game-side input backend string for `Comparison details` (`ImageMetadata.input`).
    pub fn detailed_input(&self) -> Option<String> {
        self.input_api.clone()
    }

    /// Quality preset string for `Comparison details` (`ImageMetadata.preset`).
    pub fn detailed_preset(&self) -> Option<String> {
        let is_dlss = self.is_dlss_family();
        self.quality_preset
            .map(|p| p.display_name(is_dlss).to_string())
    }

    /// Internal rendering resolution string (`WxH`) for `Comparison details`.
    pub fn rendering_resolution_string(&self) -> Option<String> {
        self.render_resolution.map(|(w, h)| format!("{w}x{h}"))
    }

    /// Generates a clear, concise image label from the active OptiScaler state.
    /// Falls back to `None` when no upscaler information has been parsed.
    pub fn format_label(&self, screenshot_dims: Option<(u32, u32)>) -> Option<String> {
        if !self.has_upscaler_info() {
            return None;
        }
        let is_dlss = self.is_dlss_family();
        let mut parts: Vec<String> = Vec::with_capacity(3);

        if let Some(mut name) = self.short_upscaler_name() {
            if is_dlss {
                if let Some(letter) = &self.dlss_preset_letter {
                    name.push(' ');
                    name.push_str(letter);
                }
            }
            parts.push(name);
        } else if is_dlss {
            if let Some(letter) = &self.dlss_preset_letter {
                parts.push(format!("Preset {letter}"));
            }
        }

        if let Some(preset) = self.quality_preset {
            parts.push(preset.display_name(is_dlss).to_string());
        }

        let display = self.display_resolution.or(screenshot_dims);
        if let Some((rw, rh)) = self.render_resolution {
            if let Some((dw, dh)) = display {
                if rw == dw && rh == dh {
                    parts.push(format!("{dh}p"));
                } else {
                    parts.push(format!("{rh}p → {dh}p"));
                }
            } else {
                parts.push(format!("{rh}p"));
            }
        } else if let Some((_, dh)) = display {
            if parts.is_empty() {
                return None;
            }
            parts.push(format!("{dh}p"));
        }

        if parts.is_empty() {
            None
        } else {
            Some(sanitize_text(&parts.join(" · "), MAX_LABEL_CHARS))
        }
    }

    /// One-line status summary for the Watch Folder modal preview.
    pub fn preview_summary(&self) -> Option<String> {
        let mut summary = self.format_label(None).unwrap_or_default();
        if let Some((rw, rh)) = self.render_resolution {
            if let Some((dw, dh)) = self.display_resolution {
                let exact = format!("{rw}×{rh} → {dw}×{dh}");
                if summary.is_empty() {
                    summary = exact;
                } else if let Some(tech) = self.detailed_technology() {
                    let preset_part = self
                        .detailed_preset()
                        .map(|p| format!(" · {p}"))
                        .unwrap_or_default();
                    summary = format!("{tech}{preset_part} · {exact}");
                }
            }
        }
        if let Some(gpu) = &self.gpu_name {
            if summary.is_empty() {
                summary = format!("GPU: {gpu}");
            } else {
                summary.push_str(&format!(" ({gpu})"));
            }
        }
        if summary.is_empty() {
            None
        } else {
            Some(summary)
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DlssPresetTracker {
    override_active: bool,
    preset_for_all: Option<u32>,
    override_by_quality: [Option<u32>; 6],
    effective_override_by_quality: [Option<u32>; 6],
    original_by_quality: [Option<u32>; 6],
    external_preset: Option<u32>,
    saw_preset_log: bool,
}

impl DlssPresetTracker {
    fn clear_override(&mut self) {
        self.override_active = false;
        self.preset_for_all = None;
        self.override_by_quality = [None; 6];
        self.effective_override_by_quality = [None; 6];
    }

    fn effective_code(&self, quality_idx: Option<usize>) -> Option<u32> {
        let orig_q = quality_idx.and_then(|idx| self.original_by_quality[idx]);
        if self.override_active {
            // Mirrors `DLSSFeature::ProcessInitParams` / `DLSSDFeature::ProcessInitParams`
            // precedence: final logged `Preset_*` -> `RenderPresetForAll` -> per-quality
            // `RenderPreset*` -> original game preset.
            let eff_q = quality_idx.and_then(|idx| self.effective_override_by_quality[idx]);
            let cfg_q = quality_idx.and_then(|idx| self.override_by_quality[idx]);
            eff_q.or(self.preset_for_all).or(cfg_q).or(orig_q)
        } else {
            orig_q.or(self.external_preset)
        }
    }
}

/// Stateful streaming parser for `OptiScaler.log`.
#[derive(Debug, Clone)]
pub struct OptiScalerLogParser {
    state: OptiScalerState,
    in_gpu_block: bool,
    dlss_presets: DlssPresetTracker,
    dlssd_presets: DlssPresetTracker,
    /// True once any `[D]` (Debug) or `[T]` (Trace) log line has been observed.
    /// At `LogLevel<=1`, all non-DLSS input wrappers log `CreateDLSSContext` immediately before
    /// `NVSDK_NGX_*_CreateFeature`, so direct DLSS calls can never be hijacked by earlier
    /// capability-query / unused context creations.
    saw_debug_log: bool,
    /// Non-DLSS input wrapper (`"XeSS"`, `"FSR 3.1"`, `"FSR 3"`, `"FSR 2"`) currently creating
    /// an internal NGX feature via `CreateDLSSContext` -> `NVSDK_NGX_*_CreateFeature`.
    pending_create_input: Option<&'static str>,
    /// Non-DLSS input wrapper currently dispatching a frame via `NVSDK_NGX_*_EvaluateFeature`.
    pending_eval_input: Option<&'static str>,
    /// Non-DLSS input wrapper currently releasing and immediately recreating its internal NGX
    /// feature (e.g. `hk_xessD3D12Execute Recreating the feature`), so `ReleaseFeature` does not
    /// wipe the input tag before the immediately following `CreateFeature` / `EvaluateFeature`.
    recreating_input: Option<&'static str>,
    /// True while inside `CreateDLSSContext*` (only invoked by non-DLSS input wrappers).
    in_non_dlss_create_context: bool,
    /// Active OptiScaler upscaler handle ID (`1_000_000..2_000_000`), used to match
    /// `NVSDK_NGX_*_ReleaseFeature releasing feature with id <id>` without falsely clearing
    /// newer handles or reacting to Frame Generation (`>= 2_000_000`) / native NGX (`< 1_000_000`).
    active_upscaler_handle: Option<u32>,
    /// True once any `LogLevel=1` per-frame upscaler evaluation log line has been observed.
    saw_eval_log: bool,
    /// Monotonic counter incremented on per-frame upscaler evaluation lines (and on upscaler
    /// feature init/creation while `saw_eval_log` is active) for live reader staleness checks.
    eval_count: u64,
    /// Parsed `HH:MM:SS.ffffff` timestamp (seconds since midnight) of the latest upscaler
    /// evaluation or feature-init activity.
    last_activity_log_secs: Option<f64>,
    /// Parsed `HH:MM:SS.ffffff` timestamp of the latest timestamped line in the log.
    latest_log_secs: Option<f64>,
    /// Inactivity gap threshold (in seconds) for `LogLevel=1` frozen-upscaler detection.
    eval_stale_timeout_secs: f64,
    /// Explicit game title parsed from `CheckQuirks Game Name: <name>`.
    explicit_game_name: Option<String>,
    /// Fallback game title inferred from `Setting DllPath to <path>`.
    path_game_name: Option<String>,
}

impl Default for OptiScalerLogParser {
    fn default() -> Self {
        Self {
            state: OptiScalerState::default(),
            in_gpu_block: false,
            dlss_presets: DlssPresetTracker::default(),
            dlssd_presets: DlssPresetTracker::default(),
            saw_debug_log: false,
            pending_create_input: None,
            pending_eval_input: None,
            recreating_input: None,
            in_non_dlss_create_context: false,
            active_upscaler_handle: None,
            saw_eval_log: false,
            eval_count: 0,
            last_activity_log_secs: None,
            latest_log_secs: None,
            eval_stale_timeout_secs: DEFAULT_EVAL_STALE_TIMEOUT.as_secs_f64(),
            explicit_game_name: None,
            path_game_name: None,
        }
    }
}

impl OptiScalerLogParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_eval_stale_timeout(mut self, timeout: Duration) -> Self {
        self.eval_stale_timeout_secs = timeout.as_secs_f64();
        self
    }

    pub fn state(&self) -> &OptiScalerState {
        &self.state
    }

    /// Returns the effective OptiScaler state, clearing active upscaler metadata when a
    /// `LogLevel=1` session's log timestamps show the upscaler is no longer being evaluated.
    pub fn effective_state(&self) -> OptiScalerState {
        if self.is_frozen_by_log_gap() {
            self.state.without_upscaler_info()
        } else {
            self.state.clone()
        }
    }

    pub fn into_state(self) -> OptiScalerState {
        self.effective_state()
    }

    /// Returns `true` if any `LogLevel=1` per-frame upscaler evaluation line has been observed.
    pub fn saw_eval_log(&self) -> bool {
        self.saw_eval_log
    }

    /// Returns the monotonic evaluation activity counter for live reader staleness checks.
    pub fn eval_count(&self) -> u64 {
        self.eval_count
    }

    /// Returns `true` when `LogLevel=1` per-frame evaluation logs were observed earlier, the log
    /// has continued emitting newer timestamps, and no upscaler evaluation has occurred within
    /// `eval_stale_timeout_secs` (mirroring OptiScaler's `IFeature::IsFrozen()`).
    pub fn is_frozen_by_log_gap(&self) -> bool {
        if !self.saw_eval_log || !self.state.has_upscaler_info() {
            return false;
        }
        let (Some(last), Some(latest)) = (self.last_activity_log_secs, self.latest_log_secs) else {
            return false;
        };
        timestamp_delta_secs(last, latest) >= self.eval_stale_timeout_secs
    }

    /// Returns `true` if the log has emitted any DLSS/DLSSD preset lines for the currently active
    /// DLSS family upscaler (indicating `LogLevel=1` Debug preset telemetry is present).
    pub fn saw_active_dlss_preset_log(&self) -> bool {
        if self.state.upscaler.as_deref() == Some("DLSSD") {
            self.dlssd_presets.saw_preset_log
        } else if self.state.is_dlss_family() {
            self.dlss_presets.saw_preset_log
        } else {
            false
        }
    }

    fn record_eval_activity(&mut self, ts: Option<f64>) {
        self.saw_eval_log = true;
        self.eval_count = self.eval_count.saturating_add(1);
        if let Some(secs) = ts {
            self.last_activity_log_secs = Some(secs);
        }
    }

    fn record_init_activity(&mut self, ts: Option<f64>) {
        if self.saw_eval_log {
            self.eval_count = self.eval_count.saturating_add(1);
            if let Some(secs) = ts {
                self.last_activity_log_secs = Some(secs);
            }
        }
    }

    fn clear_active_upscaler(&mut self) {
        self.state.clear_upscaler_info();
        self.active_upscaler_handle = None;
        self.pending_create_input = None;
        self.pending_eval_input = None;
        self.in_non_dlss_create_context = false;
        self.last_activity_log_secs = None;
    }

    fn clear_pending_input_if(&mut self, expected: &'static str) {
        if self.pending_create_input == Some(expected) {
            self.pending_create_input = None;
            self.in_non_dlss_create_context = false;
        }
        if self.pending_eval_input == Some(expected) {
            self.pending_eval_input = None;
        }
        if self.recreating_input == Some(expected) {
            self.recreating_input = None;
        }
    }

    /// Feeds a single line (with or without trailing `\r\n`) into the parser.
    pub fn feed_line(&mut self, raw_line: &str) {
        let line = raw_line.trim_end_matches(['\r', '\n']);

        // Handle multi-line `Detected GPUs:` continuation block (`IdentifyGpu.cpp`).
        // Continuation lines are indented with 22 spaces and carry no timestamp prefix.
        let (body, has_prefix, ts, is_debug_or_trace) = parse_spdlog_prefix(line);
        if is_debug_or_trace {
            self.saw_debug_log = true;
        }
        if let Some(secs) = ts {
            self.latest_log_secs = Some(secs);
        }
        if self.in_gpu_block {
            if has_prefix {
                self.in_gpu_block = false;
            } else {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    self.in_gpu_block = false;
                } else if !is_gpu_detail_line(trimmed) {
                    self.set_gpu_name(trimmed, false);
                }
                return;
            }
        }

        if body.is_empty() {
            return;
        }

        if body.contains("Detected GPUs:") {
            self.in_gpu_block = true;
            return;
        }

        // Fast substring filters before parsing detailed fields so multi-tens-of-MB Debug/Trace
        // logs stream quickly without dropping startup/init lines.
        self.parse_gpu_lines(body);
        self.parse_game_lines(body);
        self.parse_input_api_hint(body, ts);
        self.parse_version_lines(body);
        self.parse_upscaler_lifecycle(body, ts);
        self.parse_resolution_and_quality(body, ts);
        self.parse_dlss_preset(body);
    }

    fn parse_game_lines(&mut self, body: &str) {
        // `CheckQuirks Game Name: The Witcher 3` (`OptiScaler/dllmain.cpp`, `LogLevel=2` Info).
        if let Some(pos) = body.find("Game Name:") {
            let raw = body[pos + "Game Name:".len()..].trim();
            let cleaned = sanitize_text(raw, 120);
            if !cleaned.is_empty() && !is_generic_game_name(&cleaned) {
                self.explicit_game_name = Some(cleaned);
                self.state.game_name = self
                    .explicit_game_name
                    .clone()
                    .or_else(|| self.path_game_name.clone());
            }
            return;
        }

        // `Setting DllPath to D:\SteamLibrary\steamapps\common\The Witcher 3\bin\x64_dx12`
        // (`OptiScaler/dllmain.cpp`, `LogLevel=2` Info).
        if let Some(pos) = body.find("Setting DllPath to ") {
            let raw_path = body[pos + "Setting DllPath to ".len()..].trim();
            if let Some(inferred) = infer_game_title_from_game_path(raw_path) {
                self.path_game_name = Some(inferred);
                self.state.game_name = self
                    .explicit_game_name
                    .clone()
                    .or_else(|| self.path_game_name.clone());
            }
        }
    }

    fn set_gpu_name(&mut self, candidate: &str, prefer: bool) {
        let cleaned = sanitize_text(candidate.trim(), 120);
        if cleaned.is_empty()
            || cleaned
                .to_ascii_lowercase()
                .contains("microsoft basic render driver")
        {
            return;
        }
        if prefer || self.state.gpu_name.is_none() {
            self.state.gpu_name = Some(cleaned);
        }
    }

    fn parse_gpu_lines(&mut self, body: &str) {
        // `CheckForGPU Adapter: NVIDIA GeForce RTX 5060 Ti, VRAM: 16050 MB`
        if let Some(pos) = body.find("CheckForGPU Adapter:") {
            let rest = &body[pos + "CheckForGPU Adapter:".len()..];
            let name = match rest.find(", VRAM:") {
                Some(end) => &rest[..end],
                None => rest,
            };
            self.set_gpu_name(name, true);
            return;
        }

        // `hkD3D12CreateDevice Adapter Desc: NVIDIA GeForce RTX 5060 Ti`
        if let Some(pos) = body.find("Adapter Desc:") {
            let name = &body[pos + "Adapter Desc:".len()..];
            self.set_gpu_name(name, false);
        }
    }

    fn parse_input_api_hint(&mut self, body: &str, ts: Option<f64>) {
        // OptiScaler prefixes every `LOG_INFO`/`LOG_DEBUG` line with `__FUNCTION__`.
        // Matching the leading function token avoids false positives from hook-setup logs
        // (e.g. `HookFSR2ExeInputs ffxFsr2ContextCreate_Dx12: 7FF...`).
        //
        // Crucially, all non-DLSS input wrappers (`XeSS_*`, `FfxApi_*`, `FSR3_*`, `FSR2_*`)
        // internally delegate to `CreateDLSSContext` -> `NVSDK_NGX_*_CreateFeature` and
        // `NVSDK_NGX_*_EvaluateFeature`. Mirroring OptiScaler's `State::setInputApiName`,
        // we track `pending_create_input` / `pending_eval_input` so delegated NGX calls never
        // overwrite an active FSR/XeSS input back to `"DLSS"`, while genuine direct DLSS calls
        // switch `input_api` back to `"DLSS"`.
        let fn_name = body.split_whitespace().next().unwrap_or("");

        // 0. `IFeature::IFeature Handle: 1000000` (`LogLevel=2` Info across DX12/DX11/Vulkan).
        if fn_name == "IFeature::IFeature" {
            if let Some(pos) = body.find("Handle:") {
                if let Some(handle_id) = parse_leading_u32(&body[pos + "Handle:".len()..]) {
                    if OPTISCALER_HANDLE_RANGE.contains(&handle_id) {
                        self.active_upscaler_handle = Some(handle_id);
                        self.record_init_activity(ts);
                    }
                }
            }
            return;
        }

        // 1. XeSS inputs (`OptiScaler/inputs/XeSS_Dx12.cpp`, `XeSS_Dx11.cpp`, `XeSS_Vulkan.cpp`).
        //    Note: games using DLSS/FSR routinely call `hk_xess*CreateContext` at startup just to
        //    query `hk_xessGetInputResolution` (and `hk_xess*Init` never invokes `CreateDLSSContext`
        //    / `CreateFeature` directly). Only `hk_xess*Execute` actually activates XeSS input.
        if matches!(
            fn_name,
            "hk_xessD3D12Execute" | "hk_xessD3D11Execute" | "hk_xessVKExecute"
        ) {
            self.pending_create_input = Some("XeSS");
            self.pending_eval_input = Some("XeSS");
            self.state.input_api = Some("XeSS".to_string());
            if body.contains("Recreating the feature") {
                // `LOG_INFO` right before `ReleaseFeature` -> `CreateDLSSContext` -> `CreateFeature`.
                // Preserve `"XeSS"` across the immediate release without tripping `saw_eval_log` at LogLevel=2.
                self.recreating_input = Some("XeSS");
                self.record_init_activity(ts);
            } else {
                self.record_eval_activity(ts);
            }
            return;
        }
        if fn_name == "hk_xessDestroyContext" {
            self.clear_pending_input_if("XeSS");
            return;
        }

        // 2. FfxApi / FSR 3.1 inputs (`OptiScaler/inputs/FfxApi_Dx12.cpp`, `FfxApi_Vk.cpp`).
        //    Guard against Frame Generation (`*FG`) and early-returning FG/swapchain calls.
        if matches!(fn_name, "ffxDispatch_Dx12" | "ffxDispatch_Vk") {
            if body.contains("internalResolution:") || body.contains("handle:") {
                self.pending_create_input = Some("FSR 3.1");
                self.pending_eval_input = Some("FSR 3.1");
                self.state.input_api = Some("FSR 3.1".to_string());
                self.record_eval_activity(ts);
            } else if body.contains("TYPE_UPSCALE") && !body.contains("FG") {
                self.pending_create_input = Some("FSR 3.1");
            }
            return;
        }
        if matches!(fn_name, "ffxCreateContext_Dx12" | "ffxCreateContext_Vk") {
            if body.contains("context created:") || body.contains("Custom context index:") {
                self.pending_create_input = Some("FSR 3.1");
            }
            return;
        }
        if fn_name.starts_with("FfxApi_") && !fn_name.contains("FG") {
            self.pending_create_input = Some("FSR 3.1");
            self.state.input_api = Some("FSR 3.1".to_string());
            return;
        }
        if matches!(fn_name, "ffxDestroyContext_Dx12" | "ffxDestroyContext_Vk") {
            self.clear_pending_input_if("FSR 3.1");
            return;
        }

        // 3. FSR 3 inputs (`OptiScaler/inputs/FSR3_Dx12.cpp`).
        if fn_name.starts_with("ffxFsr3") && !fn_name.contains("FG") {
            if fn_name.contains("Destroy") {
                self.clear_pending_input_if("FSR 3");
            } else if fn_name.contains("ContextDispatch") {
                if body.contains("not enabled, skipping") {
                    self.clear_pending_input_if("FSR 3");
                } else if body.contains("handle:") || body.contains("internalResolution:") {
                    self.pending_create_input = Some("FSR 3");
                    self.pending_eval_input = Some("FSR 3");
                    self.state.input_api = Some("FSR 3".to_string());
                    self.record_eval_activity(ts);
                } else {
                    self.pending_create_input = Some("FSR 3");
                }
            } else if fn_name.contains("ContextCreate")
                && !body.contains("create error:")
                && !body.contains("not found")
            {
                self.pending_create_input = Some("FSR 3");
            }
            return;
        }

        // 4. FSR 2 inputs (`OptiScaler/inputs/FSR2_Dx12.cpp`, `FSR2_Dx11.cpp`, `FSR2_Vk.cpp`).
        if fn_name.starts_with("ffxFsr2") {
            if fn_name.contains("Destroy") {
                self.clear_pending_input_if("FSR 2");
            } else if fn_name.contains("ContextDispatch") {
                if body.contains("not enabled, skipping") {
                    self.clear_pending_input_if("FSR 2");
                } else if body.contains("handle:") || body.contains("internalResolution:") {
                    self.pending_create_input = Some("FSR 2");
                    self.pending_eval_input = Some("FSR 2");
                    self.state.input_api = Some("FSR 2".to_string());
                    self.record_eval_activity(ts);
                } else {
                    self.pending_create_input = Some("FSR 2");
                }
            } else if fn_name.contains("ContextCreate")
                && !body.contains("ccResult:")
                && !body.contains("not found")
            {
                self.pending_create_input = Some("FSR 2");
            }
            return;
        }

        // 5. Internal non-DLSS -> NGX bridge (`CreateDLSSContext*` inside FSR2/FSR3/FfxApi/XeSS).
        if fn_name.starts_with("CreateDLSSContext") {
            if body.contains("context created:") {
                self.in_non_dlss_create_context = false;
                self.pending_create_input = None;
            } else {
                self.in_non_dlss_create_context = true;
            }
            return;
        }

        // 6. NGX feature release (`LOG_INFO` across DX12/DX11/Vulkan, also invoked internally by
        //    `hk_xessDestroyContext`, `ffxDestroyContext_*`, `ffxFsr2ContextDestroy_*`, and
        //    `ffxFsr3*Destroy*`). Releases matching the active upscaler handle (`1_000_000..2_000_000`)
        //    clear active upscaler metadata so subsequent screenshots do not inherit stale labels.
        //    DLSSG FG (`>= 2_000_000`), native NGX (`< 1_000_000`), and older superseded handles
        //    are ignored completely (never wiping in-flight non-DLSS create/eval state).
        if matches!(
            fn_name,
            "NVSDK_NGX_D3D12_ReleaseFeature"
                | "NVSDK_NGX_D3D11_ReleaseFeature"
                | "NVSDK_NGX_VULKAN_ReleaseFeature"
        ) {
            if let Some(pos) = body.find("releasing feature with id") {
                if let Some(handle_id) =
                    parse_leading_u32(&body[pos + "releasing feature with id".len()..])
                {
                    if OPTISCALER_HANDLE_RANGE.contains(&handle_id)
                        && (self.active_upscaler_handle.is_none()
                            || self.active_upscaler_handle == Some(handle_id))
                    {
                        let recreating = self.recreating_input.take();
                        self.clear_active_upscaler();
                        if let Some(input) = recreating {
                            self.pending_create_input = Some(input);
                            self.pending_eval_input = Some(input);
                        }
                    }
                }
            }
            return;
        }

        // 7. NGX feature creation (`NVSDK_NGX_*_CreateFeature` in v0.9.5 / `TryCreateOptiFeature`
        //    in master). Guard against Frame Generation (`DLSSG`/`Nvngx_FG`) and native passthrough.
        if matches!(
            fn_name,
            "NVSDK_NGX_D3D12_CreateFeature"
                | "NVSDK_NGX_D3D11_CreateFeature"
                | "NVSDK_NGX_VULKAN_CreateFeature"
                | "NVSDK_NGX_VULKAN_CreateFeature1"
                | "TryCreateOptiFeature"
        ) {
            let is_upscaler_create = !body.contains("DLSSG")
                && !body.contains("Nvngx_FG")
                && !body.contains("FrameGeneration")
                && !body.contains("Passthrough")
                && !body.contains("calling ")
                && !body.contains("CreateFeature result")
                && (body.contains("HandleId:")
                    || body.contains("Creating ")
                    || body.contains("creating "));
            if is_upscaler_create {
                if let Some(pos) = body.find("HandleId:") {
                    if let Some(handle_id) = parse_leading_u32(&body[pos + "HandleId:".len()..]) {
                        if !OPTISCALER_HANDLE_RANGE.contains(&handle_id) {
                            return;
                        }
                        self.active_upscaler_handle = Some(handle_id);
                    }
                }
                if self.in_non_dlss_create_context {
                    if let Some(non_dlss) = self.pending_create_input {
                        self.state.input_api = Some(non_dlss.to_string());
                    }
                } else if !self.saw_debug_log {
                    // At `LogLevel=2` (Info), `FSR2`/`FSR3`/`XeSS` `CreateDLSSContext` is debug-only,
                    // so fall back to `pending_create_input` armed by `*ContextCreate` or XeSS recreate.
                    if let Some(non_dlss) = self.pending_create_input {
                        self.state.input_api = Some(non_dlss.to_string());
                    } else {
                        self.state.input_api = Some("DLSS".to_string());
                    }
                } else {
                    // At `LogLevel<=1`, all non-DLSS wrappers emit `CreateDLSSContext` before
                    // `CreateFeature`; reaching here outside `CreateDLSSContext` guarantees direct
                    // DLSS input even if an earlier unused FSR/XeSS context was created.
                    self.pending_create_input = None;
                    self.recreating_input = None;
                    self.state.input_api = Some("DLSS".to_string());
                }
                self.record_init_activity(ts);
            }
            return;
        }

        // 8. Per-frame NGX upscaler evaluation (`LogLevel=1`):
        //    `NVSDK_NGX_D3D12_EvaluateFeature Handle: 1000000, CmdList: ...` (v0.9.5)
        //    `NVSDK_NGX_D3D12_EvaluateFeature EvaluateFeature - Handle: 1000000, CmdList: ...` (master)
        //    OptiScaler upscaler handles live in `1_000_000..2_000_000` (`DLSS_MOD_ID_OFFSET`..
        //    `NVNGX_PROVIDER_ID_OFFSET`), cleanly excluding native NGX (<1M) and DLSSG FG (>=2M).
        if matches!(
            fn_name,
            "NVSDK_NGX_D3D12_EvaluateFeature"
                | "NVSDK_NGX_D3D11_EvaluateFeature"
                | "NVSDK_NGX_VULKAN_EvaluateFeature"
        ) && !body.contains("DLSSG")
            && !body.contains("Passthrough")
            && !body.contains("native DLSS")
            && !body.contains("null")
            && !body.contains("result")
        {
            if let Some(pos) = body.find("Handle:") {
                if let Some(handle_id) = parse_leading_u32(&body[pos + "Handle:".len()..]) {
                    if OPTISCALER_HANDLE_RANGE.contains(&handle_id) {
                        self.active_upscaler_handle = Some(handle_id);
                        self.in_non_dlss_create_context = false;
                        self.recreating_input = None;
                        if let Some(non_dlss) = self.pending_eval_input.take() {
                            self.state.input_api = Some(non_dlss.to_string());
                        } else {
                            self.state.input_api = Some("DLSS".to_string());
                        }
                        self.record_eval_activity(ts);
                    }
                }
            }
        }
    }

    fn parse_version_lines(&mut self, body: &str) {
        // `DLSSFeature::ReadVersion`:
        //   "DLSS v3.10.2 loaded." or "Custom DLSS v3.10.2 loaded."
        if let Some(pos) = body.find("DLSS v") {
            let rest = &body[pos + "DLSS v".len()..];
            if let Some(ver) = extract_semver_token(rest) {
                self.state.dlss_version = Some(ver);
            }
        }

        // `XeSSProxy`:
        //   "XeSS Version: v2.0.1"
        if let Some(pos) = body.find("XeSS Version:") {
            let rest = body[pos + "XeSS Version:".len()..]
                .trim_start()
                .trim_start_matches(['v', 'V']);
            if let Some(ver) = extract_semver_token(rest) {
                self.state.xess_version = Some(ver);
            }
        }

        // `FfxApiProxy`:
        //   "FfxApi Dx12 version: 3.1.3" or "FfxApi Vulkan version: 3.1.3"
        if let Some(pos) = body.find("FfxApi ") {
            let rest = &body[pos..];
            if let Some(vpos) = rest.find("version:") {
                let after = rest[vpos + "version:".len()..]
                    .trim_start()
                    .trim_start_matches(['v', 'V']);
                if let Some(ver) = extract_semver_token(after) {
                    self.state.ffx_version = Some(ver);
                }
            }
        }
    }

    fn parse_upscaler_lifecycle(&mut self, body: &str, ts: Option<f64>) {
        // FSR 4 runtime confirmations inside `FFXFeature_Dx12.cpp` / `FFXFeature_Vk.cpp`.
        if body.contains("Using OptiScaler auto exposure instead of FSR's")
            || body.contains("FSR 4 inputs, preExposure:")
        {
            self.state.fsr4_active = true;
            if self.state.upscaler.is_none() {
                self.state.upscaler = Some("FSR 3.X/4".to_string());
            }
            self.record_init_activity(ts);
            return;
        }

        // 1. Hot-swap completion (`FeatureProvider_Dx12/Dx11/Vk.cpp`):
        //    `init successful for <UpscalerDisplayName>, upscaler changed`
        if let Some(name) = extract_between(body, "init successful for ", ", upscaler changed") {
            self.set_active_upscaler(name, ts);
            return;
        }

        // 2. Hot-swap initiation (`FeatureProvider_Dx12/Dx11/Vk.cpp`):
        //    `changing backend to <UpscalerDisplayName>`
        if let Some(pos) = body.find("changing backend to ") {
            let name = body[pos + "changing backend to ".len()..].trim();
            if !name.is_empty() {
                self.set_active_upscaler(name, ts);
            }
            return;
        }

        // 3. DX12 initial creation (`NVNGX_DLSS_Dx12.cpp`):
        //    `Creating <UpscalerDisplayName> upscaler feature`
        if let Some(name) = extract_between(body, "Creating ", " upscaler feature") {
            self.set_active_upscaler(name, ts);
            return;
        }

        // 4. DX12 / Vulkan Ray Reconstruction creation:
        //    `Creating new <UpscalerDisplayName> feature for Ray Reconstruction`
        //    `Creating <UpscalerDisplayName> feature for Ray Reconstruction`
        if let Some(name) =
            extract_between(body, "Creating new ", " feature for Ray Reconstruction")
                .or_else(|| extract_between(body, "Creating ", " feature for Ray Reconstruction"))
        {
            self.set_active_upscaler(name, ts);
            return;
        }

        // 5. Hot-swap or Vulkan initial creation (`FeatureProvider_*`, `NVNGX_DLSS_Vk.cpp`):
        //    `Creating new <UpscalerDisplayName> upscaler`
        if let Some(name) = extract_between(body, "Creating new ", " upscaler") {
            self.set_active_upscaler(name, ts);
            return;
        }

        // 6. DX11 / v0.9.5 initial creation (`NVNGX_DLSS_Dx11.cpp`, `NVNGX_DLSS_Dx12.cpp`):
        //    `Creating new <UpscalerDisplayName> feature` / `creating new DLSSD feature`
        //    Guard against `Creating new Nvngx_FG DLSSG feature with HandleId:` (Frame Generation, not upscaler).
        if !body.contains("DLSSG") && !body.contains("Nvngx_FG") {
            if let Some(name) = extract_between(body, "Creating new ", " feature")
                .or_else(|| extract_between(body, "creating new ", " feature"))
            {
                self.set_active_upscaler(name, ts);
                return;
            }
        }

        // 7. Direct DLSS / DLSSD feature creation (`DLSSFeature_Dx12.cpp`, `DLSSDFeature_Dx12.cpp`):
        if body.contains("Creating DLSSD feature") {
            self.set_active_upscaler("DLSSD", ts);
        } else if body.contains("Creating DLSS feature") {
            self.set_active_upscaler("DLSS", ts);
        }
    }

    fn set_active_upscaler(&mut self, raw_name: &str, ts: Option<f64>) {
        let normalized = normalize_upscaler_name(raw_name);
        if normalized.is_empty() || normalized == "????" {
            return;
        }
        let prev_is_ffx = self
            .state
            .upscaler
            .as_deref()
            .is_some_and(|u| u.starts_with("FSR 3") || u == "FFX");
        let next_is_ffx = normalized.starts_with("FSR 3") || normalized == "FFX";
        if !next_is_ffx || !prev_is_ffx {
            self.state.fsr4_active = false;
        }
        self.state.upscaler = Some(normalized);
        self.recompute_dlss_preset_letter();
        self.record_init_activity(ts);
    }

    fn parse_resolution_and_quality(&mut self, body: &str, ts: Option<f64>) {
        // Primary (`IFeature::SetInitParameters`, Info level):
        //   `IFeature::SetInitParameters Render Resolution: 1707x960, Display Resolution 2560x1440, Quality: 2`
        // Require `SetInitParameters` so Debug-level menu/capability probes like
        // `hk_xessGetInputResolution Display Resolution: ... Render Resolution: ..., Quality: 102`
        // (which logs XeSS quality enum 100..=105) and `NVSDK_NGX_DLSS_GetOptimalSettingsCallback`
        // never clobber the active `quality_preset` or `render_resolution`.
        if body.contains("SetInitParameters") {
            if let Some(pos) = body.find("Render Resolution:") {
                // Feature creation has passed `NVSDK_NGX_*_CreateFeature` and entered `SetInitParameters`;
                // clear `pending_create_input` so a subsequent direct DLSS `CreateFeature` is not
                // misattributed to a previous FSR/XeSS wrapper.
                self.pending_create_input = None;
                self.in_non_dlss_create_context = false;
                self.recreating_input = None;

                let rest = &body[pos + "Render Resolution:".len()..];
                if let Some((rw, rh)) = parse_leading_dimensions(rest) {
                    if rw > 0 && rh > 0 {
                        self.state.render_resolution = Some((rw, rh));
                    }
                }
                if let Some(dpos) = rest.find("Display Resolution") {
                    let drest = rest[dpos + "Display Resolution".len()..]
                        .trim_start()
                        .trim_start_matches(':');
                    if let Some((dw, dh)) = parse_leading_dimensions(drest) {
                        if dw > 0 && dh > 0 {
                            self.state.display_resolution = Some((dw, dh));
                        }
                    }
                }
                if let Some(qpos) = rest.find("Quality:") {
                    let qrest = rest[qpos + "Quality:".len()..].trim_start();
                    if let Some(code) = parse_leading_i32(qrest) {
                        if let Some(preset) = OptiQualityPreset::from_ngx_code(code) {
                            self.state.quality_preset = Some(preset);
                            self.recompute_dlss_preset_letter();
                        }
                    }
                }
                self.record_init_activity(ts);
                return;
            }
        }

        // Dynamic/init DLSS size log (`DLSSFeature::ProcessEvaluateParams` / `ProcessInitParams`, Debug level):
        //   `Render Size: 1707x960, Target Size: 2560x1440, Display Size: 2560x1440`
        if let Some(pos) = body.find("Render Size:") {
            let rest = &body[pos + "Render Size:".len()..];
            if let Some((rw, rh)) = parse_leading_dimensions(rest) {
                if rw > 0 && rh > 0 {
                    self.state.render_resolution = Some((rw, rh));
                }
            }
            if let Some(dpos) = rest.find("Display Size:") {
                let drest = &rest[dpos + "Display Size:".len()..];
                if let Some((dw, dh)) = parse_leading_dimensions(drest) {
                    if dw > 0 && dh > 0 {
                        self.state.display_resolution = Some((dw, dh));
                    }
                }
            }
            if body.contains("ProcessEvaluateParams") {
                self.record_eval_activity(ts);
            }
            return;
        }

        // Dynamic per-frame FFX / XeSS / FSR2 / FSR3.1 input resolution (`Evaluate*`, Debug level):
        //   `Input Resolution: 1707x960`
        if let Some(pos) = body.find("Input Resolution:") {
            let rest = &body[pos + "Input Resolution:".len()..];
            if let Some((rw, rh)) = parse_leading_dimensions(rest) {
                if rw > 0 && rh > 0 {
                    self.state.render_resolution = Some((rw, rh));
                }
            }
            self.record_eval_activity(ts);
            return;
        }

        // Per-frame upscaler execution markers (`XeSSFeature_*::Evaluate` -> `Executing!!`,
        // `FFXFeature_*` / `FSR2Feature_*` / `FSR31Feature_*` -> `Dispatch!!`, Debug level).
        if body.ends_with("Executing!!") || body.ends_with("Dispatch!!") {
            self.record_eval_activity(ts);
        }
    }

    fn parse_dlss_preset(&mut self, body: &str) {
        // External override (`NvApiHooks.cpp`, Debug level):
        //   `DLSS External override: 13` / `DLSSD External override: 11`
        if let Some(pos) = body.find("DLSSD External override:") {
            if let Some(v) = parse_leading_u32(&body[pos + "DLSSD External override:".len()..]) {
                self.dlssd_presets.external_preset = normalize_dlss_preset_code(v);
                self.dlssd_presets.saw_preset_log = true;
                self.recompute_dlss_preset_letter();
            }
            return;
        }
        if let Some(pos) = body.find("DLSS External override:") {
            if let Some(v) = parse_leading_u32(&body[pos + "DLSS External override:".len()..]) {
                self.dlss_presets.external_preset = normalize_dlss_preset_code(v);
                self.dlss_presets.saw_preset_log = true;
                self.recompute_dlss_preset_letter();
            }
            return;
        }

        let is_dlssd = body.contains("DLSSDFeature::");
        let is_dlss = body.contains("DLSSFeature::");
        if !is_dlss && !is_dlssd {
            return;
        }
        let tracker = if is_dlssd {
            &mut self.dlssd_presets
        } else {
            &mut self.dlss_presets
        };

        // `DLSSFeature::ProcessInitParams` / `DLSSDFeature::ProcessInitParams` (Debug level):
        if body.contains("Preset override active") {
            tracker.override_active = true;
            tracker.saw_preset_log = true;
            tracker.effective_override_by_quality = [None; 6];
            self.recompute_dlss_preset_letter();
            return;
        }

        const PRESET_SLOT_MAPPINGS: [(&str, usize); 6] = [
            ("Preset_Performance ", 0),
            ("Preset_Balanced ", 1),
            ("Preset_Quality ", 2),
            ("Preset_UltraPerformance ", 3),
            ("Preset_UltraQuality ", 4),
            ("Preset_DLAA ", 5),
        ];

        // Restoring original presets when OptiScaler override is disabled:
        //   `Restoring Preset_Quality 5`, `Restoring Preset_UltraQuality 2147483659`, or
        //   `Restoring Preset_UltraPerformance 0` (`NVSDK_NGX_DLSS_Hint_Render_Preset_Default`).
        // A `0` restore hands default control back to NGX/driver and must NOT erase a real
        // non-zero `Original Preset_*` already observed earlier in the session.
        if body.contains("Restoring Preset_") {
            if tracker.override_active {
                tracker.clear_override();
            }
            tracker.saw_preset_log = true;
            for (needle, idx) in PRESET_SLOT_MAPPINGS {
                if let Some(pos) = body.find(needle) {
                    if let Some(v) = parse_leading_u32(&body[pos + needle.len()..]) {
                        if let Some(code) = normalize_dlss_preset_code(v) {
                            tracker.original_by_quality[idx] = Some(code);
                        }
                    }
                    break;
                }
            }
            self.recompute_dlss_preset_letter();
            return;
        }

        // Active / detected presets from game or external driver override:
        //   `Original Preset_Quality 13` or `Original Preset_Quality 2147483659` (`0x80000000 | 11`)
        // If `override_active` was previously true, entering a fresh `Original Preset_*` block
        // means either override is now off (`else` branch) or a new override init is starting
        // (whose immediately following `RenderPreset*` / `Preset override active` lines will
        // re-arm override cleanly).
        // As with `Restoring Preset_*`, a `0` (`NVSDK_NGX_DLSS_Hint_Render_Preset_Default`) value
        // indicates fresh/unresolved `InParameters` (e.g. after switching from FSR/XeSS or creating
        // a new feature before NGX resolves defaults) and must NOT erase a real non-zero preset
        // already learned for that quality tier during this session.
        if body.contains("Original Preset_") {
            if tracker.override_active {
                tracker.clear_override();
            }
            tracker.saw_preset_log = true;
            for (needle, idx) in PRESET_SLOT_MAPPINGS {
                if let Some(pos) = body.find(needle) {
                    if let Some(v) = parse_leading_u32(&body[pos + needle.len()..]) {
                        if let Some(code) = normalize_dlss_preset_code(v) {
                            tracker.original_by_quality[idx] = Some(code);
                        }
                    }
                    break;
                }
            }
            self.recompute_dlss_preset_letter();
            return;
        }

        // OptiScaler config override lines (`DLSSFeature::ProcessInitParams`):
        //   `RenderPresetForAll: 13`, `RenderPresetQuality: 11`, etc.
        // `RenderPresetForAll:` is always logged first in every DLSS override block, so reset
        // per-quality override slots cleanly to prevent stale presets from a previous override.
        if let Some(pos) = body.find("RenderPresetForAll:") {
            if let Some(v) = parse_leading_u32(&body[pos + "RenderPresetForAll:".len()..]) {
                tracker.override_active = true;
                tracker.saw_preset_log = true;
                tracker.preset_for_all = normalize_dlss_preset_code(v);
                tracker.override_by_quality = [None; 6];
                tracker.effective_override_by_quality = [None; 6];
                self.recompute_dlss_preset_letter();
            }
            return;
        }

        const CONFIG_SLOT_MAPPINGS: [(&str, usize); 6] = [
            ("RenderPresetPerformance:", 0),
            ("RenderPresetBalanced:", 1),
            ("RenderPresetQuality:", 2),
            ("RenderPresetUltraPerformance:", 3),
            ("RenderPresetUltraQuality:", 4),
            ("RenderPresetDLAA:", 5),
        ];
        for (needle, idx) in CONFIG_SLOT_MAPPINGS {
            if let Some(pos) = body.find(needle) {
                if let Some(v) = parse_leading_u32(&body[pos + needle.len()..]) {
                    tracker.override_active = true;
                    tracker.saw_preset_log = true;
                    tracker.override_by_quality[idx] = normalize_dlss_preset_code(v);
                    self.recompute_dlss_preset_letter();
                }
                return;
            }
        }

        // Effective overridden presets logged after `Preset override active, config overrides:`:
        //   `Preset_Quality 13`
        for (needle, idx) in PRESET_SLOT_MAPPINGS {
            if let Some(pos) = body.find(needle) {
                if let Some(v) = parse_leading_u32(&body[pos + needle.len()..]) {
                    tracker.override_active = true;
                    tracker.saw_preset_log = true;
                    tracker.effective_override_by_quality[idx] = normalize_dlss_preset_code(v);
                    self.recompute_dlss_preset_letter();
                }
                return;
            }
        }
    }

    fn recompute_dlss_preset_letter(&mut self) {
        let tracker = if self.state.upscaler.as_deref() == Some("DLSSD") {
            &self.dlssd_presets
        } else if self.state.is_dlss_family() {
            &self.dlss_presets
        } else {
            self.state.dlss_preset_letter = None;
            return;
        };
        let quality_idx = self.state.quality_preset.map(|q| match q {
            OptiQualityPreset::Performance => 0,
            OptiQualityPreset::Balanced => 1,
            OptiQualityPreset::Quality => 2,
            OptiQualityPreset::UltraPerformance => 3,
            OptiQualityPreset::UltraQuality => 4,
            OptiQualityPreset::NativeAa => 5,
        });
        let code = tracker.effective_code(quality_idx);
        self.state.dlss_preset_letter = code.and_then(dlss_preset_number_to_letter);
    }
}

/// Strips NVIDIA NGX's high bit (`0x8000_0000`, observed on OptiScaler v0.9.5+ preset reads such as
/// `2147483659 = 0x8000_0000 | 11`) and maps `0` (Default) to `None`.
fn normalize_dlss_preset_code(raw: u32) -> Option<u32> {
    let stripped = raw & 0x7FFF_FFFF;
    if stripped == 0 {
        None
    } else {
        Some(stripped)
    }
}

/// Converts an NVIDIA NGX DLSS render preset integer (with or without bit 31 `0x8000_0000` set:
/// `1` = `A`, ..., `10` = `J`, `11` = `K`, `12` = `L`, `13` = `M`, ..., `15` = `O`) to its preset
/// letter. `0` (Default) and `0x00FF_FFFF` (`NV_PRESET_LATEST`) return `None`.
pub fn dlss_preset_number_to_letter(code: u32) -> Option<String> {
    let stripped = code & 0x7FFF_FFFF;
    if (1..=15).contains(&stripped) {
        let ch = (b'A' + (stripped as u8 - 1)) as char;
        Some(ch.to_string())
    } else {
        None
    }
}

/// Convenience function to parse a complete `OptiScaler.log` string into its latest state.
pub fn parse_optiscaler_log_str(contents: &str) -> OptiScalerState {
    let mut parser = OptiScalerLogParser::new();
    for line in contents.lines() {
        parser.feed_line(line);
    }
    parser.into_state()
}

/// Incremental, read-only `OptiScaler.log` reader that tracks byte offset so repeated reads
/// on large Debug/Trace logs take sub-millisecond time and O(1) RAM, while always starting from
/// byte 0 on initial open so startup GPU/preset lines are never skipped and automatically
/// resetting if the log is recreated/truncated on game restart (`SingleFile=true`).
pub struct OptiScalerLogReader {
    path: PathBuf,
    byte_offset: u64,
    parser: OptiScalerLogParser,
    eval_stale_timeout: Duration,
    last_eval_count: u64,
    last_eval_activity_at: Option<Instant>,
    stale_since_open: bool,
}

impl OptiScalerLogReader {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            byte_offset: 0,
            parser: OptiScalerLogParser::new(),
            eval_stale_timeout: DEFAULT_EVAL_STALE_TIMEOUT,
            last_eval_count: 0,
            last_eval_activity_at: None,
            stale_since_open: false,
        }
    }

    pub fn with_eval_stale_timeout(mut self, timeout: Duration) -> Self {
        self.eval_stale_timeout = timeout;
        self.parser = self.parser.with_eval_stale_timeout(timeout);
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn saw_active_dlss_preset_log(&self) -> bool {
        self.parser.saw_active_dlss_preset_log()
    }

    /// Reads any newly appended bytes from `OptiScaler.log` (read-only) and returns the latest
    /// snapshot. If the file does not exist or cannot be opened yet, returns `Err`.
    pub fn refresh(&mut self) -> Result<OptiScalerState, String> {
        let file = File::open(&self.path)
            .map_err(|err| format!("Could not open {}: {err}", self.path.display()))?;
        let meta = file
            .metadata()
            .map_err(|err| format!("Could not read metadata for {}: {err}", self.path.display()))?;
        let file_len = meta.len();
        let file_mtime = meta.modified().ok();

        // Game restarted and recreated `OptiScaler.log` (`SingleFile=true` truncates on launch).
        if file_len < self.byte_offset {
            self.byte_offset = 0;
            self.parser =
                OptiScalerLogParser::new().with_eval_stale_timeout(self.eval_stale_timeout);
            self.last_eval_count = 0;
            self.last_eval_activity_at = None;
            self.stale_since_open = false;
        }

        let was_initial_read = self.byte_offset == 0 && self.last_eval_count == 0;

        let mut reader = BufReader::with_capacity(64 * 1024, file);
        if self.byte_offset > 0 {
            reader
                .seek(SeekFrom::Start(self.byte_offset))
                .map_err(|err| format!("Could not seek {}: {err}", self.path.display()))?;
        }

        let mut buf = Vec::with_capacity(512);
        let mut trailing_partial: Option<String> = None;
        loop {
            buf.clear();
            let n = reader
                .read_until(b'\n', &mut buf)
                .map_err(|err| format!("Could not read {}: {err}", self.path.display()))?;
            if n == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&buf);
            if buf.ends_with(b"\n") {
                self.parser.feed_line(&text);
                self.byte_offset = self.byte_offset.saturating_add(n as u64);
            } else {
                // Keep byte_offset before an unterminated trailing line so a partial flush is
                // re-read cleanly on the next refresh, while still reflecting it in this snapshot.
                trailing_partial = Some(text.into_owned());
                break;
            }
        }

        let now = Instant::now();
        let new_eval_count = self.parser.eval_count();
        if new_eval_count > self.last_eval_count {
            self.last_eval_count = new_eval_count;
            if was_initial_read {
                let mtime_stale = file_mtime
                    .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
                    .is_some_and(|age| age >= self.eval_stale_timeout);
                self.stale_since_open = mtime_stale;
                self.last_eval_activity_at = if mtime_stale { None } else { Some(now) };
            } else {
                self.stale_since_open = false;
                self.last_eval_activity_at = Some(now);
            }
        }

        let (state, saw_eval_log, partial_bumped_eval) = if let Some(partial) = trailing_partial {
            let mut snapshot = self.parser.clone();
            snapshot.feed_line(&partial);
            let bumped = snapshot.eval_count() > self.last_eval_count;
            let saw_eval = snapshot.saw_eval_log();
            (snapshot.into_state(), saw_eval, bumped)
        } else {
            (
                self.parser.effective_state(),
                self.parser.saw_eval_log(),
                false,
            )
        };

        if saw_eval_log && !partial_bumped_eval && state.has_upscaler_info() {
            let wall_stale = self.stale_since_open
                || self
                    .last_eval_activity_at
                    .is_some_and(|last| now.duration_since(last) >= self.eval_stale_timeout);
            if wall_stale {
                return Ok(state.without_upscaler_info());
            }
        }

        Ok(state)
    }
}

/// Returns `true` if `file_name` matches `OptiScaler.log` or a timestamped `OptiScaler*.log`
/// file created when `SingleFile=false` (case-insensitive).
pub fn is_optiscaler_log_filename(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.starts_with("optiscaler") && lower.ends_with(".log")
}

/// Resolves the active OptiScaler log file from a directory (or returns `dir_or_file` directly if
/// it is already a regular file).
///
/// Inside a folder, scans for `OptiScaler.log` and `OptiScaler*.log` files (supporting both
/// `SingleFile=true` and `SingleFile=false`) and returns the most recently modified file.
/// Ties on modification time prefer `OptiScaler.log`, then the lexicographically largest filename
/// (e.g. highest tick/timestamp suffix). Returns `None` if no matching log exists yet.
pub fn resolve_latest_optiscaler_log(dir_or_file: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(dir_or_file).ok()?;
    if meta.is_file() {
        return Some(dir_or_file.to_path_buf());
    }
    if !meta.is_dir() {
        return None;
    }

    let entries = std::fs::read_dir(dir_or_file).ok()?;
    let mut best: Option<(std::time::SystemTime, bool, String, PathBuf)> = None;

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name_str) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !is_optiscaler_log_filename(name_str) {
            continue;
        }
        let modified = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let lower_name = name_str.to_ascii_lowercase();
        let is_canonical = lower_name == "optiscaler.log";
        let candidate = (modified, is_canonical, lower_name, path);

        let replace = match &best {
            None => true,
            Some(current) => {
                (candidate.0, candidate.1, &candidate.2) > (current.0, current.1, &current.2)
            }
        };
        if replace {
            best = Some(candidate);
        }
    }

    best.map(|(_, _, _, path)| path)
}

/// Incremental, read-only OptiScaler log reader rooted at a game/OptiScaler folder (or direct log
/// file). Automatically picks up newly created `OptiScaler.log` / `OptiScaler_<ticks>.log` files
/// when a game launches or restarts after Watch Folder has already started.
pub struct OptiScalerDirReader {
    source: PathBuf,
    active: Option<OptiScalerLogReader>,
    eval_stale_timeout: Duration,
}

impl OptiScalerDirReader {
    pub fn new(source: PathBuf) -> Self {
        Self {
            source,
            active: None,
            eval_stale_timeout: DEFAULT_EVAL_STALE_TIMEOUT,
        }
    }

    pub fn with_eval_stale_timeout(mut self, timeout: Duration) -> Self {
        self.eval_stale_timeout = timeout;
        if let Some(reader) = self.active.take() {
            self.active = Some(reader.with_eval_stale_timeout(timeout));
        }
        self
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    /// Resolves the latest `OptiScaler*.log` in `source` and incrementally parses any new lines.
    /// Returns `Ok(None)` when `source` exists (or is not yet populated) and has no matching log
    /// file yet, or `Ok(Some((resolved_log_path, state)))` when a log file is present.
    pub fn refresh(&mut self) -> Result<Option<(PathBuf, OptiScalerState)>, String> {
        let Some(resolved) = resolve_latest_optiscaler_log(&self.source) else {
            self.active = None;
            return Ok(None);
        };

        let needs_new_reader = self
            .active
            .as_ref()
            .is_none_or(|reader| reader.path() != resolved.as_path());
        if needs_new_reader {
            self.active = Some(
                OptiScalerLogReader::new(resolved.clone())
                    .with_eval_stale_timeout(self.eval_stale_timeout),
            );
        }

        let reader = self
            .active
            .as_mut()
            .expect("active OptiScalerLogReader was just initialized");
        let state = reader.refresh()?;
        Ok(Some((resolved, state)))
    }
}

/// Applies parsed OptiScaler state to a newly captured `ImageEntry` (auto-labeling with collision
/// disambiguation and populating `Comparison details`). Leaves the entry unchanged if no
/// upscaler information was found.
pub fn apply_optiscaler_to_entry(
    entry: &mut ImageEntry,
    state: &OptiScalerState,
    existing_labels: &[String],
) -> bool {
    if !state.has_upscaler_info() {
        return false;
    }

    if let Some(base_label) = state.format_label(Some((entry.width, entry.height))) {
        entry.label = disambiguate_label(&base_label, existing_labels);
    }

    let mut meta = ImageMetadata::default();
    if let Some(tech) = state.detailed_technology() {
        meta.technology = sanitize_text(&tech, 80);
    }
    if let Some(input) = state.detailed_input() {
        meta.input = sanitize_text(&input, 80);
    }
    if let Some(preset) = state.detailed_preset() {
        meta.preset = sanitize_text(&preset, 80);
    }
    if let Some(res) = state.rendering_resolution_string() {
        meta.rendering_resolution = sanitize_text(&res, 80);
    }
    entry.metadata = meta;
    true
}

/// Populates comparison-level `GPU / hardware` from `OptiScaler.log` if detected and not already
/// filled by the user. Returns `true` if `metadata.gpu` was updated.
pub fn maybe_populate_gpu(metadata: &mut ComparisonMetadata, state: &OptiScalerState) -> bool {
    if !metadata.gpu.trim().is_empty() {
        return false;
    }
    let Some(gpu) = state.gpu_name.as_deref() else {
        return false;
    };
    let cleaned = sanitize_text(gpu, 120);
    if cleaned.is_empty() {
        return false;
    }
    metadata.gpu = cleaned;
    true
}

/// Ensures auto-generated labels are unique across the current comparison session by appending
/// ` (2)`, ` (3)`, ... when an identical label already exists (case-insensitive).
pub fn disambiguate_label(base: &str, existing_labels: &[String]) -> String {
    let base_clean = sanitize_text(base, MAX_LABEL_CHARS);
    if !existing_labels
        .iter()
        .any(|l| l.eq_ignore_ascii_case(&base_clean))
    {
        return base_clean;
    }
    for n in 2usize..=999 {
        let suffix = format!(" ({n})");
        let max_prefix = MAX_LABEL_CHARS.saturating_sub(suffix.len());
        let prefix: String = base_clean.chars().take(max_prefix).collect();
        let candidate = format!("{}{}", prefix.trim_end(), suffix);
        if !existing_labels
            .iter()
            .any(|l| l.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    base_clean
}

fn parse_spdlog_prefix(line: &str) -> (&str, bool, Option<f64>, bool) {
    // Pattern 1 (default `OptiScaler/Logger.cpp`): `[HH:MM:SS.ffffff] [L] <message>`
    if let Some(after_ts) = line.strip_prefix('[') {
        if let Some(close_ts) = after_ts.find("] [") {
            if let Some(ts) = parse_timestamp_secs(&after_ts[..close_ts]) {
                let after_level_open = &after_ts[close_ts + 3..];
                if let Some(close_lvl) = after_level_open.find("] ") {
                    let level = after_level_open[..close_lvl].trim();
                    let is_debug_or_trace =
                        matches!(level, "D" | "T" | "d" | "t" | "debug" | "trace");
                    return (
                        &after_level_open[close_lvl + 2..],
                        true,
                        Some(ts),
                        is_debug_or_trace,
                    );
                }
            }
        }
    }

    // Pattern 2 (`#ifdef LOG_ASYNC`): `HH:MM:SS.ffffff\tL\t<message>`
    if let Some(tab1) = line.find('\t') {
        if let Some(ts) = parse_timestamp_secs(&line[..tab1]) {
            let rest = &line[tab1 + 1..];
            if let Some(tab2) = rest.find('\t') {
                let level = rest[..tab2].trim();
                let is_debug_or_trace = matches!(level, "D" | "T" | "d" | "t" | "debug" | "trace");
                return (&rest[tab2 + 1..], true, Some(ts), is_debug_or_trace);
            }
        }
    }

    (line, false, None, false)
}

fn parse_timestamp_secs(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    if bytes.len() < 8
        || !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || bytes[2] != b':'
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
        || bytes[5] != b':'
        || !bytes[6].is_ascii_digit()
        || !bytes[7].is_ascii_digit()
    {
        return None;
    }
    let hours = ((bytes[0] - b'0') * 10 + (bytes[1] - b'0')) as u32;
    let mins = ((bytes[3] - b'0') * 10 + (bytes[4] - b'0')) as u32;
    let secs = ((bytes[6] - b'0') * 10 + (bytes[7] - b'0')) as u32;
    if hours > 23 || mins > 59 || secs > 60 {
        return None;
    }
    let mut frac = 0.0_f64;
    if bytes.len() > 8 && bytes[8] == b'.' {
        let mut scale = 0.1_f64;
        for &b in &bytes[9..] {
            if !b.is_ascii_digit() {
                break;
            }
            frac += ((b - b'0') as f64) * scale;
            scale *= 0.1;
        }
    }
    Some((hours * 3600 + mins * 60 + secs) as f64 + frac)
}

/// Computes elapsed seconds from `earlier` to `later` for `HH:MM:SS.ffffff` timestamps,
/// handling midnight wraparound cleanly while clamping small out-of-order thread jitter to `0.0`.
fn timestamp_delta_secs(earlier: f64, later: f64) -> f64 {
    if later >= earlier {
        later - earlier
    } else if earlier - later > 43_200.0 {
        (86_400.0 - earlier) + later
    } else {
        0.0
    }
}

fn is_gpu_detail_line(trimmed: &str) -> bool {
    trimmed.starts_with("vendorId:")
        || trimmed.starts_with("dxgi is dxvk:")
        || trimmed.starts_with("Upscaler support")
        || trimmed.starts_with("deviceId:")
}

fn extract_between<'a>(haystack: &'a str, start_pat: &str, end_pat: &str) -> Option<&'a str> {
    let start = haystack.find(start_pat)? + start_pat.len();
    let rest = &haystack[start..];
    let end = rest.find(end_pat)?;
    let slice = rest[..end].trim();
    if slice.is_empty() {
        None
    } else {
        Some(slice)
    }
}

fn normalize_upscaler_name(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_end_matches(['.', ',', '!', ';'])
        .trim()
        .strip_suffix(" w/Dx12")
        .unwrap_or(raw.trim().trim_end_matches(['.', ',', '!', ';']).trim())
        .trim();

    match trimmed.to_ascii_lowercase().as_str() {
        "xess" => "XeSS".to_string(),
        "dlss" => "DLSS".to_string(),
        "dlssd" => "DLSSD".to_string(),
        "fsr21" => "FSR 2.1.2".to_string(),
        "fsr22" => "FSR 2.2.1".to_string(),
        "fsr31" => "FSR 3.1".to_string(),
        "ffx" => "FSR 3.X".to_string(),
        _ => sanitize_text(trimmed, 40),
    }
}

fn extract_semver_token(s: &str) -> Option<String> {
    let token: String = s
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let trimmed = token.trim_matches('.');
    if trimmed.contains('.') && trimmed.chars().any(|c| c.is_ascii_digit()) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn parse_leading_dimensions(s: &str) -> Option<(u32, u32)> {
    let trimmed = s.trim_start();
    let w_end = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if w_end == 0 {
        return None;
    }
    let w: u32 = trimmed[..w_end].parse().ok()?;
    let after_w = &trimmed[w_end..];
    let after_x = after_w
        .strip_prefix('x')
        .or_else(|| after_w.strip_prefix('X'))?;
    let h_end = after_x
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after_x.len());
    if h_end == 0 {
        return None;
    }
    let h: u32 = after_x[..h_end].parse().ok()?;
    Some((w, h))
}

fn parse_leading_i32(s: &str) -> Option<i32> {
    let trimmed = s.trim_start();
    let mut end = 0usize;
    for (idx, ch) in trimmed.char_indices() {
        if (idx == 0 && ch == '-') || ch.is_ascii_digit() {
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        None
    } else {
        trimmed[..end].parse().ok()
    }
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    let trimmed = s.trim_start();
    let end = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if end == 0 {
        None
    } else {
        trimmed[..end].parse().ok()
    }
}

/// Returns `true` for generic engine/placeholder `ProductName` strings that some games leave in
/// their `.exe` version resources (so path-based inference can produce the real game title).
fn is_generic_game_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "" | "unreal engine"
            | "unrealengine"
            | "unreal engine 4"
            | "unreal engine 5"
            | "unity"
            | "unityplayer"
            | "bootstrap"
            | "bootstrappackagedgame"
            | "game"
            | "application"
            | "shipping"
            | "client"
            | "launcher"
            | "unknown"
            | "none"
    )
}

fn is_windows_drive_segment(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn looks_like_file_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    lower.ends_with(".log")
        || lower.ends_with(".ini")
        || lower.ends_with(".exe")
        || lower.ends_with(".dll")
}

fn is_ue_platform_segment(lower: &str) -> bool {
    matches!(lower, "win64" | "win32" | "wingdk" | "windows" | "linux")
        || lower.starts_with("win64")
        || lower.starts_with("linux")
}

fn is_generic_path_segment(seg: &str) -> bool {
    let lower = seg.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower.starts_with("x64_")
        || lower.starts_with("x86_")
        || lower.starts_with("win64")
        || lower.starts_with("win32")
        || lower.starts_with("linux")
        || lower.starts_with("bin_")
    {
        return true;
    }
    matches!(
        lower.as_str(),
        "bin"
            | "bin64"
            | "bin32"
            | "binaries"
            | "x64"
            | "x86"
            | "x86_64"
            | "amd64"
            | "arm64"
            | "wingdk"
            | "windows"
            | "dx12"
            | "dx11"
            | "d3d12"
            | "d3d11"
            | "vulkan"
            | "vk"
            | "shipping"
            | "retail"
            | "release"
            | "debug"
            | "build"
            | "dist"
            | "content"
            | "engine"
            | "game"
            | "games"
            | "data"
            | "exe"
            | "pc"
            | "pc_dx12"
            | "pc_dx11"
            | "pc_vk"
            | "steam"
            | "steamapps"
            | "common"
            | "steamlibrary"
            | "compatdata"
            | "pfx"
            | "prefixes"
            | "prefix"
            | "drive_c"
            | "dosdevices"
            | "proton"
            | "wine"
            | "steamuser"
            | "heroic"
            | "lutris"
            | "bottles"
            | "gog"
            | "epic"
            | "epic games"
            | "gog games"
            | "gog galaxy"
            | "xboxgames"
            | "ea games"
            | "origin games"
            | "ubisoft game launcher"
            | "program files"
            | "program files (x86)"
            | "users"
            | "home"
            | "desktop"
            | "documents"
            | "downloads"
            | "videos"
            | "wideo"
            | "pictures"
            | "screenshots"
            | "appdata"
            | "local"
            | "roaming"
            | "share"
            | "flatpak"
            | "app"
            | "default"
            | "temp"
            | "tmp"
            | "var"
            | "opt"
            | "usr"
            | "mnt"
            | "run"
            | "media"
            | "optiscaler"
            | "mods"
            | "plugins"
            | "reshade"
            | "specialk"
            | "special k"
            | "nvidia"
            | "amd"
            | "intel"
            | "root"
            | "system32"
            | "syswow64"
    )
}

fn clean_inferred_game_title(candidate: &str) -> Option<String> {
    let cleaned = sanitize_text(candidate.trim(), 120);
    if cleaned.is_empty()
        || is_generic_path_segment(&cleaned)
        || is_generic_game_name(&cleaned)
        || cleaned.starts_with('.')
    {
        None
    } else {
        Some(cleaned)
    }
}

/// Infers a clean game title from an OptiScaler `DllPath` or game/OptiScaler folder path (handles
/// both `\` and `/` separators, Linux paths, and Wine/Proton `Z:\home\...` paths). Prefers
/// unambiguous storefront/library paths (`steamapps/common`, `Epic Games`, `GOG Galaxy/Games`,
/// `GOG Games`, `XboxGames`, `EA Games`, `Ubisoft Game Launcher/Games`, `Heroic`, `Lutris`,
/// `Games`), then Unreal Engine `<Game>/Binaries/<Win64|Linux>`, then walks backwards skipping
/// generic runtime/architecture/prefix/system folders. Returns `None` rather than a bogus name.
pub fn infer_game_title_from_game_path(raw_path: &str) -> Option<String> {
    let mut segments: Vec<&str> = raw_path
        .trim()
        .trim_matches('"')
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && *s != "." && *s != ".." && *s != "?" && !is_windows_drive_segment(s)
        })
        .collect();

    if let Some(&last) = segments.last() {
        if looks_like_file_segment(last) {
            segments.pop();
        }
    }
    if segments.is_empty() {
        return None;
    }

    let lower_segs: Vec<String> = segments.iter().map(|s| s.to_ascii_lowercase()).collect();

    // Tier 1a: Specific storefront / launcher root markers (checked before generic `Games` so
    // Linux paths like `/home/user/Games/Heroic/<Game>` or `Z:\home\user\Games\Steam\steamapps\common\<Game>`
    // resolve to the game rather than the launcher subfolder).
    for i in 0..lower_segs.len() {
        let next_idx = match lower_segs[i].as_str() {
            "steamapps" if lower_segs.get(i + 1).map(String::as_str) == Some("common") => {
                Some(i + 2)
            }
            "gog galaxy" if lower_segs.get(i + 1).map(String::as_str) == Some("games") => {
                Some(i + 2)
            }
            "ubisoft game launcher"
                if lower_segs.get(i + 1).map(String::as_str) == Some("games") =>
            {
                Some(i + 2)
            }
            "epic games" | "gog games" | "xboxgames" | "ea games" | "origin games" | "heroic"
            | "lutris" => Some(i + 1),
            _ => None,
        };
        if let Some(idx) = next_idx {
            if let Some(&cand) = segments.get(idx) {
                if let Some(title) = clean_inferred_game_title(cand) {
                    return Some(title);
                }
            }
        }
    }

    // Tier 1b: Generic `Games/<Game>` root folder (after specific storefronts/launchers).
    for i in 0..lower_segs.len() {
        if lower_segs[i] == "games" {
            if let Some(&cand) = segments.get(i + 1) {
                if let Some(title) = clean_inferred_game_title(cand) {
                    return Some(title);
                }
            }
        }
    }

    // Tier 2: Unreal Engine `<Game>\Binaries\<Win64|Win32|WinGDK|Windows|Linux>` layout.
    for i in 1..lower_segs.len() {
        if lower_segs[i] == "binaries"
            && lower_segs
                .get(i + 1)
                .is_some_and(|next| is_ue_platform_segment(next))
        {
            if let Some(title) = clean_inferred_game_title(segments[i - 1]) {
                return Some(title);
            }
        }
    }

    // Tier 3: Walk backwards skipping generic binary/platform/mod/prefix/system folders, never
    // treating a Windows/Unix username (`Users/<name>`, `home/<name>`, `run/media/<name>`),
    // Flatpak app ID (`app/<id>`), or Proton Steam AppID (`compatdata/<id>`) as a game title.
    for i in (0..segments.len()).rev() {
        if i > 0 && matches!(lower_segs[i - 1].as_str(), "users" | "home" | "compatdata") {
            continue;
        }
        if i > 1 && lower_segs[i - 2] == "run" && lower_segs[i - 1] == "media" {
            continue;
        }
        if i > 0 && lower_segs[i - 1] == "app" && segments[i].contains('.') {
            continue;
        }
        if let Some(title) = clean_inferred_game_title(segments[i]) {
            return Some(title);
        }
    }

    None
}
