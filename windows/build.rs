use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");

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
    let manifest_path = out_dir.join("app.manifest");
    let rc_path = out_dir.join("app.rc");

    fs::write(&ico_path, build_brand_ico(&[16, 32, 48, 64]))
        .expect("failed to write Windows application icon");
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
        payloads.push((size, encode_ico_dib(size)));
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

fn encode_ico_dib(size: u32) -> Vec<u8> {
    let rgba = render_brand_rgba(size);
    let and_row_bytes = size.div_ceil(32) * 4;
    let and_mask_len = (and_row_bytes * size) as usize;
    let xor_len = (size * size * 4) as usize;

    let mut buf = Vec::with_capacity(40 + xor_len + and_mask_len);
    // BITMAPINFOHEADER (40 bytes); biHeight is doubled for XOR + AND masks per ICO spec.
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
