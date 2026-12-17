use super::testing::*;
use super::*;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];
const SIZE: (u32, u32) = (4, 4);

fn decoder(bytes: Vec<u8>) -> FrameDecoder {
    FrameDecoder::new(Arc::from(bytes)).expect("a frame decoder")
}

/// The next frame: its pixel at each of `points`, and its delay.
fn next(decoder: &mut FrameDecoder, points: &[(u32, u32)]) -> (Vec<[u8; 4]>, f64) {
    let delay = decoder.next_frame().unwrap().expect("a frame");
    let frame = decoder.frame();
    assert_eq!(
        frame.len(),
        (SIZE.0 * SIZE.1 * 4) as usize,
        "the whole image"
    );
    let pixels = points
        .iter()
        .map(|(x, y)| {
            let at = ((y * SIZE.0 + x) * 4) as usize;
            [frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]
        })
        .collect();
    (pixels, delay)
}

fn at(x: u32, y: u32, size: u32, rgba: [u8; 4], dispose: TestDispose, over: bool) -> TestFrame {
    TestFrame {
        x,
        y,
        width: size,
        height: size,
        rgba,
        delay_ms: 100,
        dispose,
        over,
    }
}

#[test]
fn animated_gifs_apngs_and_webps_are_told_from_still_images_by_their_headers() {
    let two = [whole(SIZE, RED, 70), whole(SIZE, GREEN, 100)];
    let one = [whole(SIZE, RED, 70)];
    assert_eq!(first_frame_ms(&gif(SIZE, &two, None)), Some(70.0));
    assert_eq!(first_frame_ms(&apng(SIZE, &two, 0, None)), Some(70.0));
    assert_eq!(first_frame_ms(&webp(SIZE, &two, 0)), Some(70.0));
    assert_eq!(
        first_frame_ms(&apng(SIZE, &two, 0, Some(BLUE))),
        Some(70.0),
        "a default image outside the animation is not a frame"
    );
    assert_eq!(
        first_frame_ms(&gif(SIZE, &one, Some(gif::Repeat::Infinite))),
        None
    );
    assert_eq!(first_frame_ms(&apng(SIZE, &one, 0, Some(BLUE))), None);
    assert_eq!(first_frame_ms(&webp(SIZE, &one, 0)), None);
    for format in [
        image::ImageFormat::Png,
        image::ImageFormat::WebP,
        image::ImageFormat::Jpeg,
        image::ImageFormat::Gif,
    ] {
        let mut still = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::new(4, 4))
            .write_to(&mut still, format)
            .unwrap();
        assert_eq!(first_frame_ms(still.get_ref()), None, "{format:?}");
    }
}

#[test]
fn a_gif_frame_leaves_the_canvas_under_its_transparent_pixels_and_disposes_as_it_says() {
    let frames = [
        whole(SIZE, RED, 100),
        at(1, 1, 2, GREEN, TestDispose::Restore, false),
        at(0, 0, 1, BLUE, TestDispose::Clear, false),
        at(3, 3, 1, CLEAR, TestDispose::Keep, false),
    ];
    let mut frames = decoder(gif(SIZE, &frames, None));
    let points = [(0, 0), (1, 1), (3, 3)];
    assert_eq!(next(&mut frames, &points).0, [RED, RED, RED]);
    assert_eq!(next(&mut frames, &points).0, [RED, GREEN, RED]);
    assert_eq!(
        next(&mut frames, &points).0,
        [BLUE, RED, RED],
        "the green square restored what it covered"
    );
    assert_eq!(
        next(&mut frames, &points).0,
        [CLEAR, RED, RED],
        "the blue pixel cleared, a transparent one drew nothing"
    );
    assert!(frames.next_frame().unwrap().is_none(), "the play is over");
}

#[test]
fn an_apng_blends_or_replaces_as_its_frames_say_and_skips_a_default_image_outside_its_animation() {
    let half_green = [0, 255, 0, 128];
    let half_blue = [0, 0, 255, 128];
    let frames = [
        whole(SIZE, RED, 100),
        at(0, 0, 2, half_green, TestDispose::Clear, true),
        at(2, 2, 2, half_blue, TestDispose::Keep, false),
    ];
    let mut frames = decoder(apng(SIZE, &frames, 0, Some(BLUE)));
    let points = [(0, 0), (2, 2)];
    assert_eq!(
        next(&mut frames, &points).0,
        [RED, RED],
        "the blue default image is not a frame"
    );
    assert_eq!(
        next(&mut frames, &points).0,
        [[127, 128, 0, 255], RED],
        "half green over red: 127/255 of red, 128/255 of green, opaque"
    );
    assert_eq!(
        next(&mut frames, &points).0,
        [CLEAR, half_blue],
        "the blended square cleared; the next replaced what it covers"
    );
}

#[test]
fn an_animated_webp_starts_transparent_and_blends_an_opaque_pixel_as_its_exact_colour() {
    let orange = [200, 100, 50, 255];
    let frames = [
        at(0, 0, 2, RED, TestDispose::Keep, false),
        at(2, 2, 2, GREEN, TestDispose::Clear, true),
        at(0, 2, 2, BLUE, TestDispose::Keep, true),
        at(0, 0, 2, orange, TestDispose::Keep, true),
    ];
    let mut frames = decoder(webp(SIZE, &frames, 0));
    let points = [(0, 0), (2, 2), (0, 2)];
    assert_eq!(
        next(&mut frames, &points).0,
        [RED, CLEAR, CLEAR],
        "whatever background colour the file names"
    );
    assert_eq!(next(&mut frames, &points).0, [RED, GREEN, CLEAR]);
    assert_eq!(next(&mut frames, &points).0, [RED, CLEAR, BLUE]);
    assert_eq!(next(&mut frames, &points).0, [orange, CLEAR, BLUE]);
}

#[test]
fn frames_of_10_ms_or_less_show_for_100_ms_and_loop_counts_read_as_browsers_read_them() {
    let delays = |frames: &[TestFrame], bytes: Vec<u8>| {
        let mut decoder = decoder(bytes);
        (0..frames.len())
            .map(|_| decoder.next_frame().unwrap().unwrap())
            .collect::<Vec<_>>()
    };
    let timed: Vec<TestFrame> = [0, 10, 20, 70]
        .into_iter()
        .map(|delay_ms| whole(SIZE, RED, delay_ms))
        .collect();
    assert_eq!(
        delays(&timed, gif(SIZE, &timed, None)),
        [100.0, 100.0, 20.0, 70.0]
    );
    assert_eq!(
        delays(&timed, apng(SIZE, &timed, 0, None)),
        [100.0, 100.0, 20.0, 70.0]
    );
    assert_eq!(
        delays(&timed, webp(SIZE, &timed, 0)),
        [100.0, 100.0, 20.0, 70.0]
    );
    let two = [whole(SIZE, RED, 100), whole(SIZE, GREEN, 100)];
    // A GIF's count is how many times it plays again; none plays it once.
    assert_eq!(decoder(gif(SIZE, &two, None)).plays(), Some(1));
    assert_eq!(
        decoder(gif(SIZE, &two, Some(gif::Repeat::Finite(2)))).plays(),
        Some(3)
    );
    assert_eq!(
        decoder(gif(SIZE, &two, Some(gif::Repeat::Infinite))).plays(),
        None
    );
    assert_eq!(decoder(apng(SIZE, &two, 3, None)).plays(), Some(3));
    assert_eq!(decoder(apng(SIZE, &two, 0, None)).plays(), None);
    assert_eq!(decoder(webp(SIZE, &two, 2)).plays(), Some(2));
    assert_eq!(decoder(webp(SIZE, &two, 0)).plays(), None);
}

#[test]
fn steady_playback_draws_its_frames_without_allocating_a_buffer_per_frame() {
    use crate::allocated::so_far;
    const BIG: (u32, u32) = (512, 512);
    let whole_image = (BIG.0 * BIG.1 * 4) as usize;
    let frames = [
        whole(BIG, RED, 100),
        at(128, 128, 128, GREEN, TestDispose::Restore, true),
        at(0, 256, 256, BLUE, TestDispose::Clear, true),
        at(256, 0, 128, [0, 255, 0, 128], TestDispose::Keep, true),
    ];
    for (format, bytes) in [
        ("gif", gif(BIG, &frames, Some(gif::Repeat::Infinite))),
        ("png", apng(BIG, &frames, 0, None)),
        ("webp", webp(BIG, &frames, 0)),
    ] {
        let mut frames = decoder(bytes);
        let step = |frames: &mut FrameDecoder| {
            if frames.next_frame().unwrap().is_none() {
                frames.restart().unwrap();
                assert!(frames.next_frame().unwrap().is_some());
            }
        };
        // The first play sizes its buffers.
        for _ in 0..5 {
            step(&mut frames);
        }
        let before = so_far();
        for _ in 0..10 {
            step(&mut frames);
        }
        let allocated = so_far() - before;
        assert!(
            allocated < whole_image,
            "{format}: {allocated} bytes allocated over 10 frames of a {whole_image} byte image"
        );
    }
}

#[test]
fn a_play_starts_again_from_its_first_frame_on_a_transparent_canvas() {
    let frames = [
        at(0, 0, 2, RED, TestDispose::Keep, false),
        at(2, 2, 2, GREEN, TestDispose::Keep, false),
    ];
    for bytes in [
        gif(SIZE, &frames, Some(gif::Repeat::Infinite)),
        // An APNG's first frame covers the image: drawn over, it leaves the canvas as it is.
        apng(
            SIZE,
            &[
                TestFrame {
                    over: true,
                    ..whole(SIZE, CLEAR, 100)
                },
                frames[1],
            ],
            0,
            None,
        ),
        webp(SIZE, &frames, 0),
    ] {
        let mut frames = decoder(bytes);
        next(&mut frames, &[]);
        assert_eq!(next(&mut frames, &[(2, 2)]).0, [GREEN]);
        assert!(frames.next_frame().unwrap().is_none());
        frames.restart().unwrap();
        assert_eq!(
            next(&mut frames, &[(2, 2)]).0,
            [CLEAR],
            "the last play's frames are gone"
        );
    }
}
