pub mod comparison_file;
pub mod diagnostics;
pub mod embedded_metadata;
pub mod geometry;
pub mod hdr;
pub mod icons;
pub mod loader;
pub mod model;
pub mod optiscaler;
pub mod renderer;
pub mod session;
pub mod state;
pub mod ui;
pub mod watch_folder;
pub mod wic;
pub mod win32_move;

use std::ffi::OsString;
use std::path::PathBuf;

/// Parses optional image file paths passed as CLI arguments to the executable.
/// Skips `argv[0]`. Supports `--` to terminate flag parsing so filenames beginning with `-` work.
pub fn parse_cli_paths<I>(args: I) -> Vec<PathBuf>
where
    I: IntoIterator<Item = OsString>,
{
    let mut paths = Vec::new();
    let mut treat_all_as_paths = false;

    for arg in args.into_iter().skip(1) {
        if !treat_all_as_paths {
            if arg == "--" {
                treat_all_as_paths = true;
                continue;
            }
            if let Some(s) = arg.to_str() {
                if s.starts_with('-') {
                    continue;
                }
            }
        }
        if !arg.is_empty() {
            paths.push(PathBuf::from(arg));
        }
    }
    paths
}

/// Formats the user-facing version string (`Version <version>+<short-sha>`) matching the
/// Web/PWA Help modal, falling back cleanly to `Version <version>` when no valid commit SHA
/// is available (for example, when built from a source tarball outside a git repository).
pub fn format_app_version_label(version: &str, git_sha: Option<&str>) -> String {
    let version = version.trim();
    if let Some(raw_sha) = git_sha {
        let trimmed = raw_sha.trim();
        if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            let short: String = trimmed
                .chars()
                .take(8)
                .map(|c| c.to_ascii_lowercase())
                .collect();
            return format!("Version {version}+{short}");
        }
    }
    format!("Version {version}")
}

/// Returns the platform-standard application config directory inside `base`:
/// - Windows: `<base>\UpscaleCompare` (`%APPDATA%\UpscaleCompare`)
/// - Linux / Unix: `<base>/upscale-compare` (`$XDG_CONFIG_HOME/upscale-compare` or `~/.config/upscale-compare`)
pub fn resolve_app_config_dir(base: &std::path::Path, is_windows: bool) -> PathBuf {
    let folder = if is_windows {
        "UpscaleCompare"
    } else {
        "upscale-compare"
    };
    base.join(folder)
}

/// Returns the platform-standard per-user application config directory:
/// - Windows: `%APPDATA%\UpscaleCompare`
/// - Linux / Unix: `$XDG_CONFIG_HOME/upscale-compare` (falling back to `~/.config/upscale-compare`)
pub fn app_config_dir() -> Option<PathBuf> {
    let base = dirs::config_dir()?;
    Some(resolve_app_config_dir(&base, cfg!(target_os = "windows")))
}

/// Returns the build-time version label (`Version <Cargo.toml version>+<8-char-sha>` or
/// `Version <Cargo.toml version>` outside a git repository).
pub fn app_version_label() -> String {
    format_app_version_label(
        env!("CARGO_PKG_VERSION"),
        option_env!("UPSCALE_COMPARE_GIT_SHA"),
    )
}
