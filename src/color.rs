//! Color math: sRGB hex, mixing, and OKLCH.

pub type Rgba = [f32; 4];

pub const fn hex(c: u32) -> Rgba {
    [
        ((c >> 16) & 0xff) as f32 / 255.0,
        ((c >> 8) & 0xff) as f32 / 255.0,
        (c & 0xff) as f32 / 255.0,
        1.0,
    ]
}

/// `#rrggbb` or `#rrggbbaa` (the `#` is optional).
pub fn parse_hex(s: &str) -> Option<Rgba> {
    let s = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    match s.len() {
        6 => Some(hex(v)),
        8 => {
            let mut c = hex(v >> 8);
            c[3] = (v & 0xff) as f32 / 255.0;
            Some(c)
        }
        _ => None,
    }
}

pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        1.0,
    ]
}

/// OKLCH (lightness 0..1, chroma, hue in degrees) to gamma-encoded sRGB.
/// Equal steps look equal, so every label hue reads at the same weight.
/// Colors outside sRGB lose chroma until they fit.
pub fn oklch(l: f32, c: f32, h: f32) -> Rgba {
    let to_linear = |c: f32| {
        let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
        let l_ = (l + 0.396_337_8 * a + 0.215_803_76 * b).powi(3);
        let m_ = (l - 0.105_561_35 * a - 0.063_854_17 * b).powi(3);
        let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_,
            -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_,
            -0.004_196_086 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_,
        ]
    };
    let fits = |rgb: &[f32; 3]| rgb.iter().all(|v| (-1e-4..=1.0 + 1e-4).contains(v));
    let mut rgb = to_linear(c);
    if !fits(&rgb) {
        let (mut lo, mut hi) = (0.0, c);
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            if fits(&to_linear(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        rgb = to_linear(lo);
    }
    let encode = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    };
    [encode(rgb[0]), encode(rgb[1]), encode(rgb[2]), 1.0]
}

/// The OKLCH hue (degrees) of a gamma-encoded sRGB color.
pub fn hue(c: Rgba) -> f32 {
    let lin = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(c[0]), lin(c[1]), lin(c[2]));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    bb.atan2(a).to_degrees().rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_endpoints_and_gamut() {
        let near = |a: Rgba, b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 2e-3);
        assert!(near(oklch(1.0, 0.0, 0.0), [1.0, 1.0, 1.0]));
        assert!(near(oklch(0.0, 0.0, 0.0), [0.0, 0.0, 0.0]));
        // Pure sRGB red is oklch(0.628, 0.2577, 29.23).
        assert!(near(oklch(0.627_955, 0.257_683, 29.2339), [1.0, 0.0, 0.0]));
        // Far out of gamut still lands inside it.
        for h in (0..360).step_by(15) {
            let c = oklch(0.9, 0.4, h as f32);
            assert!(c[..3].iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn hex_and_hue_round_trip() {
        assert_eq!(parse_hex("#ff0000"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(parse_hex("00000080").map(|c| c[3]), Some(128.0 / 255.0));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("#gg0000"), None);
        for h in [10.0, 100.0, 200.0, 300.0] {
            let got = hue(oklch(0.6, 0.1, h));
            assert!((got - h).abs() < 0.5, "{h} -> {got}");
        }
    }
}
