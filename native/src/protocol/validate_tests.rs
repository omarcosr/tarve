use super::*;
use serde_json::json;

fn document(children: Value) -> Node {
    serde_json::from_value(json!({"id":"root","kind":"window","children":children})).unwrap()
}

/// A style shared by several nodes is checked on the first: the others still get their own
/// node checks, and the first error in document order is the one reported.
#[test]
fn a_shared_style_checked_once_leaves_each_node_its_own_checks() {
    let style = json!({"width":40,"textAlign":"center","transition":{"opacity":{"duration":100}}});
    let slider = |id: &str, max: f64, motion_from: Value| {
        json!({"id":id,"kind":"slider","style":style,"motionFrom":motion_from,
            "control":{"role":"slider","value":0,"min":0,"max":max,"step":1},"children":[]})
    };
    let valid = || slider("a", 10.0, json!({"opacity":0}));
    assert_eq!(
        validate(&document(json!([valid(), slider("b", 10.0, Value::Null)]))),
        Ok(())
    );
    assert_eq!(
        validate(&document(json!([valid(), slider("b", 0.0, Value::Null)]))),
        Err("Range control requires finite values, max > min and step > 0".into())
    );
    assert_eq!(
        validate(&document(json!([
            valid(),
            slider("b", 10.0, json!({"bogus":1}))
        ]))),
        Err("Unsupported motionFrom property on b: bogus".into())
    );
    assert_eq!(
        validate(&document(json!([valid(), valid()]))),
        Err("Invalid or duplicate id: a".into())
    );
    let wrong = json!({"textAlign":"middle"});
    assert_eq!(
        validate(&document(json!([
            {"id":"first","kind":"text","style":wrong,"children":[]},
            {"id":"second","kind":"text","style":wrong,"children":[]}
        ]))),
        Err("Invalid textAlign on first: middle".into())
    );
}

/// Checking a style takes no handle of it, so a style no node holds any more goes (the interner
/// lets it go); a style written after its check is checked again.
#[test]
fn a_checked_style_is_held_by_nothing_and_checked_again_once_written() {
    let node: Node = serde_json::from_value(
        json!({"id":"a","kind":"text","style":{"width":40,"userSelect":"text"},"children":[]}),
    )
    .unwrap();
    let handles = NodeStyle::strong_count(&node.style);
    assert_eq!(validate_patch(std::slice::from_ref(&node)), Ok(()));
    assert_eq!(
        NodeStyle::strong_count(&node.style),
        handles,
        "checking it took no handle"
    );
    let mut own: Node =
        serde_json::from_value(json!({"id":"b","kind":"text","children":[]})).unwrap();
    own.style = NodeStyle::new()
        .with(StyleKey::Width, 41)
        .with(StyleKey::UserSelect, "text");
    assert_eq!(validate_patch(std::slice::from_ref(&own)), Ok(()));
    own.style
        .set_typed(StyleKey::UserSelect, StyleValue::str("sideways"));
    assert_eq!(
        validate_patch(std::slice::from_ref(&own)),
        Err("Invalid userSelect on b: sideways".into()),
        "written in place, its only handle"
    );
}

/// A Rust app's typed nodes are refused what JSON refuses, with JSON's message, the node named
/// where JSON's message does not: a document, an update, a patch and a mutation batch.
#[test]
fn a_typed_node_is_refused_what_json_refuses() {
    let node = |value: Value| -> Node { serde_json::from_value(value).unwrap() };
    let with_children = |children: Vec<Node>| {
        let mut root = document(json!([]));
        root.children = children;
        root
    };
    let mut zero = node(json!({"id":"s","kind":"scroll","children":[]}));
    zero.extra_mut().scroll_speed = 0.0;
    let mut nan = zero.clone();
    nan.extra_mut().scroll_speed = f64::NAN;
    let mut shadow = node(json!({"id":"t","kind":"text","children":[]}));
    shadow.style = NodeStyle::new().with(
        StyleKey::TextShadow,
        value_from_json(
            StyleKey::TextShadow,
            &json!({"color":"#000000","blur":1.0e9}),
        ),
    );
    let mut bogus = node(json!({"id":"x","kind":"view","children":[]}));
    bogus.set_kind("bogus");
    let speed = "Scroll speed must be finite and greater than zero";
    let blur = "Invalid textShadow on t: expected { x?, y?, blur?, color } (blur 0..=200)";
    for (refused, json, rust) in [
        (&zero, speed.to_string(), format!("{speed} on s")),
        (&nan, speed.to_string(), format!("{speed} on s")),
        (&shadow, blur.to_string(), blur.to_string()),
        (
            &bogus,
            "Unknown component: bogus".to_string(),
            "Unknown component: bogus on x".to_string(),
        ),
    ] {
        let root = with_children(vec![refused.clone()]);
        assert_eq!(validate(&root), Err(json.clone()), "{}", refused.id);
        assert_eq!(
            validate_structure(&root),
            Err(rust.clone()),
            "{}",
            refused.id
        );
        let create = [TreeMutation::Create {
            node: Box::new(refused.clone()),
        }];
        assert_eq!(
            validate_mutations(&create),
            Err(json.clone()),
            "{}",
            refused.id
        );
        assert_eq!(
            validate_mutations_structure(&create),
            Err(rust.clone()),
            "{}",
            refused.id
        );
        let patch = std::slice::from_ref(refused);
        assert_eq!(validate_patch_structure(patch), Err(rust), "{}", refused.id);
        if refused.kind != NodeKind::Unknown {
            assert_eq!(validate_patch(patch), Err(json), "{}", refused.id);
        }
    }
    // A textAlign a patch lets through leaves its style unchecked: an update refuses it.
    let mut align = node(json!({"id":"a","kind":"text","children":[]}));
    align.style = NodeStyle::new()
        .with(StyleKey::Width, 43)
        .with(StyleKey::TextAlign, "middle");
    assert_eq!(
        validate_patch_structure(std::slice::from_ref(&align)),
        Ok(())
    );
    let root = with_children(vec![align]);
    assert_eq!(
        validate_structure(&root),
        Err("Invalid textAlign on a: middle".into())
    );
    assert_eq!(validate(&root), validate_structure(&root));
}

/// The window applies a command the bridge validated without checking it again: it leaves
/// the tree, and reports the errors the tree's own checks find, as the validating entry does.
#[test]
fn a_prevalidated_command_applies_as_the_validating_one() {
    use crate::tree::Tree;
    let start = || {
        Tree::new(document(json!([
            {"id":"list","kind":"column","children":[
                {"id":"a","kind":"text","text":"A","children":[]},
                {"id":"b","kind":"button","text":"B","children":[]}]},
            {"id":"label","kind":"text","text":"label","children":[]}
        ])))
    };
    let (mut validated, mut prevalidated) = (start(), start());
    let same = |step: &str, validated: &mut Tree, prevalidated: &mut Tree| {
        validated.compute(400.0, 300.0).unwrap();
        prevalidated.compute(400.0, 300.0).unwrap();
        assert_eq!(
            validated.snapshots_json(),
            prevalidated.snapshots_json(),
            "{step}"
        );
        assert_eq!(validated.focused, prevalidated.focused, "{step}");
        assert_eq!(
            validated.active_modal(),
            prevalidated.active_modal(),
            "{step}"
        );
    };
    same("start", &mut validated, &mut prevalidated);
    let patches = [
        json!([{"id":"label","kind":"text","text":"changed","style":{"width":120},"children":[]},
            {"id":"list","kind":"column","modal":true,"style":{"gap":4},"children":[]}]),
        json!([{"id":"missing","kind":"text","text":"x","children":[]}]),
        json!([{"id":"label","kind":"button","text":"x","children":[]}]),
    ];
    let mut applied = 0;
    for patch in patches {
        let nodes: Vec<Node> = serde_json::from_value(patch).unwrap();
        let result = validated.patch(nodes.clone());
        assert_eq!(result, prevalidated.patch_prevalidated(nodes), "patch");
        applied += usize::from(result.is_ok());
        same("patch", &mut validated, &mut prevalidated);
    }
    let batches = [
        json!([{"type":"create","node":{"id":"c","kind":"text","text":"C","children":[]}},
            {"type":"children","id":"list","children":["c","a"]},
            {"type":"remove","id":"b"},
            {"type":"patch","node":{"id":"a","kind":"text","text":"A2","children":[]}}]),
        json!([{"type":"children","id":"list","children":["missing"]}]),
        json!([{"type":"children","id":"c","children":["list"]}]),
        json!([]),
    ];
    for batch in batches {
        let mutations: Vec<TreeMutation> = serde_json::from_value(batch).unwrap();
        let result = validated.mutate(mutations.clone());
        assert_eq!(
            result,
            prevalidated.mutate_prevalidated(mutations),
            "mutate"
        );
        applied += usize::from(result.is_ok());
        same("mutate", &mut validated, &mut prevalidated);
    }
    assert_eq!(applied, 3);
}

/// A scene's GPU resources and compute passes are components a document and an update may hold.
#[test]
fn a_scene_may_hold_gpu_buffers_textures_and_compute_passes() {
    let gpu = json!([
        {"id":"cells","kind":"buffer","scene3d":{"name":"cells","size":16},"children":[]},
        {"id":"volume","kind":"texture","scene3d":{"name":"volume","size":[4,4,4]},"children":[]},
        {"id":"step","kind":"compute","scene3d":{"code":"@compute @workgroup_size(1) fn main() {}"},"children":[]}
    ]);
    let scene = json!({"id":"scene","kind":"scene","children":gpu});
    assert_eq!(validate(&document(json!([scene]))), Ok(()));
    let mutations: Vec<TreeMutation> =
        serde_json::from_value(json!([{"type":"create","node":scene}])).unwrap();
    assert_eq!(validate_mutations(&mutations), Ok(()));
}
