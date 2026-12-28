use super::*;
use crate::css::parse_style;
use crate::style;

fn css(source: &str) -> Style {
    parse_style(source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn str(value: Option<&StyleValue>) -> Option<&str> {
    value.and_then(StyleValue::as_str)
}

#[test]
fn markup_refuses_what_no_rust_step_resolves() {
    for key in [
        HostKey::Inline,
        HostKey::ObjectFit,
        HostKey::OverflowX,
        HostKey::OverflowY,
        HostKey::Appearance,
        HostKey::AccentColor,
        HostKey::TrackColor,
        HostKey::WritingMode,
    ] {
        assert_eq!(key.markup_refusal(), None, "{key:?}");
    }
    assert!(
        HostKey::BackgroundImage
            .markup_refusal()
            .is_some_and(|why| why.contains("<Image"))
    );
    let refused = |source: &str| markup_refusal(&css(source)).map(|(name, _)| name);
    assert_eq!(
        refused("background-image: url(a.png)"),
        Some("backgroundImage")
    );
    assert_eq!(refused("animation-name: spin"), Some("animationName"));
    assert_eq!(refused("animation: spin 1s"), Some("animation"));
    assert_eq!(
        refused("position: static; top: 4px; object-fit: cover; overflow-x: auto"),
        None
    );
    let hover = Style::new().with(
        StyleKey::Hover,
        Style::new().with_host(HostKey::Content, "\"x\""),
    );
    assert_eq!(
        markup_refusal(&hover).map(|(name, _)| name),
        Some("content")
    );
}

#[test]
fn host_keys_sit_beside_the_schema_keys() {
    let mut style = Style::new()
        .with(StyleKey::Padding, 4)
        .with_host(HostKey::Content, "\"a\"");
    style.set_host(HostKey::Inline, true);
    assert_eq!(style.get(StyleKey::Padding), Some(&StyleValue::Number(4.0)));
    assert_eq!(str(style.get_host(HostKey::Content)), Some("\"a\""));
    assert_eq!(
        style.get_host(HostKey::Inline),
        Some(&StyleValue::Bool(true))
    );
    assert_eq!(style.iter().count(), 1);
    assert_eq!(
        style.host_iter().map(|(key, _)| key).collect::<Vec<_>>(),
        [HostKey::Inline, HostKey::Content]
    );
    assert_eq!(style.len(), 3);
    // Every schema key keeps its slot under host keys.
    let mut full = Style::new();
    for key in StyleKey::all() {
        full.set(key, StyleValue::Number(key as usize as f64));
    }
    for key in HostKey::ALL {
        full.set_host(key, StyleValue::Number(-(key as usize as f64)));
    }
    for key in StyleKey::all() {
        assert_eq!(
            full.get(key),
            Some(&StyleValue::Number(key as usize as f64))
        );
    }
    for key in HostKey::ALL {
        assert_eq!(
            full.get_host(key),
            Some(&StyleValue::Number(-(key as usize as f64)))
        );
        assert_eq!(HostKey::from_name(key.name()), Some(key));
    }
    let native = full.without_host();
    assert!(!native.has_host());
    assert_eq!(native.len(), crate::STYLE_KEY_COUNT);
    assert!(Style::ptr_eq(&native.without_host(), &native));
    assert_eq!(
        style.remove_host(HostKey::Inline),
        Some(StyleValue::Bool(true))
    );
    assert!(!style.contains_host(HostKey::Inline));
}

#[test]
fn merge_overlay_and_equality_take_host_keys() {
    let base = Style::new()
        .with(StyleKey::Width, 10)
        .with_host(HostKey::ObjectFit, "cover");
    let over = Style::new()
        .with_host(HostKey::ObjectFit, "contain")
        .with_host(HostKey::OverflowX, "auto");
    let merged = base.merge(&over);
    assert_eq!(str(merged.get_host(HostKey::ObjectFit)), Some("contain"));
    assert_eq!(str(merged.get_host(HostKey::OverflowX)), Some("auto"));
    assert_eq!(merged.get(StyleKey::Width), Some(&StyleValue::Number(10.0)));
    assert_eq!(base.overlay(&over), merged);
    assert_ne!(base, base.without_host());
    let nested = Style::new().with(StyleKey::Hover, base);
    assert!(
        !nested
            .without_host()
            .get(StyleKey::Hover)
            .and_then(StyleValue::as_style)
            .is_some_and(Style::has_host)
    );
}

#[test]
fn style_macro_takes_host_keys() {
    let made = style! { padding: 2, inline: "block", overflowY: "scroll" };
    assert_eq!(str(made.get_host(HostKey::Inline)), Some("block"));
    assert_eq!(str(made.get_host(HostKey::OverflowY)), Some("scroll"));
    assert_eq!(
        AnyKey::lookup("objectFit"),
        Some(AnyKey::Host(HostKey::ObjectFit))
    );
    assert_eq!(
        AnyKey::lookup("padding"),
        Some(AnyKey::Style(StyleKey::Padding))
    );
}

#[test]
fn a_div_scrolls_or_collapses_its_overflow() {
    let (axis, style) = div_overflow(&style! { overflow: "auto", display: "flex", padding: 4 });
    assert_eq!(axis, Some(ScrollAxis::Vertical));
    assert!(!style.contains(StyleKey::Overflow));
    assert_eq!(
        style
            .get(StyleKey::Direction)
            .and_then(|value| value.keyword(StyleKey::Direction)),
        Some("row")
    );
    let (axis, _) = div_overflow(&style! { overflowX: "auto" });
    assert_eq!(axis, Some(ScrollAxis::Horizontal));
    let (axis, _) = div_overflow(&style! { overflow: "scroll", overflowX: "scroll" });
    assert_eq!(axis, Some(ScrollAxis::Both));
    let (axis, style) = div_overflow(&style! { overflowX: "hidden", width: 3 });
    assert_eq!(axis, None);
    assert_eq!(style, style! { width: 3, overflow: "hidden" });
    let (_, style) = div_overflow(&style! { overflowY: "visible", overflow: "visible" });
    assert_eq!(style, style! { overflow: "visible" });
    let plain = style! { overflow: "clip" };
    assert!(Style::ptr_eq(&div_overflow(&plain).1, &plain));
}

#[test]
fn a_block_scrolls_in_a_div_of_its_box() {
    let style = style! { overflow: "auto", padding: 8, fontSize: 20, transition: "all", margin: 4, hover: { foreground: "#ff0000" }, md: { gap: 2, width: 9 } };
    let BlockOverflow::Scroll { outer, content } = block_overflow(&style) else {
        panic!("scrolls")
    };
    assert_eq!(outer.get(StyleKey::Padding), Some(&StyleValue::Number(8.0)));
    assert_eq!(
        content.get(StyleKey::Padding),
        Some(&StyleValue::Number(0.0))
    );
    assert!(content.contains(StyleKey::FontSize) && !outer.contains(StyleKey::FontSize));
    assert!(content.contains(StyleKey::Transition) && outer.contains(StyleKey::Transition));
    assert!(
        outer.contains(StyleKey::Overflow)
            && outer.contains(StyleKey::Margin)
            && outer.contains(StyleKey::Hover)
    );
    assert_eq!(
        outer.get(StyleKey::Md).and_then(StyleValue::as_style),
        Some(&style! { width: 9 })
    );
    assert_eq!(
        content.get(StyleKey::Md).and_then(StyleValue::as_style),
        Some(&style! { gap: 2 })
    );
    assert_eq!(
        block_overflow(&style! { overflowX: "clip", overflow: "visible" }),
        BlockOverflow::Style(style! { overflow: "hidden" })
    );
}

#[test]
fn an_inline_box_takes_its_place_on_the_line() {
    let style = style! { inline: "block", width: 40 };
    let block = InlineParent {
        text_align: Some("center"),
        ..InlineParent::default()
    };
    assert_eq!(
        inline_level(&style, Some(&block)),
        style! { width: 40, alignSelf: "center" }
    );
    let rtl = InlineParent {
        text_align: Some("left"),
        rtl: true,
        ..InlineParent::default()
    };
    assert_eq!(
        inline_level(&style, Some(&rtl)),
        style! { width: 40, alignSelf: "end" }
    );
    let row = InlineParent {
        display: Some("flex"),
        ..InlineParent::default()
    };
    assert_eq!(inline_level(&style, Some(&row)), style! { width: 40 });
    assert_eq!(inline_level(&style, None), style! { width: 40 });
}

#[test]
fn generated_content_reads_strings_escapes_and_attributes() {
    let attribute = |name: &str| (name == "data-tip").then(|| "hi".to_owned());
    assert_eq!(
        content_text(r#""a\26 b" attr(data-tip) 'c\'d'"#, attribute).as_deref(),
        Some("a&bhic'd")
    );
    assert_eq!(content_text("\"\"", attribute).as_deref(), Some(""));
    assert_eq!(content_text("none", attribute), None);
}

#[test]
fn a_background_url_is_an_image_under_the_children() {
    let style = css(
        "background-image: url('a.png'), linear-gradient(red, blue); background-size: 100% 100%; border-radius: 4px",
    );
    let (rest, layer) = background_image(&style);
    let layer = layer.expect("an image layer");
    assert_eq!((layer.url.as_str(), layer.fit), ("a.png", "fill"));
    assert_eq!(
        layer.style.get(StyleKey::Radius),
        Some(&StyleValue::Number(4.0))
    );
    assert!(!rest.has_host());
    assert!(rest.contains(StyleKey::Background));
    assert_eq!(
        rest.get(StyleKey::Position)
            .and_then(|value| value.keyword(StyleKey::Position)),
        Some("relative")
    );
    let (rest, layer) = background_image(&css("background: url(b.png) center / contain"));
    assert_eq!(layer.map(|layer| layer.fit), Some("contain"));
    assert!(!rest.has_host());
}

#[test]
fn position_static_takes_its_offsets_away() {
    let style = css("position: static; top: 4px; margin: 2px");
    assert_eq!(settled(&style), style! { margin: 2 });
    let base = css("position: absolute; left: -9999px");
    let style = base.clone().with(StyleKey::Focus, css("position: static"));
    let out = settled(&style);
    assert_eq!(
        out.get(StyleKey::Focus).and_then(StyleValue::as_style),
        Some(&style! { position: "relative", left: "auto" })
    );
    assert!(Style::ptr_eq(&settled(&base), &base));
}

#[test]
fn a_css_animation_reads_its_shorthand_and_longhands() {
    let (rest, animation) = css_animation(&css(
        "animation: spin 1.5s 200ms infinite alternate both ease-in; opacity: 1",
    ));
    let animation = animation.expect("an animation");
    assert_eq!(animation.name, "spin");
    assert_eq!(
        (animation.duration, animation.delay, animation.iterations),
        (1500.0, 200.0, f64::INFINITY)
    );
    assert_eq!(
        (
            animation.direction.as_str(),
            animation.fill.as_str(),
            animation.easing.as_str()
        ),
        ("alternate", "both", "ease-in")
    );
    assert_eq!(rest, style! { opacity: 1 });
    let (_, animation) = css_animation(&css(
        "animation-name: fade, spin; animation-duration: 2s; animation-timing-function: cubic-bezier(0, 0, 1, 1)",
    ));
    let animation = animation.expect("an animation");
    assert_eq!(
        (
            animation.name.as_str(),
            animation.duration,
            animation.easing.as_str()
        ),
        ("fade", 2000.0, "cubic-bezier(0, 0, 1, 1)")
    );
    assert_eq!(css_animation(&css("animation: none")).1, None);
    let frames = [Keyframe {
        offset: 1.0,
        declarations: vec![("transform".into(), "translateX(100%)".into())],
    }];
    let declared = |name: &str| (name == "transform").then(|| "translateX(-100%)".to_owned());
    let out = animation_frames(&frames, declared);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].offset, 0.0);
    assert_eq!(
        out[0].declarations,
        [("transform".to_owned(), "translateX(-100%)".to_owned())]
    );
}

#[test]
fn css_declarations_write_host_keys() {
    let style = css(
        "display: inline-flex; content: \"\\201C\"; overflow: hidden auto; object-fit: scale-down; writing-mode: vertical-lr",
    );
    assert_eq!(
        style
            .get(StyleKey::Display)
            .and_then(|value| value.keyword(StyleKey::Display)),
        Some("flex")
    );
    assert_eq!(
        style.get_host(HostKey::Inline),
        Some(&StyleValue::Bool(true))
    );
    assert_eq!(str(style.get_host(HostKey::Content)), Some("\"\\201C\""));
    assert_eq!(
        (
            str(style.get_host(HostKey::OverflowX)),
            str(style.get_host(HostKey::OverflowY))
        ),
        (Some("hidden"), Some("auto"))
    );
    assert!(!style.contains(StyleKey::Overflow));
    assert_eq!(str(style.get_host(HostKey::ObjectFit)), Some("scale-down"));
    assert_eq!(
        str(style.get_host(HostKey::WritingMode)),
        Some("vertical-lr")
    );
    let block = css("display: inline-block; overflow-x: scroll; overflow: overlay");
    assert_eq!(str(block.get_host(HostKey::Inline)), Some("block"));
    assert!(!block.contains(StyleKey::Display) && !block.contains_host(HostKey::OverflowX));
    assert_eq!(str(block.get(StyleKey::Overflow)), Some("auto"));
    assert!(!css("display: inline; display: block").contains_host(HostKey::Inline));
    assert!(parse_style("object-fit: squash").is_err());
    assert!(parse_style("overflow-x: sideways").is_err());
    assert!(parse_style("accent-color: notacolour").is_err());
    let longhands = css("animation-name: a; animation: spin 1s");
    assert!(!longhands.contains_host(HostKey::AnimationName));
    assert_eq!(str(longhands.get(StyleKey::Animation)), Some("spin 1s"));
}

#[test]
fn a_range_input_paints_its_accent_and_track() {
    let (style, vertical) = range_style(
        &style! { appearance: "none", trackColor: "#00ff00", writingMode: "vertical-lr", width: 4 },
    );
    assert!(vertical);
    assert_eq!(
        style.get(StyleKey::Foreground),
        Some(&StyleValue::Color(Rgba::TRANSPARENT))
    );
    assert_eq!(
        style.get(StyleKey::BorderColor),
        Some(&StyleValue::Color(Rgba::rgb(0, 255, 0)))
    );
    assert!(!style.has_host());
    let (style, vertical) = range_style(&style! { accentColor: "#ff0000" });
    assert!(!vertical);
    assert_eq!(
        style.get(StyleKey::Foreground),
        Some(&StyleValue::Color(Rgba::rgb(255, 0, 0)))
    );
    assert_eq!(
        image_fit(&style! { objectFit: "scale-down" }),
        Some("contain")
    );
}
