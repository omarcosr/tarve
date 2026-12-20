//! A camera picture into a target's pixels: converted from the camera's layout, turned, mirrored
//! and scaled in one pass (nearest sample). The sample maps are kept and remade only when a size or
//! the placement changes, so a frame allocates nothing.

/// The YCbCr range: cameras on desktops send studio range, Android's YUV_420_888 is full (JFIF).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Limited,
    Full,
}

#[derive(Clone, Copy, Debug)]
pub enum Planes<'a> {
    Nv12 {
        y: &'a [u8],
        y_stride: usize,
        uv: &'a [u8],
        uv_stride: usize,
    },
    /// Separate U and V planes, `uv_step` bytes between samples (1 for I420, 2 when interleaved).
    Yuv420 {
        y: &'a [u8],
        y_stride: usize,
        u: &'a [u8],
        v: &'a [u8],
        uv_stride: usize,
        uv_step: usize,
    },
    Yuyv {
        data: &'a [u8],
        stride: usize,
    },
    Bgrx {
        data: &'a [u8],
        stride: usize,
    },
    Rgb24 {
        data: &'a [u8],
        stride: usize,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Image<'a> {
    pub width: u32,
    pub height: u32,
    pub planes: Planes<'a>,
    pub range: Range,
}

/// How the picture fills the target: all of it cropped (`Cover`), all of the picture with bars
/// (`Contain`), or stretched (`Fill`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Cover,
    Contain,
    Fill,
}

/// Byte order of the target's pixels; the fourth byte is always 255.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Bgra,
    Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// Clockwise degrees the picture turns: 0, 90, 180 or 270.
    pub rotation: u32,
    /// Mirrored left to right after it turned (a selfie preview).
    pub mirror: bool,
    pub fit: Fit,
}

impl Placement {
    pub const IDENTITY: Placement = Placement {
        rotation: 0,
        mirror: false,
        fit: Fit::Fill,
    };
}

pub struct Target<'a> {
    pub data: &'a mut [u8],
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub stride: usize,
    pub order: Order,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    image: (u32, u32),
    target: (u32, u32),
    placement: Placement,
}

/// The sample maps of one image size, target size and placement.
#[derive(Default)]
pub struct Scaler {
    key: Option<Key>,
    /// Per target column the picture holds, the image coordinate it samples: x, or y once turned.
    cols: Vec<u32>,
    /// Per target row, the other coordinate.
    rows: Vec<u32>,
    x0: usize,
    y0: usize,
}

struct Coefficients {
    y_offset: i32,
    y_scale: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}

impl Coefficients {
    /// BT.601 in 8.8 fixed point.
    fn of(range: Range) -> Coefficients {
        match range {
            Range::Limited => Coefficients {
                y_offset: 16,
                y_scale: 298,
                rv: 409,
                gu: 100,
                gv: 208,
                bu: 516,
            },
            Range::Full => Coefficients {
                y_offset: 0,
                y_scale: 256,
                rv: 359,
                gu: 88,
                gv: 183,
                bu: 454,
            },
        }
    }

    #[inline(always)]
    fn rgb(&self, y: u8, u: u8, v: u8) -> [u8; 3] {
        let c = (i32::from(y) - self.y_offset) * self.y_scale + 128;
        let d = i32::from(u) - 128;
        let e = i32::from(v) - 128;
        let clamp = |value: i32| (value >> 8).clamp(0, 255) as u8;
        [
            clamp(c + self.rv * e),
            clamp(c - self.gu * d - self.gv * e),
            clamp(c + self.bu * d),
        ]
    }
}

impl Scaler {
    /// Sizes of the picture once turned.
    fn plan(&mut self, key: Key) {
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let Key {
            image: (iw, ih),
            target: (tw, th),
            placement,
        } = key;
        let turned = placement.rotation % 180 == 90;
        let (dw, dh) = if turned { (ih, iw) } else { (iw, ih) };
        let (fx, fy) = (
            f64::from(tw) / f64::from(dw.max(1)),
            f64::from(th) / f64::from(dh.max(1)),
        );
        let (sx, sy) = match placement.fit {
            Fit::Fill => (fx, fy),
            Fit::Contain => (fx.min(fy), fx.min(fy)),
            Fit::Cover => (fx.max(fy), fx.max(fy)),
        };
        let (ox, oy) = (
            (f64::from(tw) - f64::from(dw) * sx) / 2.0,
            (f64::from(th) - f64::from(dh) * sy) / 2.0,
        );
        let span = |offset: f64, scale: f64, size: u32, length: u32| {
            let start = offset.max(0.0).round().min(f64::from(size)) as usize;
            let end = (offset + f64::from(length) * scale)
                .min(f64::from(size))
                .round()
                .max(start as f64) as usize;
            (start, end)
        };
        let (x0, x1) = span(ox, sx, tw, dw);
        let (y0, y1) = span(oy, sy, th, dh);
        let sample = |at: usize, offset: f64, scale: f64, length: u32| {
            (((at as f64 + 0.5 - offset) / scale).floor().max(0.0) as u32)
                .min(length.saturating_sub(1))
        };
        self.cols.clear();
        self.cols.extend((x0..x1).map(|x| {
            let mut u = sample(x, ox, sx, dw);
            if placement.mirror {
                u = dw - 1 - u;
            }
            match placement.rotation {
                90 => ih - 1 - u,
                180 => iw - 1 - u,
                _ => u,
            }
        }));
        self.rows.clear();
        self.rows.extend((y0..y1).map(|y| {
            let v = sample(y, oy, sy, dh);
            match placement.rotation {
                180 => ih - 1 - v,
                270 => iw - 1 - v,
                _ => v,
            }
        }));
        self.x0 = x0;
        self.y0 = y0;
    }

    /// Draws `image` into `target`; what the picture leaves uncovered (`Contain`) is black.
    pub fn draw(&mut self, image: &Image<'_>, placement: Placement, target: &mut Target<'_>) {
        if image.width == 0 || image.height == 0 || target.width == 0 || target.height == 0 {
            return;
        }
        let rotation = placement.rotation % 360 / 90 * 90;
        let placement = Placement {
            rotation,
            ..placement
        };
        self.plan(Key {
            image: (image.width, image.height),
            target: (target.width, target.height),
            placement,
        });
        self.bars(target);
        let turned = rotation % 180 == 90;
        let k = Coefficients::of(image.range);
        match image.planes {
            Planes::Nv12 {
                y,
                y_stride,
                uv,
                uv_stride,
            } => self.run(target, turned, |ix, iy| {
                let at = iy / 2 * uv_stride + ix / 2 * 2;
                k.rgb(y[iy * y_stride + ix], uv[at], uv[at + 1])
            }),
            Planes::Yuv420 {
                y,
                y_stride,
                u,
                v,
                uv_stride,
                uv_step,
            } => self.run(target, turned, |ix, iy| {
                let at = iy / 2 * uv_stride + ix / 2 * uv_step;
                k.rgb(y[iy * y_stride + ix], u[at], v[at])
            }),
            Planes::Yuyv { data, stride } => self.run(target, turned, |ix, iy| {
                let at = iy * stride + ix / 2 * 4;
                k.rgb(data[at + (ix & 1) * 2], data[at + 1], data[at + 3])
            }),
            Planes::Bgrx { data, stride } => self.run(target, turned, |ix, iy| {
                let at = iy * stride + ix * 4;
                [data[at + 2], data[at + 1], data[at]]
            }),
            Planes::Rgb24 { data, stride } => self.run(target, turned, |ix, iy| {
                let at = iy * stride + ix * 3;
                [data[at], data[at + 1], data[at + 2]]
            }),
        }
    }

    #[inline(always)]
    fn run(&self, target: &mut Target<'_>, turned: bool, sample: impl Fn(usize, usize) -> [u8; 3]) {
        let swap = target.order == Order::Bgra;
        for (row, &r) in self.rows.iter().enumerate() {
            let start = (self.y0 + row) * target.stride + self.x0 * 4;
            let line = &mut target.data[start..start + self.cols.len() * 4];
            for (pixel, &c) in line.as_chunks_mut::<4>().0.iter_mut().zip(&self.cols) {
                let (ix, iy) = if turned {
                    (r as usize, c as usize)
                } else {
                    (c as usize, r as usize)
                };
                let [red, green, blue] = sample(ix, iy);
                let (first, third) = if swap { (blue, red) } else { (red, blue) };
                *pixel = [first, green, third, 255];
            }
        }
    }

    /// Black where the picture does not reach.
    fn bars(&self, target: &mut Target<'_>) {
        let (width, height) = (target.width as usize, target.height as usize);
        let (x0, x1, y0, y1) = (
            self.x0,
            self.x0 + self.cols.len(),
            self.y0,
            self.y0 + self.rows.len(),
        );
        if x0 == 0 && x1 == width && y0 == 0 && y1 == height {
            return;
        }
        let black = |pixels: &mut [u8]| {
            pixels.as_chunks_mut::<4>().0.fill([0, 0, 0, 255]);
        };
        for y in 0..height {
            let line = &mut target.data[y * target.stride..y * target.stride + width * 4];
            if y < y0 || y >= y1 {
                black(line);
            } else {
                black(&mut line[..x0 * 4]);
                black(&mut line[x1 * 4..]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];

    /// A BGRX image of RGB pixels, row by row.
    fn bgrx(pixels: &[[u8; 3]]) -> Vec<u8> {
        pixels.iter().flat_map(|&[r, g, b]| [b, g, r, 0]).collect()
    }

    fn draw(image: &Image<'_>, placement: Placement, width: u32, height: u32) -> Vec<[u8; 3]> {
        let mut out = vec![7; (width * height * 4) as usize];
        let mut target = Target {
            data: &mut out,
            width,
            height,
            stride: width as usize * 4,
            order: Order::Rgba,
        };
        Scaler::default().draw(image, placement, &mut target);
        assert!(out.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
        out.as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, _]| [r, g, b])
            .collect()
    }

    fn pair() -> Vec<u8> {
        bgrx(&[RED, BLUE])
    }

    fn image(data: &[u8], width: u32, height: u32) -> Image<'_> {
        Image {
            width,
            height,
            planes: Planes::Bgrx {
                data,
                stride: width as usize * 4,
            },
            range: Range::Limited,
        }
    }

    #[test]
    fn turns_a_quarter_clockwise() {
        let data = pair();
        // [red, blue] turned clockwise stands red on top of blue; counter-clockwise, blue on top.
        let place = |rotation| Placement {
            rotation,
            ..Placement::IDENTITY
        };
        assert_eq!(draw(&image(&data, 2, 1), place(90), 1, 2), vec![RED, BLUE]);
        assert_eq!(draw(&image(&data, 2, 1), place(270), 1, 2), vec![BLUE, RED]);
        assert_eq!(draw(&image(&data, 2, 1), place(180), 2, 1), vec![BLUE, RED]);
        assert_eq!(draw(&image(&data, 2, 1), place(0), 2, 1), vec![RED, BLUE]);
    }

    #[test]
    fn turns_a_square_picture_like_a_photo() {
        // 2x2: red, blue / green, white. Turned clockwise: green, red / white, blue.
        let (g, w) = ([0, 255, 0], [255, 255, 255]);
        let data = bgrx(&[RED, BLUE, g, w]);
        let place = |rotation| Placement {
            rotation,
            ..Placement::IDENTITY
        };
        assert_eq!(
            draw(&image(&data, 2, 2), place(90), 2, 2),
            vec![g, RED, w, BLUE]
        );
        assert_eq!(
            draw(&image(&data, 2, 2), place(270), 2, 2),
            vec![BLUE, w, RED, g]
        );
    }

    #[test]
    fn mirrors_after_turning() {
        let data = pair();
        let mirrored = Placement {
            mirror: true,
            ..Placement::IDENTITY
        };
        assert_eq!(draw(&image(&data, 2, 1), mirrored, 2, 1), vec![BLUE, RED]);
        // Turned clockwise (red over blue), a left-right mirror of one column changes nothing.
        assert_eq!(
            draw(
                &image(&data, 2, 1),
                Placement {
                    rotation: 90,
                    ..mirrored
                },
                1,
                2
            ),
            vec![RED, BLUE]
        );
    }

    #[test]
    fn contain_letterboxes_and_cover_crops() {
        let data = pair();
        let contain = draw(
            &image(&data, 2, 1),
            Placement {
                fit: Fit::Contain,
                ..Placement::IDENTITY
            },
            4,
            4,
        );
        let black = [0, 0, 0];
        assert_eq!(contain[0..4], [black; 4]);
        assert_eq!(contain[4..8], [RED, RED, BLUE, BLUE]);
        assert_eq!(contain[8..12], [RED, RED, BLUE, BLUE]);
        assert_eq!(contain[12..16], [black; 4]);
        // Cover: 2x1 scaled to fill a 1x2 target height shows the middle of the picture.
        let wide = bgrx(&[RED, RED, BLUE, BLUE]);
        assert_eq!(
            draw(
                &image(&wide, 4, 1),
                Placement {
                    fit: Fit::Cover,
                    ..Placement::IDENTITY
                },
                2,
                2
            ),
            vec![RED, BLUE, RED, BLUE]
        );
        // Fill stretches both ways.
        assert_eq!(
            draw(&image(&data, 2, 1), Placement::IDENTITY, 4, 2),
            vec![RED, RED, BLUE, BLUE, RED, RED, BLUE, BLUE]
        );
    }

    #[test]
    fn studio_and_full_range_yuv() {
        // Studio-range red, as BT.601 codes it.
        let y = [81, 81, 81, 81];
        let uv = [90, 240];
        let nv12 = Image {
            width: 2,
            height: 2,
            planes: Planes::Nv12 {
                y: &y,
                y_stride: 2,
                uv: &uv,
                uv_stride: 2,
            },
            range: Range::Limited,
        };
        assert_eq!(draw(&nv12, Placement::IDENTITY, 1, 1), vec![RED]);
        // Full range: white and black stay white and black.
        let y = [255, 0];
        let (u, v) = ([128], [128]);
        let yuv = Image {
            width: 2,
            height: 1,
            planes: Planes::Yuv420 {
                y: &y,
                y_stride: 2,
                u: &u,
                v: &v,
                uv_stride: 1,
                uv_step: 1,
            },
            range: Range::Full,
        };
        assert_eq!(
            draw(&yuv, Placement::IDENTITY, 2, 1),
            vec![[255; 3], [0; 3]]
        );
        // YUYV: two pixels share U and V.
        let yuyv = [235, 128, 16, 128];
        let image = Image {
            width: 2,
            height: 1,
            planes: Planes::Yuyv {
                data: &yuyv,
                stride: 4,
            },
            range: Range::Limited,
        };
        assert_eq!(
            draw(&image, Placement::IDENTITY, 2, 1),
            vec![[255; 3], [0; 3]]
        );
    }

    #[test]
    fn bgra_targets_swap_red_and_blue() {
        let data = pair();
        let mut out = vec![0; 8];
        let mut target = Target {
            data: &mut out,
            width: 2,
            height: 1,
            stride: 8,
            order: Order::Bgra,
        };
        Scaler::default().draw(&image(&data, 2, 1), Placement::IDENTITY, &mut target);
        assert_eq!(out, [0, 0, 255, 255, 255, 0, 0, 255]);
    }

    #[test]
    fn a_changed_target_size_remaps() {
        let data = pair();
        let mut scaler = Scaler::default();
        let mut small = vec![0; 8];
        scaler.draw(
            &image(&data, 2, 1),
            Placement::IDENTITY,
            &mut Target {
                data: &mut small,
                width: 2,
                height: 1,
                stride: 8,
                order: Order::Rgba,
            },
        );
        let mut large = vec![0; 16];
        scaler.draw(
            &image(&data, 2, 1),
            Placement::IDENTITY,
            &mut Target {
                data: &mut large,
                width: 4,
                height: 1,
                stride: 16,
                order: Order::Rgba,
            },
        );
        assert_eq!(
            large,
            [
                255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255
            ]
        );
    }
}
