//! Logical properties (`ps-4`, `border-s`, `rounded-ss`) among physical ones (reconciler/variants.ts
//! `LOGICAL`, `writeLogical`, `LogicalCascade`; tailwind.ts `physicalWrites`).
use super::{Draft, apply_utility};
use crate::{Corners, Field, List, Shared, Sides, StyleKey, StyleValue, Text};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Group {
    Margin,
    Padding,
    BorderWidth,
    BorderColors,
    Inset,
    Radius,
}

/// Each logical key: the physical style it writes and the side it lands on left-to-right and
/// right-to-left (block sides are the same both ways: Tarve lays text out horizontally).
const LOGICAL: [(StyleKey, Group, &str, &str); 24] = {
    use Group::*;
    use StyleKey as K;
    [
        (K::MarginInlineStart, Margin, "left", "right"),
        (K::MarginInlineEnd, Margin, "right", "left"),
        (K::MarginBlockStart, Margin, "top", "top"),
        (K::MarginBlockEnd, Margin, "bottom", "bottom"),
        (K::PaddingInlineStart, Padding, "left", "right"),
        (K::PaddingInlineEnd, Padding, "right", "left"),
        (K::PaddingBlockStart, Padding, "top", "top"),
        (K::PaddingBlockEnd, Padding, "bottom", "bottom"),
        (K::InsetInlineStart, Inset, "left", "right"),
        (K::InsetInlineEnd, Inset, "right", "left"),
        (K::InsetBlockStart, Inset, "top", "top"),
        (K::InsetBlockEnd, Inset, "bottom", "bottom"),
        (K::BorderInlineStartWidth, BorderWidth, "left", "right"),
        (K::BorderInlineEndWidth, BorderWidth, "right", "left"),
        (K::BorderBlockStartWidth, BorderWidth, "top", "top"),
        (K::BorderBlockEndWidth, BorderWidth, "bottom", "bottom"),
        (K::BorderInlineStartColor, BorderColors, "left", "right"),
        (K::BorderInlineEndColor, BorderColors, "right", "left"),
        (K::BorderBlockStartColor, BorderColors, "top", "top"),
        (K::BorderBlockEndColor, BorderColors, "bottom", "bottom"),
        (K::BorderStartStartRadius, Radius, "topLeft", "topRight"),
        (K::BorderStartEndRadius, Radius, "topRight", "topLeft"),
        (K::BorderEndStartRadius, Radius, "bottomLeft", "bottomRight"),
        (K::BorderEndEndRadius, Radius, "bottomRight", "bottomLeft"),
    ]
};

/// A logical key's physical style and the sides it lands on left-to-right and right-to-left.
pub(crate) fn logical_side(key: StyleKey) -> Option<(Group, &'static str, &'static str)> {
    LOGICAL
        .iter()
        .find(|(known, ..)| *known == key)
        .map(|(_, group, ltr, rtl)| (*group, *ltr, *rtl))
}

pub(crate) fn is_logical(key: StyleKey) -> bool {
    logical_keys().contains(key)
}

/// The logical keys, as a set.
pub(crate) fn logical_keys() -> crate::KeySet {
    static KEYS: std::sync::OnceLock<crate::KeySet> = std::sync::OnceLock::new();
    *KEYS.get_or_init(|| LOGICAL.iter().map(|(key, ..)| *key).collect())
}

fn group_key(group: Group) -> Option<StyleKey> {
    Some(match group {
        Group::Margin => StyleKey::Margin,
        Group::Padding => StyleKey::Padding,
        Group::BorderWidth => StyleKey::BorderWidth,
        Group::BorderColors => StyleKey::BorderColors,
        Group::Radius => StyleKey::Radius,
        Group::Inset => return None,
    })
}

fn inset_key(side: &str) -> StyleKey {
    match side {
        "top" => StyleKey::Top,
        "right" => StyleKey::Right,
        "bottom" => StyleKey::Bottom,
        _ => StyleKey::Left,
    }
}

fn side_slot<'a>(sides: &'a mut Sides, side: &str) -> &'a mut Option<StyleValue> {
    match side {
        "top" => &mut sides.top,
        "right" => &mut sides.right,
        "bottom" => &mut sides.bottom,
        _ => &mut sides.left,
    }
}

fn corner_slot<'a>(corners: &'a mut Corners, corner: &str) -> &'a mut Option<StyleValue> {
    match corner {
        "topLeft" => &mut corners.top_left,
        "topRight" => &mut corners.top_right,
        "bottomRight" => &mut corners.bottom_right,
        _ => &mut corners.bottom_left,
    }
}

fn set_field(fields: &mut Vec<Field>, name: &str, value: StyleValue) {
    match fields.iter_mut().find(|field| field.name.as_str() == name) {
        Some(field) => field.value = value,
        None => fields.push(Field {
            name: Text::new(name),
            value,
        }),
    }
}

/// Writes a logical key's `value` to the side `rtl` maps it to in `out`, over the rest of that
/// physical style.
pub(crate) fn write_logical(
    out: &mut BTreeMap<StyleKey, StyleValue>,
    key: StyleKey,
    value: StyleValue,
    rtl: bool,
) {
    let Some((group, ltr_side, rtl_side)) = logical_side(key) else {
        return;
    };
    let side = if rtl { rtl_side } else { ltr_side };
    let Some(group_key) = group_key(group) else {
        out.insert(inset_key(side), value);
        return;
    };
    let current = out
        .get(&group_key)
        .filter(|current| !matches!(current, StyleValue::Null));
    let next = match group {
        Group::Radius => {
            let mut corners = match current {
                Some(StyleValue::Corners(corners)) => corners.get().clone(),
                None => Corners::default(),
                Some(scalar) => Corners {
                    top_left: Some(scalar.clone()),
                    top_right: Some(scalar.clone()),
                    bottom_right: Some(scalar.clone()),
                    bottom_left: Some(scalar.clone()),
                },
            };
            *corner_slot(&mut corners, side) = Some(value);
            StyleValue::Corners(Shared::new(corners))
        }
        // A single `borderColor` stays the colour of the sides `borderColors` leaves out.
        Group::BorderColors => {
            let mut fields = match current {
                Some(StyleValue::Object(fields)) => fields.to_vec(),
                _ => Vec::new(),
            };
            set_field(&mut fields, side, value);
            StyleValue::Object(List::new(fields))
        }
        _ => {
            let mut sides = match current {
                Some(StyleValue::Sides(sides)) => sides.get().clone(),
                None => Sides::default(),
                Some(scalar) => Sides {
                    top: Some(scalar.clone()),
                    right: Some(scalar.clone()),
                    bottom: Some(scalar.clone()),
                    left: Some(scalar.clone()),
                },
            };
            *side_slot(&mut sides, side) = Some(value);
            StyleValue::Sides(Shared::new(sides))
        }
    };
    out.insert(group_key, next);
}

/// What a utility writes to the physical sides and corners.
pub(crate) type Writes = BTreeMap<StyleKey, StyleValue>;

/// The sides of `group` a style fragment sets; `None` is all of them (a single value).
fn sides_set(write: &Writes, group: Group) -> Option<Vec<&'static str>> {
    const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
    let present = |key: StyleKey| {
        write
            .get(&key)
            .is_some_and(|value| !matches!(value, StyleValue::Null))
    };
    let Some(key) = group_key(group) else {
        return Some(
            SIDES
                .into_iter()
                .filter(|side| present(inset_key(side)))
                .collect(),
        );
    };
    // Per-side colours name their sides; a single colour alone covers all of them.
    if group == Group::BorderColors
        && !present(StyleKey::BorderColors)
        && present(StyleKey::BorderColor)
    {
        return None;
    }
    match write.get(&key) {
        None | Some(StyleValue::Null) => Some(Vec::new()),
        Some(StyleValue::Sides(sides)) => Some(
            [
                ("top", &sides.top),
                ("right", &sides.right),
                ("bottom", &sides.bottom),
                ("left", &sides.left),
            ]
            .into_iter()
            .filter(|(_, value)| value.is_some())
            .map(|(name, _)| name)
            .collect(),
        ),
        Some(StyleValue::Corners(corners)) => Some(
            [
                ("topLeft", &corners.top_left),
                ("topRight", &corners.top_right),
                ("bottomRight", &corners.bottom_right),
                ("bottomLeft", &corners.bottom_left),
            ]
            .into_iter()
            .filter(|(_, value)| value.is_some())
            .map(|(name, _)| name)
            .collect(),
        ),
        Some(StyleValue::Object(fields)) => Some(
            fields
                .iter()
                .filter_map(|field| SIDES.into_iter().find(|side| *side == field.name.as_str()))
                .collect(),
        ),
        Some(_) => None,
    }
}

/// The physical sides and corners `utility` sets: it runs over a style whose sides are all a
/// sentinel, and what it leaves at the sentinel it did not set (`rounded-l-sm` fills the other
/// corners in).
pub(crate) fn physical_writes(utility: &str) -> Writes {
    let unset = StyleValue::str("\u{0}unset");
    let sides = || {
        StyleValue::Sides(Shared::new(Sides {
            top: Some(unset.clone()),
            right: Some(unset.clone()),
            bottom: Some(unset.clone()),
            left: Some(unset.clone()),
        }))
    };
    let mut probe = Draft::default();
    probe.values.insert(StyleKey::Padding, sides());
    probe.values.insert(StyleKey::Margin, sides());
    probe.values.insert(StyleKey::BorderWidth, sides());
    probe.values.insert(
        StyleKey::BorderColors,
        StyleValue::Object(
            ["top", "right", "bottom", "left"]
                .into_iter()
                .map(|side| Field {
                    name: Text::new(side),
                    value: unset.clone(),
                })
                .collect(),
        ),
    );
    probe.values.insert(
        StyleKey::Radius,
        StyleValue::Corners(Shared::new(Corners {
            top_left: Some(unset.clone()),
            top_right: Some(unset.clone()),
            bottom_right: Some(unset.clone()),
            bottom_left: Some(unset.clone()),
        })),
    );
    for key in [
        StyleKey::Top,
        StyleKey::Right,
        StyleKey::Bottom,
        StyleKey::Left,
    ] {
        probe.values.insert(key, unset.clone());
    }
    apply_utility(&mut probe, utility);
    let set = |value: &Option<StyleValue>| value.clone().filter(|value| *value != unset);
    let mut writes = Writes::new();
    for (key, value) in probe.values {
        let kept = match &value {
            value if *value == unset => None,
            StyleValue::Sides(sides) => {
                let kept = Sides {
                    top: set(&sides.top),
                    right: set(&sides.right),
                    bottom: set(&sides.bottom),
                    left: set(&sides.left),
                };
                (kept != Sides::default()).then(|| StyleValue::Sides(Shared::new(kept)))
            }
            StyleValue::Corners(corners) => {
                let kept = Corners {
                    top_left: set(&corners.top_left),
                    top_right: set(&corners.top_right),
                    bottom_right: set(&corners.bottom_right),
                    bottom_left: set(&corners.bottom_left),
                };
                (kept != Corners::default()).then(|| StyleValue::Corners(Shared::new(kept)))
            }
            StyleValue::Object(fields) => {
                let kept: Vec<Field> = fields
                    .iter()
                    .filter(|field| field.value != unset)
                    .cloned()
                    .collect();
                (!kept.is_empty()).then(|| StyleValue::Object(List::new(kept)))
            }
            _ => Some(value.clone()),
        };
        if let Some(kept) = kept {
            writes.insert(key, kept);
        }
    }
    writes
}

/// A logical value waiting for the end of its cascade, and the directions no later physical side
/// overrode it in.
#[derive(Clone, Debug)]
struct Pending {
    key: StyleKey,
    value: StyleValue,
    ltr: bool,
    rtl: bool,
}

/// Logical keys among physical ones in cascade order: the later wins on the side both set.
/// `take` moves the logical keys a write left in a style aside, `override_with` marks those a
/// later write's physical sides cover, and `place` puts back what is left: as it is while it
/// applies both ways, under `rtl`/`ltr` while it applies one way.
#[derive(Clone, Debug, Default)]
pub(crate) struct LogicalCascade {
    pending: Vec<Pending>,
}

impl LogicalCascade {
    pub(crate) fn take(&mut self, style: &mut Draft) {
        let keys: Vec<StyleKey> = style
            .values
            .keys()
            .copied()
            .filter(|key| is_logical(*key))
            .collect();
        for key in keys {
            let Some(value) = style.values.remove(&key) else {
                continue;
            };
            let entry = Pending {
                key,
                value,
                ltr: true,
                rtl: true,
            };
            match self.pending.iter_mut().find(|pending| pending.key == key) {
                Some(pending) => *pending = entry,
                None => self.pending.push(entry),
            }
        }
    }

    pub(crate) fn override_with(&mut self, write: &Writes) {
        for entry in &mut self.pending {
            let Some((group, ltr_side, rtl_side)) = logical_side(entry.key) else {
                continue;
            };
            let sides = sides_set(write, group);
            let covers = |side: &str| sides.as_ref().is_none_or(|sides| sides.contains(&side));
            if covers(ltr_side) {
                entry.ltr = false;
            }
            if covers(rtl_side) {
                entry.rtl = false;
            }
        }
    }

    pub(crate) fn size(&self) -> usize {
        self.pending.len()
    }

    /// `holder`: the path of the style that holds the target as its `state` (`hover`), where a
    /// one-way value goes under `rtl`/`ltr`; `direction`: the one the target applies in already
    /// (`rtl:ps-4`).
    pub(crate) fn place(
        &mut self,
        root: &mut Draft,
        target: &[StyleKey],
        holder: &[StyleKey],
        state: Option<StyleKey>,
        direction: Option<StyleKey>,
    ) {
        for Pending {
            key,
            value,
            ltr,
            rtl,
        } in std::mem::take(&mut self.pending)
        {
            let only = match (ltr, rtl) {
                (true, true) => None,
                (true, false) => Some(StyleKey::Ltr),
                (false, true) => Some(StyleKey::Rtl),
                (false, false) => continue,
            };
            if only.is_some() && direction.is_some() && only != direction {
                continue;
            }
            let Some(only) = only.filter(|only| Some(*only) != direction) else {
                root.at(target).values.insert(key, value);
                continue;
            };
            let mut path = holder.to_vec();
            path.push(only);
            path.extend(state);
            // An `rtl:`/`ltr:` class comes later in the cascade than a plain one.
            root.at(&path).values.entry(key).or_insert(value);
        }
    }
}
