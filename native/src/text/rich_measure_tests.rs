use super::*;
use std::sync::Arc;

#[test]
fn css_generic_font_families_are_resolved_as_generics() {
    let node = |family: &str| -> Node {
        serde_json::from_value(serde_json::json!({
            "id": "font-family",
            "kind": "text",
            "text": "123",
            "style": { "fontFamily": family }
        }))
        .unwrap()
    };

    let system = node("system-ui");
    assert_eq!(
        node_font_family(&system, GenericFamily::Serif),
        FontFamily::from(default_ui_generic_family())
    );

    let monospace = node("monospace");
    assert_eq!(
        node_font_family(&monospace, GenericFamily::Serif),
        FontFamily::from(GenericFamily::Monospace)
    );

    let named = node("Segoe UI");
    assert_eq!(
        node_font_family(&named, GenericFamily::Serif),
        FontFamily::Source("Segoe UI".into())
    );
}

#[derive(Debug)]
struct GlyphRunProbe {
    origin: (f64, f64),
    first_glyph: Option<(u32, f64, f64)>,
}

#[derive(Default)]
struct ProbeTarget {
    runs: Vec<GlyphRunProbe>,
    clips: Vec<Rect>,
    pops: usize,
}

impl PaintTarget for ProbeTarget {
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}

    fn fill<S: vello::kurbo::Shape>(
        &mut self,
        _fill: Fill,
        _transform: Affine,
        _color: Color,
        _shape: &S,
    ) {
    }

    fn stroke<S: vello::kurbo::Shape>(
        &mut self,
        _stroke: &Stroke,
        _transform: Affine,
        _color: Color,
        _shape: &S,
    ) {
    }

    fn push_clip<S: vello::kurbo::Shape>(&mut self, _fill: Fill, _transform: Affine, shape: &S) {
        self.clips.push(shape.bounding_box());
    }

    fn push_opacity<S: vello::kurbo::Shape>(
        &mut self,
        _alpha: f32,
        _transform: Affine,
        _shape: &S,
    ) {
    }

    fn pop_layer(&mut self) {
        self.pops += 1;
    }

    fn draw_image(&mut self, _key: &str, _image: &vello::peniko::ImageData, _transform: Affine) {}

    fn draw_glyphs(
        &mut self,
        _font: &vello::peniko::FontData,
        _font_size: f32,
        _normalized_coords: &[i16],
        transform: Affine,
        _color: Color,
        glyphs: &[PaintGlyph],
    ) {
        let coeffs = transform.as_coeffs();
        let origin = (coeffs[4], coeffs[5]);
        let first_glyph = glyphs.first().map(|glyph| {
            (
                glyph.id,
                origin.0 + f64::from(glyph.x),
                origin.1 + f64::from(glyph.y),
            )
        });
        self.runs.push(GlyphRunProbe {
            origin,
            first_glyph,
        });
    }
}

#[cfg(feature = "markdown")]
#[test]
fn streamed_markdown_lines_match_lines_shaped_from_scratch() {
    // Appends that change earlier lines: a link whose reference comes later, a fence and a
    // table still open, a last line without its line break going on.
    let source = "[later][ref] and **bold** text\n\n```ts\nlet a = 1;\nlet b = 2;\n```\n\n\
                  - one\n- two\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nLast line goes on\n\n\
                  [ref]: https://example.com\n";
    // Measured unwrapped first, as a flex layout does, then placed where it paints; the
    // streamed one is measured at another width once placed, and placed again.
    let lines = |engine: &mut TextEngine, node: &Node, remeasured: bool| {
        let unwrapped = engine.measure(node.key, None);
        let wrapped = engine.measure(node.key, Some(120.0));
        engine.layout_markdown_lines(node.key, Some(120.0));
        if remeasured {
            engine.measure(node.key, Some(60.0));
            engine.layout_markdown_lines(node.key, Some(120.0));
        }
        let lines = engine.markdown_lines[&node.key]
            .iter()
            .map(|line| {
                let MarkdownLine {
                    key,
                    range,
                    content_end,
                    nowrap,
                    block_start,
                    layout,
                    y,
                    height,
                    ..
                } = line;
                (
                    *key,
                    range.clone(),
                    *content_end,
                    *nowrap,
                    *block_start,
                    layout.len(),
                    *y,
                    *height,
                )
            })
            .collect::<Vec<_>>();
        (unwrapped, wrapped, lines)
    };
    let mut streamed = TextEngine::new();
    let mut fresh = TextEngine::new();
    let mut check = |source: &str, style: serde_json::Value| {
        let mut node: Node = serde_json::from_value(serde_json::json!({
            "id":"markdown", "kind":"markdown", "style":style
        }))
        .unwrap();
        let (text, rich) = crate::rich::markdown(source);
        node.text = text;
        node.rich = Some(Arc::new(rich));
        // As a rendering landing does: the same text may come with other spans.
        streamed.layouts.remove(&node.key);
        streamed.prepare(&node);
        fresh.forget(node.key, NodeKind::Markdown);
        fresh.prepare(&node);
        assert_eq!(
            lines(&mut streamed, &node, true),
            lines(&mut fresh, &node, false),
            "after {source:?} in {style}"
        );
    };
    for end in 1..=source.len() {
        check(&source[..end], serde_json::json!({}));
    }
    // Edits and deletions before the end, then the same text in a larger font, and grown back.
    let bold_gone = source.replacen("**bold** text", "text", 1);
    let fence_edited = bold_gone.replacen("let b = 2;", "let b = 22; // edited", 1);
    let item_gone = fence_edited.replacen("- one\n", "", 1);
    for (version, style) in [
        (bold_gone.as_str(), serde_json::json!({})),
        (fence_edited.as_str(), serde_json::json!({})),
        (item_gone.as_str(), serde_json::json!({})),
        (item_gone.as_str(), serde_json::json!({"fontSize": 18})),
        (source, serde_json::json!({"fontSize": 18})),
    ] {
        check(version, style);
    }
}

/// A worker tells where a landed rendering first differs (`note_markdown_change`): the lines
/// take it for that rendering only, and match lines shaped from scratch either way.
#[cfg(feature = "markdown")]
#[test]
fn a_told_markdown_change_holds_only_for_the_rendering_it_was_told_for() {
    let node_for = |text: &str, rich: RichContent| {
        let mut node: Node = serde_json::from_value(serde_json::json!({
            "id":"markdown", "kind":"markdown", "style":{}
        }))
        .unwrap();
        node.text = text.into();
        node.rich = Some(Arc::new(rich));
        node
    };
    let keys = |engine: &TextEngine, node: &Node| {
        engine.markdown_lines[&node.key]
            .iter()
            .map(|line| (line.key, line.range.clone()))
            .collect::<Vec<_>>()
    };
    // The same text, its first word bold in the later rendering.
    let (text, rich) = crate::rich::markdown("first line\n\nmore\n");
    let mut bold = rich.clone();
    let RichContent::Text { spans, .. } = &mut bold else {
        unreachable!("markdown renders text")
    };
    spans.insert(
        0,
        crate::rich::Span {
            range: 0..5,
            size: None,
            weight: Some(700.0),
            italic: false,
            mono: false,
            font_family: None,
            role: None,
            syntax: None,
            underline: false,
            strike: false,
            href: None,
        },
    );
    let (before, after) = (node_for(&text, rich), node_for(&text, bold));
    let (from, to) = (before.rich.clone().unwrap(), after.rich.clone().unwrap());
    let mut fresh = TextEngine::new();
    fresh.prepare(&after);
    for (told_to, first) in [
        // Told for another rendering that changed nothing: not this one's.
        (
            Arc::new(to.as_ref().clone()),
            crate::rich::FirstChange {
                span: usize::MAX,
                block: usize::MAX,
            },
        ),
        (to.clone(), to.first_change_from(&from)),
    ] {
        let mut engine = TextEngine::new();
        engine.prepare(&before);
        engine.layouts.remove(&after.key);
        engine.note_markdown_change(after.key, Arc::downgrade(&from), &told_to, first);
        engine.prepare(&after);
        assert_eq!(keys(&engine, &after), keys(&fresh, &after));
    }
}

/// An older result lands and is shaped (a source streamed faster than it parses), then the
/// newest, which the worker rendered from an earlier rendering than the shaped one: where it
/// first differs from that one says nothing of the lines shaped since.
#[cfg(feature = "markdown")]
#[test]
fn a_told_markdown_change_from_another_rendering_is_not_used() {
    let node_for = |text: &str, rich: RichContent| {
        let mut node: Node = serde_json::from_value(serde_json::json!({
            "id":"markdown", "kind":"markdown", "style":{}
        }))
        .unwrap();
        node.text = text.into();
        node.rich = Some(Arc::new(rich));
        node
    };
    let keys = |engine: &TextEngine, node: &Node| {
        engine.markdown_lines[&node.key]
            .iter()
            .map(|line| (line.key, line.range.clone()))
            .collect::<Vec<_>>()
    };
    // The worker's base, the older result shaped since (its first word bold), and the newest,
    // grown from the base: it first differs from the base past the first line.
    let (base_text, base) = crate::rich::markdown("first line\n\nmore\n");
    let mut older = base.clone();
    let RichContent::Text { spans, .. } = &mut older else {
        unreachable!("markdown renders text")
    };
    spans.insert(
        0,
        crate::rich::Span {
            range: 0..5,
            size: None,
            weight: Some(700.0),
            italic: false,
            mono: false,
            font_family: None,
            role: None,
            syntax: None,
            underline: false,
            strike: false,
            href: None,
        },
    );
    let (newest_text, newest) = crate::rich::markdown("first line\n\nmore\n\nnew\n");
    let first = newest.first_change_from(&base);
    let base = Arc::new(base);
    let (older, newest) = (node_for(&base_text, older), node_for(&newest_text, newest));
    let mut fresh = TextEngine::new();
    fresh.prepare(&newest);
    let mut engine = TextEngine::new();
    engine.prepare(&older);
    engine.layouts.remove(&newest.key);
    engine.note_markdown_change(
        newest.key,
        Arc::downgrade(&base),
        newest.rich.as_ref().unwrap(),
        first,
    );
    engine.prepare(&newest);
    assert_eq!(keys(&engine, &newest), keys(&fresh, &newest));
}

/// A first line whose larger last word wraps away at a narrow width: measured narrow and wide
/// again from cached sizes, it reports the wide baseline it is measured at.
#[cfg(feature = "markdown")]
#[test]
fn a_markdown_baseline_is_the_one_at_the_width_last_measured() {
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"markdown", "kind":"markdown", "style":{}
    }))
    .unwrap();
    let (text, mut rich) = crate::rich::markdown("aaaa bbbb cccc\n\nnext\n");
    let RichContent::Text { spans, .. } = &mut rich else {
        unreachable!("markdown renders text")
    };
    let big = text.find("cccc").unwrap();
    spans.push(crate::rich::Span {
        range: big..big + 4,
        size: Some(2.0),
        weight: None,
        italic: false,
        mono: false,
        font_family: None,
        role: None,
        syntax: None,
        underline: false,
        strike: false,
        href: None,
    });
    node.text = text;
    node.rich = Some(Arc::new(rich));
    let baseline_at = |widths: &[f32]| {
        let mut engine = TextEngine::new();
        engine.prepare(&node);
        for width in widths {
            engine.measure(node.key, Some(*width));
        }
        engine.first_baseline(node.key).expect("a first line")
    };
    let (wide, narrow) = (baseline_at(&[300.0]), baseline_at(&[60.0]));
    assert!(
        wide > narrow,
        "the larger word raises the wide first line: {wide} vs {narrow}"
    );
    assert_eq!(baseline_at(&[300.0, 60.0, 300.0]), wide);
}

#[test]
fn a_code_gutter_number_shares_its_lines_baseline() {
    // Every number is its own Parley layout, but it must use the same font
    // metrics as the source so baseline alignment also looks aligned.
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"code", "kind":"code", "showLineNumbers":true,
        "text":"alpha\n\nbravo\n\ncharlie",
        "style":{"fontFamily":"Consolas","fontSize":13,"lineHeight":1.5}
    }))
    .unwrap();
    node.rich = Some(Arc::new(crate::rich::code(&node.text, None, None)));
    let mut engine = TextEngine::new();
    engine.prepare(&node);
    let layout = engine
        .layouts
        .get(&NodeKey::default())
        .expect("layout prepared");
    let count = layout.lines().count();
    // Parley may fold a run of blank lines, so the shaped line count is the
    // authority and the gutter must be built from it, not from a count of
    // `\n` in the source. A gutter longer than the layout would number lines
    // that do not exist; one shorter drops the tail of the file.
    assert_eq!(engine.code_gutter_layouts[&NodeKey::default()].len(), count);
    // A folded blank line is exactly the case that made the numbers skip:
    // every source line still needs a number, so the gutter is built from
    // the source and each number lands on the line that owns it.
    let source_lines = node.text.split('\n').count();
    assert_eq!(
        engine.code_gutter_layouts[&NodeKey::default()].len(),
        source_lines,
        "every source line needs a number: layout has {count}, source has {source_lines}"
    );
    assert!(
        count >= 4,
        "the sample must still shape into several lines, got {count}"
    );
    let source_baselines: Vec<f64> = layout
        .lines()
        .map(|line| f64::from(line.metrics().baseline))
        .collect();
    let gutters = &engine.code_gutter_layouts[&NodeKey::default()];
    let offsets = code_gutter_y_offsets(layout, gutters);
    assert_eq!(offsets.len(), source_baselines.len());

    for (index, ((source_baseline, offset), gutter)) in source_baselines
        .iter()
        .zip(&offsets)
        .zip(gutters)
        .enumerate()
    {
        let gutter_baseline = f64::from(
            gutter
                .lines()
                .next()
                .expect("gutter number has one line")
                .metrics()
                .baseline,
        );
        let painted_baseline = offset + gutter_baseline;
        assert!(
            (painted_baseline - source_baseline).abs() < 0.001,
            "line {} gutter baseline {painted_baseline} != source baseline {source_baseline}",
            index + 1
        );
    }

    // Identical relative metrics hold when the gutter digits and the source letters
    // resolve to the same face. Without the requested family (macOS has no Consolas)
    // they can fall back to different faces; the painted baselines above still align.
    let first_font = |layout: &parley::Layout<crate::text::TextBrush>| {
        layout.lines().next().and_then(|line| {
            line.items().find_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => {
                    let font = run.run().font();
                    Some((font.data.id(), font.index))
                }
                _ => None,
            })
        })
    };
    if gutters
        .iter()
        .any(|gutter| first_font(gutter) != first_font(layout))
    {
        return;
    }
    let source_first_baseline = source_baselines[0];
    for gutter in gutters {
        let gutter_baseline = f64::from(
            gutter
                .lines()
                .next()
                .expect("gutter number has one line")
                .metrics()
                .baseline,
        );
        assert!(
            (gutter_baseline - source_first_baseline).abs() < 0.001,
            "code and gutter must use identical relative baseline metrics: {gutter_baseline} != {source_first_baseline}"
        );
    }
}

#[test]
fn code_gutter_paints_beside_source_with_optical_raster_alignment() {
    // Use the same glyph in the gutter and source so this checks the final
    // paint coordinates, not only Parley's abstract line metrics. This is
    // the regression that was visible in rich-content-view: a correct
    // line count can still look wrong when the two columns are translated
    // independently at paint time.
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"code", "kind":"code", "showLineNumbers":true,
        "text":"1\n2",
        "style":{"fontFamily":"Consolas","fontSize":13,"lineHeight":1.5}
    }))
    .unwrap();
    node.rich = Some(Arc::new(crate::rich::code(&node.text, None, None)));
    let mut engine = TextEngine::new();
    engine.prepare(&node);

    let mut target = ProbeTarget::default();
    let origin = (11.0, 17.0);
    engine.draw(
        &mut target,
        &node,
        TextDrawArea {
            origin,
            width: 200.0,
            visible_y: (0.0, 200.0),
            scroll_x: 0.0,
            editing: false,
        },
        Color::from_rgb8(0, 0, 0),
        1.0,
    );

    assert_eq!(target.runs.len(), 4, "two gutter and two source glyph runs");
    let gutters = &engine.code_gutter_layouts[&NodeKey::default()];
    for (line, gutter_layout) in gutters.iter().enumerate().take(2) {
        let gutter = &target.runs[line];
        let source = &target.runs[line + 2];
        let (gutter_id, _, gutter_y) = gutter.first_glyph.expect("gutter glyph");
        let (source_id, _, source_y) = source.first_glyph.expect("source glyph");
        assert_eq!(gutter_id, source_id, "same digit must use the same glyph");
        assert!(
            ((gutter_y - source_y) - CODE_GUTTER_OPTICAL_Y_PX).abs() < 0.001,
            "line {} gutter raster offset {} != optical offset {}",
            line + 1,
            gutter_y - source_y,
            CODE_GUTTER_OPTICAL_Y_PX
        );

        let gutter_right = gutter.origin.0 + f64::from(gutter_layout.width());
        let expected_gap = f64::from(CODE_GUTTER_PADDING) - CODE_GUTTER_OPTICAL_X;
        assert!(
            ((source.origin.0 - gutter_right) - expected_gap).abs() < 0.001,
            "line {} gutter gap {} != expected {expected_gap}",
            line + 1,
            source.origin.0 - gutter_right
        );
    }
    assert!(
        (target.runs[2].origin.0 - (origin.0 + f64::from(engine.code_gutter_width(&node)))).abs()
            < 0.001,
        "source column must start after the full gutter"
    );
}

#[test]
fn scrolled_code_source_is_clipped_after_the_fixed_code_gutter() {
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"code", "kind":"code", "showLineNumbers":true,
        "text":"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz",
        "style":{"fontFamily":"Consolas","fontSize":13,"lineHeight":1.5}
    }))
    .unwrap();
    node.rich = Some(Arc::new(crate::rich::code(&node.text, None, None)));
    let mut engine = TextEngine::new();
    engine.prepare(&node);

    let mut target = ProbeTarget::default();
    let origin = (11.0, 17.0);
    let width = 120.0;
    engine.draw(
        &mut target,
        &node,
        TextDrawArea {
            origin,
            width,
            visible_y: (0.0, 80.0),
            scroll_x: 48.0,
            editing: false,
        },
        Color::from_rgb8(0, 0, 0),
        1.0,
    );

    let gutter = f64::from(engine.code_gutter_width(&node));
    assert_eq!(target.clips.len(), 1, "source needs one dedicated clip");
    let clip = target.clips[0];
    assert!((clip.x0 - (origin.0 + gutter)).abs() < 0.001);
    assert!((clip.x1 - (origin.0 + f64::from(width))).abs() < 0.001);
    assert_eq!(target.pops, 1, "source clip must be balanced");
    let source = target.runs.last().expect("source glyph run");
    assert!(
        source.origin.0 < clip.x0,
        "the regression sample must scroll source ink behind the clip boundary"
    );
}

#[test]
fn code_gutter_width_comes_from_the_widest_shaped_number() {
    let text = (1..=120)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"code", "kind":"code", "showLineNumbers":true,
        "text":text,
        "style":{"fontFamily":"Consolas","fontSize":13,"lineHeight":1.5}
    }))
    .unwrap();
    node.rich = Some(Arc::new(crate::rich::code(&node.text, None, None)));
    let mut engine = TextEngine::new();
    engine.prepare(&node);

    let gutters = &engine.code_gutter_layouts[&NodeKey::default()];
    let widest_number = gutters.iter().map(Layout::width).fold(0.0_f32, f32::max);
    let expected = (widest_number + CODE_GUTTER_PADDING * 2.0).ceil();
    assert_eq!(engine.code_gutter_width(&node), expected);

    let right_edge = f64::from(expected) - f64::from(CODE_GUTTER_PADDING) + CODE_GUTTER_OPTICAL_X;
    for index in [0_usize, 9, 99, 119] {
        let gutter = &gutters[index];
        let x = f64::from(expected) - f64::from(gutter.width()) - f64::from(CODE_GUTTER_PADDING)
            + CODE_GUTTER_OPTICAL_X;
        assert!(
            (x + f64::from(gutter.width()) - right_edge).abs() < 0.001,
            "line {} must right-align to the same gutter edge",
            index + 1
        );
    }
}

#[test]
fn toggling_the_gutter_rebuilds_the_code_layout() {
    // The gutter is a node field, not a style key. If it stays out of the
    // layout signature, a node that switches it on keeps the unnumbered
    // geometry and the code paints underneath its own numbers.
    let mut engine = TextEngine::new();
    let build = |show: bool| {
        let mut node = Node {
            id: "code".into(),
            kind: "code".into(),
            text: "alpha\nbravo\ncharlie".into(),
            style: crate::protocol::style_from_json(
                &serde_json::json!({ "fontFamily": "Consolas", "fontSize": 13 }),
            ),
            ..serde_json::from_value(serde_json::json!({
                "id":"code", "kind":"code", "text":"alpha\nbravo\ncharlie"
            }))
            .unwrap()
        };
        node.extra_mut().show_line_numbers = show;
        node
    };
    let mut plain = build(false);
    plain.rich = Some(Arc::new(crate::rich::code(&plain.text, None, None)));
    engine.prepare(&plain);
    assert!(!engine.code_gutter_layouts.contains_key(&NodeKey::default()));

    let mut guttered = build(true);
    guttered.rich = Some(Arc::new(crate::rich::code(&guttered.text, None, None)));
    engine.prepare(&guttered);
    assert_eq!(
        engine.code_gutter_layouts[&NodeKey::default()].len(),
        3,
        "turning the gutter on must build a number per line"
    );
    // And back off again, so a toggle in either direction is safe.
    engine.prepare(&plain);
    assert!(!engine.code_gutter_layouts.contains_key(&NodeKey::default()));
}

#[test]
fn measuring_a_code_block_does_not_change_its_line_count() {
    // The measurement path re-breaks the layout. If that reflows a `Code`
    // block, the gutter — which numbers the lines it built at prepare time —
    // labels a different set of lines than the one paint draws, and the tail
    // of the file loses its numbers.
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"code", "kind":"code", "showLineNumbers":true,
        "text":"alpha\n\nbravo\ncharlie",
        "style":{"fontFamily":"Consolas","fontSize":13,"lineHeight":1.5}
    }))
    .unwrap();
    node.rich = Some(Arc::new(crate::rich::code(&node.text, None, None)));
    let mut engine = TextEngine::new();
    engine.prepare(&node);
    let before = engine.layouts[&NodeKey::default()].lines().count();
    let gutters = engine.code_gutter_layouts[&NodeKey::default()].len();
    assert_eq!(before, gutters);
    // Measure at several widths, exactly as layout and paint do.
    for width in [None, Some(200.0_f32), Some(1000.0), Some(40.0)] {
        let _ = engine.measure(NodeKey::default(), width);
        assert_eq!(
            engine.layouts[&NodeKey::default()].lines().count(),
            before,
            "measuring at {width:?} must not reflow a Code block"
        );
    }
}

#[test]
fn two_line_code_measurement_covers_the_last_line_box() {
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"code", "kind":"code",
        "text":"const answer = 42;\nconsole.log(answer);",
        "style":{"fontFamily":"Consolas","fontSize":13,"lineHeight":1.5}
    }))
    .unwrap();
    node.rich = Some(Arc::new(crate::rich::code(&node.text, Some("js"), None)));
    let mut engine = TextEngine::new();
    engine.prepare(&node);
    let expected_bottom = engine.layouts[&NodeKey::default()]
        .lines()
        .last()
        .expect("two-line code must shape lines")
        .metrics()
        .block_max_coord
        .ceil();
    let (_, measured_height) = engine.measure(NodeKey::default(), Some(760.0));
    assert_eq!(measured_height, expected_bottom);
    assert!(
        measured_height >= 13.0 * 1.5 * 2.0 * 0.9,
        "two code lines were clipped into {measured_height}px"
    );
}

#[test]
fn the_code_gutter_inset_is_reserved_by_measurement() {
    let mut with: Node = serde_json::from_value(serde_json::json!({
        "id":"a", "kind":"code", "showLineNumbers":true, "text":"alpha\nbravo",
        "style":{"fontFamily":"Consolas","fontSize":13}
    }))
    .unwrap();
    let mut without = with.clone();
    without.id = "b".into();
    without.key = NodeKey(2);
    without.extra_mut().show_line_numbers = false;
    with.rich = Some(Arc::new(crate::rich::code(&with.text, None, None)));
    without.rich = Some(Arc::new(crate::rich::code(&without.text, None, None)));
    let mut engine = TextEngine::new();
    engine.prepare(&with);
    engine.prepare(&without);
    let inset = engine.code_gutter_inset(&with);
    assert!(inset > 0.0, "a guttered block must reserve space");
    assert_eq!(engine.code_gutter_inset(&without), 0.0);
    // TextEngine measures only the source column. The tree adds the gutter
    // inset to that width when it measures the leaf and computes scrollMaxX.
    let source_width = engine.measure(with.key, None).0;
    let plain = engine.measure(without.key, None).0;
    assert_eq!(source_width, plain);
    let guttered = source_width + inset;
    assert!(
        guttered > plain,
        "gutter must widen the block: {guttered} vs {plain}"
    );
}

#[test]
fn diff_column_measure_covers_shaped_wide_rows_without_shaping_every_row() {
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"diff", "kind":"diff", "style":{"fontFamily":"Segoe UI", "fontSize":16}
    }))
    .unwrap();
    let (_, rich) = crate::rich::diff("--- a/demo.txt\n+++ b/demo.txt\n@@ -0,0 +1,4 @@\n+WWWWWWWWWW\n+界界界界界\n+🙂🙂🙂🙂🙂\n+mm\tmm\n", None, None, true, &[], None).unwrap();
    node.rich = Some(Arc::new(rich));
    let mut engine = TextEngine::new();
    let (measured, _) = engine.measure_diff(&node);
    let RichContent::Diff {
        rows,
        max_line_number,
        ..
    } = node.rich.as_deref().unwrap()
    else {
        panic!("expected diff")
    };
    for row in rows.iter().filter(|row| row.kind == DiffRowKind::Added) {
        let mut layout = engine.build_diff_row(&node, row).content;
        layout.break_all_lines(None);
        assert!(
            f64::from(measured) - diff_content_inset(&node, *max_line_number)
                >= f64::from(layout.width()),
            "estimated width clipped {}",
            row.text
        );
    }
}

#[derive(Default)]
struct GlyphTarget {
    glyphs: Vec<(u32, i64, i64)>,
    clips: usize,
    pops: usize,
}

impl PaintTarget for GlyphTarget {
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
    fn fill<S: vello::kurbo::Shape>(&mut self, _: Fill, _: Affine, _: Color, _: &S) {}
    fn stroke<S: vello::kurbo::Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
    fn push_clip<S: vello::kurbo::Shape>(&mut self, _: Fill, _: Affine, _: &S) {
        self.clips += 1;
    }
    fn push_opacity<S: vello::kurbo::Shape>(&mut self, _: f32, _: Affine, _: &S) {}
    fn pop_layer(&mut self) {
        self.pops += 1;
    }
    fn draw_image(&mut self, _: &str, _: &vello::peniko::ImageData, _: Affine) {}
    fn draw_glyphs(
        &mut self,
        _: &vello::peniko::FontData,
        _: f32,
        _: &[i16],
        transform: Affine,
        _: Color,
        glyphs: &[PaintGlyph],
    ) {
        let [.., x, y] = transform.as_coeffs();
        for glyph in glyphs {
            self.glyphs.push((
                glyph.id,
                ((x + f64::from(glyph.x)) * 100.0).round() as i64,
                ((y + f64::from(glyph.y)) * 100.0).round() as i64,
            ));
        }
    }
}

#[test]
fn chunked_code_paints_the_visible_glyphs_and_numbers_of_one_layout() {
    let text: String = (0..2000)
        .map(|i| format!("let value_{i} = compute(\"x\", {i}); // {i}\n"))
        .collect();
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"code", "kind":"code", "showLineNumbers":true, "text":text, "language":"rust",
        "style":{"fontFamily":"Consolas","fontSize":13,"lineHeight":1.5}
    }))
    .unwrap();
    node.rich = Some(Arc::new(crate::rich::code(&node.text, Some("rust"), None)));
    let paint = |chunked: bool, visible_y: (f64, f64)| {
        let mut engine = TextEngine::new();
        if !chunked {
            engine.chunked_text_area_bytes = usize::MAX;
        }
        engine.prepare(&node);
        engine.measure(NodeKey::default(), None);
        assert_eq!(engine.chunk_count(NodeKey::default()) > 1, chunked);
        let mut target = GlyphTarget::default();
        engine.draw(
            &mut target,
            &node,
            TextDrawArea {
                origin: (11.0, 17.0),
                width: 300.0,
                visible_y,
                scroll_x: 24.0,
                editing: false,
            },
            Color::from_rgb8(0, 0, 0),
            1.0,
        );
        assert_eq!(target.clips, target.pops, "balanced clips");
        target
    };
    for visible in [(0.0, 400.0), (20_000.0, 20_400.0), (38_000.0, 38_400.0)] {
        let chunked = paint(true, visible);
        let whole = paint(false, visible);
        let window = |target: &GlyphTarget| -> Vec<(u32, i64, i64)> {
            let (top, bottom) = (
                ((visible.0 + 17.0 + 40.0) * 100.0) as i64,
                ((visible.1 + 17.0 - 40.0) * 100.0) as i64,
            );
            let mut glyphs: Vec<_> = target
                .glyphs
                .iter()
                .copied()
                .filter(|g| g.2 >= top && g.2 <= bottom)
                .collect();
            glyphs.sort_unstable();
            glyphs
        };
        assert!(!window(&chunked).is_empty());
        let (a, b) = (window(&chunked), window(&whole));
        if a != b {
            let only_a: Vec<_> = a.iter().filter(|g| !b.contains(g)).take(5).collect();
            let only_b: Vec<_> = b.iter().filter(|g| !a.contains(g)).take(5).collect();
            panic!(
                "glyphs in {visible:?}: {} vs {}, chunked only {only_a:?}, whole only {only_b:?}",
                a.len(),
                b.len()
            );
        }
        assert!(
            chunked.glyphs.len() * 4 < whole.glyphs.len(),
            "only the visible chunks are painted"
        );
    }
}

#[test]
fn an_ellipsized_text_paints_each_width_as_a_text_first_drawn_there() {
    let styles = [
        serde_json::json!({"whiteSpace":"nowrap","textOverflow":"ellipsis","overflow":"hidden",
            "textAlign":"center","fontSize":14}),
        serde_json::json!({"lineClamp":2,"textAlign":"right","fontSize":14}),
    ];
    for style in styles {
        let node: Node = serde_json::from_value(serde_json::json!({
            "id":"label", "kind":"text", "style": style,
            "text":"An ellipsized label that is much longer than the box it sits in"
        }))
        .unwrap();
        let mut engine = TextEngine::new();
        engine.prepare(&node);
        engine.measure(node.key, None);
        for width in [150.0, 150.5, 151.0, 90.0, 400.0, 150.25, 151.0] {
            let mut fresh = TextEngine::new();
            fresh.prepare(&node);
            fresh.measure(node.key, None);
            assert_eq!(
                painted_glyphs(&mut engine, &node, width),
                painted_glyphs(&mut fresh, &node, width),
                "{style} at {width}"
            );
        }
    }
}

/// The glyphs `draw` paints for `node` at `width`.
fn painted_glyphs(engine: &mut TextEngine, node: &Node, width: f32) -> Vec<(u32, i64, i64)> {
    let mut target = GlyphTarget::default();
    engine.draw(
        &mut target,
        node,
        TextDrawArea {
            origin: (3.0, 5.0),
            width,
            visible_y: (0.0, 200.0),
            scroll_x: 0.0,
            editing: false,
        },
        Color::from_rgb8(0, 0, 0),
        1.0,
    );
    target.glyphs
}

/// An ellipsized text whose lines are still unwrapped is cut from them as it is; one broken at
/// another width (by its accessibility lines) is broken unwrapped again first.
#[test]
fn an_ellipsized_text_paints_the_same_whatever_width_its_lines_were_broken_at() {
    let styles = [
        serde_json::json!({"whiteSpace":"nowrap","textOverflow":"ellipsis","overflow":"hidden",
            "textAlign":"center","fontSize":14}),
        serde_json::json!({"lineClamp":2,"fontSize":14}),
    ];
    for style in styles {
        let node: Node = serde_json::from_value(serde_json::json!({
            "id":"label", "kind":"text", "style": style,
            "text":"An ellipsized label that is much longer than the box it sits in"
        }))
        .unwrap();
        let value = node.display_text();
        for width in [150.0, 90.0, 400.0, 151.0] {
            let mut unwrapped = TextEngine::new();
            unwrapped.prepare(&node);
            unwrapped.measure(node.key, None);
            let mut broken = TextEngine::new();
            broken.prepare(&node);
            broken.measure(node.key, None);
            broken.accessibility_lines(node.key, &value, Some(60.0));
            assert_eq!(
                painted_glyphs(&mut unwrapped, &node, width),
                painted_glyphs(&mut broken, &node, width),
                "{style} at {width}"
            );
        }
    }
}

/// Accessibility lines of a text already broken at their width and alignment (as last drawn)
/// are those of the text broken for them.
#[test]
fn accessibility_lines_of_a_text_broken_for_them_are_those_broken_again() {
    for align in ["start", "center", "right"] {
        let node: Node = serde_json::from_value(serde_json::json!({
            "id":"text", "kind":"text", "style":{"fontSize":14,"textAlign":align},
            "text":"A paragraph long enough to wrap over a few lines of its box"
        }))
        .unwrap();
        let value = node.display_text();
        let lines = |engine: &mut TextEngine, width: Option<f32>| {
            format!("{:?}", engine.accessibility_lines(node.key, &value, width))
        };
        let broken_again = |width: Option<f32>| {
            let mut engine = TextEngine::new();
            engine.prepare(&node);
            lines(&mut engine, Some(1.0));
            lines(&mut engine, width)
        };
        let mut engine = TextEngine::new();
        engine.prepare(&node);
        for width in [120.0, 200.0, 120.0, 77.5] {
            painted_glyphs(&mut engine, &node, width);
            for width in [Some(width), Some(width), None, None] {
                assert_eq!(
                    lines(&mut engine, width),
                    broken_again(width),
                    "{align} at {width:?}"
                );
            }
        }
    }
}

/// Texts prepared in one batch (shaped ahead on several threads, this one taking a share, and
/// each interned style hashed once) measure and paint as texts prepared one by one.
#[test]
fn texts_prepared_in_a_batch_measure_and_paint_as_texts_prepared_one_by_one() {
    let styles = [
        serde_json::json!({"fontSize":13}),
        serde_json::json!({"fontSize":15,"fontWeight":700}),
        serde_json::json!({"fontSize":13,"letterSpacing":1.5,"textAlign":"center"}),
    ];
    let nodes: Vec<Node> = (0..320_u32)
        .map(|i| {
            let mut node: Node = serde_json::from_value(serde_json::json!({
                "id": format!("t{i}"), "kind": if i % 7 == 0 { "button" } else { "text" },
                "text": format!("Item {} of the list", i % 290),
                "style": styles[i as usize % styles.len()]
            }))
            .unwrap();
            node.key = NodeKey(i + 1);
            node
        })
        .collect();
    let mut batched = TextEngine::new();
    batched.prepare_dirty(nodes.iter());
    let mut single = TextEngine::new();
    for node in &nodes {
        single.prepare(node);
    }
    for node in &nodes {
        for width in [Some(0.0), None, Some(70.0)] {
            assert_eq!(
                batched.measure(node.key, width),
                single.measure(node.key, width),
                "{} at {width:?}",
                node.id
            );
        }
        assert_eq!(
            painted_glyphs(&mut batched, node, 70.0),
            painted_glyphs(&mut single, node, 70.0),
            "{}",
            node.id
        );
    }
}

/// A batch that fails part way (the bridge catches the panic) keeps no style hashes: a style
/// later at the address of one it hashed is hashed for what it holds.
#[test]
fn a_text_prepared_after_a_failed_batch_shapes_with_its_own_style() {
    let mut node: Node = serde_json::from_value(serde_json::json!({
        "id":"a", "kind":"text", "text":"Restyled", "style":{}
    }))
    .unwrap();
    node.key = NodeKey(1);
    let mut other: Node = serde_json::from_value(serde_json::json!({
        "id":"b", "kind":"text", "text":"Other", "style":{}
    }))
    .unwrap();
    other.key = NodeKey(2);
    let mut engine = TextEngine::new();
    let reached = std::cell::Cell::new(0);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Its first pass over the nodes looks for a batch worth shaping ahead; the second
        // prepares them, failing after the first.
        engine.prepare_dirty([&node, &other].into_iter().inspect(|text| {
            if text.key == other.key {
                reached.set(reached.get() + 1);
                assert!(reached.get() < 2, "the batch fails");
            }
        }));
    }));
    assert!(failed.is_err());
    // Restyled once the failed batch is over, it measures as a fresh engine does.
    engine.forget_style_hashes();
    node.style.set_typed(
        crate::protocol::StyleKey::FontSize,
        crate::protocol::StyleValue::Number(30.0),
    );
    engine.prepare(&node);
    let mut fresh = TextEngine::new();
    fresh.prepare(&node);
    assert_eq!(
        engine.measure(node.key, None),
        fresh.measure(node.key, None)
    );
}

/// A tab is as wide as `tabSize` spaces of its own text's font and size, whichever text's
/// tabs were shaped before it.
#[test]
fn a_tab_is_as_wide_after_tabs_of_other_fonts_as_in_a_fresh_engine() {
    let texts = [
        (14, None),
        (14, Some("monospace")),
        (20, Some("monospace")),
        (20, None),
        (14, None),
        (14, Some("serif")),
    ];
    let mut engine = TextEngine::new();
    for (index, (size, family)) in texts.into_iter().enumerate() {
        let mut style = serde_json::json!({ "fontSize": size });
        if let Some(family) = family {
            style["fontFamily"] = family.into();
        }
        let node: Node = serde_json::from_value(serde_json::json!({
            "id":"tabs", "kind":"text", "text": format!("a\tb\tc {index}"), "style": style
        }))
        .unwrap();
        engine.prepare(&node);
        let mut fresh = TextEngine::new();
        fresh.prepare(&node);
        assert_eq!(
            engine.measure(node.key, None),
            fresh.measure(node.key, None),
            "{size}px {family:?}"
        );
    }
}

/// CSS tab stops: a tab reaches the next multiple of `tabSize` spaces from its line's start, so
/// what follows lines up whatever came before the tab, in a text and a field alike.
#[test]
fn a_tab_reaches_the_next_tab_stop_in_texts_and_fields_alike() {
    let mut engine = TextEngine::new();
    for kind in ["text", "input", "textarea"] {
        let mut x_of = |text: &str| {
            let mut node: Node = serde_json::from_value(serde_json::json!({
                "id":"tabbed", "kind":kind, "text":text,
                // Stops every 8 spaces (the default `tabSize`): further than "abc".
                "style":{"fontSize":16, "whiteSpace":"pre"}
            }))
            .unwrap();
            if kind != "text" {
                node.extra_mut().value = Some(text.to_string());
            }
            engine.prepare(&node);
            engine.measure(node.key, None);
            engine
                .caret_rect(node.key, text.find('X').unwrap(), None)
                .unwrap()
                .x0
        };
        let (short, long) = (x_of("a\tX"), x_of("abc\tX"));
        assert!((short - long).abs() < 0.01, "{kind}: {short} vs {long}");
        assert!(x_of("abcdefg\tX") > short + 1.0, "{kind}: the next stop");
    }
}

/// Tab stops are `tabSize` spaces as the text sets them: in a variable font, at its optical size
/// (Inter's space is narrower at 32px than at its default `opsz` of 14).
#[test]
fn a_tab_stop_is_spaces_of_the_texts_optical_size() {
    let mut engine = TextEngine::new();
    engine.fonts.collection.register_fonts(
        parley::fontique::Blob::new(Arc::new(
            include_bytes!("../../../packages/headless/fonts/InterVariable.ttf").to_vec(),
        )),
        None,
    );
    let mut x_of = |text: &str| {
        let node: Node = serde_json::from_value(serde_json::json!({
            "id":"tabbed", "kind":"text", "text":text,
            "style":{"fontSize":32, "fontFamily":"Inter Variable", "whiteSpace":"pre"}
        }))
        .unwrap();
        engine.prepare(&node);
        engine.measure(node.key, None);
        engine
            .caret_rect(node.key, text.find('X').unwrap(), None)
            .unwrap()
            .x0
    };
    let (tab, spaces) = (x_of("a\tX"), x_of("        X"));
    assert!((tab - spaces).abs() < 0.01, "{tab} vs 8 spaces at {spaces}");
}

#[test]
fn a_long_text_shapes_again_only_when_its_content_or_style_changes() {
    let long = |word: &str| -> String { (0..3_000).map(|i| format!("{word} {i}\n")).collect() };
    let (first, second) = (long("alpha"), long("bravo"));
    let markdown = |source: &str, size: u32| -> Node {
        let (text, rich) = crate::rich::markdown(source);
        let mut node: Node = serde_json::from_value(serde_json::json!({
            "id":"doc", "kind":"markdown", "style":{"fontSize": size}, "text": text
        }))
        .unwrap();
        node.rich = Some(Arc::new(rich));
        node
    };
    let code = |source: &str, size: u32| -> Node {
        serde_json::from_value(serde_json::json!({
            "id":"doc", "kind":"code", "style":{"fontSize": size}, "text": source
        }))
        .unwrap()
    };
    for is_markdown in [true, false] {
        let mut engine = TextEngine::new();
        let mut shapes = engine.shapes;
        let mut prepare = |source: &str, size: u32, reshaped: bool| {
            let node = if is_markdown {
                markdown(source, size)
            } else {
                code(source, size)
            };
            engine.prepare(&node);
            assert_eq!(
                engine.shapes > shapes,
                reshaped,
                "{} of {} bytes at {size}",
                node.kind,
                source.len()
            );
            shapes = engine.shapes;
        };
        prepare(&first, 14, true);
        prepare(&first, 14, false);
        prepare(&second, 14, true);
        prepare(&second, 14, false);
        prepare(&first, 14, true);
        prepare(&first, 15, true);
        prepare(&first, 15, false);
        prepare("short", 15, true);
        prepare("short", 15, false);
        prepare(&first, 15, true);
        prepare(&first, 15, false);
    }
}

/// The coverage of each device pixel (row, column) `draw` inks for `node`, 300 wide at
/// (11, 17), with `visible_y` in view.
fn inked_pixels(
    engine: &mut TextEngine,
    node: &Node,
    visible_y: (f64, f64),
) -> std::collections::BTreeMap<(i64, i64), u8> {
    let mut recorder = crate::shadow::ShadowRecorder::default();
    engine.draw(
        &mut recorder,
        node,
        TextDrawArea {
            origin: (11.0, 17.0),
            width: 300.0,
            visible_y,
            scroll_x: 0.0,
            editing: false,
        },
        Color::BLACK,
        1.0,
    );
    let Some(base) = recorder.base() else {
        return std::collections::BTreeMap::new();
    };
    let (image, offset) = crate::shadow::rasterize(
        &mut swash::scale::ScaleContext::new(),
        &recorder,
        base,
        0.0,
        crate::shadow::Ink::Solid(Color::BLACK),
    )
    .unwrap();
    let (left, top) = ((base.0 + offset.0) as i64, (base.1 + offset.1) as i64);
    let width = image.width as usize;
    image
        .data
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, rgba)| rgba[3] > 0)
        .map(|(index, rgba)| {
            let (column, row) = ((index % width) as i64, (index / width) as i64);
            ((top + row, left + column), rgba[3])
        })
        .collect()
}

/// Marks stacked on a line, or a negative line height, ink rows beyond the line's box: a line
/// out of view still paints into it.
#[test]
fn a_text_paints_the_pixels_in_view_whatever_part_of_it_is_in_view() {
    let accents = format!("z a{} b{}", "\u{301}".repeat(30), "\u{316}".repeat(30));
    let text = (0..20)
        .map(|i| {
            if i % 4 == 3 {
                accents.clone()
            } else {
                format!("line {i}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    for line_height in [1.4, -1.0] {
        let node: Node = serde_json::from_value(serde_json::json!({
            "id":"text", "kind":"text", "text": text,
            "style":{"fontSize":14,"lineHeight":line_height}
        }))
        .unwrap();
        let mut engine = TextEngine::new();
        engine.prepare(&node);
        engine.measure(node.key, Some(300.0));
        let whole = inked_pixels(&mut engine, &node, (f64::NEG_INFINITY, f64::INFINITY));
        let first = whole.keys().next().unwrap().0;
        let last = whole.keys().next_back().unwrap().0;
        for top in (first - 17 - 12..=last - 17).step_by(4) {
            let rows = top + 17..top + 17 + 12;
            let in_view = |pixels: &std::collections::BTreeMap<(i64, i64), u8>| {
                pixels
                    .iter()
                    .filter(|((row, _), _)| rows.contains(row))
                    .map(|(pixel, coverage)| (*pixel, *coverage))
                    .collect::<Vec<_>>()
            };
            let visible = (top as f64, top as f64 + 12.0);
            assert_eq!(
                in_view(&inked_pixels(&mut engine, &node, visible)),
                in_view(&whole),
                "lineHeight {line_height}, {visible:?} in view"
            );
        }
    }
}

/// The family and glyph of each glyph of `text`, shaped with the Han fallback of `locale`
/// (none: the system's own).
#[cfg(windows)]
fn han_glyphs(locale: Option<&str>, text: &str) -> Vec<(Option<String>, u32)> {
    let mut engine = TextEngine::new();
    engine.fonts = app_fonts::context();
    prefer_han_fallback(
        &mut engine.fonts,
        locale.map(|tag| Language::parse(tag).unwrap()),
    );
    let node: Node = serde_json::from_value(serde_json::json!({
        "id": "han", "kind": "text", "text": text, "style": {}
    }))
    .unwrap();
    engine.prepare(&node);
    let mut layout = (*engine.layouts[&NodeKey::default()]).clone();
    layout.break_all_lines(None);
    let mut glyphs = Vec::new();
    for line in layout.lines() {
        for item in line.items() {
            if let parley::PositionedLayoutItem::GlyphRun(run) = item {
                let font = run.run().font();
                let family = swash::FontRef::from_index(font.data.data(), font.index as usize)
                    .and_then(|font| {
                        font.localized_strings()
                            .find_by_id(swash::StringId::Family, None)
                            .map(|name| name.to_string())
                    });
                glyphs.extend(run.glyphs().map(|glyph| (family.clone(), glyph.id)));
            }
        }
    }
    glyphs
}

/// Windows ships a Japanese, a Korean, a Traditional and a Simplified Chinese UI font, each with
/// its own forms of the Han characters the languages share.
#[cfg(windows)]
#[test]
fn han_text_falls_back_to_the_font_of_the_ui_locale() {
    let families: Vec<_> = ["ja-JP", "ko-KR", "zh-TW", "zh-CN"]
        .into_iter()
        .map(|locale| han_glyphs(Some(locale), "直角")[0].0.clone())
        .collect();
    assert!(families.iter().all(Option::is_some), "{families:?}");
    for (index, family) in families.iter().enumerate() {
        assert!(
            !families[index + 1..].contains(family),
            "one font for two languages: {families:?}"
        );
    }
}

/// Malgun Gothic, the Korean fallback, lacks Japanese-only kanji such as 駅: the system's own
/// Han fallback still draws them.
#[cfg(windows)]
#[test]
fn han_characters_the_locale_font_lacks_fall_back_to_the_system_font() {
    let korean = han_glyphs(Some("ko-KR"), "駅");
    assert!(
        korean.iter().all(|(_, glyph)| *glyph != 0),
        "no missing glyph: {korean:?}"
    );
    assert_eq!(korean, han_glyphs(None, "駅"));
}
