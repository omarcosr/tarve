//! A flush: the dirty elements compiled again, into one command. Text and style changes go as
//! node sets, other field changes as patches, a changed list of children as a mutation batch
//! (creating the new subtrees, removing the disposed ones).
use super::{Font, Moves, Runs, compile_own, compile_run, compile_tree, remember, style_changes};
use crate::dom::kind::Content;
use crate::dom::{
    D_CHILDREN, D_FONT, D_PROPS, D_RUNS, D_STYLE, D_TEXT, D_VALUE, D_WINDOW, Dom, ElKind, Item,
    Key, QUEUED, USES_POSITION,
};
use rustc_hash::FxHashMap;
use std::cmp::Reverse;
use std::rc::Rc;
use tarve_native::host::{Command, Node as NativeNode, NodeSet, StyleSet, TreeMutation};

/// A node's new values: the whole node, and the node set saying the same when one can.
struct Change {
    node: NativeNode,
    set: Option<NodeSet>,
}

#[derive(Default)]
struct Batch {
    changes: Vec<Change>,
    at: FxHashMap<Key, usize>,
    moves: Moves,
    /// The elements whose list it sent again, each with the list sent before (`Dom::settle`).
    relisted: FxHashMap<Key, Vec<Key>>,
}

impl Batch {
    fn record(&mut self, key: Key, change: Change) {
        match self.at.get(&key) {
            None => {
                self.at.insert(key, self.changes.len());
                self.changes.push(change);
            }
            Some(&index) => {
                let earlier = &mut self.changes[index];
                let set = match (earlier.set.take(), change.set) {
                    (Some(first), Some(second)) => Some(merge(first, second)),
                    _ => None,
                };
                *earlier = Change {
                    node: change.node,
                    set,
                };
            }
        }
    }
}

fn merge(first: NodeSet, second: NodeSet) -> NodeSet {
    let style = match (first.style, second.style) {
        (Some(mut first), Some(second)) => {
            for (key, value) in second {
                first.insert(key, value);
            }
            Some(first)
        }
        (first, second) => second.or(first),
    };
    NodeSet {
        id: first.id,
        style,
        text: second.text.or(first.text),
    }
}

/// Compiles what changed since the last flush into one command, or none.
pub(crate) fn flush(dom: &mut Dom) -> Option<Command> {
    let mut batch = Batch::default();
    dom.settle_ids();
    if let Some(command) = replaced(dom) {
        return Some(command);
    }
    // Parents before children, also what compiling marks (a font a parent passes down reaches the
    // children it creates, which native takes with their final properties only): one queue, by
    // depth, then by when it was marked.
    let mut queue = std::mem::take(&mut dom.queue);
    let mut marked = Vec::new();
    let mut order = 0usize;
    loop {
        std::mem::swap(&mut dom.dirty, &mut marked);
        for key in marked.drain(..) {
            queue.push(Reverse((dom.depth(key), order, key)));
            order += 1;
        }
        let Some(Reverse((_, _, key))) = queue.pop() else {
            break;
        };
        process(dom, key, &mut batch);
    }
    dom.queue = queue;
    // A node's kind changed (`compile_own`): what the batch holds of its window goes with that
    // window's whole tree, which settles what the batch listed again. Other windows' part of the
    // batch still goes (`api::route` leaves out the part of a window going whole), and the whole
    // tree with the next flush.
    if !crate::api::other_windows() && dom.replace_root {
        dom.drop_relisted(std::mem::take(&mut batch.relisted));
        return replaced(dom);
    }
    // Whether the root reports its size changed: it does or stops.
    if let Some(root) = dom.root
        && dom.root_reports_size() != dom.root_viewport
    {
        own(dom, root, D_PROPS, &mut batch);
    }
    let Batch {
        mut changes,
        at,
        mut moves,
        relisted,
    } = batch;
    let (removes, lost) = dom.settle(relisted);
    // Native takes no other mutation of a node the batch removes, nor of what goes with it: what
    // the batch changed of an element that lost its node goes with it.
    if !lost.is_empty() {
        let live = |key: Key| dom.get(key).is_some_and(|el| el.live());
        let mut gone = vec![false; changes.len()];
        for (key, index) in at {
            gone[index] = !live(key);
        }
        let mut index = 0;
        changes.retain(|_| {
            index += 1;
            !gone[index - 1]
        });
        moves
            .children
            .retain(|(id, _)| dom.key_of_wire(id).is_none_or(live));
        moves
            .creates
            .retain(|node| dom.key_of_wire(&node.id).is_none_or(live));
        dom.disinherit_under(&lost);
    }
    if changes.is_empty()
        && moves.creates.is_empty()
        && moves.children.is_empty()
        && removes.is_empty()
    {
        return replaced(dom);
    }
    if !moves.creates.is_empty() || !moves.children.is_empty() || !removes.is_empty() {
        let mut mutations = Vec::with_capacity(
            moves.creates.len() + changes.len() + moves.children.len() + removes.len(),
        );
        mutations.extend(moves.creates.into_iter().map(|node| TreeMutation::Create {
            node: Box::new(node),
        }));
        mutations.extend(changes.into_iter().map(|change| TreeMutation::Patch {
            node: Box::new(change.node),
        }));
        mutations.extend(
            moves
                .children
                .into_iter()
                .map(|(id, children)| TreeMutation::Children { id, children }),
        );
        mutations.extend(removes.into_iter().map(|id| TreeMutation::Remove { id }));
        return Some(Command::Mutate { mutations });
    }
    if changes.iter().any(|change| change.set.is_none()) {
        return Some(Command::Patch {
            nodes: changes.into_iter().map(|change| change.node).collect(),
        });
    }
    Some(Command::SetNodes {
        nodes: changes
            .into_iter()
            .filter_map(|change| change.set)
            .collect(),
    })
}

fn process(dom: &mut Dom, key: Key, batch: &mut Batch) {
    let Some(el) = dom.get_mut(key) else {
        return;
    };
    el.flags &= !QUEUED;
    let dirty = std::mem::take(&mut el.dirty);
    if !el.live() || dirty == 0 || !matches!(el.kind, ElKind::Element(_)) {
        return;
    }
    // A text's native children are its controls, which compiling it lists.
    let dirty = match &el.compiled {
        Some(compiled) if compiled.content == Content::Text && dirty & D_CHILDREN != 0 => {
            dirty & !D_CHILDREN | D_TEXT
        }
        _ => dirty,
    };
    // The window's options read its root's style too (its background).
    if dirty & D_WINDOW != 0 || (dirty & D_STYLE != 0 && dom.root == Some(key)) {
        dom.window_dirty = true;
    }
    if dirty & (D_CHILDREN | D_TEXT) != 0 {
        super::arrange(dom, key);
    }
    if dirty & (D_STYLE | D_TEXT | D_PROPS | D_FONT | D_VALUE) != 0 {
        own(dom, key, dirty, batch);
    }
    if dirty & D_CHILDREN != 0 {
        children(dom, key, batch);
    } else if dirty & (D_RUNS | D_FONT) != 0 {
        runs(dom, key, batch);
    }
}

/// The font `key`'s parent passes down.
fn parent_font(dom: &Dom, key: Key) -> Rc<Font> {
    let mut at = dom.get(key).and_then(|el| el.parent);
    while let Some(parent) = at {
        let Some(el) = dom.get(parent) else {
            break;
        };
        if let Some(compiled) = &el.compiled
            && matches!(el.kind, ElKind::Element(_))
        {
            return compiled.font().clone();
        }
        at = el.parent;
    }
    Rc::new(Font::default())
}

/// Where `key` is among its parent's element children.
fn position(dom: &Dom, key: Key) -> Option<(usize, usize)> {
    let parent = dom
        .get(key)?
        .parent
        .and_then(|parent| dom.nearest_element(parent))?;
    let items = dom.items(parent);
    let elements: Vec<Key> = items
        .iter()
        .filter_map(|item| {
            if let Item::Element(child) = item {
                Some(*child)
            } else {
                None
            }
        })
        .collect();
    let index = elements.iter().position(|child| *child == key)?;
    Some((index, elements.len()))
}

/// `key`'s own node compiled again, sent as what changed (a text's controls listed again).
fn own(dom: &mut Dom, key: Key, dirty: u8, batch: &mut Batch) {
    let font = parent_font(dom, key);
    let Some(el) = dom.get(key) else {
        return;
    };
    let positioned = el.flags & USES_POSITION != 0;
    let at = if positioned { position(dom, key) } else { None };
    let style_fields =
        dirty & D_STYLE != 0 && el.element_kind().is_some_and(|kind| kind.style_fields);
    let Some(compiled) = &el.compiled else {
        return;
    };
    let (old_style, old_font, old_runs, old_value, old_scroll) = (
        compiled.style().clone(),
        compiled.font().clone(),
        compiled.runs,
        compiled.value().cloned(),
        compiled.scroll,
    );
    let (edits, answering) = compiled.edits();
    let old_text = compiled.text.clone();
    let held = !compiled.children.is_empty();
    let sent = dom
        .get_mut(key)
        .and_then(|el| el.compiled.as_mut())
        .and_then(|compiled| compiled.take_sent_runs());
    let Some(mut own) = compile_own(dom, key, &font, at) else {
        return;
    };
    // A style that reads its place only now (a position variant a signal brought) folds by it.
    if !positioned
        && own.uses & crate::style::USES_POSITION != 0
        && let Some(at) = position(dom, key)
        && let Some(again) = compile_own(dom, key, &font, Some(at))
    {
        own = again;
    }
    let runs = std::mem::take(&mut own.runs);
    let objects = std::mem::take(&mut own.objects);
    let text_changed = *own.node.text != *old_text;
    let value_changed = own.node.extra().value != old_value;
    // The answer to the user's edits, or a value sent again as it was, holds only if native saw
    // no edit since the last `change` delivered; a value of the app's own (a reset) wins.
    if own.node.extra().value.is_some() && (answering || !value_changed) {
        own.node.extra_mut().seen_edits = Some(edits);
    }
    let style = if old_style == own.node.style {
        Some(Vec::new())
    } else {
        style_changes(&old_style, &own.node.style)
    };
    let font_changed = !Rc::ptr_eq(&old_font, &own.font) && *old_font != *own.font;
    // Runs a first compile sent were not kept: they go again.
    let runs_changed = match &sent {
        Some(sent) => sent.0 != runs,
        None => old_runs || !runs.is_empty(),
    };
    // Runs go only in a patch: the text they lie over changed, or they did (a run's style, which
    // phrasing holds the text, the text's own style or font they differ from). So does the axis an
    // overflow's style scrolls its node along.
    // A style whose colours come to read `currentcolor` goes whole: native notes it from the style.
    let patch = dirty & D_PROPS != 0
        || style_fields
        || style.is_none()
        || (own.node.style.reads_current_color() && !old_style.reads_current_color())
        || value_changed
        || own.node.scroll_orientation != old_scroll
        || ((old_runs || !runs.is_empty()) && text_changed)
        || runs_changed;
    // The runs sent, kept for the next compile: the ones kept already while they are the same
    // (the new ones freed here, while they are hot), else these in the box the last ones were in.
    let sent = match sent {
        _ if runs.is_empty() => None,
        Some(kept) if !runs_changed => Some(kept),
        Some(mut kept) => {
            kept.0 = runs;
            Some(kept)
        }
        None => Some(Box::new(Runs(runs))),
    };
    let set = match style {
        Some(style) if !patch => (!style.is_empty() || text_changed).then(|| {
            let style = (!style.is_empty()).then(|| style.into_iter().collect::<StyleSet>());
            NodeSet {
                id: dom.wire_shared_id(key),
                style,
                text: text_changed.then(|| own.node.text.clone()),
            }
        }),
        _ => None,
    };
    let text = own.content == Content::Text;
    remember(dom, key, &mut own, sent);
    if patch || set.is_some() {
        batch.record(
            key,
            Change {
                node: own.node,
                set,
            },
        );
    }
    if text && (held || !objects.is_empty()) {
        place(
            dom,
            key,
            objects.into_iter().map(Item::Element).collect(),
            false,
            batch,
        );
    }
    if font_changed {
        font_moved(dom, key);
    }
}

/// The font `key` passes down changed: its children and runs compile again.
fn font_moved(dom: &mut Dom, key: Key) {
    let children = dom
        .get(key)
        .and_then(|el| el.compiled.as_ref())
        .map(|compiled| compiled.children.clone())
        .unwrap_or_default();
    for child in children {
        if dom.get(child).is_some_and(|el| el.is_text()) {
            dom.mark(key, D_RUNS);
        } else {
            dom.mark(child, D_FONT);
        }
    }
}

/// The tree of a window no batch can say what changed in (`Dom::replace_root`, then
/// `Dom::replace_windows`, one a flush) compiled again and sent whole. What else changed stays for
/// the next flush, which settles it (`Dom::settle`): other windows' nodes.
fn replaced(dom: &mut Dom) -> Option<Command> {
    if std::mem::take(&mut dom.replace_root)
        && let Some(root) = dom.root
    {
        return Some(Command::Update {
            root: Box::new(whole(dom, root)?),
        });
    }
    while let Some(root) = dom.replace_windows.pop() {
        // A window that closed since went with its nodes.
        if let Some(window) = crate::api::rooted_at(root) {
            let native = whole(dom, root)?;
            return Some(crate::api::window_replaced(&window, native));
        }
    }
    None
}

/// `root`'s tree compiled again from nothing. A field keeps what the user typed past the app's last
/// answer, as native holds it (`seen_edits`, which a batch's value carries too).
fn whole(dom: &mut Dom, root: Key) -> Option<NativeNode> {
    let from = dom.orphan_count();
    let edits = dom.field_edits(root);
    dom.unmount(root);
    let mut native = compile_tree(
        dom,
        root,
        &Rc::new(Font::default()),
        None,
        &mut Moves::default(),
    )?;
    dom.settle_replaced(from, root);
    if !edits.is_empty() {
        keep_edits(dom, &mut native, &edits);
    }
    Some(native)
}

/// Each field of `edits` (by its element, with the user's edits native counted at its last
/// `change`) still in `native` with a value: the value holds only if native saw no edit since.
fn keep_edits(dom: &mut Dom, native: &mut NativeNode, edits: &[(Key, u32)]) {
    fn walk(
        node: &mut NativeNode,
        by_id: &FxHashMap<String, (Key, u32)>,
        kept: &mut Vec<(Key, u32)>,
    ) {
        if node.extra().value.is_some()
            && let Some(&(key, edits)) = by_id.get(&node.id)
        {
            node.extra_mut().seen_edits = Some(edits);
            kept.push((key, edits));
        }
        for child in &mut node.children {
            walk(child, by_id, kept);
        }
    }
    let by_id: FxHashMap<String, (Key, u32)> = edits
        .iter()
        .map(|&(key, edits)| (dom.wire_id(key), (key, edits)))
        .collect();
    let mut kept = Vec::new();
    walk(native, &by_id, &mut kept);
    for (key, edits) in kept {
        if let Some(compiled) = dom.get_mut(key).and_then(|el| el.compiled.as_mut()) {
            compiled.keep_edits(edits);
        }
    }
}

/// A box's native children listed again.
fn children(dom: &mut Dom, key: Key, batch: &mut Batch) {
    let items = dom.items(key);
    place(dom, key, items, true, batch);
}

/// `key`'s native children listed again as `items` (`positioned`: a box's, whose styles may read
/// where each is among them; a text's controls are not): new subtrees created, old ones removed.
fn place(dom: &mut Dom, key: Key, items: Vec<Item>, positioned: bool, batch: &mut Batch) {
    let Some(font) = dom
        .get(key)
        .and_then(|el| el.compiled.as_ref())
        .map(|compiled| compiled.font().clone())
    else {
        return;
    };
    let count = items
        .iter()
        .filter(|item| matches!(item, Item::Element(_)))
        .count();
    let owners: Vec<Key> = items.iter().map(Item::owner).collect();
    let mut index = 0;
    for item in &items {
        match item {
            Item::Element(child) => {
                let at = positioned.then_some((index, count));
                index += 1;
                let Some(el) = dom.get(*child) else {
                    continue;
                };
                if el.live() {
                    if el.flags & USES_POSITION != 0 {
                        dom.mark(*child, D_STYLE);
                    }
                    continue;
                }
                if let Some(node) = compile_tree(dom, *child, &font, at, &mut batch.moves) {
                    batch.moves.creates.push(node);
                }
            }
            Item::Run(pieces) => {
                if dom.get(pieces[0]).is_some_and(|el| el.live()) {
                    run(dom, pieces, &font, batch);
                } else {
                    let node = compile_run(dom, pieces, &font);
                    batch.moves.creates.push(node);
                }
            }
        }
    }
    let old = dom
        .get_mut(key)
        .and_then(|el| el.compiled.as_mut())
        .map(|compiled| std::mem::replace(&mut compiled.children, owners.clone()))
        .unwrap_or_default();
    if old == owners && !dom.renamed_among(&owners) {
        return;
    }
    batch.moves.children.push((
        dom.wire_id(key),
        owners.iter().map(|owner| dom.wire_id(*owner)).collect(),
    ));
    // What it no longer lists settles at the end of the flush, against what it listed before.
    batch.relisted.entry(key).or_insert(old);
}

/// The anonymous text nodes of a box compiled again.
fn runs(dom: &mut Dom, key: Key, batch: &mut Batch) {
    let Some(font) = dom
        .get(key)
        .and_then(|el| el.compiled.as_ref())
        .map(|compiled| compiled.font().clone())
    else {
        return;
    };
    for item in dom.items(key) {
        if let Item::Run(pieces) = item
            && dom.get(pieces[0]).is_some_and(|el| el.live())
        {
            run(dom, &pieces, &font, batch);
        }
    }
}

/// One anonymous text node compiled again, sent as what changed.
fn run(dom: &mut Dom, pieces: &[Key], font: &Rc<Font>, batch: &mut Batch) {
    let owner = pieces[0];
    let Some((old_style, old_text)) = dom
        .get(owner)
        .and_then(|el| el.compiled.as_ref())
        .map(|compiled| (compiled.style().clone(), compiled.text.clone()))
    else {
        return;
    };
    let node = compile_run(dom, pieces, font);
    let text_changed = *node.text != *old_text;
    let style = if old_style == node.style {
        Some(Vec::new())
    } else {
        style_changes(&old_style, &node.style)
    };
    let set = match style {
        Some(style) if style.is_empty() && !text_changed => return,
        _ if node.style.reads_current_color() && !old_style.reads_current_color() => None,
        Some(style) => {
            let style = (!style.is_empty()).then(|| style.into_iter().collect::<StyleSet>());
            Some(NodeSet {
                id: dom.wire_shared_id(owner),
                style,
                text: text_changed.then(|| node.text.clone()),
            })
        }
        None => None,
    };
    batch.record(owner, Change { node, set });
}
