use super::*;
use std::path::PathBuf;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fixtures")
}

fn open(name: &str) -> Animation {
    let source = std::fs::read(fixtures().join(format!("{name}.json"))).unwrap();
    Animation::open(&source, &OpenOptions::default()).unwrap()
}

fn open_json(json: &str) -> Result<Animation, String> {
    Animation::open(json.as_bytes(), &OpenOptions::default())
}

fn pixel(frame: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    frame[(y * width + x) * 4..][..4].try_into().unwrap()
}

fn draw(animation: &mut Animation, frame: f64, size: u32) -> Vec<u8> {
    let mut out = vec![0; (size * size * 4) as usize];
    animation
        .render(frame, size, size, Fit::Contain, &mut out)
        .unwrap();
    out
}

fn png_bytes(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
    writer.finish().unwrap();
    bytes
}

const TRANSFORM: &str = r#""ks":{"o":{"a":0,"k":100},"r":{"a":0,"k":0},"p":{"a":0,"k":[0,0,0]},"a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":[100,100,100]}}"#;

/// A 20×20, 10-frame animation of these layers.
fn animation_json(assets: &str, layers: &str) -> String {
    format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":20,"h":20,"assets":[{assets}],"layers":[{layers}]}}"#
    )
}

/// An image layer showing the 20×20 asset `image_0`.
fn image_layer() -> String {
    format!(
        r#"{{"ddd":0,"ind":1,"ty":2,"nm":"picture","refId":"image_0","sr":1,{TRANSFORM},"ao":0,"ip":0,"op":10,"st":0,"bm":0}}"#
    )
}

/// A ZIP archive of these entries, each deflated or stored.
fn zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, bytes, deflate) in entries {
        let data = if *deflate {
            miniz_oxide::deflate::compress_to_vec(bytes, 6)
        } else {
            bytes.to_vec()
        };
        let method: u16 = if *deflate { 8 } else { 0 };
        let offset = out.len() as u32;
        let header = |signature: u32, central: bool| {
            let mut record = signature.to_le_bytes().to_vec();
            if central {
                record.extend(20u16.to_le_bytes());
            }
            record.extend(20u16.to_le_bytes());
            record.extend(0u16.to_le_bytes());
            record.extend(method.to_le_bytes());
            record.extend([0u8; 8]); // time, date, CRC (unchecked by the reader)
            record.extend((data.len() as u32).to_le_bytes());
            record.extend((bytes.len() as u32).to_le_bytes());
            record.extend((name.len() as u16).to_le_bytes());
            record.extend(0u16.to_le_bytes());
            if central {
                record.extend([0u8; 10]); // comment length, disk, attributes
                record.extend(offset.to_le_bytes());
            }
            record.extend(name.as_bytes());
            record
        };
        out.extend(header(0x0403_4b50, false));
        out.extend(&data);
        directory.extend(header(0x0201_4b50, true));
    }
    let start = out.len() as u32;
    out.extend(&directory);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

fn read_png(path: &std::path::Path) -> (u32, u32, Vec<u8>) {
    let mut decoder =
        png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buffer).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba, "{}", path.display());
    buffer.truncate(info.buffer_size());
    (info.width, info.height, buffer)
}

/// Straight-alpha RGBA over white, as the frame would show on a light page.
fn over_white(pixel: &[u8]) -> [f64; 3] {
    let alpha = f64::from(pixel[3]) / 255.0;
    [0, 1, 2].map(|c| f64::from(pixel[c]) * alpha + 255.0 * (1.0 - alpha))
}

/// Percentage of pixels whose colour over white differs by more than `tolerance` in a channel,
/// and the box (x0, y0, x1, y1) they are in.
fn differing(a: &[u8], b: &[u8], width: usize, tolerance: f64) -> (f64, [usize; 4]) {
    let pixels = a.len() / 4;
    let mut different = 0;
    let mut bounds = [usize::MAX, usize::MAX, 0, 0];
    for (index, (left, right)) in a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .enumerate()
    {
        let (left, right) = (over_white(left), over_white(right));
        if (0..3).any(|c| (left[c] - right[c]).abs() > tolerance) {
            different += 1;
            let (x, y) = (index % width, index / width);
            bounds = [
                bounds[0].min(x),
                bounds[1].min(y),
                bounds[2].max(x),
                bounds[3].max(y),
            ];
        }
    }
    (100.0 * different as f64 / pixels as f64, bounds)
}

#[test]
fn describe_reports_frames_rate_size_markers_and_slots() {
    let shapes = open("shapes").describe();
    assert_eq!(
        shapes,
        json!({
            "first": 0.0, "end": 60.0, "fps": 30.0, "width": 200, "height": 200,
            "markers": [
                { "name": "intro", "start": 0.0, "duration": 30.0 },
                { "name": "outro", "start": 30.0, "duration": 30.0 },
            ],
            "animations": [], "animation": null, "slots": ["accent"], "warnings": [],
        })
    );
    let matte = open("matte-precomp").describe();
    assert_eq!(
        (matte["end"].as_f64(), matte["fps"].as_f64()),
        (Some(40.0), Some(20.0))
    );
}

/// Frames against `<name>@<frame>.png` references in `folder` (its animations `<name>.json`, or
/// the fixtures'). An animation matches its references (no frame differs in more than 1% of the
/// pixels) when it opens without warnings, and differs when it warns, as a warning says what is
/// drawn otherwise: the number of references and the animations that break that.
fn compare_with_references(
    folder: &std::path::Path,
    animations: &std::path::Path,
) -> (usize, Vec<String>) {
    let mut references: std::collections::BTreeMap<String, Vec<(f64, PathBuf)>> =
        Default::default();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "png") {
            let stem = path.file_stem().unwrap().to_str().unwrap();
            let (name, frame) = stem.rsplit_once('@').unwrap();
            let frame: f64 = frame.parse().unwrap();
            references
                .entry(name.to_owned())
                .or_default()
                .push((frame, path));
        }
    }
    let mut failures = Vec::new();
    for (name, frames) in &references {
        let source = std::fs::read(animations.join(format!("{name}.json"))).unwrap();
        let mut animation = match Animation::open(&source, &OpenOptions::default()) {
            Ok(animation) => animation,
            Err(error) => {
                failures.push(format!("{name}: {error}"));
                continue;
            }
        };
        let warnings = animation.describe()["warnings"].clone();
        let mut mismatches = Vec::new();
        for (frame, path) in frames {
            let (width, height, expected) = read_png(path);
            let mut actual = vec![0; expected.len()];
            animation
                .render(*frame, width, height, Fit::Contain, &mut actual)
                .unwrap();
            let (percent, bounds) = differing(&actual, &expected, width as usize, 40.0);
            if percent > 1.0 {
                mismatches.push(format!(
                    "@{frame}: {percent:.2}% of the pixels differ, in {bounds:?}"
                ));
            }
        }
        match (
            warnings.as_array().is_some_and(|list| !list.is_empty()),
            mismatches.is_empty(),
        ) {
            (false, false) => {
                failures.push(format!("{name}{}", mismatches.join(&format!(", {name}"))))
            }
            (true, true) => failures.push(format!(
                "{name} matches its references yet warns {warnings}"
            )),
            _ => {}
        }
    }
    (references.values().map(Vec::len).sum(), failures)
}

/// Each fixture's first, middle and last frames against ThorVG's (scripts/reference-frames.py):
/// a wrong transform, easing, trim, gradient, matte, mask, repeater or alpha shows as more than
/// the edge pixels antialiasing alone moves.
#[test]
fn frames_match_the_thorvg_references() {
    let (count, failures) = compare_with_references(&fixtures().join("reference"), &fixtures());
    assert!(count >= 15, "missing reference frames");
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The public-domain test files of LottieFiles (fixtures/cc0) against the frames After Effects
/// rendered of them; those using what velato draws otherwise (dashes, a radial gradient's
/// highlight, masks that add up, auto-orient) warn of it.
#[test]
fn frames_match_the_after_effects_references() {
    let folder = fixtures().join("cc0");
    let (count, failures) = compare_with_references(&folder, &folder);
    assert!(count >= 20, "missing reference frames");
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A repeater's first copy has the start opacity and its last the end opacity (the Lottie format;
/// lottie-web does so), which ThorVG's references do not show: its first copy is already fading.
#[test]
fn repeater_copies_fade_from_the_start_to_the_end_opacity() {
    // repeater.json: 10 spokes 60 px from the centre, 36° apart, opacity 100% to 15%.
    let frame = draw(&mut open("repeater"), 0.0, 200);
    for (copy, alpha) in [
        (0, 255.0),
        (3, 255.0 * (1.0 - 0.85 / 3.0)),
        (9, 255.0 * 0.15),
    ] {
        let angle = f64::from(36 * copy).to_radians();
        let (x, y) = (100.0 + 60.0 * angle.sin(), 100.0 - 60.0 * angle.cos());
        let [.., actual] = pixel(&frame, 200, x.round() as usize, y.round() as usize);
        assert!(
            (f64::from(actual) - alpha).abs() <= 2.0,
            "copy {copy}: alpha {actual}, expected {alpha:.0}"
        );
    }
}

#[test]
fn contain_centres_the_animation_and_leaves_the_sides_clear() {
    let mut animation = open("shapes");
    let mut wide = vec![0; 400 * 200 * 4];
    animation
        .render(0.0, 400, 200, Fit::Contain, &mut wide)
        .unwrap();
    let mut alone = vec![0; 200 * 200 * 4];
    animation
        .render(0.0, 200, 200, Fit::Contain, &mut alone)
        .unwrap();
    for row in 0..200 {
        let line = &wide[row * 1600..(row + 1) * 1600];
        assert!(
            line[..400].iter().all(|&byte| byte == 0),
            "left of row {row}"
        );
        assert!(
            line[1200..].iter().all(|&byte| byte == 0),
            "right of row {row}"
        );
        assert_eq!(
            &line[400..1200],
            &alone[row * 800..(row + 1) * 800],
            "row {row}"
        );
    }
}

#[test]
fn cover_fills_the_box_and_fill_stretches() {
    let mut animation = open("matte-precomp");
    // The yellow backdrop is a circle 6 px inside the 160 × 160 frame. At 320 × 160, cover
    // scales it by 2 and crops the top and bottom (its circle reaches past the top edge but not
    // the sides); fill stretches it to x 12–308 and keeps y 6–154; contain leaves it at x 86–234.
    let mut cover = vec![0; 320 * 160 * 4];
    animation
        .render(0.0, 320, 160, Fit::Cover, &mut cover)
        .unwrap();
    let mut fill = vec![0; 320 * 160 * 4];
    animation
        .render(0.0, 320, 160, Fit::Fill, &mut fill)
        .unwrap();
    let mut contain = vec![0; 320 * 160 * 4];
    animation
        .render(0.0, 320, 160, Fit::Contain, &mut contain)
        .unwrap();
    let alpha = |frame: &[u8], x: usize, y: usize| frame[(y * 320 + x) * 4 + 3];
    assert_eq!(alpha(&cover, 160, 0), 255, "cover reaches the top");
    assert_eq!(alpha(&fill, 160, 0), 0, "fill keeps the circle inside");
    assert_eq!(alpha(&fill, 20, 80), 255, "fill stretches it to the sides");
    assert_eq!(alpha(&contain, 20, 80), 0, "contain keeps its proportions");
    assert_eq!(
        alpha(&cover, 2, 80),
        0,
        "cover's circle is wider than the box"
    );
}

#[test]
fn a_path_direction_of_2_draws_as_a_normal_one() {
    let ellipse = |direction: u8| {
        format!(
            r##"{{"ddd":0,"ind":1,"ty":4,"nm":"dot",{TRANSFORM},"ao":0,"ip":0,"op":10,"st":0,"bm":0,"shapes":[{{"ty":"gr","it":[{{"ty":"el","d":{direction},"p":{{"a":0,"k":[10,10]}},"s":{{"a":0,"k":[12,12]}}}},{{"ty":"fl","c":{{"a":0,"k":[1,0,0,1]}},"o":{{"a":0,"k":100}},"r":1}},{{"ty":"tr","p":{{"a":0,"k":[0,0]}},"a":{{"a":0,"k":[0,0]}},"s":{{"a":0,"k":[100,100]}},"r":{{"a":0,"k":0}},"o":{{"a":0,"k":100}}}}]}}]}}"##
        )
    };
    let normal = draw(
        &mut open_json(&animation_json("", &ellipse(1))).unwrap(),
        0.0,
        20,
    );
    let exported = draw(
        &mut open_json(&animation_json("", &ellipse(2))).unwrap(),
        0.0,
        20,
    );
    assert_eq!(pixel(&exported, 20, 10, 10), [255, 0, 0, 255]);
    assert_eq!(exported, normal);
}

#[test]
fn a_solid_layer_draws_its_colour() {
    let solid = format!(
        r##"{{"ddd":0,"ind":1,"ty":1,"nm":"solid",{TRANSFORM},"sc":"#3366cc","sw":10,"sh":20,"ao":0,"ip":0,"op":10,"st":0,"bm":0}}"##
    );
    let mut animation = open_json(&animation_json("", &solid)).unwrap();
    let frame = draw(&mut animation, 0.0, 20);
    assert_eq!(pixel(&frame, 20, 5, 10), [0x33, 0x66, 0xcc, 255]);
    assert_eq!(pixel(&frame, 20, 15, 10)[3], 0, "the solid is 10 px wide");
}

#[test]
fn text_and_camera_layers_are_skipped_with_warnings() {
    let layers = format!(
        r##"{{"ddd":0,"ind":1,"ty":5,"nm":"title",{TRANSFORM},"t":{{"d":{{"k":[]}}}},"ao":0,"ip":0,"op":10,"st":0,"bm":0}},
        {{"ddd":0,"ind":2,"ty":13,"nm":"camera","pe":{{"a":0,"k":600}},"ip":0,"op":10,"st":0}},
        {{"ddd":0,"ind":3,"ty":1,"nm":"solid",{TRANSFORM},"sc":"#ffffff","sw":20,"sh":20,"ao":0,"ip":0,"op":10,"st":0,"bm":0}}"##
    );
    let mut animation = open_json(&animation_json("", &layers)).unwrap();
    assert_eq!(
        animation.describe()["warnings"],
        json!([
            "text layer \"title\" is not drawn",
            "camera layer \"camera\" is not drawn"
        ])
    );
    assert_eq!(
        pixel(&draw(&mut animation, 0.0, 20), 20, 10, 10),
        [255, 255, 255, 255]
    );
}

#[test]
fn what_velato_draws_otherwise_is_warned_about() {
    let path = r#"{"a":0,"k":{"i":[[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0]],"v":[[0,0],[10,0],[0,10]],"c":true}}"#;
    let gradient = r#""s":{"a":0,"k":[0,0]},"e":{"a":0,"k":[10,0]},"g":{"p":2,"k":{"a":0,"k":[0,1,0,0,1,0,0,1]}}"#;
    let layers = format!(
        r##"{{"ddd":0,"ind":1,"ty":4,"nm":"plain",{TRANSFORM},"ao":0,"ip":0,"op":10,"st":0,"bm":0,
        "masksProperties":[{{"mode":"a","inv":false,"pt":{path},"o":{{"a":0,"k":100}},"x":{{"a":0,"k":0}}}},{{"mode":"i","pt":{path}}}],
        "shapes":[{{"ty":"sh","d":1,"ks":{path}}},{{"ty":"st","c":{{"a":0,"k":[1,0,0,1]}},"o":{{"a":0,"k":100}},"w":{{"a":0,"k":2}},"lc":1,"lj":1,"d":[]}},
        {{"ty":"gf","t":2,"o":{{"a":0,"k":100}},"h":{{"a":0,"k":0}},{gradient},"r":1}},{{"ty":"no"}}]}},
        {{"ddd":0,"ind":2,"ty":4,"nm":"arrow",{TRANSFORM},"ao":1,"ip":0,"op":10,"st":0,"bm":0,
        "masksProperties":[{{"mode":"a","pt":{path}}},{{"mode":"a","pt":{path}}}],
        "shapes":[{{"ty":"gr","it":[{{"ty":"sh","d":1,"ks":{path}}},{{"ty":"rd","r":{{"a":0,"k":4}}}},{{"ty":"zz","s":{{"a":0,"k":2}},"r":{{"a":0,"k":3}},"pt":{{"a":0,"k":1}}}},
        {{"ty":"gs","t":2,"o":{{"a":0,"k":50}},"h":{{"a":0,"k":40}},{gradient},"w":{{"a":0,"k":2}},"lc":1,"lj":1,"d":[{{"n":"d","v":{{"a":0,"k":4}}}},{{"n":"g","v":{{"a":0,"k":2}}}}]}},
        {{"ty":"tr","p":{{"a":0,"k":[0,0]}},"a":{{"a":0,"k":[0,0]}},"s":{{"a":0,"k":[100,100]}},"r":{{"a":0,"k":0}},"o":{{"a":0,"k":100}}}}]}}]}},
        {{"ddd":0,"ind":3,"ty":4,"nm":"faded",{TRANSFORM},"ao":0,"ip":0,"op":10,"st":0,"bm":0,
        "masksProperties":[{{"mode":"i","inv":true,"pt":{path}}},{{"mode":"s","pt":{path}}},{{"mode":"i","pt":{path},"o":{{"a":0,"k":50}}}}],
        "shapes":[{{"ty":"sh","d":1,"ks":{path}}},{{"ty":"fl","c":{{"a":0,"k":[1,0,0,1]}},"o":{{"a":0,"k":100}},"r":1}}]}}"##
    );
    let animation = open_json(&animation_json("", &layers)).unwrap();
    assert_eq!(
        animation.describe()["warnings"],
        json!([
            "auto-orient of layer \"arrow\" is not applied",
            "masks of layer \"arrow\" are drawn as the intersection of their paths",
            "rounded corners in layer \"arrow\" is not applied",
            "zig zag in layer \"arrow\" is not applied",
            "dashes in layer \"arrow\" are not drawn: the stroke is solid",
            "the opacity of a gradient in layer \"arrow\" is not applied",
            "the highlight of a radial gradient in layer \"arrow\" is not drawn",
            "masks of layer \"faded\" are drawn as the intersection of their paths",
        ])
    );
}

#[test]
fn a_blur_effect_spreads_the_layer() {
    // A 10 × 20 white solid on the left half, blurred by 10 (σ 3): its right edge fades.
    let blurred = |blurriness: f64| {
        let layer = format!(
            r##"{{"ddd":0,"ind":1,"ty":1,"nm":"solid",{TRANSFORM},"sc":"#ffffff","sw":10,"sh":20,
            "ef":[{{"ty":29,"nm":"Gaussian Blur","ef":[{{"ty":0,"v":{{"a":0,"k":{blurriness}}}}},{{"ty":7,"v":{{"a":0,"k":1}}}},{{"ty":7,"v":{{"a":0,"k":0}}}}]}}],
            "ao":0,"ip":0,"op":10,"st":0,"bm":0}}"##
        );
        let mut animation = open_json(&animation_json("", &layer)).unwrap();
        draw(&mut animation, 0.0, 20)
    };
    let sharp = blurred(0.0);
    assert_eq!(pixel(&sharp, 20, 12, 10)[3], 0);
    let soft = blurred(10.0);
    let spilled = pixel(&soft, 20, 12, 10)[3];
    assert!(
        (20..200).contains(&spilled),
        "blurred past its edge: {spilled}"
    );
}

#[test]
fn slots_take_the_files_and_the_apps_values() {
    let mut animation = open("shapes");
    // The square's centre at frame 0: (50, 60), filled with slot "accent".
    let blue = pixel(&draw(&mut animation, 0.0, 200), 200, 50, 60);
    // The file's [0.2, 0.45, 0.95] × 255, give or take rounding.
    let expected = [51.0, 114.75, 242.25, 255.0];
    assert!(
        (0..4).all(|c| (f64::from(blue[c]) - expected[c]).abs() <= 1.0),
        "{blue:?}"
    );
    let options = OpenOptions {
        slots: json!({ "accent": "#00ff00" }).as_object().unwrap().clone(),
        ..OpenOptions::default()
    };
    let source = std::fs::read(fixtures().join("shapes.json")).unwrap();
    let mut green = Animation::open(&source, &options).unwrap();
    assert_eq!(
        pixel(&draw(&mut green, 0.0, 200), 200, 50, 60),
        [0, 255, 0, 255]
    );

    animation
        .set_slots(json!({ "accent": [1, 0, 0, 1] }).as_object().unwrap())
        .unwrap();
    assert_eq!(
        pixel(&draw(&mut animation, 0.0, 200), 200, 50, 60),
        [255, 0, 0, 255]
    );
    animation.set_slots(&Map::new()).unwrap();
    assert_eq!(
        pixel(&draw(&mut animation, 0.0, 200), 200, 50, 60),
        blue,
        "the file's value again"
    );

    let unknown = animation.set_slots(json!({ "nope": 1 }).as_object().unwrap());
    assert_eq!(unknown, Err("the animation has no slot \"nope\"".into()));
    let mut plain = open("repeater");
    assert_eq!(
        plain.set_slots(&Map::new()),
        Err("the animation has no slots".into())
    );
}

#[test]
fn a_dotlottie_archive_opens_its_animations_and_images() {
    let shapes = std::fs::read(fixtures().join("shapes.json")).unwrap();
    let image = png_bytes(1, 1, &[200, 0, 0, 255]);
    let picture = animation_json(
        r#"{"id":"image_0","w":20,"h":20,"u":"/images/","p":"red.png","e":0}"#,
        &image_layer(),
    );
    let manifest = br#"{"version":"1","animations":[{"id":"shapes"},{"id":"picture"}]}"#;
    let archive = zip(&[
        ("manifest.json", manifest, false),
        ("animations/shapes.json", &shapes, true),
        ("animations/picture.json", picture.as_bytes(), true),
        ("images/red.png", &image, false),
    ]);
    let first = Animation::open(&archive, &OpenOptions::default()).unwrap();
    let description = first.describe();
    assert_eq!(description["animations"], json!(["shapes", "picture"]));
    assert_eq!(description["animation"], json!("shapes"));
    assert_eq!(description["width"], json!(200));

    let options = OpenOptions {
        animation: Some("picture".into()),
        ..OpenOptions::default()
    };
    let mut second = Animation::open(&archive, &options).unwrap();
    assert_eq!(
        pixel(&draw(&mut second, 0.0, 20), 20, 10, 10),
        [200, 0, 0, 255]
    );

    let options = OpenOptions {
        animation: Some("other".into()),
        ..OpenOptions::default()
    };
    assert_eq!(
        Animation::open(&archive, &options).err(),
        Some("the .lottie archive has no animation \"other\"".into())
    );

    // Version 2 keeps animations in a/ and images in i/.
    let manifest = br#"{"version":"2","animations":[{"id":"picture"}]}"#;
    let archive = zip(&[
        ("manifest.json", manifest, true),
        ("a/picture.json", picture.as_bytes(), true),
        ("i/red.png", &image, true),
    ]);
    let mut version_2 = Animation::open(&archive, &OpenOptions::default()).unwrap();
    assert_eq!(
        pixel(&draw(&mut version_2, 0.0, 20), 20, 10, 10),
        [200, 0, 0, 255]
    );

    let mut damaged = archive.clone();
    damaged.truncate(archive.len() - 30);
    assert_eq!(
        Animation::open(&damaged, &OpenOptions::default()).err(),
        Some("the .lottie archive is damaged".into())
    );
}

#[test]
fn image_files_load_from_the_animation_directory() {
    let directory = std::env::temp_dir().join(format!("tarve-lottie-{}", std::process::id()));
    std::fs::create_dir_all(directory.join("images")).unwrap();
    std::fs::write(
        directory.join("images/blue.png"),
        png_bytes(1, 1, &[0, 0, 200, 255]),
    )
    .unwrap();
    let json = animation_json(
        r#"{"id":"image_0","w":20,"h":20,"u":"images/","p":"blue.png","e":0}"#,
        &image_layer(),
    );
    let options = OpenOptions {
        directory: Some(directory.clone()),
        ..OpenOptions::default()
    };
    let mut animation = Animation::open(json.as_bytes(), &options).unwrap();
    let drawn = pixel(&draw(&mut animation, 0.0, 20), 20, 10, 10);
    let mut elsewhere = open_json(&json).unwrap();
    let warnings = elsewhere.describe()["warnings"].clone();
    let missing = pixel(&draw(&mut elsewhere, 0.0, 20), 20, 10, 10);
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(drawn, [0, 0, 200, 255]);
    assert_eq!(missing[3], 0);
    assert_eq!(
        warnings,
        json!(["image \"image_0\" (\"blue.png\") was not found"])
    );
}

#[test]
fn frames_come_out_unpremultiplied() {
    let mut animation = open("shapes");
    // The dot's opacity eases from 100% to 40%: its red fill keeps its colour at a lower alpha.
    let mut frame = vec![0; 200 * 200 * 4];
    animation
        .render(59.0, 200, 200, Fit::Contain, &mut frame)
        .unwrap();
    let pixel = &frame[(150 * 200 + 100) * 4..][..4];
    assert!((90..=115).contains(&pixel[3]), "alpha {pixel:?}");
    assert!(pixel[0] > 220 && pixel[1] < 110, "straight red {pixel:?}");
}

#[test]
fn an_embedded_png_image_layer_draws() {
    // A 1×1 opaque green PNG, as Bodymovin embeds images (`e`: 1, a data URL in `p`).
    use base64::Engine as _;
    let url = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png_bytes(1, 1, &[0, 200, 0, 255]))
    );
    let asset = format!(r#"{{"id":"image_0","w":20,"h":20,"u":"","p":"{url}","e":1}}"#);
    let mut animation = open_json(&animation_json(&asset, &image_layer())).unwrap();
    assert_eq!(
        pixel(&draw(&mut animation, 0.0, 20), 20, 10, 10),
        [0, 200, 0, 255]
    );
}

#[test]
fn the_c_abi_reports_errors_and_unknown_ids() {
    let error = || {
        let mut message = [0u8; 256];
        let length = unsafe { tarve_lottie_error(message.as_mut_ptr(), message.len() as u32) };
        String::from_utf8_lossy(&message[..length as usize]).into_owned()
    };
    let bad = b"{\"v\":\"5\"";
    let id = unsafe { tarve_lottie_open(bad.as_ptr(), bad.len() as u32, std::ptr::null(), 0) };
    assert_eq!(id, 0);
    assert!(
        error().starts_with("the animation is not JSON"),
        "{}",
        error()
    );

    let source = std::fs::read(fixtures().join("shapes.json")).unwrap();
    let options = br##"{"slots":{"accent":"#ff0000"}}"##;
    let open = |options: &[u8]| unsafe {
        tarve_lottie_open(
            source.as_ptr(),
            source.len() as u32,
            options.as_ptr(),
            options.len() as u32,
        )
    };
    let id = open(options);
    assert_ne!(id, 0);
    assert_eq!(open(b"[1"), 0, "options that are not JSON");
    assert!(error().starts_with("invalid options"), "{}", error());
    let mut text = vec![0u8; 8];
    let length = unsafe { tarve_lottie_describe(id, text.as_mut_ptr(), text.len() as u32) };
    let mut text = vec![0u8; length as usize];
    assert_eq!(
        unsafe { tarve_lottie_describe(id, text.as_mut_ptr(), length as u32) },
        length
    );
    let description: Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(description["fps"], json!(30.0));
    let slots = br##"{"accent":"red"}"##;
    assert_eq!(
        unsafe { tarve_lottie_set_slots(id, slots.as_ptr(), slots.len() as u32) },
        -3
    );
    assert_eq!(error(), "slot \"accent\": \"red\" is not a #rrggbb colour");
    assert_eq!(
        unsafe { tarve_lottie_set_slots(9999, slots.as_ptr(), slots.len() as u32) },
        -1
    );
    tarve_lottie_close(id);

    let source = std::fs::read(fixtures().join("repeater.json")).unwrap();
    let id =
        unsafe { tarve_lottie_open(source.as_ptr(), source.len() as u32, std::ptr::null(), 0) };
    assert_ne!(id, 0);
    let mut out = vec![0u8; 10 * 10 * 4];
    let render = |id, width, fit, out: &mut Vec<u8>| unsafe {
        tarve_lottie_render(id, 0.0, width, 10, fit, out.as_mut_ptr(), out.len() as u32)
    };
    assert_eq!(render(id, 10, 0, &mut out), 0);
    assert_eq!(render(id, 11, 0, &mut out), -2, "buffer of another size");
    assert_eq!(render(id, 10, 7, &mut out), -2, "unknown fit");
    tarve_lottie_close(id);
    assert_eq!(render(id, 10, 0, &mut out), -1, "closed");
}

/// What a stand-in for the Tarve library's surface entry points was handed.
#[derive(Debug, Default)]
struct Surface {
    /// handle, width, height, stride, format and the RGBA rows of each picture.
    pictures: Vec<(u64, u32, u32, u32, u32, Vec<u8>)>,
    /// handle and delay of each frame request.
    requests: Vec<(u64, u64)>,
}

static SURFACE: Mutex<Surface> = Mutex::new(Surface {
    pictures: Vec::new(),
    requests: Vec::new(),
});
/// The handle the stand-in knows; any other is a surface that is gone.
const LIVE: u64 = 7;

unsafe extern "C" fn present(
    handle: u64,
    pixels: *const u8,
    width: u32,
    height: u32,
    stride: u32,
    format: u32,
) -> i32 {
    if handle != LIVE {
        return -1;
    }
    let row = if stride == 0 { width * 4 } else { stride };
    // SAFETY: tarve_surface_present's contract: `row` × `height` readable bytes.
    let rows = unsafe { std::slice::from_raw_parts(pixels, (row * height) as usize) }.to_vec();
    SURFACE
        .lock()
        .unwrap()
        .pictures
        .push((handle, width, height, stride, format, rows));
    0
}

extern "C" fn request_frame(handle: u64, delay_us: u64) -> i32 {
    if handle != LIVE {
        return -1;
    }
    SURFACE.lock().unwrap().requests.push((handle, delay_us));
    0
}

#[test]
fn frames_go_to_the_surface_without_passing_through_the_caller() {
    let source = std::fs::read(fixtures().join("shapes.json")).unwrap();
    let id =
        unsafe { tarve_lottie_open(source.as_ptr(), source.len() as u32, std::ptr::null(), 0) };
    assert_ne!(id, 0);
    assert_eq!(
        tarve_lottie_present(id, 0.0, LIVE, 100, 100, 0),
        -5,
        "no runtime attached yet"
    );
    runtime::set(runtime::Runtime {
        present,
        request_frame,
    });
    assert_eq!(tarve_lottie_present(id, 0.0, LIVE, 100, 100, 0), 0);
    assert_eq!(tarve_lottie_present(id, 59.0, LIVE, 100, 100, 0), 0);
    assert_eq!(tarve_lottie_present(id, 0.0, 99, 100, 100, 0), -4, "gone");
    assert_eq!(
        tarve_lottie_present(id, 0.0, LIVE, 0, 100, 0),
        -2,
        "no size"
    );
    assert_eq!(
        tarve_lottie_present(id, 0.0, LIVE, 100, 100, 9),
        -2,
        "unknown fit"
    );
    assert_eq!(tarve_lottie_request_frame(LIVE, 33.3337), 0);
    assert_eq!(tarve_lottie_request_frame(99, 1.0), -4, "gone");
    tarve_lottie_close(id);
    assert_eq!(
        tarve_lottie_present(id, 0.0, LIVE, 100, 100, 0),
        -1,
        "closed"
    );

    let mut reference = open("shapes");
    let surface = SURFACE.lock().unwrap();
    assert_eq!(surface.pictures.len(), 2);
    for ((handle, width, height, stride, format, rows), frame) in
        surface.pictures.iter().zip([0.0, 59.0])
    {
        assert_eq!(
            (*handle, *width, *height, *stride, *format),
            (LIVE, 100, 100, 0, runtime::PRESENT_RGBA)
        );
        assert!(
            *rows == draw(&mut reference, frame, 100),
            "frame {frame}'s pixels"
        );
    }
    assert_eq!(surface.requests, vec![(LIVE, 33_334)]);
}

#[test]
fn a_frame_past_the_largest_side_is_refused_without_keeping_a_buffer() {
    unsafe extern "C" fn shown(_: u64, _: *const u8, _: u32, _: u32, _: u32, _: u32) -> i32 {
        0
    }
    let runtime = runtime::Runtime {
        present: shown,
        request_frame,
    };
    let mut animation = open("shapes");
    assert_eq!(
        animation.present(&runtime, LIVE, 0.0, MAX_SIDE + 1, 1, Fit::Contain),
        Err(RenderError::Size)
    );
    assert_eq!(animation.pixels.capacity(), 0);
    assert_eq!(
        animation.present(&runtime, LIVE, 0.0, 10, 10, Fit::Contain),
        Ok(PresentResult::Shown)
    );
    assert_eq!(
        animation.pixels.len(),
        10 * 10 * 4,
        "reused by the next frame"
    );
    assert_eq!(
        animation.present(&runtime, LIVE, 0.0, 10, MAX_SIDE + 1, Fit::Contain),
        Err(RenderError::Size)
    );
    assert_eq!(
        animation.present(&runtime, LIVE, 0.0, 10, 10, Fit::Contain),
        Ok(PresentResult::Shown)
    );
}

/// A layer drawing a filled 10×10 square.
fn square_layer(index: usize) -> String {
    format!(
        r#"{{"ty":4,"ind":{index},"nm":"square","ip":0,"op":10,"st":0,{TRANSFORM},"shapes":[{{"ty":"rc","d":1,"s":{{"a":0,"k":[10,10]}},"p":{{"a":0,"k":[10,10]}},"r":{{"a":0,"k":0}}}},{{"ty":"fl","c":{{"a":0,"k":[1,0,0,1]}},"o":{{"a":0,"k":100}},"r":1}}]}}"#
    )
}

/// `levels` precomps, each showing the one below it `uses` times, the last a square, shown by
/// as many layers: the square `levels` precomps deep.
fn nested_precomps(levels: usize, uses: usize) -> String {
    let showing = |id: String| {
        (0..uses)
            .map(|index| {
                format!(
                    r#"{{"ty":0,"ind":{},"refId":"{id}","w":20,"h":20,"ip":0,"op":10,"st":0,{TRANSFORM}}}"#,
                    index + 1
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut assets = vec![format!(r#"{{"id":"p0","layers":[{}]}}"#, square_layer(1))];
    for level in 1..levels {
        assets.push(format!(
            r#"{{"id":"p{level}","layers":[{}]}}"#,
            showing(format!("p{}", level - 1))
        ));
    }
    animation_json(&assets.join(","), &showing(format!("p{}", levels - 1)))
}

/// `count` squares, each but the first matted by the one above it.
fn matte_chain(count: usize) -> String {
    let layers: Vec<String> = (0..count)
        .map(|index| {
            let mut layer: Value = serde_json::from_str(&square_layer(index + 1)).unwrap();
            if index > 0 {
                layer["tt"] = json!(1);
            }
            if index + 1 < count {
                layer["td"] = json!(1);
            }
            layer.to_string()
        })
        .collect();
    animation_json("", &layers.join(","))
}

#[test]
fn nesting_past_the_limit_is_refused_at_open_and_the_deepest_allowed_draws_on_a_small_stack() {
    let too_deep = Some(format!(
        "the animation nests precomps or mattes more than {} levels deep",
        prepare::MAX_DEPTH
    ));
    // ~5 MB of JSON: velato drew it recursively, a stack frame per precomp, and overflowed.
    let chain = nested_precomps(20_000, 1);
    assert_eq!(open_json(&chain).err(), too_deep);
    let id = unsafe { tarve_lottie_open(chain.as_ptr(), chain.len() as u32, std::ptr::null(), 0) };
    assert_eq!(id, 0, "refused through the C ABI too");
    assert_eq!(
        open_json(&nested_precomps(prepare::MAX_DEPTH + 1, 1)).err(),
        too_deep
    );
    assert_eq!(
        open_json(&matte_chain(prepare::MAX_DEPTH + 2)).err(),
        too_deep
    );
    for deepest in [
        nested_precomps(prepare::MAX_DEPTH, 1),
        matte_chain(prepare::MAX_DEPTH + 1),
    ] {
        // A quarter of the 1 MiB stack Windows gives a process's main thread, where apps' JS
        // (and the frames it draws) runs.
        let drawn = std::thread::Builder::new()
            .stack_size(256 << 10)
            .spawn(move || {
                let mut animation = open_json(&deepest).unwrap();
                pixel(&draw(&mut animation, 0.0, 20), 20, 10, 10)
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(drawn[3], 255, "the square is drawn");
    }
}

#[test]
fn a_frame_drawing_more_than_the_budget_is_refused_at_open() {
    let too_much = |source: &str| {
        open_json(source)
            .err()
            .is_some_and(|error| error.starts_with("a frame of the animation draws more than"))
    };
    // 4⁸ squares through 8 precomps each shown 4 times (457 ms and 175 MB a 32 × 32 frame).
    assert!(too_much(&nested_precomps(8, 4)));
    assert!(open_json(&nested_precomps(5, 4)).is_ok());
    // A square, its fill and a repeater: 1 + 3 × copies.
    let repeated = |copies: &str| {
        let mut layer: Value = serde_json::from_str(&square_layer(1)).unwrap();
        let repeater = format!(
            r#"{{"ty":"rp","c":{copies},"o":{{"a":0,"k":0}},"m":1,"tr":{{"ty":"tr","p":{{"a":0,"k":[1,0]}},"a":{{"a":0,"k":[0,0]}},"s":{{"a":0,"k":[100,100]}},"r":{{"a":0,"k":0}},"so":{{"a":0,"k":100}},"eo":{{"a":0,"k":100}}}}}}"#
        );
        layer["shapes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::from_str(&repeater).unwrap());
        animation_json("", &layer.to_string())
    };
    let fixed = |copies: u64| repeated(&format!(r#"{{"a":0,"k":{copies}}}"#));
    assert!(too_much(&fixed(100_000)));
    assert!(too_much(&fixed(prepare::MAX_WORK / 3 + 1)));
    assert!(open_json(&fixed((prepare::MAX_WORK - 1) / 3)).is_ok());
    // From 1 to 2 copies, eased along a curve whose handle overshoots to a million.
    let eased = repeated(
        r#"{"a":1,"k":[{"t":0,"s":[1],"o":{"x":[0.5],"y":[1000000]},"i":{"x":[0.5],"y":[1]}},{"t":10,"s":[2]}]}"#,
    );
    assert!(too_much(&eased));
    let mut animation = open_json(&repeated(
        r#"{"a":1,"k":[{"t":0,"s":[1],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},{"t":10,"s":[2]}]}"#,
    ))
    .unwrap();
    assert_eq!(pixel(&draw(&mut animation, 9.0, 20), 20, 10, 10)[3], 255);
}

/// The start of a PNG file of `width` × `height` RGBA pixels, up to its header: no pixels.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    drop(encoder.write_header().unwrap());
    bytes
}

/// An animation showing embedded image assets `image_0`… of these PNG files.
fn with_images(files: &[Vec<u8>]) -> String {
    use base64::Engine as _;
    let assets: Vec<String> = files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            format!(
                r#"{{"id":"image_{index}","w":20,"h":20,"u":"","p":"data:image/png;base64,{}","e":1}}"#,
                base64::engine::general_purpose::STANDARD.encode(file)
            )
        })
        .collect();
    animation_json(&assets.join(","), &image_layer())
}

#[test]
fn images_past_the_side_or_the_decoded_budget_are_refused_before_decoding() {
    assert_eq!(
        open_json(&with_images(&[png_header(16_385, 1)])).err(),
        Some("image \"image_0\" is 16385 × 1 px: more than 16384 px a side".into())
    );
    // 8192 × 4097 × 4 bytes: past 128 MiB, which its header says.
    assert_eq!(
        open_json(&with_images(&[png_header(8192, 4097)])).err(),
        Some(
            "the animation's images take more than 128 MiB decoded (image \"image_0\" is 8192 × 4097 px)"
                .into()
        )
    );
    // Two images of 64 MiB decoded each: the second is past what the first left.
    let half = png_bytes(4096, 4096, &vec![0; 4096 * 4096 * 4]);
    let over = png_bytes(4096, 4097, &vec![0; 4096 * 4097 * 4]);
    let refused = open_json(&with_images(&[half.clone(), over])).err();
    assert!(
        refused.as_deref().is_some_and(
            |error| error.starts_with("the animation's images take more than 128 MiB decoded")
        ),
        "{refused:?}"
    );
    assert!(open_json(&with_images(&[half.clone(), half])).is_ok());
}

#[test]
fn image_files_outside_the_animation_directory_are_not_read() {
    let base = std::env::temp_dir().join(format!("tarve-lottie-outside-{}", std::process::id()));
    let directory = base.join("animation");
    std::fs::create_dir_all(&directory).unwrap();
    let secret = base.join("secret.png");
    std::fs::write(&secret, png_bytes(1, 1, &[0, 0, 200, 255])).unwrap();
    let options = OpenOptions {
        directory: Some(directory.clone()),
        ..OpenOptions::default()
    };
    let absolute = secret.to_string_lossy().replace('\\', "/");
    let mut results = Vec::new();
    for (folder, file) in [
        ("../", "secret.png"),
        ("images/../../", "secret.png"),
        ("", absolute.as_str()),
    ] {
        let json = animation_json(
            &format!(r#"{{"id":"image_0","w":20,"h":20,"u":"{folder}","p":"{file}","e":0}}"#),
            &image_layer(),
        );
        let mut animation = Animation::open(json.as_bytes(), &options).unwrap();
        results.push((
            pixel(&draw(&mut animation, 0.0, 20), 20, 10, 10)[3],
            animation.describe()["warnings"][0]
                .as_str()
                .unwrap_or("")
                .to_owned(),
        ));
    }
    std::fs::remove_dir_all(&base).unwrap();
    for (alpha, warning) in results {
        assert_eq!(alpha, 0, "nothing drawn");
        assert!(
            warning.contains("is outside the animation's folder: it is not read"),
            "{warning}"
        );
    }
}

#[test]
fn archive_entries_inflating_past_the_budget_are_refused() {
    // Two images of 70 MiB inflated each, deflated to a few kilobytes.
    let big = vec![0u8; 70 << 20];
    let picture = animation_json(
        r#"{"id":"a","w":20,"h":20,"u":"/images/","p":"a.png","e":0},{"id":"b","w":20,"h":20,"u":"/images/","p":"b.png","e":0}"#,
        &image_layer(),
    );
    let manifest = br#"{"version":"1","animations":[{"id":"picture"}]}"#;
    let archive = zip(&[
        ("manifest.json", manifest, false),
        ("animations/picture.json", picture.as_bytes(), true),
        ("images/a.png", &big, true),
        ("images/b.png", &big, true),
    ]);
    let refused = Animation::open(&archive, &OpenOptions::default()).err();
    assert!(
        refused.as_deref().is_some_and(|error| error
            .starts_with("the .lottie archive's entries take more than 128 MiB inflated (images/")),
        "{refused:?}"
    );
}
