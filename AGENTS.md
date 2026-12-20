# AGENTS.md

Durable engineering reference for coding agents working in `upscale-compare`.
Keep this file concise and invariant-focused — do **not** use it as a per-PR changelog or progress diary.

## Architecture & Platform Boundaries

- **Web / PWA (`src/`, `shared/`)**: React + TypeScript + Vite SPA/PWA continuously deployed from `main` via `.github/workflows/deploy-pages.yml`. Web has **no SemVer** — the About modal displays the commit identifier only.
- **Android APK (`android/`)**: Capacitor WebView wrapper sharing `src/` and `shared/`, built into offline-signed SemVer releases (`vX.Y.Z`, versioned in `android/release.properties`). Every change in `src/` or `shared/` must preserve Android APK compatibility.
- **Windows Native (`windows/`)**: Pure Rust desktop `.exe` using `eframe`/`egui` + `wgpu` (Direct3D 12 + DirectComposition), zero WebView/Electron. Independently versioned with SemVer (`windows-vX.Y.Z` in `windows/Cargo.toml`) and built via `.github/workflows/windows.yml`.
- **Do not modify unless explicitly requested**: `worker/` (deferred Share Comparison backend), `research/`, `docs/analysis/`, and `.agents/environment.json`.

## Core Product & UX Invariants

- **Pixel fidelity**: Never alter, re-encode, or copy original image bytes. `100%` zoom must map 1 source pixel to exactly 1 physical screen pixel. Preserve aspect ratios and switch images/geometry atomically (no intermediate stretched frames).
- **Session & single-image flow**: Support `1–10` images per session on Web/PWA and Android, and `1–20` images per session on Windows Rust (with simultaneous Side-by-Side panes capped at `10`). In single-image view, keep 2-image controls visible but `disabled`, and show `+ Add image` in Slot B. Show the `Image size mismatch` dialog at most once per session.
- **Multi-pane Side-by-Side**: Single-row `2–10` panes (`PANES` selector when 3+ images are loaded, automatic slot-swap preventing duplicate active panes, bottom bar omitting `Swap` for 3+ panes) is for **Windows Rust and Desktop WWW/PWA only**. Mobile WWW/PWA and Android APK remain 2-pane.
- **Zoom presets**: The `600%` zoom preset is **mobile WWW/PWA and Android APK only** — never add it to Desktop WWW/PWA or Windows Rust.
- **Modals & dropdowns**: Keep modal headers/footers pinned with dark, rounded, overflow-only custom scrollbars. Do not impose artificial fixed `max-height` caps on `A`–`J` image-selector dropdowns (bound only by available viewport space), and isolate mouse-wheel scrolling over dropdowns from stage zoom.
- **Camera stability**: Changing reference Slot `A` or swapping images under `Match Width` / `Match Height` must preserve resolution-stable camera/zoom framing.

## Windows Rust (`windows/`) Guardrails

- **DirectComposition & MPO bypass (`windows/src/renderer.rs`, `windows/src/win32_move.rs`, `windows/src/ui.rs`)**: Preserve DX12 DirectComposition (`Dx12SwapchainKind::DxgiFromVisual`) with `DXGI_ALPHA_MODE_PREMULTIPLIED` and its fallback chain (DX12 DirectComposition Mailbox → DX12 HWND → Vulkan/GLES). This bypasses hardware MPO to prevent green flashes on Windows 11 / 180 Hz / RTX GPUs.
- **Windows Defender hygiene**: Avoid suspicious Win32 or screen-capture hooks and keep the standard unstripped multi-CGU `[profile.release]` in `windows/Cargo.toml` so unsigned builds do not trigger Defender heuristics (`Behavior:Win32/DefenseEvasion.A!ml`).
- **Read-only formats & HDR (`windows/src/loader.rs`, `windows/src/hdr.rs`)**: Support PNG, JPEG, WebP, BMP, AVIF, JXL, and JXR read-only, with deterministic stateless HDR-to-SDR tone mapping anchored to ITU-R BT.2408 (`203 nits`).

## Workflow, Verification & Release Conventions

- **General rules**: Write all code, UI copy, docs, commits, and PRs in English. Preserve the `AGPL-3.0-only` license (`LICENSE`). Never provision paid cloud resources or trigger live deployments.
- **Never skip, disable, or weaken tests.** Run all checks relevant to touched areas:
  - **Formatting**: `npm run format:check` (and `git diff --check`)
  - **Web / shared (`src/`, `shared/`)**: `npm run typecheck`, `npm run build`, `npm test`, `npm run test:e2e`, `npm run test:demo`, `npm run test:pwa:build`
  - **Android web compatibility**: `npm run test:android:web` (plus `npm run test:android:release` for release changes)
  - **Windows Rust (`windows/`)**: `cargo test --locked` (run in `windows/`; CI also runs `cargo build --release --locked` on `windows-latest`)
- **PRs & Releases**:
  - Always open a separate PR targeting `main`. Never auto-merge, never push tags, and never create GitHub Releases directly from the agent VM (it cannot upload release assets to `uploads.github.com`).
  - For release-bump PRs (`windows-vX.Y.Z` or Android `vX.Y.Z`), include a ready-to-paste local PowerShell 7 (`pwsh`) publish script in the PR response that:
    - matches the previous release's changelog and asset naming format,
    - creates a fresh working folder on `D:\`,
    - auto-detects the CI Run ID and artifact via `gh` (zero manual `Read-Host` prompts for artifact names),
    - writes release notes using a literal `@' ... '@` here-string with `-Encoding utf8NoBOM`.
