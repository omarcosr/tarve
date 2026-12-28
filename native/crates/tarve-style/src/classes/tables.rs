//! Tailwind's scales and the palette (packages/core/src/tailwind-tables.ts, tailwind-palette.ts).

pub(super) const UNIT: f64 = 4.0;
pub(super) const BASE_FONT: f64 = 16.0;
/// The theme's font size (`theme.font.size`), what `tracking-*` is of without a `text-*` size.
pub(super) const THEME_FONT: f64 = 14.0;

pub(super) const SHADES: [&str; 11] = [
    "50", "100", "200", "300", "400", "500", "600", "700", "800", "900", "950",
];

/// Tailwind CSS 4's default palette: each family's shades 50 … 950 as sRGB hex.
pub(super) const PALETTE: &[(&str, &str)] = &[
    (
        "red",
        "fef2f2 ffe2e2 ffc9c9 ffa2a2 ff6467 fb2c36 e7000b c10007 9f0712 82181a 460809",
    ),
    (
        "orange",
        "fff7ed ffedd4 ffd6a8 ffb86a ff8904 ff6900 f54a00 ca3500 9f2d00 7e2a0c 441306",
    ),
    (
        "amber",
        "fffbeb fef3c6 fee685 ffd230 ffba00 fd9a00 e17100 bb4d00 973c00 7b3306 461901",
    ),
    (
        "yellow",
        "fefce8 fef9c2 fff085 ffdf20 fcc800 efb100 d08700 a65f00 894b00 733e0a 432004",
    ),
    (
        "lime",
        "f7fee7 ecfcca d8f999 bbf451 9ae600 7ccf00 5ea500 497d00 3d6300 35530e 192e03",
    ),
    (
        "green",
        "f0fdf4 dcfce7 b9f8cf 7bf1a8 05df72 00c951 00a63e 008236 016630 0d542b 032e15",
    ),
    (
        "emerald",
        "ecfdf5 d0fae5 a4f4cf 5ee9b5 00d492 00bc7d 009966 007a55 006045 004f3b 002c22",
    ),
    (
        "teal",
        "f0fdfa cbfbf1 96f7e4 46ecd5 00d5be 00bba7 009689 00786f 005f5a 0b4f4a 022f2e",
    ),
    (
        "cyan",
        "ecfeff cefafe a2f4fd 53eafd 00d3f2 00b8db 0092b8 007595 005f78 104e64 053345",
    ),
    (
        "sky",
        "f0f9ff dff2fe b8e6fe 74d4ff 00bcff 00a6f4 0084d1 0069a8 00598a 024a70 052f4a",
    ),
    (
        "blue",
        "eff6ff dbeafe bedbff 8ec5ff 51a2ff 2b7fff 155dfc 1447e6 193cb8 1c398e 162456",
    ),
    (
        "indigo",
        "eef2ff e0e7ff c6d2ff a3b3ff 7c86ff 615fff 4f39f6 432dd7 372aac 312c85 1e1a4d",
    ),
    (
        "violet",
        "f5f3ff ede9fe ddd6ff c4b4ff a684ff 8e51ff 7f22fe 7008e7 5d0ec0 4d179a 2f0d68",
    ),
    (
        "purple",
        "faf5ff f3e8ff e9d4ff dab2ff c27aff ad46ff 9810fa 8200db 6e11b0 59168b 3c0366",
    ),
    (
        "fuchsia",
        "fdf4ff fae8ff f6cfff f4a8ff ed6bff e12afb c800de a800b7 8a0194 721378 4b004f",
    ),
    (
        "pink",
        "fdf2f8 fce7f3 fccee8 fda5d5 fb64b6 f6339a e60076 c6005c a3004c 861043 510424",
    ),
    (
        "rose",
        "fff1f2 ffe4e6 ffccd3 ffa1ad ff637e ff2056 ec003f c70036 a50036 8b0836 4d0218",
    ),
    (
        "slate",
        "f8fafc f1f5f9 e2e8f0 cad5e2 90a1b9 62748e 45556c 314158 1d293d 0f172b 020618",
    ),
    (
        "gray",
        "f9fafb f3f4f6 e5e7eb d1d5dc 99a1af 6a7282 4a5565 364153 1e2939 101828 030712",
    ),
    (
        "zinc",
        "fafafa f4f4f5 e4e4e7 d4d4d8 9f9fa9 71717b 52525c 3f3f46 27272a 18181b 09090b",
    ),
    (
        "neutral",
        "fafafa f5f5f5 e5e5e5 d4d4d4 a1a1a1 737373 525252 404040 262626 171717 0a0a0a",
    ),
    (
        "stone",
        "fafaf9 f5f5f4 e7e5e4 d6d3d1 a6a09b 79716b 57534d 44403b 292524 1c1917 0c0a09",
    ),
];

pub(super) fn font_size(name: &str) -> Option<(f64, f64)> {
    Some(match name {
        "xs" => (12.0, 16.0),
        "sm" => (14.0, 20.0),
        "base" => (16.0, 24.0),
        "lg" => (18.0, 28.0),
        "xl" => (20.0, 28.0),
        "2xl" => (24.0, 32.0),
        "3xl" => (30.0, 36.0),
        "4xl" => (36.0, 40.0),
        "5xl" => (48.0, 48.0),
        "6xl" => (60.0, 60.0),
        "7xl" => (72.0, 72.0),
        "8xl" => (96.0, 96.0),
        "9xl" => (128.0, 128.0),
        _ => return None,
    })
}

pub(super) fn font_weight(name: &str) -> Option<f64> {
    Some(match name {
        "thin" => 100.0,
        "extralight" => 200.0,
        "light" => 300.0,
        "normal" => 400.0,
        "medium" => 500.0,
        "semibold" => 600.0,
        "bold" => 700.0,
        "extrabold" => 800.0,
        "black" => 900.0,
        _ => return None,
    })
}

pub(super) fn font_family(name: &str) -> Option<&'static str> {
    Some(match name {
        "sans" => "system-ui",
        "serif" => "serif",
        "mono" => "monospace",
        _ => return None,
    })
}

pub(super) fn leading(name: &str) -> Option<f64> {
    Some(match name {
        "none" => 1.0,
        "tight" => 1.25,
        "snug" => 1.375,
        "normal" => 1.5,
        "relaxed" => 1.625,
        "loose" => 2.0,
        _ => return None,
    })
}

pub(super) fn tracking(name: &str) -> Option<f64> {
    Some(match name {
        "tighter" => -0.05,
        "tight" => -0.025,
        "normal" => 0.0,
        "wide" => 0.025,
        "wider" => 0.05,
        "widest" => 0.1,
        _ => return None,
    })
}

pub(super) fn radius(name: &str) -> Option<f64> {
    Some(match name {
        "none" => 0.0,
        "xs" => 2.0,
        "sm" | "" => 4.0,
        "md" => 6.0,
        "lg" => 8.0,
        "xl" => 12.0,
        "2xl" => 16.0,
        "3xl" => 24.0,
        "4xl" => 32.0,
        "full" => 9999.0,
        _ => return None,
    })
}

pub(super) fn container(name: &str) -> Option<f64> {
    Some(match name {
        "3xs" => 256.0,
        "2xs" => 288.0,
        "xs" => 320.0,
        "sm" => 384.0,
        "md" => 448.0,
        "lg" => 512.0,
        "xl" => 576.0,
        "2xl" => 672.0,
        "3xl" => 768.0,
        "4xl" => 896.0,
        "5xl" => 1024.0,
        "6xl" => 1152.0,
        "7xl" => 1280.0,
        _ => return None,
    })
}

pub(super) fn shadow(name: &str) -> Option<&'static str> {
    Some(match name {
        "2xs" => "0 1px #0000000d",
        "xs" => "0 1px 2px 0 #0000000d",
        "sm" | "" => "0 1px 3px 0 #0000001a, 0 1px 2px -1px #0000001a",
        "md" => "0 4px 6px -1px #0000001a, 0 2px 4px -2px #0000001a",
        "lg" => "0 10px 15px -3px #0000001a, 0 4px 6px -4px #0000001a",
        "xl" => "0 20px 25px -5px #0000001a, 0 8px 10px -6px #0000001a",
        "2xl" => "0 25px 50px -12px #00000040",
        "none" => "none",
        _ => return None,
    })
}

/// Tailwind 4 text shadows; the protocol paints one layer, so multi-layer sizes keep their widest.
pub(super) fn text_shadow(name: &str) -> Option<&'static str> {
    Some(match name {
        "2xs" => "0 1px 0 #00000026",
        "xs" => "0 1px 1px #00000033",
        "sm" => "0 2px 2px #00000013",
        "md" => "0 2px 4px #00000013",
        "lg" => "0 3px 6px #00000013",
        "none" => "none",
        _ => return None,
    })
}

pub(super) fn inset_shadow(name: &str) -> Option<&'static str> {
    Some(match name {
        "2xs" => "inset 0 1px #0000000d",
        "xs" => "inset 0 1px 1px #0000000d",
        "sm" => "inset 0 2px 4px #0000000d",
        "none" => "none",
        _ => return None,
    })
}

pub(super) fn blur(name: &str) -> Option<f64> {
    Some(match name {
        "xs" => 4.0,
        "sm" => 8.0,
        "md" => 12.0,
        "lg" => 16.0,
        "xl" => 24.0,
        "2xl" => 40.0,
        "3xl" => 64.0,
        "none" => 0.0,
        _ => return None,
    })
}

pub(super) fn easing(name: &str) -> Option<&'static str> {
    Some(match name {
        "linear" => "linear",
        "in" => "easeIn",
        "out" => "easeOut",
        "in-out" => "easeInOut",
        _ => return None,
    })
}

pub(super) const OBJECT_FITS: &[&str] = &["fill", "contain", "cover", "none", "scale-down"];
pub(super) const BORDER_STYLES: &[&str] =
    &["solid", "dashed", "dotted", "double", "none", "hidden"];
pub(super) const OVERFLOWS: &[&str] = &["visible", "hidden", "clip", "auto", "scroll"];
pub(super) const WHITESPACE: &[&str] = &["normal", "nowrap", "pre", "pre-wrap", "pre-line"];
