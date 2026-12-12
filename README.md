<p align="center">
  <img src="public/favicon.svg" width="72" height="72" alt="Upscale Compare logo">
</p>

# Upscale Compare

**See the difference between your game screenshots.**

Compare DLSS, FSR, XeSS, other anti-aliasing methods or any two images with synchronized
zoom and precise pixel inspection. Open up to ten screenshots, choose your A/B
pair, and inspect the originals locally.

**[Open the web app](https://kuba25x.github.io/upscale-compare/) ·
[Download for Windows](https://github.com/Kuba25x/upscale-compare/releases?q=Windows) ·
[Download for Android](https://github.com/Kuba25x/upscale-compare/releases?q=Android) ·
[Report an issue](https://github.com/Kuba25x/upscale-compare/issues)**

## Made for close inspection

- **Split Screen** with a draggable divider, or synchronized **Side-by-Side**.
- **Fit, 100%, 200% and 400%** zoom. At 100%, one source pixel maps to one physical
  display pixel, including on high-density screens.
- Mouse-wheel zoom, drag-to-pan, one-finger pan and two-finger pinch.
- Up to ten PNG, JPEG or static WebP originals (plus BMP, AVIF, JXL and JXR with HDR-to-SDR tone mapping on Windows), editable labels and quick A/B swapping.
- Correct aspect ratios and common pixel scale for images with different dimensions.
- Minimalist comparison mode on Android and mobile web; native fullscreen on Windows and desktop browsers.
- A compact Android landscape interface with expandable image controls.
- **Original bytes stay intact:** importing/comparing never recompresses or resizes
  the source files. Fit scales the displayed view, not the file.

## Screenshots

Compare bilinear and Lanczos upscaling on a photograph of the Galactic Center.
[Image credit and capture details](docs/SCREENSHOTS.md).

**Desktop**

![Desktop Split Screen comparing two upscales of the Galactic Center](docs/images/desktop-split.jpg)

**Mobile portrait**

<img src="docs/images/mobile-portrait-split.jpg" width="360" alt="Portrait Split Screen with the zoom controls below the Galactic Center detail">

**Mobile landscape**

![Landscape Split Screen with a compact toolbar above the Galactic Center panorama](docs/images/mobile-landscape-split.jpg)

## Web, Windows or Android?

|                         | Web / PWA                                              | Windows (`.exe`)                                                | Android APK                                           |
| ----------------------- | ------------------------------------------------------ | --------------------------------------------------------------- | ----------------------------------------------------- |
| Start                   | Open the link in a modern browser                      | Run `upscale-compare.exe` from Releases                         | Install the APK from Releases                         |
| Local comparison        | Yes; no image upload                                   | Yes; native Rust app, no browser engine                         | Yes; bundled app works offline                        |
| Offline start           | After app resources are cached; browser may evict them | Always offline; standalone `.exe`                               | App resources are bundled                             |
| Image selection         | Browser file input                                     | Native Windows file picker, drag-and-drop, or CLI paths         | System Photo Picker; Browse files / Files alternative |
| Session storage         | Last comparison and originals in browser storage       | File paths, labels and view state in `%APPDATA%\UpscaleCompare` | Original copies and session in private app storage    |
| File ceiling            | 20 MiB per file                                        | 512 MiB per file                                                | Provisional 256 MiB per file                          |
| Image bounds            | 36 million pixels; 16,384 pixels per side              | 64 million pixels; 16,384 pixels per side                       | Same pixel/dimension bounds                           |
| Public Share Comparison | Unavailable                                            | Unavailable                                                     | Unavailable                                           |

All three versions accept one to ten images and share the comparison geometry.
A file passing the Android size ceiling is not guaranteed to decode successfully.
4K/8K memory use depends on the device and WebView; Xiaomi 15T / Android 16
qualification is still pending.

The PWA uses the same comparison interface as the browser page. Its cache contains
app resources, never your screenshots or metadata. Installation does not guarantee
offline readiness. The APK instead bundles its resources and restores private
originals and session state. Cloud-backed files must finish downloading before
either version can import them offline.

## Use the web app or install the PWA

1. [Open Upscale Compare](https://kuba25x.github.io/upscale-compare/) online and choose
   up to ten local PNG, JPEG or static WebP screenshots. Compare in Split Screen
   or Side-by-Side; your originals are never recompressed or uploaded.
2. For offline use, open **Help & About** on a phone or **Keyboard shortcuts (?)**
   on a computer. Under **Installation and offline**, wait for **App resources are
   ready offline**.
3. In Android Chrome's menu, choose **Install app** or **Add to Home screen** and
   confirm installation. Open the app from its icon. Menu wording varies by browser.

Offline works in a regular tab too. Refreshing or reopening restores the last
local comparison. Browsers can evict saved data. Reconnect if the app cannot
open offline. Updates wait until all existing tabs and app windows close.

On the web, installed PWAs, and Android, open **Manage Images** to add, replace,
or remove screenshots. **Image Alignment** can keep original pixel sizes or
scale B proportionally to match the width or height of A. **Clear comparison**
removes the saved session and its local copies. Closing the dialog returns to the viewer
with one to ten images, or to **Upload Images** when no images remain.
On phones, edit any screenshot label in **Manage Images** in either orientation.
The landscape **Images** panel provides quick A/B selection and swapping. Both
orientations show the current zoom in the compact zoom selector. **Help & About**
is available in **Manage Images** and on the phone landing screen.

[Installation, supported browsers and limits](docs/PWA.md) ·
[Manual release and phone checklist](docs/PWA_RELEASE_QA.md)

## Download and run on Windows

Requires **64-bit Windows 10 or Windows 11**. Pure native Rust executable with no
browser engine, no WebView/WebView2, and no installation step.

1. Open [**Upscale Compare for Windows v1.2.0**](https://github.com/Kuba25x/upscale-compare/releases/tag/windows-v1.2.0) (or browse [all Windows releases](https://github.com/Kuba25x/upscale-compare/releases?q=Windows)) and download `upscale-compare.exe` under **Assets**.
2. Run `upscale-compare.exe` and open up to ten PNG, JPEG, static WebP, BMP,
   AVIF, JXL or JXR screenshots via the file picker, drag-and-drop, or
   command-line arguments. HDR screenshots (such as 16-bit float scRGB JXR or
   10/12-bit PQ/HLG AVIF and JXL) are automatically tone-mapped to SDR for
   consistent comparison on standard displays.

**Windows SmartScreen:** Because this is a free open-source project built via
public GitHub Actions without a paid code-signing certificate, Windows SmartScreen
may warn on first launch. Choose **More info** → **Run anyway**, or verify the
executable against `SHA256SUMS` on the release page.

Originals are read in place and never modified, recompressed or copied into app
storage. Session restoration (`%APPDATA%\UpscaleCompare\session.json`) stores only
file paths, labels, alignment and view state.

[Native Windows architecture and build details](windows/README.md)

## Download and install Android

Requires **Android 7.0 or later** and an up-to-date Android System WebView.
No computer or developer tools are needed.

1. Open [**Upscale Compare for Android v1.1.1**](https://github.com/Kuba25x/upscale-compare/releases/tag/v1.1.1) (or browse [all Android releases](https://github.com/Kuba25x/upscale-compare/releases?q=Android)) and download `upscale-compare-1.1.1.apk` under **Assets**.
2. Open the downloaded file. If prompted, allow **Install unknown apps** for
   your browser or file manager, then return to the installer.
3. Tap **Install**, open Upscale Compare and select up to ten screenshots.

**Moving from a debug Preview:** keep your original screenshots outside the app and
record any labels or alignment settings you need. Uninstall the Preview before
installing v1.0.0. Android rejects in-place updates across these signing keys.
Uninstalling clears private copies and the saved comparison. Reimport the originals
after installation. Keep the stable app installed for future owner-signed updates.

The same release page provides checksums, the signing fingerprint and corresponding source.

Originals are streamed into private app storage with SHA-256 verification. Your
source files are not edited or deleted. A completed session can be restored
offline after restarting the app. Use **Clear comparison** to remove its private
copies; uninstalling or clearing app data deletes the session and stored originals.
Copies use real device space: up to 1 GiB per committed comparison, with a bounded
replacement allowance and a free-space reserve. See [storage and limits](docs/ANDROID.md#storage-and-lifecycle).

[Android guide and device checklist](docs/ANDROID.md) ·
[Owner release/signing runbook](docs/RELEASE_1_0_GUIDE.md)

## Quick start for contributors

For the local frontend-only version, no Cloudflare account is needed:

```sh
npm ci
npm run dev:demo
```

Open the URL printed by Vite. Use Node 24 in CI (minimum Node 22.12 for the web
toolchain). Android builds use pinned Node 24.19.0, npm 11.9.0, JDK 21 and the
committed Gradle wrapper.

```sh
npm run build
npm test
npm run test:e2e
npm run test:demo
npm run test:android:web
npm run test:pwa:build
```

For the native Windows Rust desktop app in [`windows/`](windows/README.md) (Rust 1.85+):

```sh
cd windows
cargo test
cargo build --release
```

See [development and controls](docs/DEVELOPMENT.md),
[testing](docs/TESTING.md), [contributing](CONTRIBUTING.md),
[Windows native builds](windows/README.md) and [Android builds](docs/ANDROID.md). New UI strings, code and documentation are in English.

## Technical documentation

Public sharing remains unavailable. Backend code and local test tools are retained
for development; production Cloudflare workflows remain locked. No preview release
enables hosting, public uploads or billing. Web production builds now register a
[private offline app shell](docs/PWA_BUILDS.md) after load. Development and Android
exclude this integration. [Release qualification](docs/PWA_RELEASE_QA.md) separates
automated checks from physical-device and hosted-site acceptance; no deployment
is implied by the source or documentation.

| Topic                                     | Documentation                                                                                                                                  |
| ----------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| Architecture and API                      | [Architecture](docs/ARCHITECTURE.md), [API](docs/API.md)                                                                                       |
| Original bytes and image geometry         | [Fidelity and restoration](docs/ORIGINAL_FIDELITY.md), [resource limits](docs/RESOURCE_LIMITS.md)                                              |
| Security, privacy and deletion            | [Security](SECURITY.md), [privacy](docs/PRIVACY.md)                                                                                            |
| Deployment and production locks           | [Deployment](docs/DEPLOYMENT.md), [operations](docs/OPERATIONS.md)                                                                             |
| Cost policy and emergency stop            | [Free-tier operations](docs/FREE_TIER_OPERATIONS.md), [cost controls](docs/COST_CONTROLS.md)                                                   |
| Local sharing tests and recovery          | [Validation](docs/LOCAL_SHARING_VALIDATION.md), [recovery](docs/PUBLICATION_RECOVERY.md), [retries](docs/PUBLICATION_RETRIES.md)               |
| Research and outstanding feasibility work | [Sharing](docs/FREE_SHARING_FEASIBILITY.md), [storage](docs/FREE_STORAGE_RESEARCH.md), [execution](docs/FREE_VALIDATION_EXECUTION_RESEARCH.md) |
| Project status                            | [Progress](PROGRESS.md)                                                                                                                        |

## License

Upscale Compare is licensed under **AGPL-3.0-only**. See [LICENSE](LICENSE).
Redistributing an APK requires its Corresponding Source and applicable notices;
modified hosted versions also have network-source obligations.

[Frontend dependency notices](public/third-party-licenses.txt) are generated with
npm run notices. Android adds Capacitor, tslib and native runtime notices to the APK;
the release preparation bundle includes exact project/dependency source and a
resolved inventory. See [distribution requirements](docs/ANDROID_RELEASE.md#license-and-dependency-distribution).
