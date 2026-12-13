use crate::protocol::{Node, NodeKey};
use crate::tree::{SharedNode, Tree};
use std::sync::Arc;

/// What the 3D world reads of what the app sent for a scene: its settings, and its entities'
/// kind, settings and structure. Its box's style and layout are left out, as an `<img>` tries
/// again only for a new `src`: a failed scene whose box animates is not made again each frame.
/// Each node's version is held, with its depth, in document order.
pub(super) struct Input(Vec<(Arc<Node>, usize)>);

impl Input {
    pub(super) fn of(tree: &Tree, scene: &str) -> Self {
        let mut nodes = Vec::new();
        Self::walk(tree, scene, |node, depth| {
            nodes.push((node.version(), depth));
            true
        });
        Self(nodes)
    }

    /// Whether the app sent nothing the world reads since: checked each frame a failed scene
    /// syncs, without copying. A node written again with the same such values is held at its
    /// new version, so that the next check finds it by address.
    pub(super) fn is_current(&mut self, tree: &Tree, scene: &str) -> bool {
        let mut held = self.0.iter_mut();
        Self::walk(tree, scene, |node, depth| {
            let Some((version, at)) = held.next() else {
                return false;
            };
            if *at != depth {
                return false;
            }
            if std::ptr::eq(Arc::as_ptr(version), &**node) {
                return true;
            }
            if !read_alike(version, node) {
                return false;
            }
            *version = node.version();
            true
        }) && held.next().is_none()
    }

    /// `visit`s the scene's node and its entities' in document order, with their depth, while
    /// it returns true; false when it stopped. Other nodes and theirs are skipped, as
    /// `World::sync` skips them.
    fn walk(tree: &Tree, scene: &str, mut visit: impl FnMut(&SharedNode, usize) -> bool) -> bool {
        let Some(entry) = tree.entries.get(scene) else {
            return true;
        };
        if !visit(&entry.node, 0) {
            return false;
        }
        let mut stack: Vec<(NodeKey, usize)> =
            entry.children.iter().rev().map(|key| (*key, 1)).collect();
        while let Some((key, depth)) = stack.pop() {
            let Some(entry) = tree.entries.get(key) else {
                continue;
            };
            if !entry.node.kind.is_scene_entity() {
                continue;
            }
            if !visit(&entry.node, depth) {
                return false;
            }
            stack.extend(entry.children.iter().rev().map(|key| (*key, depth + 1)));
        }
        true
    }
}

/// Whether the 3D world reads the same of both nodes.
fn read_alike(a: &Node, b: &Node) -> bool {
    a.id == b.id
        && a.kind == b.kind
        && a.extra().scene3d == b.extra().scene3d
        && a.extra().src == b.extra().src
}
