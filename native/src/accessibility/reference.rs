//! The accessibility update as it was built before `AccessibilityTree::build` inherited in one
//! pass and hashed nodes structurally: whatever both are given, they must build the same.
use super::*;
use serde_json::json;

fn debug_hash(node: &AccessNode) -> u64 {
    use std::fmt::Write;
    use std::hash::Hasher;
    struct Feed(std::collections::hash_map::DefaultHasher);
    impl Write for Feed {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.write(text.as_bytes());
            Ok(())
        }
    }
    let mut feed = Feed(Default::default());
    let _ = write!(feed, "{node:?}");
    feed.0.finish()
}

fn ignored_boxes<'a>(tree: &Tree, order: &'a [String]) -> HashSet<&'a str> {
    let mut referenced: HashSet<&str> = HashSet::default();
    for entry in tree.entries.values() {
        referenced.extend(entry.node.extra().labelled_by.iter().map(String::as_str));
        if let Some(control) = &entry.node.extra().control {
            referenced.insert(control.group.as_str());
        }
    }
    if let Some(focused) = tree.focused.as_deref() {
        referenced.insert(focused);
    }
    if let Some(modal) = tree.active_modal() {
        referenced.insert(modal);
    }
    order
        .iter()
        .map(String::as_str)
        .filter(|id| {
            let node = &tree.entries[*id].node;
            *id != tree.root
                && !referenced.contains(id)
                && (tree.hidden(*id)
                    || (matches!(node.kind.as_str(), "view" | "row" | "column")
                        && node.extra().control.is_none()
                        && !node.modal
                        && node.extra().labelled_by.is_empty()
                        && node.text.is_empty()
                        && !node.takes_focus()))
        })
        .collect()
}

fn push_children(
    builder: &AccessibilityTree,
    tree: &Tree,
    ignored: &HashSet<&str>,
    children: &[String],
    out: &mut Vec<NodeId>,
) {
    for child in children {
        if ignored.contains(child.as_str()) {
            if let Some(entry) = tree.entries.get(child) {
                let inside: Vec<String> =
                    tree.entries.child_ids(entry).map(str::to_string).collect();
                push_children(builder, tree, ignored, &inside, out);
            }
        } else if let Some(id) = builder.ids.get(child) {
            out.push(*id);
        }
    }
}

fn effectively_disabled(tree: &Tree, id: &str) -> bool {
    let mut current = Some(id);
    while let Some(current_id) = current {
        let entry = &tree.entries[current_id];
        if entry.node.disabled {
            return true;
        }
        current = tree.entries.parent_of(entry);
    }
    false
}

fn effectively_inert(tree: &Tree, id: &str) -> bool {
    let mut current = Some(id);
    while let Some(current_id) = current {
        let entry = &tree.entries[current_id];
        if entry.node.inert {
            return true;
        }
        current = tree.entries.parent_of(entry);
    }
    false
}

fn hidden(tree: &Tree, id: &str, modal: Option<&str>) -> bool {
    if tree.is_virtual_parked(id) || tree.hidden(id) {
        return true;
    }
    let mut current = Some(id);
    while let Some(current_id) = current {
        let entry = &tree.entries[current_id];
        if entry
            .node
            .string(crate::protocol::StyleKey::Display, "flex")
            == "none"
            || entry.node.inert
        {
            return true;
        }
        current = tree.entries.parent_of(entry);
    }
    modal.is_some_and(|modal_id| {
        id != tree.root
            && !tree.is_descendant_of(id, modal_id)
            && !tree.is_descendant_of(modal_id, id)
    })
}

fn has_scroll_ancestor(tree: &Tree, id: &str) -> bool {
    let mut parent = tree.entries.parent_of(&tree.entries[id]);
    while let Some(parent_id) = parent {
        let entry = &tree.entries[parent_id];
        if matches!(entry.node.kind.as_str(), "scroll" | "textarea")
            && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0)
        {
            return true;
        }
        parent = tree.entries.parent_of(entry);
    }
    false
}

fn build(
    builder: &mut AccessibilityTree,
    tree: &mut Tree,
    title: &str,
    scale_factor: f64,
) -> TreeUpdate {
    if let Err(message) = tree.finish_deferred_subtrees(std::time::Duration::MAX) {
        tree.warnings.push(message);
    }
    builder.reverse.clear();
    builder.text_run_starts.clear();
    let order: Vec<String> = tree
        .order()
        .iter()
        .map(|&key| tree.entries.id(key).to_string())
        .collect();
    for native_id in &order {
        builder.native_id_for(native_id);
    }

    let modal = tree.active_modal().map(str::to_string);
    let root_id = builder.ids[&tree.root];
    let ignored = ignored_boxes(tree, &order);
    let mut nodes = Vec::with_capacity(tree.entries.len() * 2);

    for native_id in &order {
        if ignored.contains(native_id.as_str()) {
            continue;
        }
        let (
            tarve_node,
            entry_children,
            entry_scroll_x,
            entry_scroll,
            entry_scroll_max_x,
            entry_scroll_max,
        ) = {
            let entry = &tree.entries[native_id];
            (
                entry.node.clone(),
                tree.entries
                    .child_ids(entry)
                    .map(str::to_string)
                    .collect::<Vec<_>>(),
                entry.scroll_x,
                entry.scroll,
                entry.scroll_max_x,
                entry.scroll_max,
            )
        };
        let role = AccessibilityTree::role(&tarve_node);
        let id = builder.ids[native_id];
        let mut node = AccessNode::new(role);

        if native_id == &tree.root {
            node.set_label(title);
            node.set_transform(Affine::scale(scale_factor));
        }
        if let Some(rect) = tree.visible_rect(native_id)
            && [rect.x0, rect.y0, rect.x1, rect.y1]
                .iter()
                .all(|value| value.is_finite())
        {
            node.set_bounds(Rect {
                x0: rect.x0,
                y0: rect.y0,
                x1: rect.x1,
                y1: rect.y1,
            });
        }

        let mut children: Vec<NodeId> = Vec::with_capacity(entry_children.len());
        push_children(builder, tree, &ignored, &entry_children, &mut children);

        if let Some(control) = &tarve_node.extra().control {
            if !control.label.is_empty() {
                if control.role == "label" {
                    node.set_value(&control.label);
                } else {
                    node.set_label(&control.label);
                }
            }
            if !control.description.is_empty() {
                node.set_description(&control.description);
            }
            AccessibilityTree::apply_control_state(&mut node, control);
            if !control.group.is_empty()
                && let Some(group) = builder.ids.get(&control.group).copied()
            {
                node.set_member_of(group);
                if control.role == "radio" {
                    let radio_group: Vec<NodeId> = order
                        .iter()
                        .filter(|candidate| {
                            tree.entries[*candidate]
                                .node
                                .extra()
                                .control
                                .as_ref()
                                .is_some_and(|candidate_control| {
                                    candidate_control.role == "radio"
                                        && candidate_control.group == control.group
                                })
                        })
                        .filter_map(|candidate| builder.ids.get(candidate).copied())
                        .collect();
                    node.set_radio_group(radio_group);
                }
            }
        }

        if !tarve_node.extra().labelled_by.is_empty() {
            let labels: Vec<NodeId> = tarve_node
                .extra()
                .labelled_by
                .iter()
                .filter_map(|label| builder.ids.get(label).copied())
                .collect();
            if !labels.is_empty() {
                node.set_labelled_by(labels);
            }
        }

        match tarve_node.kind.as_str() {
            "markdown" if !tarve_node.text.is_empty() => {
                let value = tarve_node
                    .rich
                    .as_ref()
                    .and_then(|rich| {
                        rich.accessibility_text(&tarve_node.text, 0..tarve_node.text.len())
                    })
                    .unwrap_or_else(|| tarve_node.text.clone());
                node.set_value(value);
            }
            "text" | "code" | "diff" if !tarve_node.text.is_empty() => {
                node.set_value(&tarve_node.text)
            }
            "button"
                if tarve_node
                    .extra()
                    .control
                    .as_ref()
                    .is_none_or(|control| control.label.is_empty())
                    && !tarve_node.text.is_empty() =>
            {
                node.set_label(&tarve_node.text)
            }
            "input" | "textarea" => {
                if tarve_node.read_only {
                    node.set_read_only();
                }
                if !tarve_node.extra().placeholder.is_empty() {
                    node.set_placeholder(&tarve_node.extra().placeholder);
                }
                if let Some(value) = AccessibilityTree::text_value(&tarve_node) {
                    node.set_value(&value);
                    let runs = builder.build_text_runs(tree, native_id, &value);
                    children.extend(runs.iter().map(|run| run.id));
                    if !runs.is_empty() {
                        if let Some((anchor, focus)) = tree.accessibility_text_selection(native_id)
                        {
                            let original = tarve_node.extra().value.as_deref().unwrap_or("");
                            let anchor_character =
                                AccessibilityTree::byte_to_character(original, anchor);
                            let focus_character =
                                AccessibilityTree::byte_to_character(original, focus);
                            if let (Some(anchor), Some(focus)) = (
                                AccessibilityTree::text_position(&runs, anchor_character),
                                AccessibilityTree::text_position(&runs, focus_character),
                            ) {
                                node.set_text_selection(TextSelection { anchor, focus });
                            }
                        }
                        nodes.extend(runs.into_iter().map(|run| (run.id, run.node)));
                    }
                }
            }
            _ => {}
        }
        if let Some(client) = tarve_node.extra().text_client.as_deref() {
            let origin = tree.visible_rect(native_id).map(|rect| (rect.x0, rect.y0));
            builder.text_client(
                native_id,
                (client, origin),
                &mut node,
                &mut children,
                &mut nodes,
            );
        }

        if !children.is_empty() {
            node.set_children(children);
        }

        if effectively_disabled(tree, native_id) {
            node.set_disabled();
        }
        if hidden(tree, native_id, modal.as_deref())
            || tarve_node
                .extra()
                .control
                .as_ref()
                .is_some_and(|control| control.role == "otpSlot")
        {
            node.set_hidden();
        }
        if tarve_node.modal {
            node.set_modal();
        }
        if matches!(tarve_node.kind.as_str(), "scroll" | "textarea") {
            node.set_clips_children();
            if entry_scroll_max_x > 0.0 {
                node.set_scroll_x(entry_scroll_x);
                node.set_scroll_x_min(0.0);
                node.set_scroll_x_max(entry_scroll_max_x);
            }
            if entry_scroll_max > 0.0 {
                node.set_scroll_y(entry_scroll);
                node.set_scroll_y_min(0.0);
                node.set_scroll_y_max(entry_scroll_max);
            }
        }

        if let Some(control) = &tarve_node.extra().control {
            match control.role.as_str() {
                "alert" => node.set_live(Live::Assertive),
                "status" => node.set_live(Live::Polite),
                _ => {}
            }
        }

        if AccessibilityTree::is_form_target(&tarve_node)
            && let Some(field) = builder.field_context(tree, native_id)
        {
            if let Some(label) = field.label {
                node.set_labelled_by([label]);
            }
            if let Some(description) = field.description {
                node.set_described_by([description]);
            }
            if let Some(error) = field.error {
                node.set_error_message(error);
                node.set_invalid(Invalid::True);
            }
            let fallback_description = field.error_text.or(field.description_text);
            if let Some(field_description) = fallback_description {
                let existing = tarve_node
                    .extra()
                    .control
                    .as_ref()
                    .map(|control| control.description.as_str())
                    .filter(|value| !value.is_empty());
                if existing != Some(field_description.as_str()) {
                    let combined = existing
                        .map(|value| format!("{value}. {field_description}"))
                        .unwrap_or(field_description);
                    node.set_description(combined);
                } else {
                    node.set_description(field_description);
                }
            }
            if field.required {
                node.set_required();
            }
        }

        if !effectively_disabled(tree, native_id) && !effectively_inert(tree, native_id) {
            if tarve_node.takes_focus() || tree.is_focus_stop(native_id) {
                node.add_action(Action::Focus);
            }
            let invokable = tarve_node.kind == "button"
                || (tarve_node.kind == "pressable"
                    && (tarve_node.focusable || tarve_node.extra().control.is_some()));
            if !tarve_node.modal && invokable {
                node.add_action(Action::Click);
            }
            if matches!(tarve_node.kind.as_str(), "input" | "textarea") {
                node.add_action(Action::SetValue);
                node.add_action(Action::ReplaceSelectedText);
                if tree.user_select_mode(native_id) != crate::tree::UserSelectMode::None {
                    node.add_action(Action::SetTextSelection);
                }
            }
            if tarve_node.extra().text_client.is_some() {
                node.add_action(Action::SetTextSelection);
            }
            if matches!(tarve_node.kind.as_str(), "slider" | "splitter") {
                node.add_action(Action::SetValue);
                node.add_action(Action::Increment);
                node.add_action(Action::Decrement);
            }
            if let Some(expanded) = tarve_node
                .extra()
                .control
                .as_ref()
                .and_then(|control| control.expanded)
            {
                if expanded {
                    node.add_action(Action::Collapse);
                } else {
                    node.add_action(Action::Expand);
                }
            }
            if matches!(tarve_node.kind.as_str(), "scroll" | "textarea")
                && (entry_scroll_max > 0.0 || entry_scroll_max_x > 0.0)
            {
                if entry_scroll_max_x > 0.0 {
                    node.add_action(Action::ScrollLeft);
                    node.add_action(Action::ScrollRight);
                }
                if entry_scroll_max > 0.0 {
                    node.add_action(Action::ScrollUp);
                    node.add_action(Action::ScrollDown);
                }
                node.add_action(Action::SetScrollOffset);
            }
            if has_scroll_ancestor(tree, native_id) {
                node.add_action(Action::ScrollIntoView);
            }
        }

        nodes.push((id, node));
    }

    let focus = tree
        .focused
        .as_ref()
        .filter(|focused| !ignored.contains(focused.as_str()))
        .and_then(|focused| builder.ids.get(focused).copied())
        .or_else(|| {
            tree.active_modal()
                .and_then(|modal| builder.ids.get(modal).copied())
        })
        .unwrap_or(root_id);
    let full = builder.sent.is_empty();
    let nodes = if full {
        builder.sent = nodes
            .iter()
            .map(|(id, node)| (*id, debug_hash(node)))
            .collect();
        nodes
    } else {
        let current: HashSet<NodeId> = nodes.iter().map(|(id, _)| *id).collect();
        builder.sent.retain(|id, _| current.contains(id));
        nodes
            .into_iter()
            .filter(|(id, node)| {
                let hash = debug_hash(node);
                if builder.sent.get(id) == Some(&hash) {
                    return false;
                }
                builder.sent.insert(*id, hash);
                true
            })
            .collect()
    };
    let tree = full.then(|| {
        let mut info = TreeInfo::new(root_id);
        info.toolkit_name = Some("Tarve".into());
        info.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
        info
    });
    TreeUpdate {
        nodes,
        tree,
        tree_id: TreeId::ROOT,
        focus,
    }
}

/// Row `index` of the document as of `step`: each kind of node the update projects, a few
/// of them changing from one step to the next.
fn row(index: usize, step: usize) -> serde_json::Value {
    let id = |part: &str| format!("{part}-{index}");
    let changed = index % 7 == step % 7;
    let label = if changed {
        format!("Row {index} at {step}")
    } else {
        format!("Row {index}")
    };
    let notes = format!("{label}\nsecond line\nthird");
    let read_only = index.is_multiple_of(3);
    let disabled = index % 32 == 6;
    let display = if changed { "flex" } else { "none" };
    let error = if changed { "Required" } else { "Invalid" };
    let volume = (index + step) % 10;
    let radios: Vec<serde_json::Value> = (0..3)
        .map(|choice| {
            let checked = choice == step % 3;
            json!({"id":format!("radio-{index}-{choice}"),"kind":"pressable",
                "control":{"role":"radio","label":format!("Choice {choice}"),"group":id("radios"),
                "checked":checked},"children":[]})
        })
        .collect();
    let content = match index % 16 {
        0 => json!({"id":id("text"),"kind":"text","text":label,"children":[]}),
        1 => json!({"id":id("button"),"kind":"button","text":label,"children":[]}),
        2 => json!({"id":id("input"),"kind":"input","value":label,"placeholder":"Name",
            "readOnly":read_only,"children":[]}),
        3 => json!({"id":id("notes"),"kind":"textarea","value":notes,
            "style":{"width":160,"height":40},"children":[]}),
        4 => json!({"id":id("check"),"kind":"pressable",
            "control":{"role":"checkbox","label":label,"checked":changed},"children":[]}),
        5 => json!({"id":id("radios"),"kind":"column",
            "control":{"role":"radiogroup","label":"Choice"},"children":radios}),
        6 => {
            json!({"id":id("off"),"kind":"view","disabled":disabled,"inert":index % 64 == 22,"children":[
            {"id":id("off-button"),"kind":"button","text":label,"children":[]}]})
        }
        7 => json!({"id":id("gone"),"kind":"view","style":{"display":display},"children":[
            {"id":id("gone-text"),"kind":"text","text":label,"children":[]}]}),
        8 => {
            json!({"id":id("scroll"),"kind":"scroll","style":{"width":120,"height":30},"children":[
            {"id":id("scroll-content"),"kind":"view","style":{"height":90,"shrink":0},"children":[
                {"id":id("scroll-button"),"kind":"button","text":label,"children":[]}]}]})
        }
        9 => json!({"id":id("field"),"kind":"column",
            "control":{"role":"field","label":"Email","required":true},"children":[
            {"id":id("field-label"),"kind":"view","control":{"role":"label","label":"Email"},
                "children":[]},
            {"id":id("field-input"),"kind":"input","inputType":"email","value":label,"children":[]},
            {"id":id("field-error"),"kind":"text","text":"Invalid",
                "control":{"role":"alert","label":error},"children":[]}]}),
        10 => json!({"id":id("slider"),"kind":"slider",
            "control":{"role":"slider","label":"Volume","value":volume,"min":0,"max":10,"step":1},
            "children":[]}),
        11 => {
            let shown = if index % 32 == 11 {
                json!({"visibility":"visible"})
            } else {
                json!({})
            };
            json!({"id":id("box"),"kind":"view",
                "style":{"visibility":if changed {"hidden"} else {"visible"}},"children":[
                {"id":id("box-inner"),"kind":"row","children":[
                    {"id":id("box-text"),"kind":"text","text":label,"style":shown,"children":[]},
                    {"id":id("box-button"),"kind":"button","text":label,"children":[]}]}]})
        }
        12 => json!({"id":id("named"),"kind":"input","labelledBy":[id("name-label")],
            "children":[]}),
        13 => json!({"id":id("press"),"kind":"pressable","focusable":true,"children":[
            {"id":id("press-text"),"kind":"text","text":label,"children":[]}]}),
        14 => json!({"id":id("menu"),"kind":"pressable",
            "control":{"role":"menuitem","label":label,"checked":changed,"expanded":read_only},
            "children":[]}),
        _ => json!({"id":id("tab"),"kind":"pressable",
            "control":{"role":"tab","label":label,"selected":changed},"children":[]}),
    };
    let mut children = vec![content];
    // An editor the app draws: its value read as a text box's.
    if index % 16 == 13 {
        children.push(json!({"id":id("client"),"kind":"view","focusTarget":true,
            "textClient":{"multiline":true,"readOnly":read_only,"value":notes,
                "selection":{"anchor":1,"focus":3 + step % 5}},
            "style":{"width":160,"height":20},"children":[]}));
    }
    if index % 16 == 12 {
        children.insert(
            0,
            json!({"id":id("name-label"),"kind":"view",
                "control":{"role":"label","label":"Name"},"children":[]}),
        );
    }
    json!({"id":id("row"),"kind":"row","style":{"height":24,"shrink":0},"children":children})
}

fn document(rows: std::ops::Range<usize>, step: usize, modal: bool) -> TarveNode {
    let rows: Vec<serde_json::Value> = rows.map(|index| row(index, step)).collect();
    let feed_row = |id: &str| {
        json!({"id":id,"kind":"row","style":{"height":40,"shrink":0},"children":[
            {"id":format!("{id}-text"),"kind":"text","text":id,"children":[]}]})
    };
    let mut children = vec![
        json!({"id":"list","kind":"scroll","style":{"flex":1,"minHeight":0},
            "children":[{"id":"rows","kind":"column","style":{"shrink":0},"children":rows}]}),
        json!({"id":"feed","kind":"scroll","style":{"width":240,"height":80},
            "control":{"role":"virtualList","value":0},
            "virtualList":{"estimatedItemHeight":40,"itemCount":2,"windowStart":0,"windowEnd":1,
                "renderedKeys":["s:visible"],"retainedKey":"s:parked"},
            "children":[{"id":"feed-content","kind":"column","style":{"width":"100%"},"children":[
                feed_row("visible-row"),
                {"id":"feed-after","kind":"view","style":{"height":40,"shrink":0},"children":[]},
                feed_row("parked-row")]}]}),
    ];
    if modal {
        children.push(json!({"id":"overlay","kind":"column",
            "control":{"role":"group","label":"Overlay"},"children":[
            {"id":"dialog","kind":"column","modal":true,"children":[
                {"id":"dialog-text","kind":"text","text":"Sure?","children":[]},
                {"id":"dialog-ok","kind":"button","text":"OK","children":[]}]}]}));
    }
    serde_json::from_value(json!({"id":"root","kind":"window","children":children})).unwrap()
}

/// The same document, changed the same way, built by the reference and by `build`.
struct Pair {
    reference_tree: Tree,
    tree: Tree,
    reference: AccessibilityTree,
    built: AccessibilityTree,
}

impl Pair {
    fn check(&mut self, step: &str, change: impl Fn(&mut Tree)) -> TreeUpdate {
        for tree in [&mut self.reference_tree, &mut self.tree] {
            change(tree);
            tree.compute(800.0, 600.0).unwrap();
        }
        let expected = build(
            &mut self.reference,
            &mut self.reference_tree,
            "Window",
            1.25,
        );
        let update = self.built.build(&mut self.tree, "Window", 1.25);
        assert_eq!(update.focus, expected.focus, "{step}: focus");
        assert_eq!(update.tree, expected.tree, "{step}: tree");
        assert_eq!(
            update.nodes.len(),
            expected.nodes.len(),
            "{step}: nodes sent"
        );
        for (node, expected) in update.nodes.iter().zip(&expected.nodes) {
            assert_eq!(node, expected, "{step}: node");
        }
        let (built, reference) = (&self.built, &self.reference);
        assert_eq!(built.ids, reference.ids, "{step}: ids");
        assert_eq!(built.text_ids, reference.text_ids, "{step}: text ids");
        assert_eq!(built.reverse, reference.reverse, "{step}: ids resolved");
        assert_eq!(
            built.text_run_starts, reference.text_run_starts,
            "{step}: text run starts"
        );
        assert_eq!(built.next_id, reference.next_id, "{step}: next id");
        let held = |state: &AccessibilityTree| {
            let mut ids: Vec<NodeId> = state.sent.keys().copied().collect();
            ids.sort();
            ids
        };
        assert_eq!(held(built), held(reference), "{step}: nodes held as sent");
        update
    }
}

#[test]
fn builds_the_same_updates_as_the_reference_on_a_large_document() {
    let mut pair = Pair {
        reference_tree: Tree::new(document(0..2_000, 0, false)),
        tree: Tree::new(document(0..2_000, 0, false)),
        reference: AccessibilityTree::default(),
        built: AccessibilityTree::default(),
    };
    let first = pair.check("first", |_| {});
    assert!(first.tree.is_some() && first.nodes.len() > 2_000);
    assert!(pair.tree.is_virtual_parked("parked-row-text"));
    assert!(pair.check("unchanged", |_| {}).nodes.is_empty());
    for step in 1..4 {
        let changed = pair.check(&format!("step {step}"), |tree| {
            tree.update(document(0..2_000, step, false))
        });
        assert!(!changed.nodes.is_empty());
    }
    pair.check("focus", |tree| {
        let _ = tree.focus("notes-19");
    });
    let modal = pair.check("modal", |tree| tree.update(document(0..2_000, 3, true)));
    let overlay = pair.built.ids["overlay"];
    assert!(
        modal
            .nodes
            .iter()
            .any(|(id, node)| *id == overlay && !node.is_hidden())
    );
    pair.check("scrolled", |tree| {
        tree.pointer_move(100.0, 100.0);
        tree.wheel_2d(0.0, 900.0);
    });
    pair.check("rows removed", |tree| {
        tree.update(document(500..1_800, 3, true))
    });
    pair.check("rows back", |tree| {
        tree.update(document(0..2_100, 4, false))
    });
    pair.reference.sent.clear();
    pair.built.sent.clear();
    assert!(pair.check("client again", |_| {}).tree.is_some());
}
