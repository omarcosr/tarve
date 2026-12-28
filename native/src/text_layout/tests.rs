use super::*;
use crate::tree::Tree;
use serde_json::json;

fn spec(text: &str, spec: Value) -> Vec<u8> {
    let json = serde_json::to_vec(&spec).unwrap();
    let mut input = (json.len() as u32).to_le_bytes().to_vec();
    input.extend(json);
    input.extend(text.as_bytes());
    input
}

fn args(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

struct Summary {
    width: f64,
    height: f64,
    rtl: bool,
    /// `[start, end, left, advance, top, bottom, baseline, ascent, descent]` per line.
    lines: Vec<Vec<f64>>,
}

fn summary(values: &[f64]) -> Summary {
    Summary {
        width: values[0],
        height: values[1],
        rtl: values[2] != 0.0,
        lines: values[4..]
            .chunks(LINE_VALUES)
            .map(<[f64]>::to_vec)
            .collect(),
    }
}

fn layout(text: &str, value: Value) -> (u32, Summary) {
    let (handle, values) = call(op::NEW, 0, &spec(text, value)).unwrap();
    (handle as u32, summary(&values))
}

fn ask(op: u32, handle: u32, values: &[f64]) -> Vec<f64> {
    call(op, handle, &args(values)).unwrap().1
}

const STYLE: &str = r#"{"fontSize":16,"lineHeight":1.5,"fontFamily":"sans-serif"}"#;

fn style() -> Value {
    serde_json::from_str(STYLE).unwrap()
}

#[test]
fn a_layout_is_what_a_text_node_of_its_style_and_width_shows() {
    let text = "The quick brown fox jumps over the lazy dog, again and again and again.";
    let mut node_style = style();
    node_style["width"] = json!(150);
    let root: Node = serde_json::from_value(json!({"id":"root","kind":"window","children":[
        {"id":"p","kind":"text","text":text,"style":node_style,"children":[]}
    ]}))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(400.0, 300.0).unwrap();
    let key = tree.key_of("p");
    let (handle, laid) = layout(text, json!({"style":style(), "width":150}));
    assert!(laid.lines.len() > 2, "it wraps at the width");
    assert_eq!(laid.height, tree.entries["p"].rect.height());
    for index in [0, 7, 33, text.len()] {
        let shown = tree.text.caret_rect(key, index, Some(150.0)).unwrap();
        let rect = ask(op::CARET, handle, &[index as f64, 0.0]);
        assert_eq!(
            rect,
            [shown.x0, shown.y0, shown.x1 - shown.x0, shown.y1 - shown.y0]
        );
    }
    let shown: Vec<f64> = tree
        .text
        .range_rects(key, 4, 40, Some(150.0))
        .iter()
        .flat_map(|rect| [rect.x0, rect.y0, rect.x1 - rect.x0, rect.y1 - rect.y0])
        .collect();
    assert_eq!(ask(op::RECTS, handle, &[4.0, 40.0]), shown);
    let (index, upstream) = tree.text.hit_at(key, 60.0, 30.0, Some(150.0)).unwrap();
    let hit = ask(op::HIT, handle, &[60.0, 30.0]);
    assert_eq!(hit[..2], [index as f64, f64::from(u8::from(upstream))]);
    assert_eq!(hit[2], 1.0, "on the second line");
    call(op::FREE, handle, &[]).unwrap();
}

#[test]
fn offsets_are_utf16_and_lines_carry_their_boxes_and_baselines() {
    // 😀 is two UTF-16 units and four bytes; é one unit and two bytes.
    let text = "é😀 one\ntwo";
    let (handle, laid) = layout(text, json!({"style":style()}));
    assert_eq!(laid.lines.len(), 2);
    let (first, second) = (&laid.lines[0], &laid.lines[1]);
    assert_eq!(first[..2], [0.0, 8.0], "the first line takes its break");
    assert_eq!(second[..2], [8.0, 11.0]);
    assert_eq!(first[5], second[4], "lines stack");
    assert!(
        first[4] < first[6] && first[6] < first[5],
        "the baseline is inside the line"
    );
    assert!(first[7] > 0.0 && first[8] > 0.0, "ascent and descent");
    assert_eq!(laid.height, second[5].ceil());
    assert!(!laid.rtl);
    // After 😀 (UTF-16 3), its caret is right of é's.
    let after_e = ask(op::CARET, handle, &[1.0, 0.0]);
    let after_emoji = ask(op::CARET, handle, &[3.0, 0.0]);
    assert!(after_emoji[0] > after_e[0]);
    // Inside the surrogate pair names its character's start.
    assert_eq!(ask(op::CARET, handle, &[2.0, 0.0]), after_e);
    let hit = ask(
        op::HIT,
        handle,
        &[after_emoji[0] + 0.1, after_emoji[1] + 2.0],
    );
    assert_eq!(hit[0], 3.0);
    // A selection over the break covers both lines.
    let rects = ask(op::RECTS, handle, &[5.0, 10.0]);
    assert_eq!(rects.len(), 8);
    call(op::FREE, handle, &[]).unwrap();
}

#[test]
fn a_soft_wrap_has_two_caret_places_and_hits_tell_them_apart() {
    let text = "alpha beta gamma delta";
    let (handle, laid) = layout(text, json!({"style":style(), "width":60}));
    assert!(laid.lines.len() >= 2);
    // The first line ends where the second starts.
    let wrap = laid.lines[0][1];
    assert_eq!(laid.lines[1][0], wrap);
    let before = ask(op::CARET, handle, &[wrap, 1.0]);
    let after = ask(op::CARET, handle, &[wrap, 0.0]);
    assert!(
        before[1] < after[1],
        "upstream on the line before, downstream after"
    );
    // Far right of the first line hits its end, upstream.
    let hit = ask(op::HIT, handle, &[500.0, laid.lines[0][4] + 2.0]);
    assert_eq!(hit, [wrap, 1.0, 0.0]);
    call(op::FREE, handle, &[]).unwrap();
}

#[test]
fn right_to_left_text_hits_and_moves_as_it_shows() {
    let text = "abc אבג def";
    let (handle, laid) = layout(text, json!({"style":style()}));
    assert!(!laid.rtl, "its first strong character is left to right");
    // Walking right on screen from the start reaches the end, and inside the Hebrew run the
    // offset goes down: it runs right to left.
    let mut at = (0.0, 0.0);
    let mut went_back = false;
    for _ in 0..text.chars().count() * 2 {
        let moved = ask(op::MOVE, handle, &[at.0, at.1, 1.0, 0.0]);
        went_back |= moved[0] < at.0;
        at = (moved[0], moved[1]);
    }
    assert!(went_back);
    assert_eq!(at.0, text.encode_utf16().count() as f64);
    // The Hebrew run's selection box is one box per direction run, not one for the range.
    let start = text.find('א').unwrap();
    let rects = ask(op::RECTS, handle, &[start as f64 - 1.0, start as f64 + 3.0]);
    assert!(!rects.is_empty());
    let (other, rtl) = layout("אבג def", json!({"style":style()}));
    assert!(rtl.rtl, "a paragraph starting right to left");
    // Its start is on the right: the caret at 0 is right of the one at its end.
    let start = ask(op::CARET, other, &[0.0, 0.0]);
    let end = ask(op::CARET, other, &[3.0, 0.0]);
    assert!(start[0] > end[0]);
    call(op::FREE, handle, &[]).unwrap();
    call(op::FREE, other, &[]).unwrap();
}

#[test]
fn layouts_follow_the_fonts_the_app_registers_and_the_system_text_size() {
    let mut layouts = Layouts::new();
    // As long as Inter's name (`single_face_font`), and no other test's.
    let family = "Tarve Laidface";
    let mut style = style();
    style["fontFamily"] = json!(family);
    let text = "Wide wide words";
    let (handle, values) = layouts
        .call(op::NEW, 0, &spec(text, json!({"style":style})))
        .unwrap();
    let handle = handle as u32;
    let fallback = summary(&values).width;
    let font = crate::text::layout_tests::single_face_font(family, &[]);
    let registered = layouts.call(op::FONT, 0, &font).unwrap().1;
    assert_eq!(registered, [1.0], "a new font");
    let with_font = summary(&layouts.call(op::SUMMARY, handle, &[]).unwrap().1).width;
    assert_ne!(with_font, fallback, "laid out again in the app's font");
    let again = layouts.call(op::FONT, 0, &font).unwrap().1;
    assert_eq!(again, [0.0], "the same font twice is registered once");

    let height = summary(&layouts.call(op::SUMMARY, handle, &[]).unwrap().1).height;
    let _scaled = crate::environment::scale_text_for_test(2.0);
    let scaled = summary(&layouts.call(op::SUMMARY, handle, &[]).unwrap().1);
    assert!(
        scaled.height >= height * 2.0 - 1.0,
        "twice the text size: {} for {height}",
        scaled.height
    );
    layouts.call(op::FREE, handle, &[]).unwrap();
}

#[test]
fn assistive_technology_reads_a_layouts_lines_as_they_are_after_a_new_width_or_text_size() {
    let mut layouts = Layouts::new();
    let text = "one two three four five six seven";
    let (handle, _) = layouts
        .call(op::NEW, 0, &spec(text, json!({"style":style()})))
        .unwrap();
    let handle = handle as u32;
    let lines = |layouts: &mut Layouts| layouts.accessibility_lines(handle).unwrap().1;
    let unwrapped = lines(&mut layouts);
    assert_eq!(unwrapped.len(), 1);
    layouts.call(op::WIDTH, handle, &args(&[80.0])).unwrap();
    let narrow = lines(&mut layouts);
    assert!(narrow.len() > 2, "broken at the new width");

    let _scaled = crate::environment::scale_text_for_test(2.0);
    layouts.follow_fonts();
    let scaled = lines(&mut layouts);
    assert!(
        scaled.len() > narrow.len(),
        "twice the text size breaks into more lines: {} for {}",
        scaled.len(),
        narrow.len()
    );
    assert!(scaled[0].y1 >= narrow[0].y1 * 2.0 - 1.0);
    layouts.call(op::FREE, handle, &[]).unwrap();
}

#[test]
fn a_layouts_width_is_its_widest_lines_advance_unrounded() {
    let (handle, laid) = layout("one\ntwo three\nfour", json!({"style":style()}));
    let widest = laid.lines.iter().map(|line| line[3]).fold(0.0, f64::max);
    assert_eq!(laid.width, widest);
    call(op::FREE, handle, &[]).unwrap();
}

#[test]
fn tabs_reach_the_next_tab_stop_from_the_lines_start() {
    // Stops every 8 spaces (the default `tabSize`): further than "abc", nearer than "abcdefgh".
    let style = json!({"fontSize":16, "fontFamily":"sans-serif", "whiteSpace":"pre"});
    let x_of = |text: &str| {
        let (handle, _) = layout(text, json!({"style":style}));
        let at = text.find('X').unwrap() as f64;
        let x = ask(op::CARET, handle, &[at, 0.0])[0];
        call(op::FREE, handle, &[]).unwrap();
        x
    };
    // One column of tab stops: X after "a" and after "abc" lines up.
    let (short, long) = (x_of("a\tX"), x_of("abc\tX"));
    assert!((short - long).abs() < 0.01, "{short} vs {long}");
    // Past the first stop, the next one.
    let further = x_of("abcdefgh\tX");
    assert!(further > short + 1.0);
    // Each line counts from its own start.
    let second = {
        let text = "abc\na\tX";
        let (handle, _) = layout(text, json!({"style":style}));
        let x = ask(op::CARET, handle, &[text.find('X').unwrap() as f64, 0.0])[0];
        call(op::FREE, handle, &[]).unwrap();
        x
    };
    assert!((second - short).abs() < 0.01);
}

#[test]
fn grapheme_and_word_boundaries_come_from_the_layout() {
    // e + combining acute (2 units), 👍🏽 (4 units), then two words.
    let text = "e\u{301}👍🏽 hello, world";
    let (handle, _) = layout(text, json!({"style":style(), "width":null}));
    let next = |at: f64| ask(op::GRAPHEME, handle, &[at, 1.0])[0];
    let previous = |at: f64| ask(op::GRAPHEME, handle, &[at, 0.0])[0];
    assert_eq!(next(0.0), 2.0, "an accented e is one grapheme");
    assert_eq!(next(2.0), 6.0, "a toned emoji is one");
    assert_eq!(previous(6.0), 2.0);
    assert_eq!(previous(4.0), 2.0, "from inside one, its start");
    assert_eq!(previous(0.0), 0.0);
    let end = text.encode_utf16().count() as f64;
    assert_eq!(next(end), end);
    let hello = text.encode_utf16().count() - "hello, world".encode_utf16().count();
    let word = |at: usize| ask(op::WORD, handle, &[at as f64]);
    assert_eq!(word(hello + 2), [hello as f64, (hello + 5) as f64]);
    assert_eq!(
        word(text.encode_utf16().count()),
        [(hello + 7) as f64, end],
        "at the end, the word before it"
    );
    call(op::FREE, handle, &[]).unwrap();
}

#[test]
fn a_new_width_breaks_again_without_shaping_and_set_replaces_the_text() {
    // Its own layouts: the shapes it counts are its own.
    let mut layouts = Layouts::new();
    let text = "one two three four five six seven";
    let (handle, values) = layouts
        .call(op::NEW, 0, &spec(text, json!({"style":style()})))
        .unwrap();
    let handle = handle as u32;
    let unwrapped = summary(&values);
    assert_eq!(unwrapped.lines.len(), 1);
    let shapes = layouts.engine.shapes;
    let narrow = summary(&layouts.call(op::WIDTH, handle, &args(&[80.0])).unwrap().1);
    assert!(narrow.lines.len() > 2);
    assert!(narrow.width <= 80.0);
    assert_eq!(
        layouts.engine.shapes, shapes,
        "breaking again shapes nothing"
    );
    let wide = summary(
        &layouts
            .call(op::WIDTH, handle, &args(&[f64::NAN]))
            .unwrap()
            .1,
    );
    assert_eq!(wide.lines.len(), 1);

    // Runs in UTF-8 bytes style the text as a text node's runs do.
    let (_, values) = layouts
        .call(
            op::SET,
            handle,
            &spec(
                "small BIG",
                json!({"style":style(), "runs":[{"start":6, "end":9, "style":{"fontSize":40}}]}),
            ),
        )
        .unwrap();
    let styled = summary(&values);
    assert!(styled.height > unwrapped.height * 2.0);
    let big = layouts
        .call(op::RECTS, handle, &args(&[6.0, 9.0]))
        .unwrap()
        .1;
    let small = layouts
        .call(op::RECTS, handle, &args(&[0.0, 5.0]))
        .unwrap()
        .1;
    assert!(big[2] > small[2], "the big run is wider than the small one");
    layouts.call(op::FREE, handle, &[]).unwrap();
    assert!(layouts.call(op::CARET, handle, &args(&[0.0, 0.0])).is_err());
    assert!(
        !layouts.engine.remembers(NodeKey(handle)),
        "a freed layout leaves nothing in the engine"
    );
}
