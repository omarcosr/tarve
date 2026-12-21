//! Pointer probing for focus changes and shell icon frames sized for the screen.
use super::*;

#[test]
fn pointer_target_at_finds_the_pressable_under_a_point() {
    let anchor = node(
        "anchor",
        "pressable",
        json!({"width":40,"height":20}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![anchor]));
    tree.compute(200.0, 100.0).unwrap();
    let rect = tree.entries["anchor"].rect;
    assert_eq!(
        tree.pointer_target_at((rect.x0 + 5.0, rect.y0 + 5.0))
            .as_deref(),
        Some("anchor")
    );
    assert_eq!(
        tree.pointer_target_at((rect.x1 + 50.0, rect.y1 + 50.0)),
        None
    );
    assert_eq!(
        tree.hovered, None,
        "probing a point leaves the pointer state alone"
    );
}

#[cfg(target_os = "windows")]
const NOTEPAD: &str = r"C:\Windows\System32\notepad.exe";

#[cfg(target_os = "windows")]
fn notepad_icon(style: serde_json::Value) -> Node {
    let mut icon = node("icon", "image", style, vec![]);
    icon.extra_mut().src = NOTEPAD.into();
    icon
}

/// Renders the icon frames `tree` asked for and hands them over, as the image workers do.
#[cfg(target_os = "windows")]
fn load_icon_frames(tree: &mut Tree) -> Vec<String> {
    let requests = tree.take_icon_frame_requests();
    for request in &requests {
        let (size, src) = crate::exe_icon::parse_frame_request(request).unwrap();
        let frame = crate::tree::decode_icon_frame(src, size);
        tree.finish_remote_image(request.clone(), frame);
    }
    requests
}

/// Texture key, pixels across and device pixels across of the last image a paint at `scale`
/// draws.
#[cfg(target_os = "windows")]
fn last_image(tree: &mut Tree, scale: f64) -> (String, u32, f64) {
    let mut recorder = PaintRecorder::default();
    tree.paint(scale, &mut recorder);
    let (key, _, width, _, transform) = recorder.images.last().unwrap().clone();
    (key, width, transform.as_coeffs()[0] * f64::from(width))
}

#[cfg(target_os = "windows")]
#[test]
fn exe_icons_draw_a_frame_of_their_exact_size_one_to_one() {
    let mut tree = Tree::new(root(vec![notepad_icon(json!({"width":24,"height":24}))]));
    tree.compute(200.0, 100.0).unwrap();
    let (key, width, _) = last_image(&mut tree, 1.25);
    assert_eq!(
        key, NOTEPAD,
        "the natural frame is drawn until the sized one loads"
    );
    assert!(width > 30);
    let request = crate::exe_icon::frame_request(NOTEPAD, 30);
    assert_eq!(tree.take_icon_frame_requests(), vec![request.clone()]);
    tree.paint(1.25, &mut PaintRecorder::default());
    assert!(
        tree.take_icon_frame_requests().is_empty(),
        "a pending frame is requested once"
    );
    let decoded = crate::tree::decode_icon_frame(NOTEPAD, 30).unwrap();
    tree.dirty.paint = false;
    tree.finish_remote_image(request.clone(), Ok(decoded));
    assert!(tree.dirty.paint);
    assert_eq!(
        tree.image_cache_len(),
        1,
        "frames do not enter the layout cache"
    );
    let (key, width, device) = last_image(&mut tree, 1.25);
    assert_eq!((key, width), (request, 30));
    assert!((device - 30.0).abs() < 1e-6, "drawn 1:1, not {device} px");
    assert_eq!(
        tree.entries["icon"].rect.width(),
        24.0,
        "layout keeps its size"
    );
}

#[cfg(target_os = "windows")]
#[test]
fn an_exe_icon_whose_size_animates_asks_for_one_frame_once_it_settles() {
    let sized = |size: f64| notepad_icon(json!({"width": size, "height": size}));
    let mut tree = Tree::new(root(vec![sized(24.0)]));
    tree.compute(200.0, 200.0).unwrap();
    tree.advance_motion(0.0);
    tree.paint(1.0, &mut PaintRecorder::default());
    let rest = crate::exe_icon::frame_request(NOTEPAD, 24);
    assert_eq!(load_icon_frames(&mut tree), vec![rest.clone()]);
    // Grown a step a frame from 24 to 48 px, as a resize or a script animation does.
    for frame in 1..=12 {
        let ms = f64::from(frame) * 16.0;
        let size = 24.0 + 2.0 * f64::from(frame);
        tree.advance_motion(ms);
        tree.patch(vec![sized(size)]).unwrap();
        tree.compute(200.0, 200.0).unwrap();
        assert_eq!(tree.entries["icon"].rect.width(), size);
        let (key, _, _) = last_image(&mut tree, 1.0);
        assert_eq!(key, rest, "at {ms} ms the frame loaded nearest is drawn");
        assert!(
            tree.take_icon_frame_requests().is_empty(),
            "no frame asked for at {ms} ms"
        );
    }
    let settles = tree
        .next_clock_tick_ms()
        .expect("a tick once the size settles");
    tree.dirty.paint = false;
    tree.advance_motion(settles);
    assert!(tree.dirty.paint, "the icon paints again once settled");
    tree.compute(200.0, 200.0).unwrap();
    tree.paint(1.0, &mut PaintRecorder::default());
    let settled = crate::exe_icon::frame_request(NOTEPAD, 48);
    assert_eq!(load_icon_frames(&mut tree), vec![settled.clone()]);
    let (key, width, device) = last_image(&mut tree, 1.0);
    assert_eq!((key, width), (settled, 48));
    assert!((device - 48.0).abs() < 1e-6, "drawn 1:1, not {device} px");
    assert_eq!(tree.next_clock_tick_ms(), None, "nothing more to settle");
}

/// Lays out and paints `tree` at scale 1 until nothing waits on the clock, loading the icon
/// frames it asks for: those requests.
#[cfg(target_os = "windows")]
fn settle_icons(tree: &mut Tree) -> Vec<String> {
    tree.compute(200.0, 200.0).unwrap();
    tree.paint(1.0, &mut PaintRecorder::default());
    let mut asked = load_icon_frames(tree);
    for _ in 0..100 {
        let Some(at) = tree.next_clock_tick_ms() else {
            return asked;
        };
        tree.advance_motion(at);
        tree.compute(200.0, 200.0).unwrap();
        tree.paint(1.0, &mut PaintRecorder::default());
        asked.extend(load_icon_frames(tree));
    }
    panic!("the clock never settles");
}

/// A 32 px icon in a box scaled by `scale`, as `hover:scale-110` does.
#[cfg(target_os = "windows")]
fn scaled_icon(scale: f64) -> Node {
    node(
        "dock",
        "view",
        json!({"transform": {"scale": scale}}),
        vec![notepad_icon(json!({"width":32,"height":32}))],
    )
}

#[cfg(target_os = "windows")]
#[test]
fn an_exe_icon_scrolled_away_and_back_draws_its_frame_at_once() {
    let row = || notepad_icon(json!({"width":24,"height":24}));
    let mut tree = Tree::new(root(vec![row()]));
    let frame = crate::exe_icon::frame_request(NOTEPAD, 24);
    assert_eq!(settle_icons(&mut tree), vec![frame.clone()]);
    // A virtual list drops the row scrolled away and makes it again on the way back.
    tree.update(root(vec![]));
    settle_icons(&mut tree);
    tree.update(root(vec![row()]));
    tree.compute(200.0, 200.0).unwrap();
    let (key, width, _) = last_image(&mut tree, 1.0);
    assert_eq!((key, width), (frame, 24), "its frame, not the natural one");
    assert!(
        tree.take_icon_frame_requests().is_empty(),
        "no frame asked for again"
    );
}

#[cfg(target_os = "windows")]
#[test]
fn an_exe_icon_hovered_in_and_out_asks_for_each_frame_once() {
    let mut tree = Tree::new(root(vec![scaled_icon(1.0)]));
    tree.advance_motion(0.0);
    let rest = crate::exe_icon::frame_request(NOTEPAD, 32);
    let hovered = crate::exe_icon::frame_request(NOTEPAD, 35);
    assert_eq!(settle_icons(&mut tree), vec![rest.clone()]);
    tree.update(root(vec![scaled_icon(1.1)]));
    assert_eq!(settle_icons(&mut tree), vec![hovered.clone()]);
    for (scale, frame, size) in [(1.0, &rest, 32), (1.1, &hovered, 35), (1.0, &rest, 32)] {
        tree.update(root(vec![scaled_icon(scale)]));
        tree.compute(200.0, 200.0).unwrap();
        let (key, width, _) = last_image(&mut tree, 1.0);
        assert_eq!((&key, width), (frame, size), "at scale {scale}, at once");
        assert!(
            tree.take_icon_frame_requests().is_empty(),
            "no frame asked for again at scale {scale}"
        );
        assert_eq!(tree.next_clock_tick_ms(), None, "nothing to settle");
    }
}

#[cfg(target_os = "windows")]
#[test]
fn a_quick_hover_back_to_a_loaded_frame_wakes_nothing() {
    let mut tree = Tree::new(root(vec![scaled_icon(1.0)]));
    tree.advance_motion(0.0);
    settle_icons(&mut tree);
    tree.update(root(vec![scaled_icon(1.1)]));
    tree.compute(200.0, 200.0).unwrap();
    tree.paint(1.0, &mut PaintRecorder::default());
    assert!(
        tree.next_clock_tick_ms().is_some(),
        "the hovered size waits"
    );
    tree.update(root(vec![scaled_icon(1.0)]));
    tree.compute(200.0, 200.0).unwrap();
    let (key, ..) = last_image(&mut tree, 1.0);
    assert_eq!(key, crate::exe_icon::frame_request(NOTEPAD, 32));
    assert_eq!(
        tree.next_clock_tick_ms(),
        None,
        "back on its frame, the window is not woken"
    );
}

#[cfg(target_os = "windows")]
#[test]
fn an_exe_icon_shown_while_it_scales_in_asks_for_one_frame() {
    let popup = |scale: f64, icons: Vec<Node>| {
        node(
            "popup",
            "view",
            json!({
                "transform": {"scale": scale},
                "transition": {"transform": {"duration": 160, "easing": "linear"}}
            }),
            icons,
        )
    };
    let mut tree = Tree::new(root(vec![popup(0.5, vec![])]));
    tree.advance_motion(0.0);
    assert!(settle_icons(&mut tree).is_empty());
    // Opened: it scales in from half its size with the icon in it.
    let icon = notepad_icon(json!({"width":32,"height":32}));
    tree.update(root(vec![popup(1.0, vec![icon])]));
    let frame = crate::exe_icon::frame_request(NOTEPAD, 32);
    assert_eq!(settle_icons(&mut tree), vec![frame.clone()]);
    let (key, width, _) = last_image(&mut tree, 1.0);
    assert_eq!((key, width), (frame, 32));
}

#[cfg(target_os = "windows")]
#[test]
fn an_exe_icon_dragged_out_leaves_what_the_window_draws() {
    let mut tree = Tree::new(root(vec![notepad_icon(json!({"width":24,"height":24}))]));
    tree.advance_motion(0.0);
    let frame = crate::exe_icon::frame_request(NOTEPAD, 24);
    assert_eq!(settle_icons(&mut tree), vec![frame.clone()]);
    let image = tree.render_element("icon", 2.0, 256).unwrap();
    assert_eq!(image.width, 48);
    assert!(
        tree.take_icon_frame_requests().is_empty(),
        "the drag image asks for no frame"
    );
    assert_eq!(
        tree.next_clock_tick_ms(),
        None,
        "nor wakes the window to settle"
    );
    let (key, width, _) = last_image(&mut tree, 1.0);
    assert_eq!((key, width), (frame, 24));
}

#[cfg(target_os = "windows")]
#[test]
fn an_exe_icon_dragged_out_larger_than_its_frames_is_not_sampled_up() {
    let sized = |size: u32| notepad_icon(json!({"width": size, "height": size}));
    let dragged = |sizes: &[u32], scale: f64| {
        let mut tree = Tree::new(root(vec![sized(sizes[0])]));
        tree.advance_motion(0.0);
        for &size in sizes {
            tree.update(root(vec![sized(size)]));
            settle_icons(&mut tree);
        }
        tree.render_element("icon", scale, 256).unwrap().rgba
    };
    let mut fresh = Tree::new(root(vec![sized(24)]));
    fresh.compute(200.0, 200.0).unwrap();
    let natural = fresh.render_element("icon", 2.0, 256).unwrap().rgba;
    assert!(
        dragged(&[24], 2.0) == natural,
        "at twice its size, the natural frame, not the 24 px one sampled up"
    );
    assert!(
        dragged(&[48, 24], 2.0) == dragged(&[48], 1.0),
        "the 48 px frame loaded before, drawn 1:1"
    );
}

#[cfg(target_os = "windows")]
#[test]
fn exe_icon_frames_every_icon_leaves_at_once_stay_bounded() {
    let icons = |sizes: &[u32]| {
        root(
            sizes
                .iter()
                .enumerate()
                .map(|(index, &size)| {
                    let mut icon = node(
                        &format!("icon-{index}"),
                        "image",
                        json!({"width": size, "height": size}),
                        vec![],
                    );
                    icon.extra_mut().src = NOTEPAD.into();
                    icon
                })
                .collect(),
        )
    };
    let mut tree = Tree::new(icons(&[24, 25, 26, 27, 28, 29]));
    tree.advance_motion(0.0);
    assert_eq!(settle_icons(&mut tree).len(), 6);
    let all = tree.image_memory().0;
    // All drawn at 24 px: five frames go idle with none asked for, one more than a source keeps.
    tree.update(icons(&[24; 6]));
    assert!(settle_icons(&mut tree).is_empty());
    let held = tree.image_memory().0;
    assert!(held + 25 * 25 * 4 <= all, "{held} of {all} bytes held");
}

#[cfg(target_os = "windows")]
#[test]
fn exe_icon_frames_count_against_the_image_cache_cap() {
    use crate::tree::MAX_IMAGE_CACHE_BYTES;
    let mut tree = Tree::new(root(vec![notepad_icon(json!({"width":24,"height":24}))]));
    tree.advance_motion(0.0);
    settle_icons(&mut tree);
    // Pixels that fill the cache to 4 bytes short of its cap.
    let mut room = MAX_IMAGE_CACHE_BYTES - tree.image_memory().0 - 4;
    let mut index = 0;
    while room > 0 {
        let rows = (room / (4096 * 4)).min(4096) as u32;
        let size = if rows > 0 {
            (4096, rows)
        } else {
            (1, (room / 4) as u32)
        };
        tree.finish_blank_remote_image(&format!("https://example.com/filler-{index}"), size);
        room -= size.0 as usize * size.1 as usize * 4;
        index += 1;
    }
    // Drawn at 30 px on another screen: its frame is asked for and arrives.
    tree.paint(1.25, &mut PaintRecorder::default());
    let settles = tree.next_clock_tick_ms().expect("the new size settles");
    tree.advance_motion(settles);
    tree.paint(1.25, &mut PaintRecorder::default());
    let asked = load_icon_frames(&mut tree);
    assert_eq!(asked, vec![crate::exe_icon::frame_request(NOTEPAD, 30)]);
    let (pixels, kept) = tree.image_memory();
    assert!(
        pixels + kept <= MAX_IMAGE_CACHE_BYTES,
        "{pixels} + {kept} bytes"
    );
}

#[cfg(target_os = "windows")]
#[test]
fn exe_icon_frames_stay_bounded_as_sizes_and_sources_pass_through() {
    let sized = |size: u32| notepad_icon(json!({"width": size, "height": size}));
    let mut tree = Tree::new(root(vec![sized(60)]));
    tree.advance_motion(0.0);
    let mut held = Vec::new();
    for size in 60..80 {
        tree.update(root(vec![sized(size)]));
        let asked = settle_icons(&mut tree);
        assert_eq!(asked, vec![crate::exe_icon::frame_request(NOTEPAD, size)]);
        held.push(tree.image_memory().0);
    }
    // Ten sizes more do not hold ten frames more: less than two of the largest.
    let largest = 79 * 79 * 4;
    assert!(held[19].saturating_sub(held[9]) < 2 * largest, "{held:?}");
    // Other images push the icon's out of the image cache: its frames go with it.
    tree.update(root(vec![]));
    let others: Vec<Node> = (0..300)
        .map(|i| {
            let mut other = node(&format!("other-{i}"), "image", json!({"width":4,"height":4}), vec![]);
            other.extra_mut().image = Some(
                serde_json::from_value(json!({"kind":"rgba","key":format!("k{i}"),"data":"AAAA/w==","width":1,"height":1}))
                    .unwrap(),
            );
            other
        })
        .collect();
    tree.update(root(others));
    tree.update(root(vec![]));
    assert!(
        tree.image_memory().0 < 60 * 60 * 4,
        "{} bytes held",
        tree.image_memory().0
    );
}

#[cfg(target_os = "windows")]
#[test]
fn an_exe_icon_under_a_scale_transform_draws_a_frame_of_its_scaled_size() {
    let dock = node(
        "dock",
        "view",
        json!({"transform": {"scale": 1.5}}),
        vec![notepad_icon(json!({"width":32,"height":32}))],
    );
    let mut tree = Tree::new(root(vec![dock]));
    tree.compute(200.0, 200.0).unwrap();
    tree.paint(1.0, &mut PaintRecorder::default());
    let request = crate::exe_icon::frame_request(NOTEPAD, 48);
    assert_eq!(load_icon_frames(&mut tree), vec![request.clone()]);
    let (key, width, device) = last_image(&mut tree, 1.0);
    assert_eq!((key, width), (request, 48));
    assert!((device - 48.0).abs() < 1e-6, "drawn 1:1, not {device} px");
}
