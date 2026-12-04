//! Deterministic, stateless HDR-to-SDR color conversion and tone mapping.
//!
//! Because Upscale Compare displays pairs of screenshots side-by-side and in split-screen,
//! HDR conversion intentionally avoids per-image adaptive exposure (which would cause two
//! screenshots of the same scene to shift brightness relative to each other if one contains
//! an extra bright highlight). Instead, all HDR inputs are normalized to ITU-R BT.2408
//! reference diffuse white (`203 nits` = `1.0` linear) in Rec.709/sRGB primaries and rolled
//! off with a smooth, C1-continuous highlight shoulder into `[0.0, 1.0]` before exact
//! IEC 61966-2-1 sRGB encoding.

/// ITU-R BT.2408 SDR reference diffuse white in nits (cd/m^2).
pub const SDR_REFERENCE_WHITE_NITS: f32 = 203.0;

/// Windows / DirectX / IEC 61966-2-2 scRGB white point (`1.0` = `80 nits`).
pub const SCRGB_WHITE_NITS: f32 = 80.0;

/// Shoulder start in normalized linear Rec.709 space.
/// Values below this threshold pass through 1:1 with zero contrast or color distortion.
const SHOULDER_START: f32 = 0.80;

/// Highlight desaturation strength for very bright HDR peaks (e.g. >1000 nits).
const HIGHLIGHT_DESATURATION: f32 = 0.15;

/// Converts an IEEE 754 binary16 (half-precision float) bit pattern to `f32`.
/// Non-finite values (`NaN` / `±Inf`) are sanitized to `0.0` / finite bounds by callers.
#[inline]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let frac = (bits & 0x03FF) as u32;

    if exp == 0 {
        if frac == 0 {
            return f32::from_bits(sign);
        }
        // Subnormal binary16: (-1)^sign * 2^-14 * (frac / 2^10)
        let val = (frac as f32) * (1.0 / 16_777_216.0); // 2^-24
        return if sign != 0 { -val } else { val };
    }
    if exp == 0x1F {
        // Infinity or NaN
        return f32::from_bits(sign | 0x7F80_0000 | (frac << 13));
    }

    let f32_exp = (exp + (127 - 15)) << 23;
    let f32_frac = frac << 13;
    f32::from_bits(sign | f32_exp | f32_frac)
}

/// Sanitizes an arbitrary float sample so NaN becomes `0.0` and ±Inf clamps to a safe bound.
#[inline]
pub fn sanitize_f32(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else if v.is_infinite() {
        if v.is_sign_positive() {
            1000.0
        } else {
            0.0
        }
    } else {
        v
    }
}

/// Exact IEC 61966-2-1 sRGB EOTF (electrical `[0, 1]` -> linear `[0, 1]`).
#[inline]
pub fn srgb_to_linear(v: f32) -> f32 {
    let v = sanitize_f32(v).clamp(0.0, 1.0);
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact IEC 61966-2-1 sRGB OETF (linear `[0, 1]` -> electrical `[0, 1]`).
#[inline]
pub fn linear_to_srgb(v: f32) -> f32 {
    let v = sanitize_f32(v).clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Converts a linear `[0, 1]` channel to an 8-bit sRGB byte.
#[inline]
pub fn linear_to_srgb_u8(v: f32) -> u8 {
    (linear_to_srgb(v) * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Converts a normalized `[0, 1]` sRGB float sample directly to `u8`.
#[inline]
pub fn srgb_f32_to_u8(v: f32) -> u8 {
    (sanitize_f32(v).clamp(0.0, 1.0) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// SMPTE ST 2084 (PQ) EOTF: electrical `[0, 1]` -> absolute luminance in nits `[0, 10000]`.
#[inline]
pub fn pq_to_nits(v: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;

    let v = sanitize_f32(v).clamp(0.0, 1.0);
    if v == 0.0 {
        return 0.0;
    }
    let vp = v.powf(1.0 / M2);
    let num = (vp - C1).max(0.0);
    let den = (C2 - C3 * vp).max(1e-6);
    (num / den).powf(1.0 / M1) * 10_000.0
}

/// ARIB STD-B67 (HLG) inverse OETF: electrical `[0, 1]` -> scene-linear `[0, 1]`.
#[inline]
fn hlg_inverse_oetf(v: f32) -> f32 {
    const A: f32 = 0.17883277;
    const B: f32 = 1.0 - 4.0 * A;
    const C: f32 = 0.55991073; // 0.5 - A * ln(4 * A)

    let v = sanitize_f32(v).clamp(0.0, 1.0);
    if v <= 0.5 {
        (v * v) / 3.0
    } else {
        (((v - C) / A).exp() + B) / 12.0
    }
}

/// Converts HLG electrical RGB `[0, 1]` to display-linear RGB in nits (1000-nit reference peak,
/// system gamma 1.2 per ITU-R BT.2100).
#[inline]
pub fn hlg_to_nits_rgb(r: f32, g: f32, b: f32, bt2020_luma: bool) -> [f32; 3] {
    let lr = hlg_inverse_oetf(r);
    let lg = hlg_inverse_oetf(g);
    let lb = hlg_inverse_oetf(b);
    let y = if bt2020_luma {
        0.2627 * lr + 0.6780 * lg + 0.0593 * lb
    } else {
        0.2126 * lr + 0.7152 * lg + 0.0722 * lb
    };
    let ootf_gain = if y > 0.0 { 1000.0 * y.powf(0.2) } else { 0.0 };
    [lr * ootf_gain, lg * ootf_gain, lb * ootf_gain]
}

/// Exact linear ITU-R BT.2020 (D65) -> linear Rec.709 / sRGB (D65) 3x3 conversion.
#[inline]
pub fn bt2020_to_rec709(r: f32, g: f32, b: f32) -> [f32; 3] {
    [
        1.6604910 * r - 0.5876411 * g - 0.0728499 * b,
        -0.1245505 * r + 1.1328999 * g - 0.0083494 * b,
        -0.0181508 * r - 0.1005789 * g + 1.1187297 * b,
    ]
}

/// Exact linear Display P3 (D65 / SMPTE 432) -> linear Rec.709 / sRGB (D65) 3x3 conversion.
#[inline]
pub fn display_p3_to_rec709(r: f32, g: f32, b: f32) -> [f32; 3] {
    [
        1.2249401 * r - 0.2249401 * g,
        -0.0420569 * r + 1.0420569 * g,
        -0.0196376 * r - 0.0786361 * g + 1.0982737 * b,
    ]
}

/// Softly maps negative wide-gamut linear Rec.709 channels toward pixel luminance so saturated
/// BT.2020/P3/scRGB colors stay in gamut without harsh channel clipping or hue distortion.
#[inline]
pub fn compress_negative_gamut(r: f32, g: f32, b: f32) -> [f32; 3] {
    let r = sanitize_f32(r);
    let g = sanitize_f32(g);
    let b = sanitize_f32(b);
    let min_c = r.min(g).min(b);
    if min_c >= 0.0 {
        return [r, g, b];
    }
    let y = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(0.0);
    if y <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    // Blend toward (y, y, y) just enough so the minimum component reaches 0.0.
    let denom = y - min_c;
    if denom <= 1e-6 {
        return [y, y, y];
    }
    let scale = (y / denom).clamp(0.0, 1.0);
    [
        (y + (r - y) * scale).max(0.0),
        (y + (g - y) * scale).max(0.0),
        (y + (b - y) * scale).max(0.0),
    ]
}

/// Tone-maps normalized linear Rec.709 RGB (`1.0` = `203 nits` SDR reference diffuse white)
/// into 8-bit sRGB `[R, G, B]`.
///
/// - Shadows and midtones (`max(R, G, B) <= 0.8`) pass through unchanged for faithful contrast.
/// - Highlights above `0.8` roll off smoothly along a C1-continuous hyperbolic shoulder into
///   `[0.8, 1.0)` with gentle highlight desaturation toward white so bright HDR areas retain
///   detail instead of clipping flat.
#[inline]
pub fn tonemap_hdr_linear_to_srgb_u8(r: f32, g: f32, b: f32) -> [u8; 3] {
    let [mut r, mut g, mut b] = compress_negative_gamut(r, g, b);
    let peak = r.max(g).max(b);
    if peak > SHOULDER_START {
        let excess = peak - SHOULDER_START;
        let headroom = 1.0 - SHOULDER_START;
        let mapped_peak = SHOULDER_START + (headroom * excess) / (headroom + excess);
        let scale = mapped_peak / peak;
        r *= scale;
        g *= scale;
        b *= scale;

        let desat = 1.0 - 1.0 / (1.0 + HIGHLIGHT_DESATURATION * excess);
        r += (mapped_peak - r) * desat;
        g += (mapped_peak - g) * desat;
        b += (mapped_peak - b) * desat;
    }
    [
        linear_to_srgb_u8(r),
        linear_to_srgb_u8(g),
        linear_to_srgb_u8(b),
    ]
}

/// Converts a Windows scRGB linear pixel (`1.0` = `80 nits`, Rec.709 primaries with possible
/// negative wide-gamut values and HDR highlights `> 1.0`) into 8-bit sRGB `[R, G, B]`.
#[inline]
pub fn scrgb_to_srgb_u8(r: f32, g: f32, b: f32) -> [u8; 3] {
    const SCALE: f32 = SCRGB_WHITE_NITS / SDR_REFERENCE_WHITE_NITS;
    tonemap_hdr_linear_to_srgb_u8(r * SCALE, g * SCALE, b * SCALE)
}

/// Converts linear SDR Rec.709 RGB (values expected in `[0, 1]`, no HDR exposure scaling)
/// into 8-bit sRGB `[R, G, B]`, still compressing negative wide-gamut channels cleanly.
#[inline]
pub fn linear_sdr_to_srgb_u8(r: f32, g: f32, b: f32) -> [u8; 3] {
    let [r, g, b] = compress_negative_gamut(r, g, b);
    [
        linear_to_srgb_u8(r),
        linear_to_srgb_u8(g),
        linear_to_srgb_u8(b),
    ]
}

/// Un-premultiplies an RGB triple in-place when `alpha` is in `(0, 1)`.
#[inline]
pub fn unpremultiply_rgb(rgb: [f32; 3], alpha: f32) -> [f32; 3] {
    let a = sanitize_f32(alpha).clamp(0.0, 1.0);
    if a <= 1e-6 || a >= 1.0 {
        rgb
    } else {
        [rgb[0] / a, rgb[1] / a, rgb[2] / a]
    }
}
