use super::*;

/// `property` as a motion vector were the node's style to set it to `value`
/// (a transform object merges over the node's own, keeping its origin).
pub(super) fn motion_value_with(node: &Node, property: &str, value: View<'_>) -> Option<Vec<f32>> {
    let key = StyleKey::from_name(property)?;
    let own = node.style.at(key);
    if key == StyleKey::Transform && value.is_object() && own.is_object() {
        return Some(transform_vector_with(|name| match value.field(name) {
            Some(over) => over.as_f64(),
            None => own.field(name)?.as_f64(),
        }));
    }
    // A keyframe's values are an `animation` object's fields: typed values.
    let View::Value(value, _) = value else {
        return None;
    };
    let mut node = node.clone();
    node.style.set_typed(key, value.clone());
    motion_value(&node, property, VisualState::default())
}

/// `style.animation`: CSS `@keyframes` with a `from` and a `to` (the style's own value
/// where `to` leaves a property out), run `iterations` times (`"infinite"`: for ever),
/// every other run backwards with `direction: "alternate"`. A changed animation starts
/// over; an unchanged one keeps running through updates; none stops it.
pub(super) fn animation_tracks(
    node: &Node,
    previous: Option<&Entry>,
    now_ms: f64,
    motions: &mut HashMap<String, MotionTrack>,
) {
    let animation = node
        .style
        .field_of(StyleKey::Animation)
        .filter(|value| value.is_object());
    let before = previous.and_then(|entry| entry.node.style.get(StyleKey::Animation));
    motions.retain(|_, track| track.repeat.is_none());
    let Some(animation) = animation else {
        return;
    };
    if let Some(previous) = previous.filter(|_| before == animation.value()) {
        for (property, track) in previous.motions().into_iter().flatten() {
            if track.repeat.is_some() {
                motions.insert(property.clone(), track.clone());
            }
        }
        return;
    }
    let Some(from) = animation.get("from").entries() else {
        return;
    };
    let to = Some(animation.get("to")).filter(|to| to.is_object());
    let Some(timing) = run_timing(animation, 1000.0, false) else {
        return;
    };
    let iterations = match animation.field("iterations") {
        Some(value) if value.is_str("infinite") => f64::INFINITY,
        Some(value) => value.as_f64().filter(|n| *n > 0.0).unwrap_or(1.0),
        None => 1.0,
    };
    let alternate = animation.get("direction").is_str("alternate");
    for (property, start) in from {
        if !MOTION_PROPERTIES.contains(&property) {
            continue;
        }
        let Some(start) = motion_value_with(node, property, start) else {
            continue;
        };
        let end = match to.and_then(|to| to.field(property)) {
            Some(end) => motion_value_with(node, property, end),
            None => {
                motion_value(node, property, VisualState::default()).or_else(|| match property {
                    "opacity" => Some(vec![1.0]),
                    "radius" => Some(vec![0.0; 4]),
                    _ => None,
                })
            }
        };
        let Some(end) = end else {
            continue;
        };
        // A spring's run lasts until it comes to rest from `start`.
        if let Some(mut track) = MotionTrack::new(property, start, end, now_ms, timing, false) {
            track.repeat = Some((iterations, alternate));
            motions.insert(property.to_string(), track);
        }
    }
}
