use super::*;
use crate::theme::{DARK_THEME, LIGHT_THEME, ThemeColor};

fn num(value: f64) -> StyleValue {
    StyleValue::Number(value)
}

fn sides(
    top: Option<f64>,
    right: Option<f64>,
    bottom: Option<f64>,
    left: Option<f64>,
) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides {
        top: top.map(num),
        right: right.map(num),
        bottom: bottom.map(num),
        left: left.map(num),
    }))
}

fn hex(text: &str) -> StyleValue {
    StyleValue::Color(Rgba::from_hex(text).unwrap())
}

fn nested(style: &Style, key: StyleKey) -> Style {
    style
        .get(key)
        .and_then(StyleValue::as_style)
        .cloned()
        .unwrap_or_else(|| panic!("no {key:?} in {style:?}"))
}

fn context(width: f64) -> VariantContext {
    VariantContext {
        viewport_width: width,
        viewport_height: 600.0,
        ..VariantContext::default()
    }
}

#[test]
fn classes_set_host_keys_and_any_transition() {
    let style = parse_classes("object-cover overflow-x-auto md:overflow-y-scroll").unwrap();
    assert_eq!(
        style
            .get_host(HostKey::ObjectFit)
            .and_then(StyleValue::as_str),
        Some("cover")
    );
    assert_eq!(
        style
            .get_host(HostKey::OverflowX)
            .and_then(StyleValue::as_str),
        Some("auto")
    );
    let folded = fold_variants(&style, &LIGHT_THEME, &context(1000.0)).style;
    assert_eq!(
        folded
            .get_host(HostKey::OverflowY)
            .and_then(StyleValue::as_str),
        Some("scroll")
    );
    assert_eq!(
        folded
            .get_host(HostKey::ObjectFit)
            .and_then(StyleValue::as_str),
        Some("cover")
    );
    // tailwind.ts transitions what Tarve animates for any `transition-*`.
    let all = parse_classes("transition-all").unwrap();
    for class in [
        "transition-colors",
        "transition-[width]",
        "transition-size",
        "transition",
    ] {
        assert_eq!(parse_classes(class).unwrap(), all, "{class}");
    }
    let own = Style::new()
        .with(StyleKey::Padding, 8)
        .with_host(HostKey::ObjectFit, "contain");
    let text = "p-4 object-cover hover:p-2 hover:bg-red-500 md:overflow-x-auto";
    let merged = compiled_with_style(&classes(text), &own);
    assert_eq!(merged, classes_with_style(text, &own));
    assert_eq!(
        merged
            .get_host(HostKey::ObjectFit)
            .and_then(StyleValue::as_str),
        Some("contain")
    );
    assert_eq!(
        nested(&merged, StyleKey::Hover).get(StyleKey::Padding),
        None
    );
    assert!(Style::ptr_eq(
        &compiled_with_style(&Style::EMPTY, &own),
        &own
    ));
}

#[test]
fn layout_and_spacing() {
    let style = parse_classes(
        "flex flex-col items-center justify-between gap-2 p-4 px-6 mt-1 w-full h-10 min-w-0",
    )
    .unwrap();
    assert_eq!(
        style.get(StyleKey::Display),
        Some(&keyword(StyleKey::Display, "flex"))
    );
    assert_eq!(
        style.get(StyleKey::Direction),
        Some(&keyword(StyleKey::Direction, "column"))
    );
    assert_eq!(
        style.get(StyleKey::Align),
        Some(&keyword(StyleKey::Align, "center"))
    );
    assert_eq!(
        style.get(StyleKey::Justify),
        Some(&keyword(StyleKey::Justify, "between"))
    );
    assert_eq!(style.get(StyleKey::Gap), Some(&num(8.0)));
    assert_eq!(
        style.get(StyleKey::Padding),
        Some(&sides(Some(16.0), Some(24.0), Some(16.0), Some(24.0)))
    );
    assert_eq!(
        style.get(StyleKey::Margin),
        Some(&sides(Some(4.0), None, None, None))
    );
    assert_eq!(
        style.get(StyleKey::Width),
        Some(&StyleValue::percent(100.0))
    );
    assert_eq!(style.get(StyleKey::Height), Some(&num(40.0)));
    assert_eq!(style.get(StyleKey::MinWidth), Some(&num(0.0)));
    assert_eq!(
        parse_classes("mx-auto mt-2").unwrap().get(StyleKey::Margin),
        Some(&StyleValue::Sides(Shared::new(Sides {
            top: Some(num(8.0)),
            right: Some(StyleValue::Auto),
            bottom: None,
            left: Some(StyleValue::Auto),
        })))
    );
}

#[test]
fn colours_tokens_and_opacity() {
    let style = parse_classes("bg-zinc-900 text-white border-red-500/50 bg-[#123456]").unwrap();
    assert_eq!(style.get(StyleKey::Background), Some(&hex("#123456")));
    assert_eq!(style.get(StyleKey::Foreground), Some(&hex("#ffffff")));
    assert_eq!(style.get(StyleKey::BorderColor), Some(&hex("#fb2c3680")));
    let tokens = parse_classes("bg-primary/50 text-muted-foreground").unwrap();
    assert_eq!(
        tokens.get(StyleKey::Background),
        Some(&StyleValue::Token(Token {
            color: ThemeColor::Primary,
            alpha: Some(50)
        }))
    );
    assert_eq!(
        tokens.get(StyleKey::Foreground),
        Some(&StyleValue::Token(Token {
            color: ThemeColor::MutedForeground,
            alpha: None
        }))
    );
    let arbitrary = parse_classes("text-[#fff]/50 bg-[#102030]/25").unwrap();
    assert_eq!(arbitrary.get(StyleKey::Foreground), Some(&hex("#ffffff80")));
    assert_eq!(arbitrary.get(StyleKey::Background), Some(&hex("#10203040")));
}

#[test]
fn typography_follows_the_theme_font() {
    let style = parse_classes("text-sm/6 font-semibold tracking-wide").unwrap();
    assert_eq!(style.get(StyleKey::FontSize), Some(&num(14.0)));
    assert_eq!(
        style.get(StyleKey::LineHeight),
        Some(&StyleValue::Length(24.0, Unit::Px))
    );
    assert_eq!(style.get(StyleKey::FontWeight), Some(&num(600.0)));
    assert_eq!(style.get(StyleKey::LetterSpacing), Some(&num(0.35)));
}

#[test]
fn corners_collapse_when_equal() {
    let corners = |tl: f64, tr: f64, br: f64, bl: f64| {
        StyleValue::Corners(Shared::new(Corners {
            top_left: Some(num(tl)),
            top_right: Some(num(tr)),
            bottom_right: Some(num(br)),
            bottom_left: Some(num(bl)),
        }))
    };
    assert_eq!(
        parse_classes("rounded-t-lg").unwrap().get(StyleKey::Radius),
        Some(&corners(8.0, 8.0, 0.0, 0.0))
    );
    assert_eq!(
        parse_classes("rounded-lg rounded-b-none")
            .unwrap()
            .get(StyleKey::Radius),
        Some(&corners(8.0, 8.0, 0.0, 0.0))
    );
    assert_eq!(
        parse_classes("rounded-t-md rounded-b-md")
            .unwrap()
            .get(StyleKey::Radius),
        Some(&num(6.0))
    );
}

#[test]
fn state_and_wrapper_variants_nest() {
    let style = parse_classes(
        "bg-white hover:bg-zinc-100 active:scale-95 dark:bg-black dark:hover:bg-zinc-800 md:p-6",
    )
    .unwrap();
    assert_eq!(
        nested(&style, StyleKey::Hover).get(StyleKey::Background),
        Some(&hex("#f4f4f5"))
    );
    assert!(
        matches!(nested(&style, StyleKey::Active).get(StyleKey::Transform), Some(StyleValue::Transform(t)) if t.scale == Some(0.95))
    );
    let dark = nested(&style, StyleKey::Dark);
    assert_eq!(dark.get(StyleKey::Background), Some(&hex("#000000")));
    assert_eq!(
        nested(&dark, StyleKey::Hover).get(StyleKey::Background),
        Some(&hex("#27272a"))
    );
    assert_eq!(
        nested(&style, StyleKey::Md).get(StyleKey::Padding),
        Some(&num(24.0))
    );
}

#[test]
fn strict_parsing_names_the_nearest_class() {
    let error = parse_classes("p-4 flx").unwrap_err();
    assert_eq!((error.offset, error.len), (4, 3));
    assert!(error.message.contains("`flex`"), "{}", error.message);
    let variant = parse_classes("p-4 hovr:p-8").unwrap_err();
    assert!(variant.message.contains("`hover`"), "{}", variant.message);
    assert!(parse_classes("print:p-8").is_err());
    // The run-time form drops what it does not know, as Tailwind does.
    assert_eq!(
        classes("unknown-class p-4 print:p-8"),
        Style::from_entries_typed(vec![(StyleKey::Padding, num(16.0))])
    );
    assert_eq!(classes(""), Style::EMPTY);
    for text in [
        "p-4 flx",
        "p-4 hovr:p-8",
        "print:p-8",
        "p-4 md:hover:bg-primary transition-anything ps-2 grid",
        "",
        "  ",
    ] {
        let parsed = parse_classes(text).ok();
        assert_eq!(known(text), parsed.is_some(), "{text}");
        assert_eq!(parse_known(text), parsed, "{text}");
    }
}

#[test]
fn run_time_strings_are_cached_until_the_palette_changes() {
    assert!(Style::ptr_eq(&classes("p-4 gap-1"), &classes("p-4 gap-1")));
    assert_eq!(classes("bg-brandq").get(StyleKey::Background), None);
    extend_tailwind([("brandq", "#ff0000")]).unwrap();
    assert_eq!(
        classes("bg-brandq").get(StyleKey::Background),
        Some(&hex("#ff0000"))
    );
    assert!(extend_tailwind([("bad name", "#fff")]).is_err());
}

#[test]
fn explicit_style_wins_over_classes_and_their_variants() {
    let own = Style::from_entries_typed(vec![
        (StyleKey::Padding, num(8.0)),
        (StyleKey::Opacity, num(1.0)),
    ]);
    let merged = classes_with_style("p-4 hover:opacity-50 hover:p-2 grid", &own);
    assert_eq!(merged.get(StyleKey::Padding), Some(&num(8.0)));
    assert_eq!(
        merged.get(StyleKey::Display),
        Some(&keyword(StyleKey::Display, "grid"))
    );
    // Every key the hover style set is the author's: nothing of it is left.
    assert_eq!(merged.get(StyleKey::Hover), None);
    let kept = classes_with_style("hover:bg-red-500 hover:p-2", &own);
    assert_eq!(
        nested(&kept, StyleKey::Hover),
        Style::from_entries_typed(vec![(StyleKey::Background, hex("#fb2c36"))])
    );
}

#[test]
fn a_physical_side_after_a_logical_one_wins_where_they_meet() {
    let style = parse_classes("ps-4 pl-2").unwrap();
    assert_eq!(
        style.get(StyleKey::Padding),
        Some(&sides(None, None, None, Some(8.0)))
    );
    assert_eq!(
        nested(&style, StyleKey::Rtl).get(StyleKey::PaddingInlineStart),
        Some(&num(16.0))
    );
    let ltr = fold_variants(&style, &LIGHT_THEME, &context(800.0)).style;
    assert_eq!(
        ltr,
        Style::from_entries_typed(vec![(
            StyleKey::Padding,
            sides(None, None, None, Some(8.0))
        )])
    );
    let rtl = fold_variants(
        &style,
        &LIGHT_THEME,
        &VariantContext {
            rtl: true,
            ..context(800.0)
        },
    )
    .style;
    assert_eq!(
        rtl,
        Style::from_entries_typed(vec![(
            StyleKey::Padding,
            sides(None, Some(16.0), None, Some(8.0))
        )])
    );
}

#[test]
fn folding_reads_window_theme_and_place() {
    let responsive = classes("p-2 md:p-4 lg:p-6");
    for (width, padding) in [(500.0, 8.0), (800.0, 16.0), (1100.0, 24.0)] {
        let folded = fold_variants(&responsive, &LIGHT_THEME, &context(width));
        assert_eq!(
            folded.style,
            Style::from_entries_typed(vec![(StyleKey::Padding, num(padding))])
        );
        assert!(folded.used_viewport && !folded.used_position);
    }
    let themed = classes("bg-white dark:bg-black");
    assert_eq!(
        fold_variants(&themed, &LIGHT_THEME, &context(800.0))
            .style
            .get(StyleKey::Background),
        Some(&hex("#ffffff"))
    );
    let dark = fold_variants(&themed, &DARK_THEME, &context(800.0));
    assert_eq!(
        dark.style,
        Style::from_entries_typed(vec![(StyleKey::Background, hex("#000000"))])
    );
    let placed = classes("p-2 first:pt-0");
    let first = VariantContext {
        position: Some(Position { index: 0, count: 3 }),
        ..context(800.0)
    };
    let folded = fold_variants(&placed, &LIGHT_THEME, &first);
    assert_eq!(
        folded.style.get(StyleKey::Padding),
        Some(&sides(Some(0.0), Some(8.0), Some(8.0), Some(8.0)))
    );
    assert!(folded.used_position);
    let plain = classes("p-2");
    assert!(Style::ptr_eq(
        &fold_variants(&plain, &LIGHT_THEME, &first).style,
        &plain
    ));
}

#[test]
fn viewport_units_become_px() {
    let style = Style::from_entries_typed(vec![
        (StyleKey::Width, StyleValue::Length(50.0, Unit::Vw)),
        (
            StyleKey::Height,
            StyleValue::calc(crate::Calc::Sum(crate::CalcSum {
                px: -20.0,
                vh: 100.0,
                ..Default::default()
            })),
        ),
        (
            StyleKey::MaxWidth,
            StyleValue::calc(crate::Calc::Sum(crate::CalcSum {
                percent: 50.0,
                vw: 10.0,
                ..Default::default()
            })),
        ),
    ]);
    let folded = fold_variants(&style, &LIGHT_THEME, &context(1000.0));
    assert!(folded.used_viewport);
    assert_eq!(folded.style.get(StyleKey::Width), Some(&num(500.0)));
    assert_eq!(folded.style.get(StyleKey::Height), Some(&num(580.0)));
    assert_eq!(
        folded.style.get(StyleKey::MaxWidth),
        Some(&StyleValue::calc(crate::Calc::Sum(crate::CalcSum {
            px: 100.0,
            percent: 50.0,
            ..Default::default()
        })))
    );
}

#[test]
fn filters_combine_across_variants() {
    let style = classes("blur-sm hover:grayscale");
    let step = |name: &str, amount: f64| {
        StyleValue::object([(
            if name == "blur" { "blur" } else { "grayscale" },
            num(amount),
        )])
    };
    assert_eq!(style.get(StyleKey::Filter), Some(&step("blur", 8.0)));
    let hover = nested(&style, StyleKey::Hover);
    assert_eq!(
        hover.get(StyleKey::Filter),
        Some(&StyleValue::List(List::new(vec![
            step("blur", 8.0),
            step("grayscale", 1.0)
        ])))
    );
}
