//! Text style: `wordBreak`, `overflowWrap`, `textOverflow` at the start and middle, a `TextArea`
//! that keeps its lines, `textIndent`, `lineHeight` in px, decoration colour, thickness and
//! offset, and padded, rounded run backgrounds.
use super::*;
use unicode_segmentation::UnicodeSegmentation;
use vello::kurbo::{Affine, Rect, Shape, Stroke};
use vello::peniko::{Color, Fill, ImageData};

fn text(id: &str, style: serde_json::Value, label: &str) -> Node {
    let mut t = node(id, "text", style, vec![]);
    t.text = label.into();
    t
}

fn laid_out(children: Vec<Node>) -> Tree {
    let mut tree = Tree::new(root(children));
    tree.compute(400.0, 300.0).unwrap();
    tree
}

/// The byte ranges of `id`'s lines, broken at its box's width.
fn lines(tree: &mut Tree, id: &str) -> Vec<std::ops::Range<usize>> {
    let width = tree.entries[id].rect.width() as f32;
    let value = tree.entries[id].node.display_text();
    let mut lines: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
    // One entry per glyph run: a line shaped in several fonts has several.
    for run in tree
        .text
        .accessibility_lines(tree.key_of(id), &value, Some(width))
    {
        // In visual order: a right-to-left part ends a line's text before its own start.
        match lines.last_mut() {
            Some((index, range)) if *index == run.line_index => {
                range.start = range.start.min(run.byte_range.start);
                range.end = range.end.max(run.byte_range.end);
            }
            _ => lines.push((run.line_index, run.byte_range)),
        }
    }
    lines.into_iter().map(|(_, range)| range).collect()
}

/// Fills (colour and window bounds) and glyphs painted.
#[derive(Default)]
struct Painted {
    fills: Vec<(Color, Rect)>,
    glyphs: usize,
    /// Per glyph run, the window x of its leftmost glyph and the y of its baseline.
    runs: Vec<(f64, f64)>,
    /// Each glyph's id and window x.
    placed: Vec<(u32, f64)>,
}

impl crate::paint::PaintTarget for Painted {
    fn fill<S: Shape>(&mut self, _: Fill, transform: Affine, color: Color, shape: &S) {
        self.fills
            .push((color, transform.transform_rect_bbox(shape.bounding_box())));
    }
    fn stroke<S: Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
    fn push_clip<S: Shape>(&mut self, _: Fill, _: Affine, _: &S) {}
    fn push_opacity<S: Shape>(&mut self, _: f32, _: Affine, _: &S) {}
    fn pop_layer(&mut self) {}
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
    fn draw_image(&mut self, _: &str, _: &ImageData, _: Affine) {}
    fn draw_glyphs(
        &mut self,
        _: &vello::peniko::FontData,
        _: f32,
        _: &[i16],
        transform: Affine,
        _: Color,
        glyphs: &[crate::paint::PaintGlyph],
    ) {
        self.glyphs += glyphs.len();
        let at = |glyph: &crate::paint::PaintGlyph| {
            transform * vello::kurbo::Point::new(f64::from(glyph.x), f64::from(glyph.y))
        };
        if let Some(first) = glyphs.first() {
            let left = glyphs
                .iter()
                .map(|glyph| at(glyph).x)
                .fold(f64::INFINITY, f64::min);
            self.runs.push((left, at(first).y));
        }
        self.placed
            .extend(glyphs.iter().map(|glyph| (glyph.id, at(glyph).x)));
    }
}

impl Painted {
    fn ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.placed.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids
    }
}

fn paint(tree: &mut Tree) -> Painted {
    let mut painted = Painted::default();
    tree.paint(1.0, &mut painted);
    painted
}

fn fills_of(painted: &Painted, hex: &str) -> Vec<Rect> {
    let color = crate::tree::color(hex);
    painted
        .fills
        .iter()
        .filter(|(fill, _)| *fill == color)
        .map(|(_, rect)| *rect)
        .collect()
}

#[test]
fn word_break_breaks_inside_words_or_keeps_cjk_runs_whole() {
    let label = "Hello wonderful world";
    let style = |word_break: &str| json!({"width":90,"fontSize":16,"wordBreak":word_break});
    let mut tree = laid_out(vec![
        text("normal", style("normal"), label),
        text("all", style("break-all"), label),
    ]);
    let word = label.find("wonderful").unwrap();
    let normal = lines(&mut tree, "normal");
    assert!(normal.len() > 1, "{normal:?}");
    assert!(
        normal[..normal.len() - 1]
            .iter()
            .all(|line| label[..line.end].ends_with(' ')),
        "normal breaks after spaces only: {normal:?}"
    );
    let all = lines(&mut tree, "all");
    assert!(
        all[0].end > word && all[0].end < word + "wonderful".len(),
        "break-all fills the first line inside a word: {all:?}"
    );

    // Korean breaks between syllables by default; keep-all only where words end.
    let korean = "안녕하세요 반갑습니다 여러분";
    let first_word = korean.find(' ').unwrap();
    let word_width = {
        let mut tree = laid_out(vec![text("probe", json!({"fontSize":16}), korean)]);
        let word = tree
            .text
            .range_rects(tree.key_of("probe"), 0, first_word, Some(1000.0));
        word[0].x1 - word[0].x0
    };
    // Each five-syllable word fits a line, a word and a half does not.
    let width = word_width * 1.5;
    let style = |word_break: &str| json!({"width":width,"fontSize":16,"wordBreak":word_break});
    let mut tree = laid_out(vec![
        text("normal", style("normal"), korean),
        text("keep", style("keep-all"), korean),
    ]);
    let normal = lines(&mut tree, "normal");
    assert!(
        normal[0].end > first_word + 1 && !korean[..normal[0].end].ends_with(' '),
        "normal breaks inside the second word: {normal:?}"
    );
    let keep = lines(&mut tree, "keep");
    assert_eq!(keep.len(), 3, "keep-all: one word per line: {keep:?}");
    assert!(
        keep[..2]
            .iter()
            .all(|line| korean[..line.end].ends_with(' ')),
        "{keep:?}"
    );
}

#[test]
fn overflow_wrap_breaks_a_word_wider_than_its_line_and_anywhere_narrows_min_content() {
    let word = "Supercalifragilisticexpialidocious";
    let style = |wrap: &str| json!({"width":80,"fontSize":16,"overflowWrap":wrap});
    let mut tree = laid_out(vec![
        text("normal", style("normal"), word),
        text("anywhere", style("anywhere"), word),
        text("break-word", style("break-word"), word),
    ]);
    assert_eq!(lines(&mut tree, "normal").len(), 1, "normal overflows");
    for id in ["anywhere", "break-word"] {
        let broken = lines(&mut tree, id);
        assert!(broken.len() > 1, "{id}: {broken:?}");
        assert!(tree.entries[id].rect.height() > tree.entries["normal"].rect.height());
    }

    // In a narrow row, a flex item shrinks no narrower than its min-content width: the
    // longest word, but one character with `anywhere`.
    let row = |id: &str, wrap: &str| {
        node(
            &format!("{id}-row"),
            "view",
            json!({"direction":"row","width":20}),
            vec![text(id, json!({"fontSize":16,"overflowWrap":wrap}), word)],
        )
    };
    let tree = laid_out(vec![
        row("normal", "normal"),
        row("anywhere", "anywhere"),
        row("break-word", "break-word"),
    ]);
    let width = |id: &str| tree.entries[id].rect.width();
    assert!(width("normal") > 100.0, "the word: {}", width("normal"));
    assert_eq!(width("break-word"), width("normal"));
    assert!(width("anywhere") <= 20.0, "{}", width("anywhere"));
}

#[test]
fn text_overflow_cuts_the_start_or_the_middle_of_a_line() {
    let label = "abcdefghijklmnopqrstuvwxyz0123456789";
    let style = |overflow: &str| json!({"width":120,"fontSize":16,"whiteSpace":"nowrap","overflow":"hidden","textOverflow":overflow});
    let mut tree = laid_out(vec![
        text("end", style("ellipsis"), label),
        text("start", style("ellipsis-start"), label),
        text("middle", style("ellipsis-middle"), label),
    ]);
    let mut shown = |id: &str| {
        let node = (*tree.entries[id].node).clone();
        let (width, lines) = tree.text.truncated_metrics(&node, 120.0).expect(id);
        assert!(
            width <= 120.5 && lines == 1,
            "{id}: width {width}, lines {lines}"
        );
        tree.text.truncated_text(&node, 120.0).expect(id)
    };
    let end = shown("end");
    let head = end.strip_suffix('…').expect(&end);
    assert!(!head.is_empty() && label.starts_with(head), "{end}");

    let start = shown("start");
    let tail = start.strip_prefix('…').expect(&start);
    assert!(
        !tail.is_empty() && tail.len() < label.len() && label.ends_with(tail),
        "{start}"
    );

    let middle = shown("middle");
    let (head, tail) = middle.split_once('…').expect(&middle);
    assert!(
        !head.is_empty() && label.starts_with(head),
        "the start kept: {middle}"
    );
    assert!(
        !tail.is_empty() && label.ends_with(tail),
        "the end kept: {middle}"
    );
    assert!(head.len() + tail.len() < label.len());
}

#[test]
fn an_input_shows_its_cut_line_at_rest_and_the_whole_line_while_editing() {
    let label = "abcdefghijklmnopqrstuvwxyz0123456789";
    let input: Node = serde_json::from_value(json!({
        "id":"field","kind":"input","value":label,
        "style":{"width":120,"fontSize":16,"textOverflow":"ellipsis-middle"},"children":[]
    }))
    .unwrap();
    let mut tree = laid_out(vec![input]);
    let at_rest = paint(&mut tree);
    tree.focus("field");
    let editing = paint(&mut tree);
    assert!(
        at_rest.glyphs < editing.glyphs,
        "at rest {} glyphs, editing {}",
        at_rest.glyphs,
        editing.glyphs
    );
    let node = (*tree.entries["field"].node).clone();
    let shown = tree.text.truncated_text(&node, 100.0).expect("cut");
    let (head, tail) = shown.split_once('…').expect(&shown);
    assert!(label.starts_with(head) && label.ends_with(tail) && !tail.is_empty());
}

#[test]
fn a_text_area_with_whitespace_pre_keeps_its_lines_and_scrolls_sideways() {
    let value = format!("short\n{}", "word ".repeat(40));
    let area = |id: &str, style: serde_json::Value| -> Node {
        serde_json::from_value(
            json!({"id":id,"kind":"textarea","value":value,"style":style,"children":[]}),
        )
        .unwrap()
    };
    let mut wrapped = Tree::new(root(vec![area(
        "editor",
        json!({"width":200,"height":100}),
    )]));
    wrapped.compute(240.0, 140.0).unwrap();
    assert!(lines(&mut wrapped, "editor").len() > 2);
    assert_eq!(wrapped.entries["editor"].scroll_max_x, 0.0);

    let mut tree = Tree::new(root(vec![area(
        "editor",
        json!({"width":200,"height":100,"whiteSpace":"pre"}),
    )]));
    tree.compute(240.0, 140.0).unwrap();
    assert_eq!(
        lines(&mut tree, "editor").len(),
        2,
        "one line per source line"
    );
    let max = tree.entries["editor"].scroll_max_x;
    assert!(max > 200.0, "the long line overflows: {max}");

    let before = paint(&mut tree);
    let left = |painted: &Painted| {
        painted
            .runs
            .iter()
            .map(|run| run.0)
            .fold(f64::INFINITY, f64::min)
    };
    tree.pointer_move(50.0, 50.0);
    tree.wheel_2d(60.0, 0.0);
    assert_eq!(tree.entries["editor"].scroll_x, 60.0);
    let scrolled = paint(&mut tree);
    assert!(
        (left(&scrolled) - (left(&before) - 60.0)).abs() < 0.5,
        "the text moves left: {} then {}",
        left(&before),
        left(&scrolled)
    );
    tree.wheel_2d(10_000.0, 0.0);
    assert_eq!(
        tree.entries["editor"].scroll_x, max,
        "no further than its end"
    );

    // Editing keeps the caret in view: at the long line's end, then back at its start.
    tree.wheel_2d(-10_000.0, 0.0);
    tree.focus("editor");
    tree.key("Down");
    tree.key("End");
    let at_end = tree.entries["editor"].scroll_x;
    assert!(at_end > 0.0 && at_end <= max, "{at_end} of {max}");
    tree.key("Home");
    assert_eq!(tree.entries["editor"].scroll_x, 0.0);
}

#[test]
fn text_indent_moves_the_first_line_only() {
    let label = "First line wraps onto a second line here";
    let style = |indent: f64| json!({"width":150,"fontSize":16,"textIndent":indent});
    let mut tree = laid_out(vec![
        text("plain", style(0.0), label),
        text("indented", style(24.0), label),
    ]);
    let indented = lines(&mut tree, "indented");
    assert!(indented.len() > 1, "{indented:?}");
    let x = |tree: &mut Tree, id: &str, byte: usize| {
        tree.text
            .range_rects(tree.key_of(id), byte, byte + 1, Some(150.0))[0]
            .x0
    };
    let first = x(&mut tree, "indented", 0) - x(&mut tree, "plain", 0);
    assert!((first - 24.0).abs() < 0.5, "first line in by {first}");
    let second = indented[1].start;
    assert!(
        x(&mut tree, "indented", second).abs() < 0.5,
        "the second line starts at the edge"
    );
}

#[test]
fn line_height_in_px_sets_each_line_box_and_a_number_stays_a_multiple() {
    let long = "A line that wraps at least once in this box";
    let mut tree = laid_out(vec![
        text("px", json!({"fontSize":16,"lineHeight":"20px"}), "One"),
        text(
            "px-wrapped",
            json!({"width":120,"fontSize":16,"lineHeight":"20px"}),
            long,
        ),
        text("multiple", json!({"fontSize":16,"lineHeight":1.5}), "One"),
    ]);
    assert_eq!(tree.entries["px"].rect.height(), 20.0);
    let count = lines(&mut tree, "px-wrapped").len();
    assert!(count > 1);
    assert_eq!(
        tree.entries["px-wrapped"].rect.height(),
        20.0 * count as f64
    );
    assert_eq!(tree.entries["multiple"].rect.height(), 24.0);
}

#[test]
fn decoration_color_thickness_and_offset_place_the_underline() {
    let label = text(
        "label",
        json!({"fontSize":16,"textDecoration":"underline","textDecorationColor":"#ff0000",
               "textDecorationThickness":3,"textUnderlineOffset":4}),
        "Underlined",
    );
    let mut run = text("run", json!({"fontSize":16}), "Some linked words");
    run.extra_mut().runs = crate::protocol::runs_from_json(json!([{"start":5,"end":11,"style":{
        "textDecoration":"underline","textDecorationColor":"#0000ff",
        "textDecorationThickness":2,"textUnderlineOffset":3
    }}]));
    let mut tree = laid_out(vec![label, run]);
    let painted = paint(&mut tree);
    let baseline_in = |id: &str| {
        let rect = tree.entries[id].rect;
        painted
            .runs
            .iter()
            .find(|(x, y)| rect.contains((*x, *y)))
            .map(|run| run.1)
            .expect(id)
    };

    let red = fills_of(&painted, "#ff0000");
    assert_eq!(red.len(), 1, "{red:?}");
    assert!((red[0].height() - 3.0).abs() < 0.01, "{:?}", red[0]);
    assert!(
        (red[0].y0 - (baseline_in("label") + 4.0)).abs() < 0.5,
        "{:?} under a baseline at {}",
        red[0],
        baseline_in("label")
    );

    let blue = fills_of(&painted, "#0000ff");
    assert_eq!(blue.len(), 1, "{blue:?}");
    assert!((blue[0].height() - 2.0).abs() < 0.01, "{:?}", blue[0]);
    assert!((blue[0].y0 - (baseline_in("run") + 3.0)).abs() < 0.5);
    let origin = tree.entries["run"].rect.x0;
    let words = tree.text.range_rects(
        tree.key_of("run"),
        5,
        11,
        Some(tree.entries["run"].rect.width() as f32),
    )[0];
    assert!(
        (blue[0].x0 - (origin + words.x0)).abs() < 0.5
            && (blue[0].x1 - (origin + words.x1)).abs() < 0.5,
        "under the run only: {:?} for {words:?}",
        blue[0]
    );
}

#[test]
fn a_padded_run_background_is_a_box_on_each_line_it_spans() {
    let label = "Use inline code chip that wraps here";
    let start = label.find("inline").unwrap();
    let end = label.find(" here").unwrap();
    let chip = |padding: serde_json::Value| {
        let mut t = text("chip", json!({"width":140,"fontSize":16}), label);
        t.extra_mut().runs =
            crate::protocol::runs_from_json(json!([{"start":start,"end":end,"style":{
                "background":"#00ff00","padding":padding,"radius":4
            }}]));
        t
    };
    let padded = json!({"top":2,"right":4,"bottom":2,"left":4});
    let mut tree = laid_out(vec![chip(padded)]);
    let lines_spanned = {
        let width = tree.entries["chip"].rect.width() as f32;
        tree.text
            .range_rects(tree.key_of("chip"), start, end, Some(width))
    };
    assert!(lines_spanned.len() > 1, "{lines_spanned:?}");
    let boxes = fills_of(&paint(&mut tree), "#00ff00");
    assert_eq!(
        boxes.len(),
        lines_spanned.len(),
        "one box per line: {boxes:?}"
    );
    let origin = tree.entries["chip"].rect.origin();
    for (rect, line) in boxes.iter().zip(&lines_spanned) {
        assert!(
            (rect.x0 - (origin.x + line.x0 - 4.0)).abs() < 0.5,
            "each line's box has its left padding: {rect:?} for {line:?}"
        );
        assert!(
            (rect.center().y - (origin.y + (line.y0 + line.y1) / 2.0)).abs() < 1.0,
            "each box sits on its own line: {rect:?} for {line:?}"
        );
    }

    // The padding grows each box by its top and bottom, and the left padding is kept clear
    // of the text before the box.
    let mut flat = laid_out(vec![chip(json!(0))]);
    let flat_boxes = fills_of(&paint(&mut flat), "#00ff00");
    assert_eq!(flat_boxes.len(), boxes.len());
    assert!((boxes[0].height() - flat_boxes[0].height() - 4.0).abs() < 0.01);
    assert!(
        (boxes[0].x0 - flat_boxes[0].x0).abs() < 0.5,
        "the text before moves aside: {:?} {:?}",
        boxes[0],
        flat_boxes[0]
    );
}

/// A text whose `word` (first occurrence) is a green run box with `padding` and a radius.
fn chip_text(label: &str, word: &str, padding: serde_json::Value) -> Node {
    let start = label.find(word).unwrap();
    let mut t = text("chip", json!({"fontSize":16}), label);
    t.extra_mut().runs =
        crate::protocol::runs_from_json(json!([{"start":start,"end":start + word.len(),"style":{
            "background":"#00ff00","padding":padding,"radius":4
        }}]));
    t
}

#[test]
fn chip_padding_shapes_whole_graphemes_as_the_unpadded_text_does() {
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    for (label, word) in [
        (
            "see \u{1F44D}\u{1F3FD} here".to_string(),
            "\u{1F44D}\u{1F3FD}",
        ),
        ("see cafe\u{301} here".to_string(), "cafe\u{301}"),
        (format!("see {family} here"), family),
        ("ok \u{1F44D}\u{1F3FD}code here".to_string(), "code"),
    ] {
        let mut flat = laid_out(vec![chip_text(&label, word, json!(0))]);
        let mut padded = laid_out(vec![chip_text(&label, word, json!({"left":6,"right":6}))]);
        let (flat, padded) = (paint(&mut flat), paint(&mut padded));
        assert_eq!(flat.ids(), padded.ids(), "{label:?}: the same glyphs");
        let (flat_box, padded_box) = (fills_of(&flat, "#00ff00"), fills_of(&padded, "#00ff00"));
        assert!(
            (padded_box[0].width() - flat_box[0].width() - 12.0).abs() < 0.5,
            "{label:?}: padded {:?}, flat {:?}",
            padded_box[0],
            flat_box[0]
        );
    }
}

#[test]
fn a_padded_box_side_keeps_its_value_to_a_sixteenth_of_a_pixel_and_clamps_past_4096px() {
    let label = "abc def ghi";
    let (word, after) = (label.find("def").unwrap(), label.find("ghi").unwrap());
    // Where `d`, `f` and `g` start, `f`'s width and the box's sides, from the text's left.
    let measure = |padding: serde_json::Value| {
        let mut t = text("chip", json!({"fontSize":16,"whiteSpace":"nowrap"}), label);
        t.extra_mut().runs =
            crate::protocol::runs_from_json(json!([{"start":word,"end":word + 3,"style":{
                "background":"#00ff00","padding":padding,"radius":4
            }}]));
        let mut tree = laid_out(vec![t]);
        let width = tree.entries["chip"].rect.width() as f32;
        let key = tree.key_of("chip");
        let mut rect = |at: usize| tree.text.range_rects(key, at, at + 1, Some(width))[0];
        let (d, f, g) = (rect(word), rect(word + 2), rect(after));
        let left = tree.entries["chip"].rect.x0;
        let chip = fills_of(&paint(&mut tree), "#00ff00")[0];
        (
            d.x0,
            f.x0,
            f.x1 - f.x0,
            g.x0,
            chip.x0 - left,
            chip.x1 - left,
        )
    };
    let (flat_d, flat_f, f_width, flat_g, ..) = measure(json!(0));
    let half_step = 1.0 / 32.0 + 0.01;
    for (left, right, shown_right) in [(3.3, 7.7, 7.7), (2.0, 5000.0, 4095.9375)] {
        let (d, f, _, g, box_left, box_right) = measure(json!({"left":left,"right":right}));
        let (shown_left, painted_right) = (d - box_left, box_right - (f + f_width));
        assert!(
            (shown_left - left).abs() <= half_step
                && (painted_right - shown_right).abs() <= half_step,
            "padding {left}/{right}: the box shows {shown_left}/{painted_right}"
        );
        let (kept_left, kept_right) = (d - flat_d, (g - f) - (flat_g - flat_f));
        assert!(
            (kept_left - shown_left).abs() < 0.01 && (kept_right - painted_right).abs() < 0.01,
            "padding {left}/{right}: kept clear {kept_left}/{kept_right}, \
             painted {shown_left}/{painted_right}"
        );
    }
}

#[test]
fn chip_padding_lies_on_the_box_sides_in_right_to_left_text() {
    for (label, word, neighbours) in [
        ("abc def ghi", "def", ["abc", "ghi"]),
        (
            "\u{5D0}\u{5D1}\u{5D2} \u{5D3}\u{5D4}\u{5D5} \u{5D6}\u{5D7}\u{5D8}",
            "\u{5D3}\u{5D4}\u{5D5}",
            ["\u{5D0}\u{5D1}\u{5D2}", "\u{5D6}\u{5D7}\u{5D8}"],
        ),
    ] {
        let mut alone = laid_out(vec![text("chip", json!({"fontSize":16}), word)]);
        let word_ids = paint(&mut alone).ids();
        let mut flat = laid_out(vec![chip_text(label, word, json!(0))]);
        let mut padded = laid_out(vec![chip_text(label, word, json!({"left":8,"right":8}))]);
        let local = |tree: &Tree, painted: &Painted| -> Vec<(u32, f64)> {
            let left = tree.entries["chip"].rect.x0;
            let mut glyphs: Vec<(u32, f64)> = painted
                .placed
                .iter()
                .filter(|(id, _)| word_ids.contains(id))
                .map(|(id, x)| (*id, x - left))
                .collect();
            glyphs.sort_by(|a, b| a.1.total_cmp(&b.1));
            glyphs
        };
        let (flat_paint, padded_paint) = (paint(&mut flat), paint(&mut padded));
        let (flat_word, padded_word) = (local(&flat, &flat_paint), local(&padded, &padded_paint));
        assert_eq!(flat_word.len(), 3, "{label}: {flat_word:?}");
        let shift = padded_word[0].1 - flat_word[0].1;
        for (a, b) in flat_word.iter().zip(&padded_word) {
            assert!(
                a.0 == b.0 && (b.1 - a.1 - shift).abs() < 0.5,
                "{label}: no gap inside the box: {flat_word:?} {padded_word:?}"
            );
        }
        let start = label.find(word).unwrap();
        let rect_of = |tree: &mut Tree, start: usize, end: usize| {
            let width = tree.entries["chip"].rect.width() as f32;
            tree.text
                .range_rects(tree.key_of("chip"), start, end, Some(width))[0]
        };
        let ink = rect_of(&mut flat, start, start + word.len());
        let left = padded.entries["chip"].rect.x0;
        let chip = fills_of(&padded_paint, "#00ff00")[0];
        assert!(
            (chip.x0 - (left + ink.x0 + shift - 8.0)).abs() < 0.5
                && (chip.x1 - (left + ink.x1 + shift + 8.0)).abs() < 0.5,
            "{label}: the box is the word and 8px each side: {chip:?} for {ink:?} moved {shift}"
        );
        for neighbour in neighbours {
            let at = label.find(neighbour).unwrap();
            let rect = rect_of(&mut padded, at, at + neighbour.len());
            assert!(
                left + rect.x1 <= chip.x0 + 0.5 || left + rect.x0 >= chip.x1 - 0.5,
                "{label}: {neighbour} clear of the box: {rect:?} {chip:?}"
            );
        }
    }
}

/// `label` with its `word` a green box padded 8px left and right, `width` wide (unset: one line).
fn padded_chip(label: &str, word: &str, width: Option<f64>) -> Node {
    let mut style = json!({"fontSize":16});
    if let Some(width) = width {
        style["width"] = json!(width);
    }
    let mut t = chip_text(label, word, json!({"left":8,"right":8}));
    t.style = crate::protocol::style_from_json(&style);
    t
}

/// The boxes `padded_chip` paints and, per box, the text outside it whose ink it covers and how
/// far it reaches past the ink of its own text on its line (left, right).
fn chip_boxes(label: &str, word: &str, width: Option<f64>) -> Vec<(Rect, Vec<String>, f64, f64)> {
    let chip = label.find(word).unwrap()..label.find(word).unwrap() + word.len();
    // Each grapheme's ink is as wide as it is unpadded.
    let mut flat = chip_text(label, word, json!(0));
    flat.style = crate::protocol::style_from_json(&json!({"fontSize":16,"whiteSpace":"nowrap"}));
    let mut flat = laid_out(vec![flat]);
    let mut tree = laid_out(vec![padded_chip(label, word, width)]);
    let boxes = fills_of(&paint(&mut tree), "#00ff00");
    let origin = tree.entries["chip"].rect.origin();
    let (flat_width, width) = (
        flat.entries["chip"].rect.width() as f32,
        tree.entries["chip"].rect.width() as f32,
    );
    let (flat_key, key) = (flat.key_of("chip"), tree.key_of("chip"));
    // Each grapheme with ink: where it is, from the left of its ink to the right, and its line's
    // middle.
    let inks: Vec<(usize, &str, f64, f64, f64)> = label
        .grapheme_indices(true)
        .filter(|(_, grapheme)| !grapheme.trim().is_empty())
        .map(|(at, grapheme)| {
            let end = at + grapheme.len();
            let unpadded = flat.text.range_rects(flat_key, at, end, Some(flat_width))[0];
            let shown = tree.text.range_rects(key, at, end, Some(width))[0];
            let x0 = origin.x + shown.x0;
            (
                at,
                grapheme,
                x0,
                x0 + unpadded.x1 - unpadded.x0,
                origin.y + (shown.y0 + shown.y1) / 2.0,
            )
        })
        .collect();
    boxes
        .into_iter()
        .map(|rect| {
            let on_line = inks.iter().filter(|(.., y)| rect.y0 < *y && *y < rect.y1);
            let covered = on_line
                .clone()
                .filter(|(at, _, x0, x1, _)| {
                    !chip.contains(at) && rect.x0 < x1 - 0.5 && rect.x1 > x0 + 0.5
                })
                .map(|(_, grapheme, ..)| grapheme.to_string())
                .collect();
            let own = on_line.filter(|(at, ..)| chip.contains(at));
            let ink_left = own.clone().map(|ink| ink.2).fold(f64::INFINITY, f64::min);
            let ink_right = own.map(|ink| ink.3).fold(f64::NEG_INFINITY, f64::max);
            (rect, covered, ink_left - rect.x0, rect.x1 - ink_right)
        })
        .collect()
}

#[test]
fn a_padded_box_wrapped_in_mixed_direction_text_covers_no_text_beside_it() {
    let (shalom, olam) = (
        "\u{5E9}\u{5DC}\u{5D5}\u{5DD}",
        "\u{5E2}\u{5D5}\u{5DC}\u{5DD}",
    );
    let hebrew = "\u{5D0}\u{5D1}\u{5D2} \u{5D3}\u{5D4}\u{5D5}";
    for (label, word, after) in [
        (
            format!("{shalom} code more {olam}"),
            "more".to_string(),
            "code ",
        ),
        (
            format!("abc {hebrew} \u{5D6}\u{5D7}\u{5D8} def"),
            hebrew.to_string(),
            "\u{5D2} ",
        ),
        (
            format!("{shalom} code more text {olam}"),
            "code more".to_string(),
            "code ",
        ),
    ] {
        // The widest box whose first line ends right after `after`.
        let end = label.find(after).unwrap() + after.len();
        let width = (20..=400)
            .rev()
            .map(f64::from)
            .find(|&width| {
                let mut tree = laid_out(vec![padded_chip(&label, &word, Some(width))]);
                lines(&mut tree, "chip").first().map(|line| line.end) == Some(end)
            })
            .expect(&label);
        let boxes = chip_boxes(&label, &word, Some(width));
        assert!(!boxes.is_empty(), "{label} at {width}");
        for (rect, covered, ..) in boxes {
            assert!(
                covered.is_empty(),
                "{label} at {width}: {rect:?} covers {covered:?}"
            );
        }
    }
}

#[test]
fn right_to_left_text_ending_a_wrapped_paragraph_has_boxes_on_its_last_line() {
    // A word per line: the middle line ends at its right with the left-to-right word, the last
    // holds right-to-left text only.
    let label = "\u{5E9}\u{5DC}\u{5D5}\u{5DD} text \u{5E2}\u{5D5}\u{5DC}\u{5DD}";
    let mut tree = laid_out(vec![text("t", json!({"fontSize":16,"width":20}), label)]);
    let last_line = lines(&mut tree, "t").pop().unwrap();
    assert_eq!(last_line, label.rfind(' ').unwrap() + 1..label.len());
    let (key, width) = (tree.key_of("t"), tree.entries["t"].rect.width() as f32);
    let &[first] = &tree
        .text
        .range_rects(key, last_line.start, last_line.start + 2, Some(width))[..]
    else {
        panic!("one box for the last line's first character");
    };
    let last_char = label.len() - 2;
    for start in [last_char, last_line.start] {
        let rects = tree.text.range_rects(key, start, label.len(), Some(width));
        assert!(
            rects.len() == 1
                && rects[0].y0 == first.y0
                && rects[0].x0 < first.x0
                && rects[0].width() > 0.0,
            "{start}..: {rects:?} beside the line's first character {first:?}"
        );
    }
}

#[test]
fn a_box_bidi_splits_on_one_line_pads_its_outer_sides_only() {
    let (aleph, dalet) = ("\u{5D0}\u{5D1}\u{5D2}", "\u{5D3}\u{5D4}\u{5D5}");
    for (label, word) in [
        (
            format!("xyz abc {aleph} {dalet} def"),
            format!("abc {aleph}"),
        ),
        (format!("{aleph} abc def {dalet}"), format!("{aleph} abc")),
    ] {
        let mut boxes = chip_boxes(&label, &word, None);
        assert_eq!(boxes.len(), 2, "{label}: one box per part");
        boxes.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
        for (rect, covered, ..) in &boxes {
            assert!(covered.is_empty(), "{label}: {rect:?} covers {covered:?}");
        }
        let (left, right) = (boxes[0].2, boxes[1].3);
        assert!(
            (left - 8.0).abs() < 0.5 && (right - 8.0).abs() < 0.5,
            "{label}: the outer sides padded: {left} {right}"
        );
    }
}

/// Inter as one face named "Tarve Ligature" whose one substitution is the optional ligature
/// (`liga`) of "fi", drawn as the glyph of "x", with that glyph's id.
fn ligature_font() -> (Vec<u8>, u32) {
    let inter = include_bytes!("../../../packages/headless/fonts/InterVariable.ttf");
    let charmap = swash::FontRef::from_index(inter, 0).unwrap().charmap();
    let [f, i, x] = ['f', 'i', 'x'].map(|c| charmap.map(c));
    // GSUB 1.0: a DFLT script whose default language has one feature, `liga`, with one lookup
    // of ligature substitutions: f + i -> x.
    #[rustfmt::skip]
    let words: [u16; 40] = [
        1, 0, 10, 30, 44,
        1, 0x4446, 0x4C54, 8, 4, 0, 0, 0xFFFF, 1, 0,
        1, 0x6C69, 0x6761, 8, 0, 1, 0,
        1, 4, 4, 0, 1, 8,
        1, 8, 1, 14, 1, 1, f, 1, 4, x, 2, i,
    ];
    let gsub: Vec<u8> = words.iter().flat_map(|word| word.to_be_bytes()).collect();
    (
        crate::text::layout_tests::single_face_font("Tarve Ligature", &[(*b"GSUB", &gsub)]),
        u32::from(x),
    )
}

#[test]
fn padding_beside_a_ligature_keeps_it_one_glyph() {
    let (font, ligature) = ligature_font();
    crate::text::app_fonts::register(font);
    for (label, word) in [("see fi here", "fi"), ("see fit here", "t")] {
        let glyphs = |padding: serde_json::Value| {
            let mut t = chip_text(label, word, padding);
            t.style = crate::protocol::style_from_json(
                &json!({"fontSize":16,"fontFamily":"Tarve Ligature"}),
            );
            paint(&mut laid_out(vec![t])).ids()
        };
        let flat = glyphs(json!(0));
        assert!(flat.contains(&ligature), "{label}: {flat:?}");
        assert_eq!(
            glyphs(json!({"left":6,"right":6})),
            flat,
            "{label}: the same glyphs"
        );
    }
}

#[test]
fn two_boxes_sharing_a_ligature_split_it_and_keep_both_paddings() {
    let (font, ligature) = ligature_font();
    crate::text::app_fonts::register(font);
    let label = "see fiX here";
    let boxed = |runs: serde_json::Value| {
        let mut t = text(
            "chip",
            json!({"fontSize":16,"fontFamily":"Tarve Ligature"}),
            label,
        );
        t.extra_mut().runs = crate::protocol::runs_from_json(runs);
        laid_out(vec![t])
    };
    let side = json!({"background":"#00ff00","padding":{"left":6,"right":6}});
    // The box on "f" alone breaks the ligature at its side: where f's box and i are then.
    let mut alone = boxed(json!([{"start":4,"end":5,"style":side}]));
    let alone_box = fills_of(&paint(&mut alone), "#00ff00")[0];
    let alone_width = alone.entries["chip"].rect.width() as f32;
    let alone_i = alone
        .text
        .range_rects(alone.key_of("chip"), 5, 6, Some(alone_width))[0];
    let mut tree = boxed(json!([
        {"start":4,"end":5,"style":side},
        {"start":6,"end":7,"style":side}
    ]));
    let painted = paint(&mut tree);
    assert!(
        !painted.ids().contains(&ligature),
        "a box's side inside the ligature splits it"
    );
    let mut boxes = fills_of(&painted, "#00ff00");
    boxes.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let left = tree.entries["chip"].rect.x0;
    let width = tree.entries["chip"].rect.width() as f32;
    let key = tree.key_of("chip");
    let ink = |tree: &mut Tree, at: usize| tree.text.range_rects(key, at, at + 1, Some(width))[0];
    let (i, x) = (ink(&mut tree, 5), ink(&mut tree, 6));
    assert!(
        (boxes[0].x0 - alone_box.x0).abs() < 0.5 && (boxes[0].x1 - alone_box.x1).abs() < 0.5,
        "f's box keeps its padding as it alone does: {:?} {alone_box:?}",
        boxes[0]
    );
    assert!((i.x0 - alone_i.x0).abs() < 0.5, "i where it alone puts it");
    assert!(boxes[0].x1 <= left + i.x0 + 0.5, "it covers no i");
    assert!(
        (boxes[1].x0 - (left + x.x0 - 6.0)).abs() < 0.5,
        "X's box keeps its left padding: {:?} {x:?}",
        boxes[1]
    );
    // i's box holds the spacing after it, which is X's left padding.
    assert!(boxes[1].x0 >= left + i.x1 - 6.0 - 0.5, "it covers no i");
}

#[test]
fn a_right_to_left_text_area_line_that_fits_does_not_scroll() {
    let value = "\u{5D0}\u{5D1}\u{5D2} ".repeat(8).trim_end().to_string();
    let area = |width: f64| -> Node {
        serde_json::from_value(json!({"id":"editor","kind":"textarea","value":value,
            "style":{"width":width,"height":100,"whiteSpace":"pre"},"children":[]}))
        .unwrap()
    };
    let mut wide = Tree::new(root(vec![area(600.0)]));
    wide.compute(700.0, 140.0).unwrap();
    let line = f64::from(wide.text.measure(wide.key_of("editor"), Some(600.0)).0);
    for slack in [0.1, 0.4, 0.85] {
        let mut tree = Tree::new(root(vec![area(line + slack)]));
        tree.compute(700.0, 140.0).unwrap();
        assert_eq!(
            tree.entries["editor"].scroll_max_x,
            0.0,
            "a {line}px line in {}px",
            line + slack
        );
    }
}

#[test]
fn a_text_area_line_ending_in_its_last_pixel_scrolls_the_caret_after_it_into_view() {
    let value = "word ".repeat(8).trim_end().to_string();
    let area = |width: f64| -> Node {
        serde_json::from_value(json!({"id":"editor","kind":"textarea","value":value,
            "style":{"width":width,"height":100,"whiteSpace":"pre"},"children":[]}))
        .unwrap()
    };
    let mut wide = Tree::new(root(vec![area(600.0)]));
    wide.compute(700.0, 140.0).unwrap();
    let (_, line) = wide.text.line_extent(wide.key_of("editor"), Some(600.0));
    let mut tree = Tree::new(root(vec![area(f64::from(line).ceil())]));
    tree.compute(700.0, 140.0).unwrap();
    tree.focus("editor");
    tree.key("End");
    let rect = tree.entries["editor"].rect;
    let caret = tree.ime_cursor_area().expect("a caret");
    assert!(
        caret.x1 <= rect.x1 + 0.01,
        "the caret after a line {line}px long shows whole: {caret:?} in {rect:?}"
    );
}

#[test]
fn a_cut_static_text_selects_and_hits_links_where_it_shows_its_text() {
    let label = "abcdefghijklmnopqrstuvwxyz0123456789";
    let cut = |overflow: &str| {
        let mut t = text(
            "t",
            json!({"width":120,"fontSize":16,"whiteSpace":"nowrap","overflow":"hidden",
                   "textOverflow":overflow,"userSelect":"text"}),
            label,
        );
        t.extra_mut().runs = crate::protocol::runs_from_json(json!([
            {"start":10,"end":14,"style":{},"id":"hidden"},
            {"start":32,"end":36,"style":{},"id":"tail"}
        ]));
        t
    };
    let drag = |tree: &mut Tree, from: f64, to: f64| {
        let y = tree.entries["t"].rect.center().y;
        tree.pointer_move(from, y);
        tree.pointer_down();
        tree.pointer_move(to, y);
        tree.pointer_up();
        tree.selected_text().unwrap_or_default()
    };

    let mut tree = laid_out(vec![cut("ellipsis-start")]);
    let painted = paint(&mut tree);
    let node = (*tree.entries["t"].node).clone();
    let shown = tree.text.truncated_text(&node, 120.0).expect("cut");
    let tail = shown.strip_prefix('…').expect(&shown).to_string();
    let rect = tree.entries["t"].rect;
    let selected = drag(&mut tree, rect.x0 + 60.0, rect.x1 - 1.0);
    assert!(
        !selected.is_empty() && selected.len() < tail.len() && tail.ends_with(&selected),
        "the end of {tail:?} shown under the drag, not {selected:?}"
    );

    // The last glyph painted is the 9 of the `tail` link; the hidden link is nowhere.
    let last = painted
        .placed
        .iter()
        .map(|(_, x)| *x)
        .fold(f64::MIN, f64::max);
    let y = rect.center().y;
    tree.pointer_move(last + 2.0, y);
    assert_eq!(
        tree.text_run_at_pointer(),
        Some(("t".into(), "tail".into()))
    );
    for step in 0..120 {
        tree.pointer_move(rect.x0 + f64::from(step), y);
        assert_ne!(
            tree.text_run_at_pointer().map(|(_, run)| run).as_deref(),
            Some("hidden"),
            "at x {step}"
        );
    }

    let mut tree = laid_out(vec![cut("ellipsis-middle")]);
    paint(&mut tree);
    let node = (*tree.entries["t"].node).clone();
    let shown = tree.text.truncated_text(&node, 120.0).expect("cut");
    let (head, tail) = shown.split_once('…').expect(&shown);
    let rect = tree.entries["t"].rect;
    let start = drag(&mut tree, rect.x0 + 1.0, rect.x0 + 20.0);
    assert!(
        !start.is_empty() && head.starts_with(&start),
        "{start:?} of {head:?}"
    );
    let end = drag(&mut tree, rect.x1 - 20.0, rect.x1 - 1.0);
    assert!(
        !end.is_empty() && tail.ends_with(&end),
        "{end:?} of {tail:?}"
    );
}

#[test]
fn a_right_to_left_text_area_that_keeps_its_lines_scrolls_to_its_caret_at_either_end() {
    let value = "\u{5E9}\u{5DC}\u{5D5}\u{5DD} ".repeat(40);
    let area: Node = serde_json::from_value(json!({"id":"editor","kind":"textarea","value":value,
        "style":{"width":200,"height":100,"whiteSpace":"pre"},"children":[]}))
    .unwrap();
    let mut tree = Tree::new(root(vec![area]));
    tree.compute(240.0, 140.0).unwrap();
    let rect = tree.entries["editor"].rect;
    // The window x of the line's leftmost glyph (where it ends) and rightmost one (where it
    // starts); a glyph is narrower than 20px.
    let line_ends = |tree: &mut Tree| {
        tree.compute(240.0, 140.0).unwrap();
        let xs: Vec<f64> = paint(tree).placed.iter().map(|(_, x)| *x).collect();
        (
            xs.iter().copied().fold(f64::INFINITY, f64::min),
            xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        )
    };
    let near = |x: f64, edge: f64| (x - edge).abs() < 20.0;

    tree.focus("editor");
    tree.place_caret_for_test("editor", value.len());
    tree.type_text("\u{5D0}");
    let (left, _) = line_ends(&mut tree);
    assert!(
        near(left, rect.x0) && left >= rect.x0 - 0.5,
        "typed at the line's end, far left: it shows at {left} in {rect:?}"
    );

    tree.key("End");
    assert_eq!(
        tree.caret_for_test(),
        0,
        "End: the right edge, where the line starts"
    );
    let (_, right) = line_ends(&mut tree);
    assert!(
        near(right, rect.x1) && right < rect.x1,
        "the line's start shows at {right} in {rect:?}"
    );

    tree.key("Home");
    assert_eq!(
        tree.caret_for_test(),
        value.len() + "\u{5D0}".len(),
        "Home: the left edge, where the line ends"
    );
    let (left, _) = line_ends(&mut tree);
    assert!(
        near(left, rect.x0) && left >= rect.x0 - 0.5,
        "the line's end shows at {left} in {rect:?}"
    );
}
