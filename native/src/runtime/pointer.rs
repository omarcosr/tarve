//! Pointer input the tree does not see as is: DOM-style `pointer` events, and two-finger
//! pinches from a trackpad (macOS) or a touch screen (`crate::touch`).
use super::*;

impl App {
    /// A DOM-style `pointer` event at the pointer, on the deepest node under it.
    pub(super) fn dom_pointer_event(&self, phase: &'static str, extra: PointerExtra) -> Event {
        Frequent::Pointer {
            phase,
            // A node holding pointer capture gets the presses too, as in the DOM.
            id: self
                .tree
                .pointer_capture()
                .map(str::to_string)
                .or_else(|| self.tree.hover_path().last().cloned()),
            x: self.tree.mouse.0,
            y: self.tree.mouse.1,
            keys: Keys {
                ctrl: self.modifiers.control_key(),
                alt: self.modifiers.alt_key(),
                shift: self.modifiers.shift_key(),
                meta: self.modifiers.super_key(),
            },
            extra,
        }
        .into()
    }
    /// A pinch step as `pinch` events for the pinchable node under the pointer.
    pub(super) fn pinch(&mut self, phase: winit::event::TouchPhase, delta: f64) -> Vec<Event> {
        let phase = match phase {
            winit::event::TouchPhase::Started => "start",
            winit::event::TouchPhase::Moved => "move",
            winit::event::TouchPhase::Ended => "end",
            winit::event::TouchPhase::Cancelled => "cancel",
        };
        self.tree.pinch(phase, delta)
    }
}
