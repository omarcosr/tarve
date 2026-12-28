use super::*;

/// An `Enum` style key's value: absent, or a string the schema lists for it. `place` names the
/// state style it sits in (`hover`, …) for the error.
pub(super) fn validate_enum(
    key: StyleKey,
    value: Option<View<'_>>,
    id: &str,
    place: Option<&str>,
) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    let name = key.name();
    let place = place
        .map(|place| format!(" in {place}"))
        .unwrap_or_default();
    // A keyword is one of the key's strings already.
    if matches!(value.value(), Some(StyleValue::Keyword(_))) {
        return Ok(());
    }
    let Some(value) = value.text() else {
        return Err(format!("{name} must be a string{place} on {id}"));
    };
    if !key.accepts(&value) {
        return Err(format!("Invalid {name}{place} on {id}: {value}"));
    }
    Ok(())
}

/// `textDecoration` in the style and in its `hover`, `focus`, `focusVisible`, `active` and
/// `disabled` states.
pub(super) fn validate_text_decoration(node: &Node) -> Result<(), String> {
    let key = StyleKey::TextDecoration;
    validate_enum(key, node.style.field_of(key), &node.id, Some("style"))?;
    for state in [
        StyleKey::Hover,
        StyleKey::Focus,
        StyleKey::FocusVisible,
        StyleKey::Active,
        StyleKey::Disabled,
    ] {
        if let Some(style) = node.style.field_of(state) {
            validate_enum(key, style.field(key.name()), &node.id, Some(state.name()))?;
        }
    }
    Ok(())
}

/// One `positionTryFallbacks` option: mirror across the containing block on
/// the block (vertical) and/or inline (horizontal) axis, as CSS `flip-block`
/// and `flip-inline`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PositionTry {
    pub block: bool,
    pub inline: bool,
}

/// Parses CSS `position-try-fallbacks`: `none` or a comma-separated list of
/// options, each a space-separated set of `flip-block` / `flip-inline`.
pub(crate) fn position_try_fallbacks(value: View<'_>) -> Result<Vec<PositionTry>, String> {
    let Some(value) = value.as_str() else {
        return Err("positionTryFallbacks must be a string".into());
    };
    let value = value.trim();
    if value == "none" {
        return Ok(Vec::new());
    }
    value
        .split(',')
        .map(|option| {
            let mut tactic = PositionTry {
                block: false,
                inline: false,
            };
            let mut tokens = 0;
            for token in option.split_whitespace() {
                let flag = match token {
                    "flip-block" => &mut tactic.block,
                    "flip-inline" => &mut tactic.inline,
                    _ => return Err(format!("Unsupported positionTryFallbacks option: {token}")),
                };
                if *flag {
                    return Err(format!("Repeated positionTryFallbacks option: {token}"));
                }
                *flag = true;
                tokens += 1;
            }
            if tokens == 0 {
                return Err("Empty positionTryFallbacks option".into());
            }
            Ok(tactic)
        })
        .collect()
}

pub(super) fn validate_position_try(node: &Node) -> Result<(), String> {
    match node.style.field_of(StyleKey::PositionTryFallbacks) {
        Some(value) => position_try_fallbacks(value)
            .map(drop)
            .map_err(|error| format!("{error} on {}", node.id)),
        None => Ok(()),
    }
}

/// A node's `transition` (skipped where the style is known to pass, `style_known`) and its
/// `motionFrom`.
pub(super) fn validate_motion(node: &Node, style_known: bool) -> Result<(), String> {
    if !style_known && let Some(value) = node.style.field_of(StyleKey::Transition) {
        let Some(transitions) = value.entries() else {
            return Err(format!("transition must be an object on {}", node.id));
        };
        for (property, value) in transitions {
            // `layout`: how a node with `layout` moves to a new box.
            if !matches!(property, "all" | "layout") && !MOTION_PROPERTIES.contains(&property) {
                return Err(format!(
                    "Unsupported transition property on {}: {property}",
                    node.id
                ));
            }
            let Some(config) = value.entries() else {
                return Err(format!(
                    "transition.{property} must be an object on {}",
                    node.id
                ));
            };
            for (key, _) in config {
                if !matches!(key, "duration" | "delay" | "easing") {
                    return Err(format!(
                        "Unsupported transition option on {}: {property}.{key}",
                        node.id
                    ));
                }
            }
            for key in ["duration", "delay"] {
                if let Some(value) = value.field(key) {
                    let Some(value) = value.as_f64().filter(|value| value.is_finite()) else {
                        return Err(format!(
                            "transition.{property}.{key} must be a finite number on {}",
                            node.id
                        ));
                    };
                    if !(0.0..=600_000.0).contains(&value) {
                        return Err(format!(
                            "transition.{property}.{key} must be between 0 and 600000 on {}",
                            node.id
                        ));
                    }
                }
            }
            if let Some(easing) = value.field("easing")
                && let Err(error) = crate::tree::validate_easing(easing)
            {
                return Err(format!(
                    "Unsupported transition easing on {}: {error}",
                    node.id
                ));
            }
        }
    }

    if let Some(from) = &node.extra().motion_from {
        from.validate(&node.id)?;
    }
    Ok(())
}

pub(super) const MAX_BOX_SHADOWS: usize = 8;

pub(super) fn valid_box_shadow(value: View<'_>) -> bool {
    let one = |shadow: View<'_>| {
        shadow.is_object()
            && shadow.field("color").is_some_and(View::is_string)
            && ["x", "y", "spread"].iter().all(|key| {
                shadow
                    .field(key)
                    .is_none_or(|value| value.as_f64().is_some_and(f64::is_finite))
            })
            && shadow.field("blur").is_none_or(|value| {
                value
                    .as_f64()
                    .is_some_and(|blur| blur.is_finite() && blur >= 0.0)
            })
            && shadow
                .field("inset")
                .is_none_or(|inset| inset.as_bool().is_some())
            && shadow.entries().is_some_and(|mut keys| {
                keys.all(|(key, _)| {
                    matches!(key, "x" | "y" | "blur" | "spread" | "color" | "inset")
                })
            })
    };
    match value.as_array() {
        Some(items) => items.len() <= MAX_BOX_SHADOWS && items.into_iter().all(one),
        None => one(value),
    }
}
