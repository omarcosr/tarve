//! `<scene>` in a library built without the `scene3d` feature: each scene reports why it shows
//! nothing, and again each time the app changes its settings or entities (as with the feature but
//! no GPU).
#[path = "scene3d/input.rs"]
mod input;

use crate::renderer::Graphics;
use crate::tree::Tree;
use input::Input;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    Left,
    Right,
}

#[derive(Default)]
pub(crate) struct Scenes {
    /// Each scene reported, as the app had sent it.
    reported: HashMap<String, Input>,
    /// The scene a left press went down on: its release there clicks it.
    pressed: Option<String>,
}

impl Scenes {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn sync(
        &mut self,
        tree: &mut Tree,
        _graphics: Option<&mut Graphics>,
        _scale: f64,
    ) -> Vec<Value> {
        let ids: HashSet<String> = tree.scene_ids().cloned().collect();
        self.reported.retain(|id, _| ids.contains(id));
        ids.into_iter()
            .filter(|id| {
                if self
                    .reported
                    .get_mut(id)
                    .is_some_and(|input| input.is_current(tree, id))
                {
                    return false;
                }
                self.reported.insert(id.clone(), Input::of(tree, id));
                true
            })
            .map(|id| {
                json!({
                    "type": "scene",
                    "id": id,
                    "event": "error",
                    "message": "This build of Tarve has no 3D support: its native library was built without the `scene3d` feature.",
                })
            })
            .collect()
    }

    pub(crate) fn release(&mut self, _tree: &mut Tree) {}

    pub(crate) fn animating(&mut self) -> bool {
        false
    }

    pub(crate) fn pointer_moved(&mut self, _tree: &Tree) -> (Vec<Value>, bool) {
        (Vec::new(), false)
    }

    pub(crate) fn pointer_left(&mut self) -> Vec<Value> {
        Vec::new()
    }

    pub(crate) fn pressed(&mut self, tree: &Tree, button: Button) {
        self.pressed = (button == Button::Left)
            .then(|| tree.scene_at_pointer().map(|(scene, ..)| scene))
            .flatten();
    }

    /// A left press released on the scene it went down on clicks it.
    pub(crate) fn released(&mut self, tree: &Tree, button: Button) -> (Vec<Value>, bool) {
        if button != Button::Left {
            return (Vec::new(), false);
        }
        let events = self
            .pressed
            .take()
            .filter(|scene| tree.scene_at_pointer().is_some_and(|(at, ..)| at == *scene))
            .map(|scene| json!({"type": "click", "id": scene}))
            .into_iter()
            .collect();
        (events, false)
    }

    pub(crate) fn wheel(&mut self, _tree: &Tree, _delta: f64) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Node;

    fn node(value: Value) -> Node {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_scene_reports_again_once_the_app_changes_it_or_its_entities() {
        let mut tree = Tree::new(node(json!({
            "id": "root", "kind": "window", "children": [{
                "id": "scene", "kind": "scene", "scene3d": {},
                "children": [{"id": "turntable", "kind": "group", "scene3d": {}}],
            }],
        })));
        let mut scenes = Scenes::new();
        let mut reported = |tree: &mut Tree| -> Vec<Value> {
            scenes
                .sync(tree, None, 1.0)
                .iter()
                .map(|event| event["id"].clone())
                .collect()
        };
        assert_eq!(reported(&mut tree), [json!("scene")]);
        assert!(reported(&mut tree).is_empty(), "unchanged: not again");
        tree.set_nodes(vec![
            serde_json::from_value(json!({"id": "scene", "style": {"width": 150}})).unwrap(),
        ])
        .unwrap();
        assert!(
            reported(&mut tree).is_empty(),
            "only its box's style changed: not again"
        );
        tree.patch(vec![node(json!({
            "id": "turntable", "kind": "group", "scene3d": {"spin": [0, 1, 0]},
        }))])
        .unwrap();
        assert_eq!(reported(&mut tree), [json!("scene")], "an entity changed");
        assert!(reported(&mut tree).is_empty(), "unchanged since: not again");
        tree.patch(vec![node(json!({
            "id": "scene", "kind": "scene", "scene3d": {"background": "#203040"},
        }))])
        .unwrap();
        assert_eq!(reported(&mut tree), [json!("scene")], "its props changed");
    }
}
