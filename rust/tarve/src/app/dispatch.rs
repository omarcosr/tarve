//! A native event of an element, taken apart into its handler's payload (app/element-events.ts):
//! the payload is moved out of the event, and a handler that reads it in place (`onWheel`,
//! `onContextMenu`) gives native its answer.
use super::Core;
use super::backend::Backend;
use crate::dom::{self, D_VALUE};
use crate::event::*;
use std::any::Any;
use tarve_native::host::{
    Click, Command, Context, DataDragOver, DiffShowMore, DiffToggleFile, DragDrop, DragStart,
    Escape, FileDragEnter, Frequent, Hover, Key, MarkdownLink, PointerEvent, Target, TextValue,
    ValueChange, VirtualListFocus, VirtualListRows, VirtualListScrollToItem, WheelEvent,
};

/// A drag under way: where its source last was, the drop target under it, and the source's drag
/// handlers from its start (a source removed mid-drag still hears its end).
pub(crate) struct Drag {
    x: f64,
    y: f64,
    over: Option<String>,
    on_move: Option<Handler>,
    on_end: Option<Handler>,
}

impl<B: Backend> Core<B> {
    /// Calls the handler `on` of the element whose node is `id` with `payload`; the payload back
    /// when the handler read it in place, and whether there was one.
    fn deliver<P: 'static>(&self, id: &str, on: On<P>, payload: P) -> (bool, Option<P>) {
        let mut slot = Some(payload);
        match self.deliver_slot(id, on.name, &mut slot) {
            None => (false, None),
            Some(returned) => (true, slot.filter(|_| returned)),
        }
    }

    /// `deliver` for every payload type (the handler takes `&mut dyn Any` already): whether the
    /// element had the handler, and whether it returned.
    fn deliver_slot(&self, id: &str, name: &'static str, slot: &mut dyn Any) -> Option<bool> {
        let handler = dom::with(|dom| dom.handler_of(id, name))?;
        Some(self.call_slot(&handler, slot))
    }

    fn call<P: 'static>(&self, handler: Option<&Handler>, _: On<P>, payload: P) {
        if let Some(handler) = handler {
            self.call_slot(handler, &mut Some(payload));
        }
    }

    /// Runs `handler` on `slot` guarded; whether it returned.
    fn call_slot(&self, handler: &Handler, slot: &mut dyn Any) -> bool {
        let mut returned = false;
        self.guard(|| {
            (handler.borrow_mut())(slot);
            returned = true;
        });
        returned
    }

    /// An event naming an element.
    pub(crate) fn element_event(&mut self, event: Event) {
        match event {
            Event::Click(Click { id, pointer, index }) => {
                self.deliver(&id, ON_CLICK, pointer.unwrap_or(NO_POINTER));
                self.deliver(&id, ON_SCENE_CLICK, index);
            }
            Event::PointerDown(PointerEvent { id, details }) => {
                self.deliver(&id, ON_POINTER_DOWN, details);
            }
            Event::PointerUp(PointerEvent { id, details }) => {
                self.deliver(&id, ON_POINTER_UP, details);
            }
            Event::PointerCancel(PointerEvent { id, details }) => {
                self.deliver(&id, ON_POINTER_CANCEL, details);
            }
            Event::DoubleClick(PointerEvent { id, details }) => {
                self.deliver(&id, ON_DOUBLE_CLICK, details);
            }
            Event::Wheel(WheelEvent { id, details, turn }) => {
                // Native holds the turn until it hears whether a handler took it.
                let (_, wheel) = self.deliver(
                    &id,
                    ON_WHEEL,
                    Wheel::new(details, turn.delta_x, turn.delta_y),
                );
                let consumed = wheel.is_some_and(|wheel| wheel.default_prevented());
                self.send(crate::api::wrap(
                    &crate::api::event_window(),
                    Command::WheelResult {
                        seq: turn.seq,
                        consumed,
                    },
                ));
            }
            Event::Context(Context { id, seq, x, y }) => {
                let (_, menu) = self.deliver(&id, ON_CONTEXT_MENU, ContextMenu::new(x, y));
                if let Some(seq) = seq {
                    let prevented = menu.is_some_and(|menu| menu.default_prevented());
                    self.send(crate::api::wrap(
                        &crate::api::event_window(),
                        Command::ContextResult { seq, prevented },
                    ));
                }
            }
            Event::LongPress(Target { id }) => {
                self.deliver(&id, ON_LONG_PRESS, ());
            }
            Event::Outside(Target { id }) => {
                self.deliver(&id, ON_OUTSIDE_CLICK, ());
            }
            Event::Submit(TextValue { id, value, .. }) => {
                self.deliver(&id, ON_SUBMIT, value);
            }
            Event::Paste(mut paste) => {
                let id = std::mem::take(&mut paste.id);
                match paste.text.take() {
                    Some(text) => {
                        self.deliver(&id, ON_PASTE_TEXT, text);
                    }
                    None if paste.files.as_ref().is_some_and(|files| !files.is_empty())
                        || paste.image.is_some() =>
                    {
                        self.deliver(&id, ON_PASTE, paste);
                    }
                    None => {}
                }
            }
            Event::Change(TextValue { id, value, edits }) => self.change(&id, value, edits),
            Event::ValueChange(ValueChange { id, value }) => {
                self.deliver(&id, ON_VALUE_CHANGE, value);
            }
            Event::VirtualListLayout(VirtualListRows { id, items }) => {
                self.deliver(&id, ON_VIRTUAL_LIST_LAYOUT, items);
            }
            Event::VirtualListScrollToItem(VirtualListScrollToItem {
                id,
                index,
                offset,
                smooth,
            }) => {
                self.deliver(&id, ON_VIRTUAL_LIST_SCROLL_TO_ITEM, (index, offset, smooth));
            }
            Event::VirtualListFocus(VirtualListFocus { id, key }) => {
                self.deliver(&id, ON_VIRTUAL_LIST_FOCUS, key);
            }
            Event::PointerLeave(Target { id }) => {
                self.deliver(&id, ON_POINTER_LEAVE, ());
            }
            Event::FileDragEnter(FileDragEnter { id, paths }) => {
                self.deliver(&id, ON_FILE_DRAG_ENTER, paths);
            }
            Event::FileDragLeave(Target { id }) => {
                self.deliver(&id, ON_FILE_DRAG_LEAVE, ());
            }
            Event::FileDrop(mut drop) => {
                if let Some(id) = drop.id.take() {
                    self.deliver(&id, ON_FILE_DROP, drop);
                }
            }
            Event::DataDragEnter(mut enter) => {
                let id = std::mem::take(&mut enter.id);
                self.deliver(&id, ON_DATA_DRAG_ENTER, enter);
            }
            Event::DataDragOver(DataDragOver { id, x, y }) => {
                self.deliver(&id, ON_DATA_DRAG_OVER, Point { x, y });
            }
            Event::DataDragLeave(Target { id }) => {
                self.deliver(&id, ON_DATA_DRAG_LEAVE, ());
            }
            Event::DataDrop(mut drop) => {
                let id = std::mem::take(&mut drop.id);
                self.deliver(&id, ON_DATA_DROP, drop);
            }
            Event::Hover(Hover { entered, id, index }) => {
                self.deliver(&id, ON_HOVER, entered);
                self.deliver(
                    &id,
                    if entered {
                        ON_MOUSE_ENTER
                    } else {
                        ON_MOUSE_LEAVE
                    },
                    (),
                );
                self.deliver(&id, ON_SCENE_HOVER, (entered, index));
            }
            Event::Key(Key { id, key }) => {
                self.deliver(&id, ON_KEY_DOWN, key);
            }
            Event::SelectionChange(mut change) => {
                let id = std::mem::take(&mut change.id);
                self.deliver(&id, ON_SELECTION_CHANGE, change);
            }
            Event::TextInput(mut entry) => {
                let id = std::mem::take(&mut entry.id);
                self.deliver(&id, ON_TEXT_INPUT, entry);
            }
            Event::Composition(mut composition) => {
                let id = std::mem::take(&mut composition.id);
                self.deliver(&id, ON_COMPOSITION, composition);
            }
            Event::TextCommand(mut command) => {
                let id = std::mem::take(&mut command.id);
                self.deliver(&id, ON_TEXT_COMMAND, command);
            }
            Event::TextKey(mut key) => {
                let id = std::mem::take(&mut key.id);
                self.deliver(&id, ON_TEXT_KEY, key);
            }
            Event::Blur(Target { id }) => {
                self.deliver(&id, ON_BLUR, ());
            }
            Event::Focus(Target { id }) => {
                self.deliver(&id, ON_FOCUS, ());
            }
            Event::FocusEnter(mut focus) => {
                let id = std::mem::take(&mut focus.id);
                self.deliver(&id, ON_FOCUS_ENTER, focus);
            }
            Event::FocusLeave(mut focus) => {
                let id = std::mem::take(&mut focus.id);
                self.deliver(&id, ON_FOCUS_LEAVE, focus);
            }
            Event::TypeAhead(mut type_ahead) => {
                let id = std::mem::take(&mut type_ahead.id);
                self.deliver(&id, ON_TYPE_AHEAD, type_ahead);
            }
            Event::ImageError(mut error) => {
                let id = std::mem::take(&mut error.id);
                let report = format!("image '{}': {}", error.src, error.message);
                // An image without `onError` fails loudly; one that handles it does not.
                if !self.deliver(&id, ON_IMAGE_ERROR, error).0 {
                    eprintln!("tarve: {report}");
                }
            }
            Event::ImageLoad(mut load) => {
                let id = std::mem::take(&mut load.id);
                self.deliver(&id, ON_IMAGE_LOAD, load);
            }
            Event::MotionComplete(mut motion) => {
                let id = std::mem::take(&mut motion.id);
                self.deliver(&id, ON_TRANSITION_END, motion);
            }
            Event::MotionSettled(mut motion) => {
                let id = std::mem::take(&mut motion.id);
                self.deliver(&id, ON_MOTION_SETTLED, motion);
            }
            Event::AccessibleAction(mut action) => {
                let id = std::mem::take(&mut action.id);
                self.deliver(&id, ON_ACCESSIBLE_ACTION, action);
            }
            Event::MarkdownLink(MarkdownLink { href, id }) => {
                self.deliver(&id, ON_MARKDOWN_LINK, href);
            }
            Event::DiffToggleFile(DiffToggleFile { id, path }) => {
                self.deliver(&id, ON_DIFF_TOGGLE_FILE, path);
            }
            Event::DiffShowMore(DiffShowMore { hidden, id, path }) => {
                self.deliver(&id, ON_DIFF_SHOW_MORE, (hidden, path));
            }
            Event::DiffLineClick(mut click) => {
                let id = std::mem::take(&mut click.id);
                self.deliver(&id, ON_DIFF_LINE_CLICK, click);
            }
            Event::Highlight(mut highlight) => {
                let id = std::mem::take(&mut highlight.id);
                self.deliver(&id, ON_HIGHLIGHT, highlight);
            }
            Event::Escape(Escape { target }) => self.escape_in(self.root_key, None, target),
            Event::DragStart(DragStart { id, x, y }) => {
                let (on_move, on_end) = dom::with(|dom| {
                    (
                        dom.handler_of(&id, ON_DRAG_MOVE.name),
                        dom.handler_of(&id, ON_DRAG_END.name),
                    )
                });
                self.deliver(&id, ON_DRAG_START, Point { x, y });
                self.drags.insert(
                    id,
                    Drag {
                        x,
                        y,
                        over: None,
                        on_move,
                        on_end,
                    },
                );
            }
            Event::Drop(DragDrop { id, target, x, y }) => {
                self.drag_end(id, target, Some((x, y)), false)
            }
            Event::DragCancel(Target { id }) => self.drag_end(id, None, None, true),
            Event::Frequent(frequent) => self.frequent(frequent),
            Event::Surface(mut surface) => {
                let id = std::mem::take(&mut surface.id);
                self.deliver(&id, ON_SURFACE, surface);
            }
            Event::Scene(scene) => {
                if scene.event == "loaded" {
                    let load = crate::components::ModelLoadEvent {
                        clips: scene.clips.unwrap_or_default(),
                        vertices: scene.vertices.unwrap_or_default(),
                        triangles: scene.triangles.unwrap_or_default(),
                    };
                    self.deliver(&scene.id, ON_SCENE_LOAD, load);
                } else {
                    self.deliver(
                        &scene.id,
                        ON_SCENE_ERROR,
                        crate::components::ModelErrorEvent {
                            message: scene.message.unwrap_or_default(),
                        },
                    );
                }
            }
            Event::Media(state) => {
                let id = state.id.clone();
                self.deliver(&id, ON_MEDIA, crate::elements::MediaReport::State(state));
            }
            Event::MediaError(error) => {
                let id = error.id.clone();
                self.deliver(&id, ON_MEDIA, crate::elements::MediaReport::Error(error));
            }
            _ => {}
        }
    }

    /// The input and layout events native sends most often.
    fn frequent(&mut self, event: Frequent) {
        match event {
            Frequent::Size {
                id,
                width,
                height,
                border_width,
                border_height,
                ..
            } => {
                if dom::with(|dom| dom.key_of(&id)) == Some(self.root_key) {
                    dom::with(|dom| dom.viewport_changed((width, height)));
                }
                self.deliver(
                    &id,
                    ON_SIZE,
                    SizeEvent {
                        width,
                        height,
                        border_width,
                        border_height,
                    },
                );
            }
            Frequent::Scroll {
                id,
                offset,
                max,
                offset_x,
                offset_y,
                max_x,
                max_y,
                source,
            } => {
                self.deliver(&id, ON_SCROLL, (offset, max, source));
                self.deliver(
                    &id,
                    ON_SCROLL_POSITION,
                    ScrollPosition {
                        x: offset_x,
                        y: offset_y,
                        max_x,
                        max_y,
                        source,
                    },
                );
            }
            Frequent::PointerMove { id, x, y } => {
                self.deliver(&id, ON_POINTER_MOVE, Point { x, y });
            }
            Frequent::Pinch {
                id,
                phase,
                scale,
                x,
                y,
            } => {
                self.deliver(&id, ON_PINCH, Pinch { phase, scale, x, y });
            }
            Frequent::DragMove { id, x, y, over } => self.drag_move(id, x, y, over),
            // The window's own pointer events (`pointer_events`): `on_event` listeners had them.
            Frequent::Pointer { .. } => {}
        }
    }

    /// A text field's edit: a field whose `value` the app holds goes back to it unless the
    /// handler set it to what the user typed. `edits`: native's count of the user's edits, which
    /// the field's next value carries back (`compile::flush`).
    fn change(&mut self, id: &str, value: String, edits: Option<u32>) {
        dom::with(|dom| {
            let Some(key) = dom.key_of(id) else {
                return;
            };
            let Some(el) = dom.get_mut(key) else {
                return;
            };
            if el.attr("value").is_none() {
                return;
            }
            if let Some(compiled) = el.compiled.as_mut() {
                compiled.answer_change(value.clone(), edits);
            }
            dom.mark(key, D_VALUE);
        });
        self.deliver(id, ON_CHANGE, value);
    }

    /// Escape: the focused field's (or focus target's) own `onEscape`, else the topmost open
    /// element's (an overlay's close), the last in document order (app.ts `topEscape`).
    pub(crate) fn escape_in(
        &mut self,
        root: crate::dom::Key,
        window: Option<&std::sync::Arc<str>>,
        target: Option<String>,
    ) {
        let handler = dom::with(|dom| {
            let own = target.as_deref().and_then(|id| {
                let key = dom.key_of(id)?;
                focus_escape(dom.get(key)?)
                    .then(|| dom.handler(key, ON_ESCAPE.name))
                    .flatten()
            });
            own.or_else(|| {
                let mut top = None;
                dom.walk(root, &mut |_, el| {
                    if el.live()
                        && !focus_escape(el)
                        && let Some((_, handler)) = el
                            .handlers()
                            .iter()
                            .find(|(name, _)| *name == ON_ESCAPE.name)
                    {
                        top = Some(handler.clone());
                    }
                });
                top
            })
        });
        match handler {
            Some(handler) => self.call(Some(&handler), ON_ESCAPE, ()),
            None => crate::api::escape_unhandled(window),
        }
    }

    fn drag_move(&mut self, id: String, x: f64, y: f64, over: Option<String>) {
        let drag = self.drags.entry(id.clone()).or_insert_with(|| Drag {
            x: 0.0,
            y: 0.0,
            over: None,
            on_move: None,
            on_end: None,
        });
        let before = std::mem::replace(&mut drag.over, over.clone());
        drag.x = x;
        drag.y = y;
        if let Some(handler) = dom::with(|dom| dom.handler_of(&id, ON_DRAG_MOVE.name)) {
            drag.on_move = Some(handler);
        }
        let on_move = drag.on_move.clone();
        if before != over {
            if let Some(left) = &before {
                self.deliver(left, ON_DRAG_LEAVE, id.clone());
            }
            if let Some(entered) = &over {
                self.deliver(entered, ON_DRAG_ENTER, id.clone());
            }
        }
        self.call(on_move.as_ref(), ON_DRAG_MOVE, DragMove { x, y, over });
    }

    /// A drag ended: dropped (at `at`, on `target`) or cancelled.
    fn drag_end(
        &mut self,
        id: String,
        target: Option<String>,
        at: Option<(f64, f64)>,
        cancelled: bool,
    ) {
        let drag = self.drags.remove(&id).unwrap_or(Drag {
            x: 0.0,
            y: 0.0,
            over: None,
            on_move: None,
            on_end: None,
        });
        let on_end = dom::with(|dom| dom.handler_of(&id, ON_DRAG_END.name)).or(drag.on_end);
        let (x, y) = at.unwrap_or((drag.x, drag.y));
        if let Some(over) = drag.over.as_deref()
            && target.as_deref() != Some(over)
        {
            self.deliver(over, ON_DRAG_LEAVE, id.clone());
        }
        if let Some(dropped) = target.as_deref() {
            self.deliver(
                dropped,
                ON_DROP,
                DropEvent {
                    source: id.clone(),
                    x,
                    y,
                },
            );
        }
        self.call(
            on_end.as_ref(),
            ON_DRAG_END,
            DragEnd {
                target,
                x,
                y,
                cancelled,
            },
        );
    }
}

/// An element whose `onEscape` means "Escape while I have focus" (a field, a focus target).
fn focus_escape(el: &crate::dom::El) -> bool {
    el.compiled.as_ref().is_some_and(|compiled| {
        matches!(compiled.native, "input" | "textarea") || compiled.focus_target
    })
}
