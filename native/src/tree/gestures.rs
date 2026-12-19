//! A two-finger pinch (touch screens, trackpads), a gesture that spans several events.
use super::*;

impl Tree {
    /// A pinch step (`phase`: "start", "move", "end", "cancel"; `delta`: the scale change since
    /// the last step) as a `pinch` event for the node with `pinch` under the pointer, which
    /// keeps it for the whole gesture. `scale` is cumulative, 1 at the start.
    pub fn pinch(&mut self, phase: &'static str, delta: f64) -> Vec<Event> {
        if phase == "start" || self.pinch_target.is_none() {
            let mut node = self.hit_root(false).and_then(|id| self.entries.key(&id));
            while let Some(id) = node {
                let entry = &self.entries[id];
                if entry.node.pinch && !entry.node.disabled {
                    break;
                }
                node = entry.parent;
            }
            self.pinch_target = node.map(|id| (self.entries.id(id).to_string(), 1.0));
            if phase != "start" && self.pinch_target.is_some() {
                // Joined mid-gesture (no start seen): report one first.
                let mut events = self.pinch_event("start");
                events.extend(self.pinch(phase, delta));
                return events;
            }
        } else if let Some((_, scale)) = self.pinch_target.as_mut() {
            *scale = (*scale * (1.0 + delta)).clamp(0.01, 100.0);
        }
        let events = self.pinch_event(if phase == "cancel" { "end" } else { phase });
        if matches!(phase, "end" | "cancel") {
            self.pinch_target = None;
        }
        events
    }
    /// A scripted pinch step (`pinch` input): `phase` `start`, `end`, `cancel`, else `move`.
    pub fn scripted_pinch(&mut self, phase: Option<&str>, delta: f64) -> Vec<Event> {
        let phase = match phase {
            Some("start") => "start",
            Some("end") => "end",
            Some("cancel") => "cancel",
            _ => "move",
        };
        self.pinch(phase, delta)
    }
    fn pinch_event(&self, phase: &'static str) -> Vec<Event> {
        let Some((id, scale)) = &self.pinch_target else {
            return vec![];
        };
        vec![
            Frequent::Pinch {
                id: id.clone(),
                phase,
                scale: *scale,
                x: self.mouse.0,
                y: self.mouse.1,
            }
            .into(),
        ]
    }
}
