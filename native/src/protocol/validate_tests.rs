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
        assert_eq!(validated.snapshots(), prevalidated.snapshots(), "{step}");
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
