//! Parity with the TypeScript this crate ports: parity/reference.ts runs each case's input through
//! packages/svelte/src/css.ts, packages/core/src/theme.ts, tailwind.ts and reconciler/variants.ts
//! under `bun`, and this test compares the Rust result with it. Every case matches, or is listed in
//! `KNOWN` with the reason; a listed case that matches again fails the test too, so the list stays
//! exact. Without `bun` on the PATH the test says so and passes.
#![allow(
    clippy::print_stderr,
    reason = "the test reports its counts and a skip"
)]
use serde_json::{Map, Value, json};
use std::process::Command;
use tarve_style::classes::{Position, VariantContext, classes, fold_variants};
use tarve_style::css::{CssContext, parse_style_lenient_in};
use tarve_style::theme::{
    DARK_THEME, LIGHT_THEME, accepts_style, accepts_style_value, resolve_theme_style,
};
use tarve_style::{Rgba, Style};

const CALC: &str = "Chrome keeps calc()/min()/max()/clamp() with a percentage as math the box resolves \
    (StyleValue::Calc, also inside grid tracks and `flex`); the TS reconciler approximates it (the px part of an offset \
    into a margin, clamp() into min/max sizes) or drops the declaration: the Chrome cases of commit 77daa4da";
const ANIMATION: &str = "a CSS `animation` shorthand is text, which Rust keeps (`host::css_animation` reads it); TS \
    theme.ts `resolveThemeStyle` spreads the text as an animation object, into one key per character";
const RANGE: &str = "Chrome clamps a math result to the property's range: `max-height: round(down, -2.5px, 1px)` is 0, \
    TS keeps -3";
const CHROME_TAKES: &str = "Chrome takes rotate() and scale(0) in a transform and em lengths in a transform or shadow, \
    which Rust holds; theme.ts `parseTransform` takes translate()/scale() in px, % and rem only and `parseBoxShadow` px and \
    rem. An empty transform is no declaration in Chrome, the identity in TS";
const COLOR: &str = "Chrome; TypeScript's change is pending";

/// Cases where the Rust port differs from the TypeScript on purpose, with the reason: exact ids, or
/// a prefix ending in `*`. The first entry that matches a case is the one it counts for.
const KNOWN: &[(&str, &str)] = &[
    ("values:animation-shorthand-over", ANIMATION),
    ("values:math-functions", RANGE),
    (
        "values:invalid-mixed-over",
        "calc() with a percentage kept where Chrome takes it (gap, row-gap, text-indent, line-height, background-size)",
    ),
    ("values:clamp-width", CALC),
    ("values:min-width-cap", CALC),
    ("values:max-height-floor", CALC),
    ("values:offset-calc", CALC),
    ("values:menu-offset-over", CALC),
    ("values:menu-margin-over", CALC),
    ("values:menu-inset-over", CALC),
    ("values:grid-min-track", CALC),
    ("values:grid-calc-track", CALC),
    ("values:grid-max-track-over", CALC),
    ("values:mixed-sizes-over", CALC),
    ("values:flex-calc-over", CALC),
    ("values:gap-calc", CALC),
    ("parity:calc-*", CALC),
    ("parity:place-items-centres-a-grid-item:#l", CALC),
    ("parity:absolute-percentage-and-calc-offsets:#a", CALC),
    (
        "parity:state-hover-changes-the-size-spacing-and-siblings:#a:hover",
        CALC,
    ),
    ("parity:state-hover-opens-a-menu:#l", CALC),
    ("parity:player-seek-bar-with-tooltip:.slider-tooltip", CALC),
    ("accepts:transform=", CHROME_TAKES),
    ("accepts:transform=scale(0)", CHROME_TAKES),
    ("accepts:transform=rotate(45deg)", CHROME_TAKES),
    ("accepts:transform=translateX(2em)", CHROME_TAKES),
    ("accepts:boxShadow=0 1em 2px red", CHROME_TAKES),
    ("accepts:color=rgb(1 2, 3)", COLOR),
    ("accepts:color=rgb(none 2 3)", COLOR),
    ("accepts:color=hsl(120, 50, 50)", COLOR),
    ("accepts:color=rgb(calc(50%) 0 0)", COLOR),
    ("accepts:color=/**/red", COLOR),
    ("accepts:color=rgb(1 2 3", COLOR),
    ("accepts:color=color-mix(red, blue)", COLOR),
    ("accepts:color=color-mix(in srgb, red 0%, blue 0%)", COLOR),
    ("accepts:color=InactiveCaptionText", COLOR),
];

fn listed(id: &str) -> Option<usize> {
    KNOWN
        .iter()
        .position(|(pattern, _)| match pattern.strip_suffix('*') {
            Some(prefix) => id.starts_with(prefix),
            None => id == *pattern,
        })
}

fn number(value: &Value, name: &str) -> f64 {
    value
        .get(name)
        .and_then(Value::as_f64)
        .unwrap_or_else(|| panic!("no `{name}` in {value}"))
}

fn rust_result(case: &Value) -> Result<Value, String> {
    let kind = case["kind"].as_str().unwrap_or_default();
    match kind {
        "css" => {
            let at = &case["context"];
            let context = CssContext {
                width: number(at, "width"),
                height: number(at, "height"),
                font_size: number(at, "fontSize"),
                box_size: at
                    .get("box")
                    .map(|size| (number(size, "width"), number(size, "height"))),
                ..CssContext::default()
            };
            let (style, _) =
                parse_style_lenient_in(case["css"].as_str().unwrap_or_default(), &context);
            let window = VariantContext {
                viewport_width: context.width,
                viewport_height: context.height,
                ..VariantContext::default()
            };
            let folded = fold_variants(&style, &LIGHT_THEME, &window).style;
            Ok(resolve_theme_style(&folded, &LIGHT_THEME).to_json())
        }
        "theme" => {
            let style = Style::from_json(&case["style"]).map_err(|error| error.to_string())?;
            Ok(resolve_theme_style(&style, &LIGHT_THEME).to_json())
        }
        "classes" => Ok(resolve_theme_style(
            &classes(case["classes"].as_str().unwrap_or_default()),
            &LIGHT_THEME,
        )
        .to_json()),
        "fold" => {
            let fold = &case["fold"];
            let theme = if fold["dark"].as_bool() == Some(true) {
                &DARK_THEME
            } else {
                &LIGHT_THEME
            };
            let context = VariantContext {
                position: fold.get("position").map(|position| Position {
                    index: number(position, "index") as usize,
                    count: number(position, "count") as usize,
                }),
                viewport_width: number(fold, "width"),
                viewport_height: number(fold, "height"),
                rtl: fold["rtl"].as_bool() == Some(true),
                ..VariantContext::default()
            };
            let folded = fold_variants(
                &classes(case["classes"].as_str().unwrap_or_default()),
                theme,
                &context,
            )
            .style;
            Ok(resolve_theme_style(&folded, theme).to_json())
        }
        "accepts" => Ok(Value::Bool(accepts_style_value(
            case["key"].as_str().unwrap_or_default(),
            case["value"].as_str().unwrap_or_default(),
        ))),
        "supports" => Ok(Value::Bool(
            Style::from_json(&case["style"]).is_ok_and(|style| accepts_style(&style)),
        )),
        other => Err(format!("unknown case kind `{other}`")),
    }
}

fn without_nulls(object: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut entries: Vec<_> = object
        .iter()
        .filter(|(_, value)| !value.is_null())
        .collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
}

/// Equal as the native tree reads them: numbers to 1e-6 (relative past 1), colours by their
/// channels (`#fff` is `#ffffffff`), object keys in any order, `null` entries absent.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (
                x.as_f64().unwrap_or(f64::NAN),
                y.as_f64().unwrap_or(f64::NAN),
            );
            (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0)
        }
        (Value::String(x), Value::String(y)) => {
            x == y
                || matches!((Rgba::from_hex(&x.to_ascii_lowercase()), Rgba::from_hex(&y.to_ascii_lowercase())), (Some(x), Some(y)) if x == y)
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            let (x, y) = (without_nulls(x), without_nulls(y));
            x.len() == y.len()
                && x.iter()
                    .zip(&y)
                    .all(|((kx, vx), (ky, vy))| kx == ky && same(vx, vy))
        }
        _ => a == b,
    }
}

#[test]
fn matches_the_typescript_reference() {
    let root = env!("CARGO_MANIFEST_DIR");
    let output = match Command::new("bun")
        .arg("parity/reference.ts")
        .current_dir(root)
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("parity: skipped, `bun` is not on the PATH");
            return;
        }
        Err(error) => panic!("parity: running bun: {error}"),
    };
    assert!(
        output.status.success(),
        "parity/reference.ts failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cases: Vec<Value> =
        serde_json::from_slice(&output.stdout).expect("reference output is JSON");
    let mut counts: std::collections::BTreeMap<String, (usize, usize)> =
        std::collections::BTreeMap::new();
    let mut unexpected = Vec::new();
    let mut hits = vec![0usize; KNOWN.len()];
    for case in &cases {
        let id = case["id"].as_str().unwrap_or_default();
        let kind = case["kind"].as_str().unwrap_or_default().to_owned();
        let expected = match case.get("error") {
            Some(error) => Err(error.as_str().unwrap_or_default().to_owned()),
            None => Ok(case.get("expected").cloned().unwrap_or_else(|| json!({}))),
        };
        let actual = rust_result(case);
        let matches = match (&expected, &actual) {
            (Ok(expected), Ok(actual)) => same(expected, actual),
            (Err(_), Err(_)) => true,
            _ => false,
        };
        let count = counts.entry(kind).or_default();
        count.0 += 1;
        if matches {
            count.1 += 1;
        }
        match (matches, listed(id)) {
            (true, _) => {}
            (false, Some(index)) => hits[index] += 1,
            (false, None) => unexpected.push(format!(
                "{id}\n  input:    {}\n  expected: {}\n  actual:   {}",
                ["css", "style", "classes"]
                    .iter()
                    .find_map(|name| case.get(*name))
                    .map_or_else(String::new, Value::to_string),
                match &expected {
                    Ok(value) => value.to_string(),
                    Err(error) => format!("error: {error}"),
                },
                match &actual {
                    Ok(value) => value.to_string(),
                    Err(error) => format!("error: {error}"),
                },
            )),
        }
    }
    for (kind, (total, matched)) in &counts {
        eprintln!("parity: {kind}: {matched}/{total} match");
    }
    for (reason, name) in [
        (CALC, "calc kept"),
        (ANIMATION, "animation"),
        (RANGE, "math range"),
        (CHROME_TAKES, "Chrome takes"),
    ] {
        let listed: usize = KNOWN
            .iter()
            .zip(&hits)
            .filter(|((_, why), _)| *why == reason)
            .map(|(_, hits)| hits)
            .sum();
        eprintln!("parity: listed, {name}: {listed}");
    }
    let stale: Vec<&str> = KNOWN
        .iter()
        .zip(&hits)
        .filter(|(_, hits)| **hits == 0)
        .map(|((id, _), _)| *id)
        .collect();
    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "{} unlisted mismatches:\n{}\n\nlisted cases that no longer differ: {stale:?}",
        unexpected.len(),
        unexpected.join("\n"),
    );
}
