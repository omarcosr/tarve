//! What applies a view's template as saved to the app built from its template as built (both from
//! `view::record`): the slots' new values, and for each root whose structure changed, its new
//! nodes, each an old one moved or a new HTML element or text, in JSON for rust/tarve/src/hot.rs.
//! Anything else is `{"rebuild": reason}`: a Rust expression of the markup edited, added or
//! moved into markup of its own; an attribute added, removed or written in Rust; a literal of
//! another type; an added element with more than a literal style or class.

use std::fmt::Write as _;

use crate::hot::{Holder, Hot, Kind, Node, Root, json_string};

pub(crate) fn diff(built: &Hot, saved: &Hot) -> String {
    match plan(built, saved) {
        Ok(json) => json,
        Err(reason) => format!("{{\"rebuild\":{}}}", json_string(&reason)),
    }
}

/// Saved slot to the app's slot: matched ones keep the built index, new ones go after the built.
struct Slots<'a> {
    built: &'a Hot,
    saved: &'a Hot,
    values: Vec<(usize, usize)>,
    extra: Vec<usize>,
}

impl Slots<'_> {
    fn pair(&mut self, b: usize, s: usize) -> Result<(), String> {
        let (bk, sk) = (&self.built.slots[b].kind, &self.saved.slots[s].kind);
        if bk != sk && !(bk == "float" && sk == "int") {
            return Err(format!(
                "a literal changed type ({} to {}): {} to {}",
                bk, sk, self.built.slots[b].value, self.saved.slots[s].value
            ));
        }
        self.values.push((b, s));
        Ok(())
    }

    fn add(&mut self, s: usize) -> usize {
        self.extra.push(s);
        self.built.slots.len() + self.extra.len() - 1
    }
}

fn plan(built: &Hot, saved: &Hot) -> Result<String, String> {
    if built.roots.len() != saved.roots.len() {
        return Err("markup was added to or taken from a Rust expression".into());
    }
    let mut slots = Slots {
        built,
        saved,
        values: Vec::new(),
        extra: Vec::new(),
    };
    let mut roots = Vec::new();
    // Each saved root's built root, and each saved root's nodes' built nodes: a root is the one
    // its matched holder holds in the same place, never the one at its index.
    let mut partner: Vec<usize> = Vec::with_capacity(saved.roots.len());
    let mut used = vec![false; built.roots.len()];
    let mut matches: Vec<Vec<Option<usize>>> = Vec::with_capacity(saved.roots.len());
    for s in &saved.roots {
        let r = built_root(built, s, &partner, &matches, &used)?;
        used[r] = true;
        partner.push(r);
        let b = &built.roots[r];
        let matched = match_root(b, s)?;
        let mut new_slots = vec![None; s.nodes.len()];
        for (si, node) in s.nodes.iter().enumerate() {
            match (&node.kind, matched[si]) {
                (Kind::Text(ss), Some(bi)) => {
                    if let Kind::Text(bs) = b.nodes[bi].kind {
                        slots.pair(bs, *ss)?;
                    }
                }
                (Kind::Element { attrs: sa, .. }, Some(bi)) => {
                    if let Kind::Element { attrs: ba, .. } = &b.nodes[bi].kind {
                        for (ba, sa) in ba.iter().zip(sa) {
                            for (&bs, &ss) in ba.slots.iter().zip(&sa.slots) {
                                slots.pair(bs, ss)?;
                            }
                        }
                    }
                }
                (Kind::Text(ss), None) => new_slots[si] = Some(vec![slots.add(*ss)]),
                (Kind::Element { attrs, .. }, None) => {
                    new_slots[si] = Some(attrs.iter().map(|a| slots.add(a.slots[0])).collect());
                }
                (Kind::Hole(_), _) => {}
            }
        }
        if changed(b, s, &matched) {
            roots.push(root_plan(r, b, s, &matched, &new_slots));
        }
        matches.push(matched);
    }
    let mut out = String::from("{\"slots\":[");
    for (k, (b, s)) in slots.values.iter().enumerate() {
        if k > 0 {
            out.push(',');
        }
        let _ = write!(out, "[{b},{}]", saved.slots[*s].value);
    }
    out.push_str("],\"extra\":[");
    for (k, s) in slots.extra.iter().enumerate() {
        if k > 0 {
            out.push(',');
        }
        let _ = write!(out, "[{},{}]", built.slots.len() + k, saved.slots[*s].value);
    }
    out.push_str("],\"roots\":[");
    out.push_str(&roots.join(","));
    out.push_str("]}");
    Ok(out)
}

/// The built root `s` stands for: the view's body for the body; else the one the built partner of
/// `s`'s holder (the hole or the attribute its expression is) holds in the same place. Saved roots
/// come after their parents, whose partners and matched nodes are known.
fn built_root(
    built: &Hot,
    s: &Root,
    partner: &[usize],
    matches: &[Vec<Option<usize>>],
    used: &[bool],
) -> Result<usize, String> {
    let moved = || "markup inside a Rust expression moved to another one".to_owned();
    let Some(parent) = s.parent else {
        return Ok(0);
    };
    let node = |n: usize| matches[parent].get(n).copied().flatten().ok_or_else(moved);
    let holder = match s.holder {
        Holder::Body => return Err(moved()),
        Holder::Hole(n) => Holder::Hole(node(n)?),
        Holder::Attr(n, a) => Holder::Attr(node(n)?, a),
    };
    let found = (0..built.roots.len()).find(|&r| {
        let b = &built.roots[r];
        b.parent == Some(partner[parent]) && b.holder == holder && b.ordinal == s.ordinal
    });
    match found {
        Some(r) if !used[r] => Ok(r),
        _ => Err(moved()),
    }
}

/// What a node must be the same in to be the same node: an element's tag and attributes (their
/// names and Rust, not their literals), a hole's tokens.
fn shape(node: &Node) -> String {
    match &node.kind {
        Kind::Element {
            tag,
            intrinsic,
            attrs,
        } => {
            let mut out = format!("e|{tag}|{intrinsic}");
            for a in attrs {
                let _ = write!(out, "|{}={}", a.name, a.sig);
            }
            out
        }
        Kind::Text(_) => "t".into(),
        Kind::Hole(sig) => format!("h|{sig}"),
    }
}

/// Each saved node's built node: the first unmatched one of the same shape, in order.
fn match_root(b: &Root, s: &Root) -> Result<Vec<Option<usize>>, String> {
    let shapes: Vec<String> = b.nodes.iter().map(shape).collect();
    let mut used = vec![false; b.nodes.len()];
    let mut matched = vec![None; s.nodes.len()];
    for (si, node) in s.nodes.iter().enumerate() {
        let want = shape(node);
        if let Some(bi) = (0..b.nodes.len()).find(|&bi| !used[bi] && shapes[bi] == want) {
            used[bi] = true;
            matched[si] = Some(bi);
        }
    }
    for (si, node) in s.nodes.iter().enumerate() {
        if matched[si].is_some() {
            continue;
        }
        match &node.kind {
            Kind::Hole(sig) => {
                return Err(format!(
                    "a Rust expression in the markup is new or edited: `{}`",
                    sig.trim()
                ));
            }
            Kind::Element {
                tag,
                intrinsic,
                attrs,
            } => {
                let same_tag = b.nodes.iter().enumerate().any(|(bi, n)| {
                    !used[bi] && matches!(&n.kind, Kind::Element { tag: t, .. } if t == tag)
                });
                if same_tag || !intrinsic {
                    return Err(format!(
                        "<{tag}> is new or its attributes changed (added, taken out, renamed or written in Rust)"
                    ));
                }
                if let Some(a) = attrs
                    .iter()
                    .find(|a| !matches!(a.sig.as_str(), "#style" | "#class"))
                {
                    return Err(format!(
                        "the new <{tag}> has `{}`: an added element takes only a literal style or class",
                        a.name
                    ));
                }
            }
            Kind::Text(_) => {}
        }
    }
    Ok(matched)
}

/// Whether the saved nodes stand otherwise than the built ones: one new or gone, or in another
/// place.
fn changed(b: &Root, s: &Root, matched: &[Option<usize>]) -> bool {
    if matched.iter().any(Option::is_none) || matched.iter().flatten().count() != b.nodes.len() {
        return true;
    }
    let top = |root: &Root| -> Vec<usize> {
        (0..root.nodes.len())
            .filter(|&k| root.nodes[k].parent.is_none())
            .collect()
    };
    let mapped =
        |list: &[usize]| -> Vec<Option<usize>> { list.iter().map(|&k| matched[k]).collect() };
    if mapped(&top(s)) != top(b).into_iter().map(Some).collect::<Vec<_>>() {
        return true;
    }
    s.nodes.iter().enumerate().any(|(si, node)| {
        let bi = matched[si].expect("all matched");
        mapped(&node.children)
            != b.nodes[bi]
                .children
                .iter()
                .map(|&c| Some(c))
                .collect::<Vec<_>>()
    })
}

fn list(out: &mut String, items: impl IntoIterator<Item = usize>) {
    out.push('[');
    for (k, item) in items.into_iter().enumerate() {
        if k > 0 {
            out.push(',');
        }
        let _ = write!(out, "{item}");
    }
    out.push(']');
}

fn root_plan(
    r: usize,
    b: &Root,
    s: &Root,
    matched: &[Option<usize>],
    new_slots: &[Option<Vec<usize>>],
) -> String {
    let mut out = format!("{{\"root\":{r},\"b\":{{\"children\":[");
    for (k, node) in b.nodes.iter().enumerate() {
        if k > 0 {
            out.push(',');
        }
        list(&mut out, node.children.iter().copied());
    }
    out.push_str("],\"top\":");
    list(
        &mut out,
        (0..b.nodes.len()).filter(|&k| b.nodes[k].parent.is_none()),
    );
    out.push_str(",\"intrinsic\":[");
    for (k, node) in b.nodes.iter().enumerate() {
        if k > 0 {
            out.push(',');
        }
        let intrinsic = matches!(
            node.kind,
            Kind::Element {
                intrinsic: true,
                ..
            }
        );
        out.push_str(if intrinsic { "true" } else { "false" });
    }
    out.push_str("]},\"nodes\":[");
    for (si, node) in s.nodes.iter().enumerate() {
        if si > 0 {
            out.push(',');
        }
        match (matched[si], &node.kind) {
            (Some(bi), Kind::Element { .. }) => {
                let _ = write!(out, "{{\"from\":{bi},\"children\":");
                list(&mut out, node.children.iter().copied());
                out.push('}');
            }
            (Some(bi), _) => {
                let _ = write!(out, "{{\"from\":{bi}}}");
            }
            (None, Kind::Element { tag, attrs, .. }) => {
                let _ = write!(out, "{{\"element\":{},\"attrs\":[", json_string(tag));
                let slots = new_slots[si].as_deref().unwrap_or_default();
                for (k, (a, slot)) in attrs.iter().zip(slots).enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "[{},{slot}]", json_string(&a.name));
                }
                out.push_str("],\"children\":");
                list(&mut out, node.children.iter().copied());
                out.push('}');
            }
            (None, Kind::Text(_)) => {
                let slot = new_slots[si].as_ref().map_or(0, |s| s[0]);
                let _ = write!(out, "{{\"text\":{slot}}}");
            }
            (None, Kind::Hole(_)) => unreachable!("a new hole is refused"),
        }
    }
    out.push_str("],\"top\":");
    list(
        &mut out,
        (0..s.nodes.len()).filter(|&k| s.nodes[k].parent.is_none()),
    );
    out.push_str(",\"removed\":");
    let mut kept = vec![false; b.nodes.len()];
    for bi in matched.iter().flatten() {
        kept[*bi] = true;
    }
    list(&mut out, (0..b.nodes.len()).filter(|&k| !kept[k]));
    out.push('}');
    out
}
