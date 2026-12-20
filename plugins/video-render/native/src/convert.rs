//! RGBA to 4:2:0 YUV (BT.709, limited range) for the encoders: I420 (planar) for GStreamer,
//! NV12 (interleaved chroma) for Media Foundation. Each chroma sample is the mean of its 2×2
//! block. 16-bit fixed point; width and height are even.

// 219/255 and 224/255 of the BT.709 weights (Kr 0.2126, Kb 0.0722), × 65536. Each chroma row sums to 0.
const YR: i32 = 11966;
const YG: i32 = 40254;
const YB: i32 = 4064;
const UR: i32 = -6596;
const UG: i32 = -22188;
const UB: i32 = 28784;
const VR: i32 = 28784;
const VG: i32 = -26145;
const VB: i32 = -2639;

#[inline(always)]
fn luma(r: i32, g: i32, b: i32) -> u8 {
    (16 + ((YR * r + YG * g + YB * b + 32768) >> 16)) as u8
}

/// Chroma of a 2×2 block from the sums of its four pixels' channels.
#[inline(always)]
fn chroma(r: i32, g: i32, b: i32) -> (u8, u8) {
    (
        (128 + ((UR * r + UG * g + UB * b + 131_072) >> 18)) as u8,
        (128 + ((VR * r + VG * g + VB * b + 131_072) >> 18)) as u8,
    )
}

/// Converts two rows of RGBA: luma into `y0` and `y1`, chroma handed to `put(column, u, v)`.
#[inline(always)]
fn rows(
    top: &[u8],
    bottom: &[u8],
    y0: &mut [u8],
    y1: &mut [u8],
    mut put: impl FnMut(usize, u8, u8),
) {
    for (column, ((a, b), (ya, yb))) in top
        .as_chunks::<8>()
        .0
        .iter()
        .zip(bottom.as_chunks::<8>().0)
        .zip(
            y0.as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(y1.as_chunks_mut::<2>().0),
        )
        .enumerate()
    {
        let px =
            |s: &[u8; 8], i: usize| (i32::from(s[i]), i32::from(s[i + 1]), i32::from(s[i + 2]));
        let (r0, g0, b0) = px(a, 0);
        let (r1, g1, b1) = px(a, 4);
        let (r2, g2, b2) = px(b, 0);
        let (r3, g3, b3) = px(b, 4);
        ya[0] = luma(r0, g0, b0);
        ya[1] = luma(r1, g1, b1);
        yb[0] = luma(r2, g2, b2);
        yb[1] = luma(r3, g3, b3);
        let (u, v) = chroma(r0 + r1 + r2 + r3, g0 + g1 + g2 + g3, b0 + b1 + b2 + b3);
        put(column, u, v);
    }
}

/// Planar Y, then U, then V (`out`: width × height × 3 / 2 bytes).
#[cfg(any(test, target_os = "linux"))]
pub fn rgba_to_i420(rgba: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let (luma_plane, chroma_planes) = out.split_at_mut(width * height);
    let (u_plane, v_plane) = chroma_planes.split_at_mut(width * height / 4);
    let half = width / 2;
    for ((source, luma_rows), (u, v)) in rgba
        .chunks_exact(width * 8)
        .zip(luma_plane.chunks_exact_mut(width * 2))
        .zip(
            u_plane
                .chunks_exact_mut(half)
                .zip(v_plane.chunks_exact_mut(half)),
        )
        .take(height / 2)
    {
        let (top, bottom) = source.split_at(width * 4);
        let (y0, y1) = luma_rows.split_at_mut(width);
        rows(top, bottom, y0, y1, |column, cb, cr| {
            u[column] = cb;
            v[column] = cr;
        });
    }
}

/// Y, then U and V interleaved (`out`: width × height × 3 / 2 bytes).
#[cfg(any(test, windows))]
pub fn rgba_to_nv12(rgba: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let (luma_plane, chroma_plane) = out.split_at_mut(width * height);
    for ((source, luma_rows), uv) in rgba
        .chunks_exact(width * 8)
        .zip(luma_plane.chunks_exact_mut(width * 2))
        .zip(chroma_plane.chunks_exact_mut(width))
        .take(height / 2)
    {
        let (top, bottom) = source.split_at(width * 4);
        let (y0, y1) = luma_rows.split_at_mut(width);
        rows(top, bottom, y0, y1, |column, cb, cr| {
            uv[column * 2] = cb;
            uv[column * 2 + 1] = cr;
        });
    }
}

// The inverse, × 65536: 255/219 for luma, 255/224 × the BT.709 chroma weights.
const LUMA: i32 = (255.0 / 219.0 * 65536.0 + 0.5) as i32;
const RV: i32 = (255.0 / 224.0 * 1.5748 * 65536.0 + 0.5) as i32;
const GU: i32 = (255.0 / 224.0 * 1.8556 * 0.0722 / 0.7152 * 65536.0 + 0.5) as i32;
const GV: i32 = (255.0 / 224.0 * 1.5748 * 0.2126 / 0.7152 * 65536.0 + 0.5) as i32;
const BU: i32 = (255.0 / 224.0 * 1.8556 * 65536.0 + 0.5) as i32;

#[inline(always)]
fn rgb(y: u8, u: u8, v: u8, out: &mut [u8; 4]) {
    let c = LUMA * (i32::from(y) - 16) + 32768;
    let (d, e) = (i32::from(u) - 128, i32::from(v) - 128);
    out[0] = ((c + RV * e) >> 16).clamp(0, 255) as u8;
    out[1] = ((c - GU * d - GV * e) >> 16).clamp(0, 255) as u8;
    out[2] = ((c + BU * d) >> 16).clamp(0, 255) as u8;
    out[3] = 255;
}

/// A 4:2:0 picture's planes: luma, and where each chroma row starts and how far apart its U and V
/// samples are (2 for NV12's interleaved pairs, 1 for I420's planes).
pub struct Planes<'a> {
    pub y: &'a [u8],
    pub y_stride: usize,
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub chroma_stride: usize,
    pub chroma_step: usize,
}

/// BT.709 limited-range YUV 4:2:0 to RGBA (alpha 255); each 2×2 block takes its chroma sample.
pub fn yuv_to_rgba(planes: &Planes, width: usize, height: usize, out: &mut [u8]) {
    for (row, line) in out.chunks_exact_mut(width * 4).take(height).enumerate() {
        let luma = &planes.y[row * planes.y_stride..];
        let chroma = (row / 2) * planes.chroma_stride;
        for (column, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let at = chroma + (column / 2) * planes.chroma_step;
            rgb(luma[column], planes.u[at], planes.v[at], pixel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BT.709 limited range in floating point: the reference the fixed point must follow.
    fn reference(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        (
            16.0 + 219.0 * y / 255.0,
            128.0 + 224.0 * (b - y) / 1.8556 / 255.0,
            128.0 + 224.0 * (r - y) / 1.5748 / 255.0,
        )
    }

    #[test]
    fn fixed_point_matches_the_bt709_formula_within_one_step() {
        for &(r, g, b) in &[
            (0, 0, 0),
            (255, 255, 255),
            (255, 0, 0),
            (0, 255, 0),
            (0, 0, 255),
            (12, 200, 99),
            (128, 128, 128),
        ] {
            let (y, u, v) = reference(f64::from(r), f64::from(g), f64::from(b));
            assert!(
                (f64::from(luma(r, g, b)) - y).abs() <= 0.51,
                "Y of {r},{g},{b}"
            );
            let (cu, cv) = chroma(r * 4, g * 4, b * 4);
            assert!(
                (f64::from(cu) - u).abs() <= 0.51,
                "U of {r},{g},{b}: {cu} vs {u}"
            );
            assert!(
                (f64::from(cv) - v).abs() <= 0.51,
                "V of {r},{g},{b}: {cv} vs {v}"
            );
        }
        assert_eq!((luma(0, 0, 0), luma(255, 255, 255)), (16, 235));
        assert_eq!(chroma(4 * 77, 4 * 77, 4 * 77), (128, 128));
    }

    #[test]
    fn i420_and_nv12_place_each_block_alike() {
        // 4×2: a red block then a blue one.
        let mut rgba = Vec::new();
        for _ in 0..2 {
            rgba.extend_from_slice(&[
                255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255,
            ]);
        }
        let mut i420 = vec![0; 12];
        let mut nv12 = vec![0; 12];
        rgba_to_i420(&rgba, 4, 2, &mut i420);
        rgba_to_nv12(&rgba, 4, 2, &mut nv12);
        assert_eq!(&i420[..8], &nv12[..8]);
        let (red_u, red_v) = chroma(4 * 255, 0, 0);
        let (blue_u, blue_v) = chroma(0, 0, 4 * 255);
        assert_eq!(&i420[8..], &[red_u, blue_u, red_v, blue_v]);
        assert_eq!(&nv12[8..], &[red_u, red_v, blue_u, blue_v]);
        assert_eq!(i420[0], luma(255, 0, 0));
        assert_eq!(i420[2], luma(0, 0, 255));
    }

    #[test]
    fn flat_colours_survive_a_round_trip_within_two_steps() {
        for &colour in &[
            [0u8, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [12, 200, 99],
            [250, 120, 30],
        ] {
            let rgba: Vec<u8> = (0..16)
                .flat_map(|_| [colour[0], colour[1], colour[2], 255])
                .collect();
            let mut nv12 = vec![0; 24];
            rgba_to_nv12(&rgba, 4, 4, &mut nv12);
            let (y, uv) = nv12.split_at(16);
            let planes = Planes {
                y,
                y_stride: 4,
                u: uv,
                v: &uv[1..],
                chroma_stride: 4,
                chroma_step: 2,
            };
            let mut back = vec![0; 64];
            yuv_to_rgba(&planes, 4, 4, &mut back);
            for pixel in back.as_chunks::<4>().0 {
                for channel in 0..3 {
                    assert!(
                        pixel[channel].abs_diff(colour[channel]) <= 2,
                        "{colour:?} came back as {pixel:?}"
                    );
                }
                assert_eq!(pixel[3], 255);
            }
        }
    }
}
