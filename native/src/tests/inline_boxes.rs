//! Controls inside a text (HTML phrasing content): each lies in the text's lines at its U+FFFC,
//! an inline-block on the baseline that wraps with the line, painted and hit where it lies.
use super::*;

/// A text holding `content`, its U+FFFC taken by a red "Go" button.
fn text_with_button(content: &str, style: serde_json::Value) -> Tree {
    let mut button = node(
        "go",
        "button",
        json!({"padding": 4, "fontSize": 16, "background": "#ff0000"}),
        vec![],
    );
    button.text = "Go".into();
    let mut text = node("p", "text", style, vec![button]);
    text.text = content.into();
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(600.0, 400.0).unwrap();
    tree
}

fn baseline(tree: &Tree, id: &str, inset: f64) -> f64 {
    tree.entries[id].rect.y0 + inset + f64::from(tree.text.first_baseline(tree.key_of(id)).unwrap())
}

#[test]
fn a_control_lies_in_the_text_line_on_its_baseline() {
    let tree = text_with_button("Name \u{FFFC} end", json!({"fontSize": 16}));
    let (text, button) = (tree.entries["p"].rect, tree.entries["go"].rect);
    assert!(
        button.x0 > text.x0 + 20.0 && button.x1 + 20.0 < text.x1,
        "between \"Name \" and \" end\": {button:?} in {text:?}"
    );
    assert!(
        text.width() > button.width() + 40.0,
        "the text's line takes the button too: {text:?}"
    );
    assert!(
        (baseline(&tree, "go", 4.0) - baseline(&tree, "p", 0.0)).abs() < 0.5,
        "the button's text sits on the line's baseline"
    );
    assert!(
        button.y0 >= text.y0 - 0.5 && button.y1 <= text.y1 + 0.5,
        "the line is as tall as the button: {button:?} in {text:?}"
    );
}

#[test]
fn a_control_wraps_with_its_line() {
    let one_line = text_with_button("Name \u{FFFC}", json!({"fontSize": 16}));
    let tree = text_with_button("Name \u{FFFC}", json!({"fontSize": 16, "width": 60}));
    let (text, button) = (tree.entries["p"].rect, tree.entries["go"].rect);
    assert!(
        (button.x0 - text.x0).abs() < 0.5,
        "the button starts the second line: {button:?} in {text:?}"
    );
    assert!(
        button.y0 > text.y0 + 10.0 && button.y1 <= text.y1 + 0.5,
        "the button is on a second line the text grows to hold: {button:?} in {text:?}"
    );
    assert!(text.height() > one_line.entries["p"].rect.height() + 10.0);
}

#[test]
fn a_control_in_a_text_is_painted_and_hit_where_it_lies() {
    let mut tree = text_with_button("Name \u{FFFC} end", json!({"fontSize": 16}));
    let button = tree.entries["go"].rect;
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    let red = vello::peniko::Color::from_rgba8(255, 0, 0, 255);
    assert!(
        recorder
            .fills
            .iter()
            .any(|(color, rect)| *color == red && *rect == button),
        "the button's background fills its box: {button:?}"
    );
    assert!(
        recorder
            .glyph_left
            .iter()
            .any(|x| *x > button.x0 && *x < button.x1),
        "its label is drawn inside it"
    );
    tree.pointer_move(button.center().x, button.center().y);
    assert_eq!(tree.hovered.as_deref(), Some("go"));
    let text = tree.entries["p"].rect;
    tree.pointer_move(text.x0 + 4.0, button.center().y);
    assert_ne!(tree.hovered.as_deref(), Some("go"));
}

/// A text `content` holding a field `field_width` wide, then a "Go" button.
fn field_and_button(content: &str, field_width: f64) -> Node {
    let field = node(
        "field",
        "input",
        json!({"width": field_width, "height": 24}),
        vec![],
    );
    let mut button = node(
        "go",
        "button",
        json!({"padding": 4, "fontSize": 16}),
        vec![],
    );
    button.text = "Go".into();
    let mut text = node("p", "text", json!({"fontSize": 16}), vec![field, button]);
    text.text = content.into();
    text
}

fn laid_out(text: Node, width: f32) -> Tree {
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(width, 400.0).unwrap();
    tree
}

/// Where the field and the button lie, and the text's first baseline.
fn placed(tree: &Tree) -> [f64; 5] {
    let (field, go) = (tree.entries["field"].rect, tree.entries["go"].rect);
    [field.x0, field.y0, go.x0, go.y0, baseline(tree, "p", 0.0)]
}

const FIELD_AND_BUTTON: &str = "Name \u{FFFC} then \u{FFFC} end";

#[test]
fn a_control_resized_moves_the_controls_after_it() {
    let mut tree = laid_out(field_and_button(FIELD_AND_BUTTON, 80.0), 600.0);
    let field = node(
        "field",
        "input",
        json!({"width": 200, "height": 24}),
        vec![],
    );
    tree.patch(vec![field]).unwrap();
    tree.compute(600.0, 400.0).unwrap();
    let fresh = laid_out(field_and_button(FIELD_AND_BUTTON, 200.0), 600.0);
    assert_eq!(placed(&tree), placed(&fresh));
}

#[test]
fn a_text_changed_around_its_controls_moves_them() {
    let changed = "A much longer name \u{FFFC} and then \u{FFFC} end";
    let mut tree = laid_out(field_and_button(FIELD_AND_BUTTON, 80.0), 600.0);
    let mut text = node("p", "text", json!({"fontSize": 16}), vec![]);
    text.text = changed.into();
    tree.patch(vec![text]).unwrap();
    tree.compute(600.0, 400.0).unwrap();
    let fresh = laid_out(field_and_button(changed, 80.0), 600.0);
    assert_eq!(placed(&tree), placed(&fresh));
}

#[test]
fn a_text_laid_out_again_at_an_earlier_width_places_its_controls_as_then() {
    let mut tree = laid_out(field_and_button(FIELD_AND_BUTTON, 80.0), 600.0);
    let wide = placed(&tree);
    // As the runtime marks a window resize.
    let resize = |tree: &mut Tree, width: f32| {
        tree.dirty.layout = true;
        tree.dirty.full = true;
        tree.compute(width, 400.0).unwrap();
        placed(tree)
    };
    assert_ne!(resize(&mut tree, 120.0), wide, "the field wraps");
    assert_eq!(resize(&mut tree, 600.0), wide);
}

/// An inline input of a control paragraph holding `value`, 80 wide whatever it holds.
fn inline_input(id: &str, value: &str) -> Node {
    let mut input = node(
        id,
        "input",
        json!({"width": 80, "padding": 4, "fontSize": 14}),
        vec![],
    );
    input.text = value.into();
    input
}

/// A paragraph of 50 controls, inputs and buttons in turn between words, wrapping in its width.
fn control_paragraph(id: &str) -> Node {
    let mut content = String::new();
    let mut controls = Vec::new();
    for index in 0..50 {
        content.push_str("some words before \u{FFFC} ");
        let key = format!("{id}/c{index}");
        controls.push(if index % 2 == 0 {
            inline_input(&key, "value")
        } else {
            let mut button = node(
                &key,
                "button",
                json!({"padding": 4, "fontSize": 14}),
                vec![],
            );
            button.text = "Go".into();
            button
        });
    }
    content.push_str("the end.");
    let mut text = node(id, "text", json!({"fontSize": 14}), controls);
    text.text = content;
    text
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

/// Layout of paragraphs holding 50 controls each: one, and a list of 500, laid out at several
/// widths (a window resize), and again after a keystroke into one of their inputs.
///   cargo test --release --lib inline_controls_bench -- --ignored --nocapture
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn inline_controls_bench() {
    use std::time::Instant;
    const WIDTHS: [f32; 6] = [240.0, 320.0, 480.0, 640.0, 800.0, 1024.0];
    for paragraphs in [1, 500] {
        let children = (0..paragraphs)
            .map(|index| control_paragraph(&format!("p{index}")))
            .collect();
        let mut tree = Tree::new(root(children));
        let start = Instant::now();
        tree.compute(1024.0, 800.0).unwrap();
        let mount = start.elapsed().as_secs_f64() * 1000.0;
        let mut resize = Vec::new();
        let calls = tree.measure_calls;
        for _ in 0..5 {
            for width in WIDTHS {
                // As the runtime marks a window resize.
                tree.dirty.layout = true;
                tree.dirty.full = true;
                let start = Instant::now();
                tree.compute(width, 800.0).unwrap();
                resize.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        let resize_calls = (tree.measure_calls - calls) / resize.len() as u64;
        let mut keystroke = Vec::new();
        let calls = tree.measure_calls;
        for round in 0..30 {
            tree.patch(vec![inline_input("p0/c0", &format!("value {round}"))])
                .unwrap();
            let start = Instant::now();
            tree.compute(1024.0, 800.0).unwrap();
            keystroke.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        let keystroke_calls = (tree.measure_calls - calls) / keystroke.len() as u64;
        println!(
            "{paragraphs} paragraph(s) of 50 controls: mount {mount:.2} ms, resize median {:.3} ms ({resize_calls} measures), keystroke median {:.3} ms ({keystroke_calls} measures)",
            median(resize),
            median(keystroke)
        );
    }
}

#[test]
fn the_text_in_a_field_and_a_button_sits_on_the_line_baseline() {
    // As `Input` and `Button` style them: a fixed height, padding only at the sides.
    let mut field = node(
        "field",
        "input",
        json!({"width": 100, "height": 38, "padding": {"left": 12, "right": 12}, "borderWidth": 1,
            "fontSize": 16, "foreground": "#0000ff"}),
        vec![],
    );
    field.extra_mut().value = Some("Value".into());
    let mut button = node(
        "go",
        "button",
        json!({"height": 36, "padding": {"left": 16, "right": 16}, "fontSize": 16,
            "foreground": "#00ff00"}),
        vec![],
    );
    button.text = "Go".into();
    let mut text = node(
        "p",
        "text",
        json!({"fontSize": 16, "foreground": "#000000"}),
        vec![field, button],
    );
    text.text = "Name \u{FFFC} then \u{FFFC} end".into();
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(600.0, 400.0).unwrap();
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    let baselines = |(r, g, b): (u8, u8, u8)| -> Vec<f64> {
        let color = vello::peniko::Color::from_rgba8(r, g, b, 255);
        recorder
            .glyphs
            .iter()
            .zip(&recorder.glyph_baseline)
            .filter(|((painted, _), _)| *painted == color)
            .map(|(_, y)| *y)
            .collect()
    };
    let line = baselines((0, 0, 0));
    let field = baselines((0, 0, 255));
    let go = baselines((0, 255, 0));
    assert!(!line.is_empty() && !field.is_empty() && !go.is_empty());
    for y in line.iter().chain(&field).chain(&go) {
        assert!(
            (y - line[0]).abs() < 0.5,
            "one baseline: line {line:?}, field {field:?}, button {go:?}"
        );
    }
}

#[test]
fn a_text_holding_a_control_paints_the_same_back_from_far_offscreen() {
    let list = || {
        let rows = (0..60)
            .map(|i| {
                let mark = node(
                    &format!("m{i}"),
                    "view",
                    json!({"width": 40, "height": 16, "background": "#ff0000"}),
                    vec![],
                );
                let mut text = node(
                    &format!("t{i}"),
                    "text",
                    json!({"fontSize": 14}),
                    vec![mark],
                );
                text.text = format!("Row {i} \u{FFFC} end");
                text
            })
            .collect();
        let column = node("c", "column", json!({"direction": "column"}), rows);
        let scroll = node(
            "s",
            "scroll",
            json!({"flex": 1, "minHeight": 0}),
            vec![column],
        );
        root(vec![scroll])
    };
    let mut tree = Tree::new(list());
    tree.compute(400.0, 300.0).unwrap();
    tree.scene(1.0);
    tree.evict_offscreen_texts();
    let mut fresh = Tree::new(list());
    fresh.compute(400.0, 300.0).unwrap();
    let painted = |tree: &mut Tree| {
        tree.scroll_to_2d("s", 0.0, 10_000.0);
        tree.compute(400.0, 300.0).unwrap();
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        recorder.glyph_left
    };
    assert_eq!(painted(&mut tree), painted(&mut fresh));
}

#[test]
fn copying_a_text_holding_a_control_leaves_its_place_out() {
    let field = node("field", "input", json!({"width": 80, "height": 24}), vec![]);
    let mut text = node(
        "p",
        "text",
        json!({"fontSize": 16, "userSelect": "all"}),
        vec![field],
    );
    text.text = "Name \u{FFFC} end".into();
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(600.0, 400.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["p"].rect;
    tree.pointer_move(rect.x0 + 4.0, rect.center().y);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.selected_text().as_deref(), Some("Name  end"));
}
