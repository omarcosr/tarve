//! Lottie JSON as velato reads it. velato draws no solid layers and rejects a file with a layer
//! type it does not know (text, camera…), so solids become the rectangle shape layers they are
//! and the other types null layers that still parent; slots (`sid` properties) take their
//! values, the app's overrides first. What is not drawn, or not drawn as the file says, is
//! reported as warnings.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value, json};
use velato::Composition;
use velato::model::{self, Content, Layer, LayerEffect, LayerReference, Repeater, Shape};

/// Deepest a frame's drawing may nest: a precomp layer in a precomp, or a layer with a matte
/// whose source has one, is a level. velato evaluates and draws them recursively on the
/// caller's stack. Of 516 real animations surveyed (README), the deepest nests 5.
pub(crate) const MAX_DEPTH: usize = 64;

/// Most a frame may draw: layers, masks, effects, paths and the paths each fill, stroke and
/// trim covers, a precomp's at each use and a repeater's at its largest copy count. Of 516
/// real animations surveyed (README), the most draws 3,583.
pub(crate) const MAX_WORK: u64 = 50_000;

pub(crate) struct Prepared {
    pub composition: Composition,
    /// `{ name, start, duration }` of each marker, in frames.
    pub markers: Vec<Value>,
    /// The slot ids the animation's properties use.
    pub slots: BTreeSet<String>,
    pub warnings: Vec<String>,
}

fn warn(warnings: &mut Vec<String>, warning: String) {
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
}

pub(crate) fn prepare(json: &[u8], overrides: &Map<String, Value>) -> Result<Prepared, String> {
    let mut root: Value = serde_json::from_slice(json)
        .map_err(|error| format!("the animation is not JSON: {error}"))?;
    let Some(object) = root.as_object_mut() else {
        return Err("the animation is not a JSON object".into());
    };
    let markers = object
        .get("markers")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(marker).collect())
        .unwrap_or_default();
    let mut warnings = Vec::new();
    if let Some(Value::Array(layers)) = object.get_mut("layers") {
        compatible_layers(layers, &mut warnings);
    }
    if let Some(Value::Array(assets)) = object.get_mut("assets") {
        for asset in assets {
            if let Some(Value::Array(layers)) = asset.get_mut("layers") {
                compatible_layers(layers, &mut warnings);
            }
        }
    }
    let mut values: Map<String, Value> = match object.remove("slots") {
        Some(Value::Object(slots)) => slots
            .into_iter()
            .filter_map(|(id, slot)| Some((id, slot.get("p")?.clone())))
            .collect(),
        _ => Map::new(),
    };
    let mut slots = BTreeSet::new();
    collect_slots(&root, &mut slots);
    for (id, value) in overrides {
        if !slots.contains(id) {
            return Err(format!("the animation has no slot {id:?}"));
        }
        values.insert(id.clone(), slot_property(id, value)?);
    }
    if !values.is_empty() {
        apply_slots(&mut root, &values);
    }
    let composition = Composition::from_json(root).map_err(|error| error.to_string())?;
    frame_cost(&composition)?;
    for layer in composition
        .layers
        .iter()
        .chain(composition.assets.values().flatten())
    {
        effect_warnings(layer, &mut warnings);
    }
    Ok(Prepared {
        composition,
        markers,
        slots,
        warnings,
    })
}

/// What drawing a frame of `composition` takes at most: `MAX_WORK` units and `MAX_DEPTH` levels,
/// or why it is refused.
pub(crate) fn frame_cost(composition: &Composition) -> Result<Cost, String> {
    let mut counter = Counter {
        assets: &composition.assets,
        precomps: HashMap::new(),
    };
    counter.layers(&composition.layers, 0)
}

/// A frame's drawing work and how many levels it nests below where it is counted.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Cost {
    pub work: u64,
    pub depth: usize,
}

struct Counter<'a> {
    assets: &'a HashMap<String, Vec<Layer>>,
    /// Each precomp counted, by asset id; `None` while its layers are counted.
    precomps: HashMap<&'a str, Option<Cost>>,
}

fn too_deep() -> String {
    format!("the animation nests precomps or mattes more than {MAX_DEPTH} levels deep")
}

fn too_much() -> String {
    format!(
        "a frame of the animation draws more than {MAX_WORK} layers, paths, fills and strokes (precomps counted at each use, repeaters at each copy)"
    )
}

fn add(work: u64, more: u64) -> Result<u64, String> {
    Some(work.saturating_add(more))
        .filter(|work| *work <= MAX_WORK)
        .ok_or_else(too_much)
}

impl<'a> Counter<'a> {
    /// `layers` at `level` levels down.
    fn layers(&mut self, layers: &'a [Layer], level: usize) -> Result<Cost, String> {
        if level > MAX_DEPTH {
            return Err(too_deep());
        }
        // A layer with a matte draws its source again in its own place; `None` while counted.
        let mut layer_costs: Vec<Option<Option<Cost>>> = vec![None; layers.len()];
        let mut total = Cost::default();
        for index in 0..layers.len() {
            let cost = self.layer(layers, index, level, &mut layer_costs)?;
            total.work = add(total.work, cost.work)?;
            total.depth = total.depth.max(cost.depth);
        }
        Ok(total)
    }

    fn layer(
        &mut self,
        layers: &'a [Layer],
        index: usize,
        level: usize,
        layer_costs: &mut [Option<Option<Cost>>],
    ) -> Result<Cost, String> {
        match layer_costs[index] {
            Some(Some(cost)) if level + cost.depth > MAX_DEPTH => return Err(too_deep()),
            Some(Some(cost)) => return Ok(cost),
            Some(None) => {
                return Err(format!(
                    "the mattes of layer {:?} form a cycle",
                    layers[index].name
                ));
            }
            None => {}
        }
        if level > MAX_DEPTH {
            return Err(too_deep());
        }
        layer_costs[index] = Some(None);
        let layer = &layers[index];
        let mut cost = Cost {
            work: add(1 + layer.masks.len() as u64, layer.effects.len() as u64)?,
            depth: 0,
        };
        match &layer.content {
            Content::None => {}
            Content::Image { .. } => cost.work = add(cost.work, 1)?,
            Content::Shape(shapes) => cost.work = add(cost.work, shape_work(shapes)?.1)?,
            Content::Instance { name, .. } => {
                let inner = self.precomp(name, level + 1)?;
                cost.work = add(cost.work, inner.work)?;
                cost.depth = inner.depth + 1;
            }
        }
        if let Some((_, LayerReference::Resolved(source))) = layer.matte
            && source < layers.len()
        {
            let matte = self.layer(layers, source, level + 1, layer_costs)?;
            cost.work = add(cost.work, matte.work)?;
            cost.depth = cost.depth.max(matte.depth + 1);
        }
        layer_costs[index] = Some(Some(cost));
        Ok(cost)
    }

    /// Precomp `name`'s layers at `level`; one velato does not find costs nothing here.
    fn precomp(&mut self, name: &'a str, level: usize) -> Result<Cost, String> {
        let cost = match self.precomps.get(name) {
            Some(Some(cost)) => *cost,
            Some(None) => return Err(format!("precomp {name:?} contains itself")),
            None => {
                let Some(layers) = self.assets.get(name) else {
                    return Ok(Cost::default());
                };
                self.precomps.insert(name, None);
                let cost = self.layers(layers, level)?;
                self.precomps.insert(name, Some(cost));
                cost
            }
        };
        if level + cost.depth > MAX_DEPTH {
            return Err(too_deep());
        }
        Ok(cost)
    }
}

/// The paths `shapes` add to their layer and the work drawing them takes: velato fills or
/// strokes every path before a fill or stroke in its group, and a repeater copies all of them.
fn shape_work(shapes: &[Shape]) -> Result<(u64, u64), String> {
    let (mut paths, mut work) = (0_u64, 0_u64);
    for shape in shapes {
        match shape {
            Shape::Group(children, _) => {
                let (inner_paths, inner_work) = shape_work(children)?;
                paths = paths.saturating_add(inner_paths);
                work = add(work, inner_work)?;
            }
            Shape::Geometry(_) => {
                paths = paths.saturating_add(1);
                work = add(work, 1)?;
            }
            Shape::Draw(_) | Shape::Trim(_) => work = add(work, paths.saturating_add(1))?,
            Shape::Repeater(repeater) => {
                let copies = most_copies(repeater).max(1);
                paths = paths.saturating_mul(copies);
                work = add(0, work.saturating_mul(copies))?;
            }
        }
    }
    Ok((paths, work))
}

/// The most copies a repeater makes at any frame. An animated count eases between keyframes
/// along a cubic curve, which stays within its control points: the keyframes' values and the
/// values its handles point at.
fn most_copies(repeater: &Repeater) -> u64 {
    let copies = match repeater {
        Repeater::Fixed(fixed) => return fixed.copies as u64,
        Repeater::Animated(animated) => &animated.copies,
    };
    let most = match copies {
        model::Value::Fixed(copies) => *copies,
        model::Value::Animated(animated) => {
            let values = &animated.values;
            let mut most = values.iter().copied().fold(0.0, f64::max);
            for (index, time) in animated.times.iter().enumerate() {
                let (Some(from), Some(to)) = (values.get(index), values.get(index + 1)) else {
                    continue;
                };
                if time.hold {
                    continue;
                }
                let out_y = time.out_tangent.map_or(0.0, |handle| handle.y);
                let in_y = time.in_tangent.map_or(1.0, |handle| handle.y);
                for y in [out_y, in_y] {
                    most = most.max(from + (to - from) * y);
                }
            }
            most
        }
    };
    // velato rounds the count; NaN and negative counts make no copies.
    most.ceil() as u64
}

fn marker(marker: &Value) -> Option<Value> {
    Some(json!({
        "name": marker.get("cm")?.as_str()?,
        "start": marker.get("tm")?.as_f64()?,
        "duration": marker.get("dr").and_then(Value::as_f64).unwrap_or(0.0),
    }))
}

fn layer_name(layer: &Value) -> String {
    format!(
        "{:?}",
        layer.get("nm").and_then(Value::as_str).unwrap_or("")
    )
}

fn compatible_layers(layers: &mut Vec<Value>, warnings: &mut Vec<String>) {
    layers.retain_mut(|layer| {
        let kind = layer.get("ty").and_then(Value::as_u64);
        let undrawn = match kind {
            // velato reports a missing type; precomps, images, nulls and shapes it draws.
            None | Some(0 | 2 | 3 | 4) => return true,
            Some(1) => {
                solid_to_shape(layer);
                return true;
            }
            // Audio, guide and data layers draw nothing in any player.
            Some(6 | 11 | 15) => None,
            Some(5) => Some("text"),
            Some(7) => Some("video placeholder"),
            Some(8) => Some("image sequence"),
            Some(9) => Some("video"),
            Some(10) => Some("image placeholder"),
            Some(12) => Some("adjustment"),
            Some(13) => Some("camera"),
            Some(14) => Some("light"),
            Some(_) => Some("unknown"),
        };
        if let Some(kind) = undrawn {
            warn(
                warnings,
                format!("{kind} layer {} is not drawn", layer_name(layer)),
            );
        }
        // A null layer still parents the layers under it; without a transform it cannot be one.
        if layer.get("ks").is_none() {
            return false;
        }
        layer["ty"] = 3.into();
        true
    });
    for layer in layers {
        let name = layer_name(layer);
        if layer
            .get("ao")
            .is_some_and(|ao| ao.as_u64() == Some(1) || ao.as_bool() == Some(true))
        {
            warn(
                warnings,
                format!("auto-orient of layer {name} is not applied"),
            );
        }
        if let Some(Value::Array(masks)) = layer.get("masksProperties")
            && !masks_are_clips(masks)
        {
            warn(
                warnings,
                format!("masks of layer {name} are drawn as the intersection of their paths"),
            );
        }
        if let Some(Value::Array(shapes)) = layer.get_mut("shapes") {
            compatible_shapes(shapes, &name, warnings);
        }
    }
}

/// Whether a scalar property is absent or `default` throughout (an animated one is not).
fn constant(property: Option<&Value>, default: f64) -> bool {
    let Some(property) = property else {
        return true;
    };
    let value = match property.get("k") {
        Some(Value::Array(list)) if list.len() == 1 => list.first(),
        other => other,
    };
    value.and_then(Value::as_f64) == Some(default)
}

/// velato clips a layer to each of its masks in turn, which draws an add or intersect mask
/// followed by intersect ones, opaque, not inverted and not expanded.
fn masks_are_clips(masks: &[Value]) -> bool {
    masks.iter().enumerate().all(|(index, mask)| {
        let mode = mask.get("mode").and_then(Value::as_str).unwrap_or("i");
        (mode == "i" || (index == 0 && mode == "a"))
            && mask.get("inv").and_then(Value::as_bool) != Some(true)
            && constant(mask.get("o"), 100.0)
            && constant(mask.get("x"), 0.0)
    })
}

/// A path's direction `d` is 3 reversed and any other value normal, as lottie-web reads it;
/// velato takes only 1 or 3, and After Effects exports write 2 as well. velato rejects a file with
/// a shape type it does not know (zig zag…), so those go, and what it leaves out of shapes
/// (dashes, gradients' opacity and highlight, path modifiers) is warned about.
fn compatible_shapes(shapes: &mut Vec<Value>, layer: &str, warnings: &mut Vec<String>) {
    shapes.retain_mut(|shape| {
        let kind = shape
            .get("ty")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        match kind.as_str() {
            "gr" => {
                if let Some(Value::Array(items)) = shape.get_mut("it") {
                    compatible_shapes(items, layer, warnings);
                }
            }
            "rc" | "el" | "sr" | "sh" => {
                if let Some(direction) = shape.get_mut("d")
                    && direction.as_u64() != Some(3)
                {
                    *direction = 1.into();
                }
            }
            "tr" | "fl" | "st" | "gf" | "gs" | "rp" | "tm" => {}
            // No style: nothing to draw in any player.
            "no" => return false,
            "rd" | "mm" | "zz" | "op" | "pb" | "tw" => {
                let modifier = match kind.as_str() {
                    "rd" => "rounded corners",
                    "mm" => "merge paths",
                    "zz" => "zig zag",
                    "op" => "offset path",
                    "pb" => "pucker and bloat",
                    _ => "twist",
                };
                warn(
                    warnings,
                    format!("{modifier} in layer {layer} is not applied"),
                );
                return kind != "zz";
            }
            _ => {
                warn(
                    warnings,
                    format!("shape {kind:?} in layer {layer} is not drawn"),
                );
                return false;
            }
        }
        if matches!(kind.as_str(), "st" | "gs")
            && shape
                .get("d")
                .and_then(Value::as_array)
                .is_some_and(|dashes| !dashes.is_empty())
        {
            warn(
                warnings,
                format!("dashes in layer {layer} are not drawn: the stroke is solid"),
            );
        }
        if matches!(kind.as_str(), "gf" | "gs") {
            if !constant(shape.get("o"), 100.0) {
                warn(
                    warnings,
                    format!("the opacity of a gradient in layer {layer} is not applied"),
                );
            }
            if shape.get("t").and_then(Value::as_u64) == Some(2) && !constant(shape.get("h"), 0.0) {
                warn(
                    warnings,
                    format!("the highlight of a radial gradient in layer {layer} is not drawn"),
                );
            }
        }
        true
    });
}

/// `#rrggbb` (or `#rrggbbaa`) as Lottie's 0–1 RGBA.
fn hex_color(text: &str) -> Option<[f64; 4]> {
    let digits = text.strip_prefix('#')?;
    if !(digits.len() == 6 || digits.len() == 8) || !digits.is_ascii() {
        return None;
    }
    let channel = |at: usize| {
        u8::from_str_radix(&digits[at..at + 2], 16)
            .ok()
            .map(|value| f64::from(value) / 255.0)
    };
    let alpha = if digits.len() == 8 { channel(6)? } else { 1.0 };
    Some([channel(0)?, channel(2)?, channel(4)?, alpha])
}

/// A solid layer is a `sw` × `sh` rectangle of colour `sc` at the layer's origin.
fn solid_to_shape(layer: &mut Value) {
    let size = |key| layer.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let (width, height) = (size("sw"), size("sh"));
    let color = layer
        .get("sc")
        .and_then(Value::as_str)
        .and_then(hex_color)
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    layer["ty"] = 4.into();
    layer["shapes"] = json!([
        { "ty": "rc", "d": 1, "s": { "a": 0, "k": [width, height] }, "p": { "a": 0, "k": [width / 2.0, height / 2.0] }, "r": { "a": 0, "k": 0 } },
        { "ty": "fl", "c": { "a": 0, "k": color }, "o": { "a": 0, "k": 100 }, "r": 1 },
    ]);
}

fn collect_slots(value: &Value, slots: &mut BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            if let Some(id) = object.get("sid").and_then(Value::as_str) {
                slots.insert(id.to_owned());
            }
            object
                .values()
                .for_each(|child| collect_slots(child, slots));
        }
        Value::Array(list) => list.iter().for_each(|child| collect_slots(child, slots)),
        _ => {}
    }
}

/// An app's slot value as a Lottie property: a property object (`k`, animated or not) as it
/// is, a `#rrggbb` colour as RGBA, anything else (a number, an array) as a static value.
fn slot_property(id: &str, value: &Value) -> Result<Value, String> {
    match value {
        Value::Object(object) if object.contains_key("k") => Ok(value.clone()),
        Value::String(text) => hex_color(text)
            .map(|color| json!({ "a": 0, "k": color }))
            .ok_or_else(|| format!("slot {id:?}: {text:?} is not a #rrggbb colour")),
        Value::Number(_) | Value::Array(_) => Ok(json!({ "a": 0, "k": value })),
        _ => Err(format!(
            "slot {id:?}: a slot takes a number, an array, a #rrggbb colour or a property object"
        )),
    }
}

fn apply_slots(value: &mut Value, values: &Map<String, Value>) {
    match value {
        Value::Object(object) => {
            let property = object
                .get("sid")
                .and_then(Value::as_str)
                .and_then(|id| values.get(id));
            if let Some(Value::Object(property)) = property {
                object.remove("a");
                object.remove("k");
                for (key, field) in property {
                    object.insert(key.clone(), field.clone());
                }
            }
            object
                .values_mut()
                .for_each(|child| apply_slots(child, values));
        }
        Value::Array(list) => list.iter_mut().for_each(|child| apply_slots(child, values)),
        _ => {}
    }
}

fn effect_warnings(layer: &Layer, warnings: &mut Vec<String>) {
    let name = format!("{:?}", layer.name);
    for effect in &layer.unsupported_effects {
        warn(
            warnings,
            format!("effect {:?} of layer {name} is not drawn", effect.name),
        );
    }
    for effect in &layer.effects {
        // vello_cpu has blur and drop shadow filters; Fill and Tint need a colour matrix it lacks.
        let kind = match effect {
            LayerEffect::Fill { .. } => "fill",
            LayerEffect::Tint { .. } => "tint",
            _ => continue,
        };
        warn(
            warnings,
            format!("{kind} effect of layer {name} is not drawn"),
        );
    }
}
