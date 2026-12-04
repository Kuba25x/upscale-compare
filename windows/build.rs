use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    emit_git_commit_sha();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    let major: u16 = env::var("CARGO_PKG_VERSION_MAJOR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let minor: u16 = env::var("CARGO_PKG_VERSION_MINOR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let patch: u16 = env::var("CARGO_PKG_VERSION_PATCH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let version_dot = format!("{major}.{minor}.{patch}.0");
    let version_comma = format!("{major},{minor},{patch},0");

    let ico_path = out_dir.join("app.ico");
    let grab_cur_path = out_dir.join("grab.cur");
    let grabbing_cur_path = out_dir.join("grabbing.cur");
    let manifest_path = out_dir.join("app.manifest");
    let rc_path = out_dir.join("app.rc");

    fs::write(&ico_path, build_brand_ico(&[16, 32, 48, 64]))
        .expect("failed to write Windows application icon");
    fs::write(&grab_cur_path, build_hand_cur(&[32, 40, 48, 56, 64], false))
        .expect("failed to write Windows grab cursor");
    fs::write(
        &grabbing_cur_path,
        build_hand_cur(&[32, 40, 48, 56, 64], true),
    )
    .expect("failed to write Windows grabbing cursor");
    fs::write(&manifest_path, build_manifest(&version_dot))
        .expect("failed to write Windows application manifest");
    fs::write(&rc_path, build_rc(&version_dot, &version_comma))
        .expect("failed to write Windows resource script");

    match target_env.as_str() {
        "msvc" => compile_msvc_resources(&out_dir, &rc_path, &target_arch),
        "gnu" => compile_gnu_resources(&out_dir, &rc_path, &target_arch),
        other => {
            println!(
                "cargo:warning=Skipping Windows resource embedding for unknown target_env={other}"
            );
        }
    }
}

fn emit_git_commit_sha() {
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");

    if let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") {
        let manifest_path = PathBuf::from(&manifest_dir);
        if let Some(git_dir) = find_git_dir(&manifest_path) {
            let head_path = git_dir.join("HEAD");
            if head_path.is_file() {
                println!("cargo:rerun-if-changed={}", head_path.display());
                if let Ok(head_contents) = fs::read_to_string(&head_path) {
                    if let Some(ref_name) = head_contents.trim().strip_prefix("ref: ") {
                        let ref_path = git_dir.join(ref_name.trim());
                        if ref_path.is_file() {
                            println!("cargo:rerun-if-changed={}", ref_path.display());
                        }
                        let packed_refs = git_dir.join("packed-refs");
                        if packed_refs.is_file() {
                            println!("cargo:rerun-if-changed={}", packed_refs.display());
                        }
                    }
                }
            }
        }
    }

    let short_sha = resolve_short_git_sha().unwrap_or_default();
    println!("cargo:rustc-env=UPSCALE_COMPARE_GIT_SHA={short_sha}");
}

fn find_git_dir(start: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file() {
            if let Ok(contents) = fs::read_to_string(&dot_git) {
                if let Some(raw_path) = contents.trim().strip_prefix("gitdir:") {
                    let parsed = PathBuf::from(raw_path.trim());
                    return Some(if parsed.is_absolute() {
                        parsed
                    } else {
                        dir.join(parsed)
                    });
                }
            }
        }
    }
    None
}

fn resolve_short_git_sha() -> Option<String> {
    if let Ok(sha) = env::var("GITHUB_SHA") {
        if let Some(short) = normalize_short_sha(&sha) {
            return Some(short);
        }
    }

    let manifest_dir = env::var("CARGO_MANIFEST_DIR").ok();
    let mut cmd = Command::new("git");
    cmd.args(["rev-parse", "HEAD"]);
    if let Some(dir) = manifest_dir {
        cmd.current_dir(dir);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8(output.stdout).ok()?;
    normalize_short_sha(&stdout)
}

fn normalize_short_sha(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(
            trimmed
                .chars()
                .take(8)
                .map(|c| c.to_ascii_lowercase())
                .collect(),
        )
    } else {
        None
    }
}

fn build_manifest(version_dot: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity
    version="{version_dot}"
    processorArchitecture="*"
    name="Kuba25x.UpscaleCompare"
    type="win32"
  />
  <description>Upscale Compare - Native Windows desktop image comparison tool</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#
    )
}

fn build_rc(version_dot: &str, version_comma: &str) -> String {
    format!(
        r#"1 ICON "app.ico"
101 CURSOR "grab.cur"
102 CURSOR "grabbing.cur"
1 24 "app.manifest"

1 VERSIONINFO
FILEVERSION {version_comma}
PRODUCTVERSION {version_comma}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x00040004L
FILETYPE 0x00000001L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "Upscale Compare Contributors\0"
            VALUE "FileDescription", "Upscale Compare\0"
            VALUE "FileVersion", "{version_dot}\0"
            VALUE "InternalName", "upscale-compare\0"
            VALUE "LegalCopyright", "AGPL-3.0-only\0"
            VALUE "OriginalFilename", "upscale-compare.exe\0"
            VALUE "ProductName", "Upscale Compare\0"
            VALUE "ProductVersion", "{version_dot}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    )
}

fn compile_msvc_resources(out_dir: &Path, rc_path: &Path, target_arch: &str) {
    let rc_exe = find_msvc_rc(target_arch).expect(
        "Could not locate Windows SDK rc.exe (or llvm-rc) to embed VERSIONINFO/manifest/icon resources",
    );
    let res_path = out_dir.join("app.res");

    let status = Command::new(&rc_exe)
        .current_dir(out_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(rc_path)
        .status()
        .unwrap_or_else(|err| panic!("failed to execute {}: {err}", rc_exe.display()));
    assert!(
        status.success(),
        "{} failed with status {status}",
        rc_exe.display()
    );

    println!("cargo:rustc-link-arg-bin=upscale-compare=/MANIFEST:NO");
    println!(
        "cargo:rustc-link-arg-bin=upscale-compare={}",
        res_path.display()
    );
}

fn find_msvc_rc(target_arch: &str) -> Option<PathBuf> {
    if let Some(p) = find_in_path("rc.exe") {
        return Some(p);
    }

    let sdk_arch = match target_arch {
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    };

    if let Ok(sdk_dir) = env::var("WindowsSdkDir") {
        if let Ok(sdk_ver) = env::var("WindowsSDKVersion") {
            let trimmed = sdk_ver.trim_end_matches(['\\', '/']);
            let candidate = PathBuf::from(&sdk_dir)
                .join("bin")
                .join(trimmed)
                .join(sdk_arch)
                .join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let mut kit_roots = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(base) = env::var(var) {
            kit_roots.push(
                PathBuf::from(base)
                    .join("Windows Kits")
                    .join("10")
                    .join("bin"),
            );
        }
    }
    kit_roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin"));

    for bin_root in kit_roots {
        if let Ok(entries) = fs::read_dir(&bin_root) {
            let mut versions: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            versions.sort();
            versions.reverse();
            for ver_dir in versions {
                for arch in [sdk_arch, "x64", "x86"] {
                    let candidate = ver_dir.join(arch).join("rc.exe");
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    find_in_path("llvm-rc.exe").or_else(|| find_in_path("llvm-rc"))
}

fn compile_gnu_resources(out_dir: &Path, rc_path: &Path, target_arch: &str) {
    let candidates = match target_arch {
        "x86" => ["i686-w64-mingw32-windres", "windres"],
        _ => ["x86_64-w64-mingw32-windres", "windres"],
    };
    let Some(windres) = candidates.iter().find_map(|name| find_in_path(name)) else {
        println!("cargo:warning=windres not found; skipping Windows PE resource embedding");
        return;
    };

    let obj_path = out_dir.join("app_res.o");
    let status = Command::new(&windres)
        .current_dir(out_dir)
        .arg("-O")
        .arg("coff")
        .arg("-i")
        .arg(rc_path)
        .arg("-o")
        .arg(&obj_path)
        .status()
        .unwrap_or_else(|err| panic!("failed to execute {}: {err}", windres.display()));
    assert!(
        status.success(),
        "{} failed with status {status}",
        windres.display()
    );

    println!(
        "cargo:rustc-link-arg-bin=upscale-compare={}",
        obj_path.display()
    );
}

fn find_in_path(program: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(program);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Builds a standard multi-resolution uncompressed 32-bit BGRA `.ico` matching the
/// Upscale Compare brand mark (`windows/src/loader.rs::generate_brand_icon_rgba`).
fn build_brand_ico(sizes: &[u32]) -> Vec<u8> {
    let mut payloads: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for &size in sizes {
        let rgba = render_brand_rgba(size);
        payloads.push((size, encode_rgba_dib(size, &rgba)));
    }

    let header_size = 6 + 16 * payloads.len();
    let total_size = header_size + payloads.iter().map(|(_, p)| p.len()).sum::<usize>();
    let mut ico = Vec::with_capacity(total_size);

    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    ico.extend_from_slice(&(payloads.len() as u16).to_le_bytes());

    let mut offset = header_size as u32;
    for (size, payload) in &payloads {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        ico.push(dim); // width
        ico.push(dim); // height
        ico.push(0); // color count
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
        ico.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += payload.len() as u32;
    }

    for (_, payload) in payloads {
        ico.extend_from_slice(&payload);
    }

    ico
}

/// Builds a standard multi-resolution 32-bit BGRA `.cur` cursor file for CSS `grab`
/// (open hand, `closed = false`) or `grabbing` (closed grasping hand, `closed = true`).
fn build_hand_cur(sizes: &[u32], closed: bool) -> Vec<u8> {
    let mut payloads: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for &size in sizes {
        let rgba = render_hand_cursor_rgba(size, closed);
        payloads.push((size, encode_rgba_dib(size, &rgba)));
    }

    let header_size = 6 + 16 * payloads.len();
    let total_size = header_size + payloads.iter().map(|(_, p)| p.len()).sum::<usize>();
    let mut cur = Vec::with_capacity(total_size);

    // ICONDIR (idType = 2 for Win32 CUR resources)
    cur.extend_from_slice(&0u16.to_le_bytes()); // reserved
    cur.extend_from_slice(&2u16.to_le_bytes()); // type = CUR
    cur.extend_from_slice(&(payloads.len() as u16).to_le_bytes());

    let mut offset = header_size as u32;
    for (size, payload) in &payloads {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        let hotspot = (*size / 2) as u16;
        cur.push(dim); // width
        cur.push(dim); // height
        cur.push(0); // color count
        cur.push(0); // reserved
        cur.extend_from_slice(&hotspot.to_le_bytes()); // xHotspot
        cur.extend_from_slice(&hotspot.to_le_bytes()); // yHotspot
        cur.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        cur.extend_from_slice(&offset.to_le_bytes());
        offset += payload.len() as u32;
    }

    for (_, payload) in payloads {
        cur.extend_from_slice(&payload);
    }

    cur
}

fn encode_rgba_dib(size: u32, rgba: &[u8]) -> Vec<u8> {
    let and_row_bytes = size.div_ceil(32) * 4;
    let and_mask_len = (and_row_bytes * size) as usize;
    let xor_len = (size * size * 4) as usize;

    let mut buf = Vec::with_capacity(40 + xor_len + and_mask_len);
    // BITMAPINFOHEADER (40 bytes); biHeight is doubled for XOR + AND masks per ICO/CUR spec.
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(size as i32).to_le_bytes());
    buf.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // planes
    buf.extend_from_slice(&32u16.to_le_bytes()); // bit count
    buf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    buf.extend_from_slice(&((xor_len + and_mask_len) as u32).to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    // XOR bitmap: bottom-up rows in BGRA order.
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            buf.push(rgba[idx + 2]); // B
            buf.push(rgba[idx + 1]); // G
            buf.push(rgba[idx]); // R
            buf.push(rgba[idx + 3]); // A
        }
    }

    // AND mask: bottom-up 1bpp rows (1 = transparent, 0 = opaque).
    for y in (0..size).rev() {
        let mut row = vec![0u8; and_row_bytes as usize];
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            if rgba[idx + 3] == 0 {
                row[(x / 8) as usize] |= 1u8 << (7 - (x % 8));
            }
        }
        buf.extend_from_slice(&row);
    }

    buf
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let c1 = vx * wx + vy * wy;
    if c1 <= 0.0 {
        return (px - ax).hypot(py - ay);
    }
    let c2 = vx * vx + vy * vy;
    if c2 <= c1 {
        return (px - bx).hypot(py - by);
    }
    let t = c1 / c2;
    (px - (ax + t * vx)).hypot(py - (ay + t * vy))
}

fn capsule_sdf(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    seg_dist(px, py, ax, ay, bx, by) - r
}

fn poly_sdf(px: f32, py: f32, pts: &[(f32, f32)]) -> f32 {
    let n = pts.len();
    let mut d = f32::MAX;
    let mut pos_cnt = 0usize;
    let mut neg_cnt = 0usize;
    for i in 0..n {
        let (ax, ay) = pts[i];
        let (bx, by) = pts[(i + 1) % n];
        d = d.min(seg_dist(px, py, ax, ay, bx, by));
        let cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
        if cross >= 0.0 {
            pos_cnt += 1;
        }
        if cross <= 0.0 {
            neg_cnt += 1;
        }
    }
    if pos_cnt == n || neg_cnt == n {
        -d
    } else {
        d
    }
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Standard Windows browser open-hand (`grab`) cursor in 32×32 logical coordinates
/// (~16×18pt silhouette centered on the palm hotspot with crisp 1pt black outline).
fn grab_hand_sdf(u: f32, v: f32) -> (f32, f32) {
    const PALM_PTS: [(f32, f32); 6] = [
        (11.8, 15.6),
        (21.4, 15.6),
        (21.1, 19.6),
        (19.6, 22.6),
        (13.3, 22.6),
        (10.8, 18.6),
    ];
    let palm = (poly_sdf(u, v, &PALM_PTS) - 0.35).max(v - 22.65);

    let thumb = capsule_sdf(u, v, 13.4, 19.4, 9.75, 15.75, 1.05);
    let f1 = capsule_sdf(u, v, 12.75, 16.0, 12.35, 10.0, 1.02);
    let f2 = capsule_sdf(u, v, 15.40, 15.7, 15.40, 8.7, 1.04);
    let f3 = capsule_sdf(u, v, 18.05, 15.8, 18.15, 9.4, 1.02);
    let f4 = capsule_sdf(u, v, 20.55, 16.5, 20.80, 11.4, 0.96);

    let d = smin(palm, thumb, 0.55).min(f1).min(f2).min(f3).min(f4);
    let creases = seg_dist(u, v, 13.95, 10.2, 14.12, 15.9)
        .min(seg_dist(u, v, 16.73, 9.5, 16.73, 15.9))
        .min(seg_dist(u, v, 19.35, 11.1, 19.35, 16.2));
    (d, creases)
}

/// Standard Windows browser closed-hand (`grabbing`) cursor in 32×32 logical coordinates
/// (~14×13pt compact clenched fist sharing the same palm base and center hotspot as `grab`).
fn grabbing_hand_sdf(u: f32, v: f32) -> (f32, f32) {
    const PALM_PTS: [(f32, f32); 6] = [
        (11.9, 15.2),
        (21.1, 15.2),
        (20.9, 19.0),
        (19.5, 21.7),
        (13.4, 21.7),
        (11.2, 18.2),
    ];
    let palm = (poly_sdf(u, v, &PALM_PTS) - 0.35).max(v - 21.75);

    let thumb = capsule_sdf(u, v, 13.3, 19.0, 10.75, 15.9, 1.05);
    let k1 = capsule_sdf(u, v, 12.90, 15.5, 12.90, 13.1, 1.06);
    let k2 = capsule_sdf(u, v, 15.40, 15.3, 15.40, 12.5, 1.08);
    let k3 = capsule_sdf(u, v, 17.90, 15.4, 17.90, 12.8, 1.06);
    let k4 = capsule_sdf(u, v, 20.30, 16.0, 20.30, 13.8, 0.98);

    let d = smin(palm, thumb, 0.55).min(k1).min(k2).min(k3).min(k4);
    let creases = seg_dist(u, v, 14.15, 12.8, 14.15, 16.1)
        .min(seg_dist(u, v, 16.65, 12.5, 16.65, 16.0))
        .min(seg_dist(u, v, 19.12, 13.1, 19.12, 16.3))
        .min(seg_dist(u, v, 11.90, 15.9, 13.05, 17.5));
    (d, creases)
}

fn render_hand_cursor_rgba(size: u32, closed: bool) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let scale = 32.0 / size as f32;
    let outline_w = 1.02_f32;
    let crease_r = 0.45_f32;
    let aa = 0.50 * scale;

    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) * scale;
            let v = (y as f32 + 0.5) * scale;
            let (d, crease) = if closed {
                grabbing_hand_sdf(u, v)
            } else {
                grab_hand_sdf(u, v)
            };
            let outer_a = ((outline_w - d) / aa + 0.5).clamp(0.0, 1.0);
            if outer_a <= 0.001 {
                continue;
            }
            let white_fill = ((-d) / aa + 0.5).clamp(0.0, 1.0);
            let crease_dark = ((crease_r - crease) / aa + 0.5).clamp(0.0, 1.0);
            // Premultiplied alpha for Win32 32-bit BGRA cursor compositing.
            let lum = (255.0 * white_fill * (1.0 - crease_dark) * outer_a).round() as u8;
            let alpha = (255.0 * outer_a).round() as u8;
            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = lum;
            rgba[idx + 1] = lum;
            rgba[idx + 2] = lum;
            rgba[idx + 3] = alpha;
        }
    }
    rgba
}

fn render_brand_rgba(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let bg = [0x10u8, 0x11, 0x14, 0xff];
    let accent = [0xa8u8, 0xdf, 0x82, 0xff];

    let radius = size as f32 * 0.25;
    let half = size as f32 * 0.5;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let qx = (px - half).abs() - (half - radius);
            let qy = (py - half).abs() - (half - radius);
            let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            if outside > 0.5 {
                continue;
            }
            let alpha = (0.5 - outside).clamp(0.0, 1.0);
            let idx = ((y * size + x) * 4) as usize;

            let vx = px * 40.0 / size as f32;
            let vy = py * 40.0 / size as f32;

            let on_h_edge = (9.0..=31.0).contains(&vx)
                && ((vy - 10.0).abs() <= 1.2 || (vy - 30.0).abs() <= 1.2);
            let on_v_edge = (9.0..=31.0).contains(&vy)
                && ((vx - 10.0).abs() <= 1.2 || (vx - 30.0).abs() <= 1.2);
            let on_divider = (vx - 20.0).abs() <= 1.2 && (7.0..=33.0).contains(&vy);

            let color = if on_h_edge || on_v_edge || on_divider {
                accent
            } else {
                bg
            };
            rgba[idx] = color[0];
            rgba[idx + 1] = color[1];
            rgba[idx + 2] = color[2];
            rgba[idx + 3] = (color[3] as f32 * alpha).round() as u8;
        }
    }
    rgba
}
