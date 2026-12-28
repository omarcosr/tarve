//! Drag and drop with other apps where the window owns it: OLE on Windows, AppKit's dragging on
//! macOS. Once a node takes their drags (`dataDropTarget`), the window's drop target is ours in
//! place of winit's (which takes files only); `startDrag` drags out. The system calls the
//! platform's target and source on this thread outside winit's callbacks: they note what they saw
//! in a `DragState` and wake the loop, and the window applies it to its tree on its next turn
//! (`App::sync_system_drag`). Elsewhere winit's file drops (`FileDrag`) are all that comes in.
use super::*;
use crate::event::DragOut;
use crate::protocol::DragData;
use crate::tree::system_drag::{DragKinds, DropEffect, DropEffects, DroppedImage};
use std::{cell::RefCell, rc::Rc};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;

/// Why dragging out does nothing here.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const UNSUPPORTED: &str = "dragging out to other apps is not supported on this platform";
/// The longest side of an element's picture under the pointer while it is dragged out.
#[cfg(any(target_os = "windows", target_os = "macos"))]
const DRAG_IMAGE_SIDE: u32 = 512;

/// A drag from another app over the window, as the platform's drop target last saw it.
#[derive(Clone)]
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub(crate) struct Hover {
    /// Logical px in the window.
    pub point: (f64, f64),
    pub kinds: DragKinds,
    pub effects: DropEffects,
    pub paths: Vec<String>,
}

/// A drop: where (logical px), what, the effects its source allowed, and its image's pixels
/// (straight RGBA: width, height, rows).
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub(crate) struct Dropped {
    pub point: (f64, f64),
    pub data: DragData,
    pub effects: DropEffects,
    pub image: Option<(u32, u32, Vec<u8>)>,
}

/// What the platform's drop target and drag source saw since the window last looked, and what
/// they answer the system with.
pub(crate) struct DragState {
    pub hover: Option<Hover>,
    /// The drag left the window (or was cancelled) since.
    pub left: bool,
    pub dropped: Option<Dropped>,
    /// What a drop now would do: the window's last answer, for the system's cursor.
    pub effect: DropEffect,
    /// A drag out ended: its request, and the effect the target took (or why it failed).
    pub finished: Option<(String, Result<DropEffect, String>)>,
    /// Something above changed: the window looks on its next turn.
    pub changed: bool,
}

impl Default for DragState {
    fn default() -> Self {
        Self {
            hover: None,
            left: false,
            dropped: None,
            effect: DropEffect::None,
            finished: None,
            changed: false,
        }
    }
}

pub(crate) type SharedDrag = Rc<RefCell<DragState>>;

/// A drag out to other apps, as `startDrag` asked for it.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub(crate) struct Outgoing {
    pub request_id: String,
    pub data: DragData,
    /// `data`'s image as straight RGBA: width, height, rows.
    pub image: Option<(u32, u32, Vec<u8>)>,
    pub drag_image: Option<DragImage>,
    pub effects: DropEffects,
    /// The pointer in the window, logical px: where a macOS drag image is placed.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub pointer: (f64, f64),
}

/// The picture under the pointer while dragging out: straight RGBA rows in device px, and where
/// the pointer is in it.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub(crate) struct DragImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub offset: (i32, i32),
    /// Device px per logical px.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub scale: f64,
}

/// A window's link to the system's drag and drop.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub(crate) struct DragLink {
    shared: SharedDrag,
    /// The platform's drop target took the window's drags (in place of winit's).
    attached: bool,
}

#[cfg(target_os = "macos")]
impl Drop for DragLink {
    fn drop(&mut self) {
        platform::detach(&self.shared);
    }
}

/// A drag out is running the system's message loop (Windows' `DoDragDrop`).
pub(super) fn in_modal_loop() -> bool {
    #[cfg(target_os = "windows")]
    {
        platform::in_modal_loop()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

impl App {
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    fn drag_link(&mut self) -> &mut DragLink {
        self.drag_link.get_or_insert_with(|| {
            Box::new(DragLink {
                shared: SharedDrag::default(),
                attached: false,
            })
        })
    }

    /// Wakes this window's loop with `DragWake`.
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    fn drag_wake(&self) -> CommandProxy {
        CommandProxy {
            proxy: self.event_proxy.clone(),
            window: self.events.window.clone(),
        }
    }

    /// Registers the file drop target winit leaves out of a window's creation (`with_drag_and_drop`,
    /// ~6 ms of OLE before the first frame): right after the window's first frame, or as `resumed`
    /// gives up on it, before any command; the window's own drop target (`platform::attach`) takes
    /// its place later, as it took winit's.
    pub(super) fn register_drop_target(&self) {
        #[cfg(target_os = "windows")]
        if let Some(window) = &self.window {
            use winit::platform::windows::WindowExtWindows;
            window.register_file_drop();
        }
    }

    /// Makes the window the platform's drop target once a node takes drags from other apps, then
    /// applies what the drop target and drag source saw: the `dataDrag*`, file drop and
    /// `dragOut` events, and the effect the system shows next.
    pub(super) fn sync_system_drag(&mut self) {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if self.tree.has_data_drop_targets()
            && !self.drag_link.as_ref().is_some_and(|link| link.attached)
            && let Some(window) = self.window.clone()
        {
            let wake = self.drag_wake();
            let link = self.drag_link();
            match platform::attach(&window, &link.shared, wake) {
                Ok(()) => link.attached = true,
                Err(message) => {
                    // Not tried again: winit's file drops stay.
                    link.attached = true;
                    self.events.push(error(format!("drag and drop: {message}")));
                }
            }
        }
        let Some(shared) = self.drag_link.as_ref().map(|link| link.shared.clone()) else {
            return;
        };
        let (left, hover, dropped, finished) = {
            let mut state = shared.borrow_mut();
            if !state.changed {
                return;
            }
            state.changed = false;
            (
                std::mem::take(&mut state.left),
                state.hover.clone(),
                state.dropped.take(),
                state.finished.take(),
            )
        };
        let mut events = vec![];
        // The drag's points are in the window's logical px: the content is zoomed past them.
        let zoom = self.os.zoom;
        let content = |(x, y): (f64, f64)| (x / zoom, y / zoom);
        if left {
            events.extend(self.tree.system_drag_leave());
        }
        if let Some(hover) = hover {
            events.extend(self.tree.system_drag_over(
                content(hover.point),
                hover.kinds,
                hover.effects,
                &hover.paths,
            ));
        }
        if let Some(dropped) = dropped {
            let image = dropped
                .image
                .as_ref()
                .map(|(width, height, rgba)| DroppedImage {
                    width: *width,
                    height: *height,
                    rgba,
                });
            let (dropped_events, _) = self.tree.system_drop(
                content(dropped.point),
                &dropped.data,
                dropped.effects,
                image,
            );
            events.extend(dropped_events);
        }
        shared.borrow_mut().effect = self.tree.system_drop_effect();
        if let Some((request_id, result)) = finished {
            events.push(drag_out_answer(&request_id, result));
        }
        if !events.is_empty() {
            self.emit(events);
            self.redraw();
        }
    }

    /// `startDrag`: drags `id`'s data out to other apps while the press that started it is
    /// held. The system takes the press (an in-app drag of it is cancelled); `dragOut` answers
    /// once the drag ends, with the effect the target took.
    pub(super) fn start_system_drag(
        &mut self,
        request_id: String,
        id: &str,
        data: DragData,
        drag_image: Option<Box<crate::protocol::ImageSource>>,
        effects: &[String],
    ) {
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (id, data, drag_image, effects);
            self.events.push(Event::DragOut(DragOut {
                effect: "none",
                error: Some(UNSUPPORTED.into()),
                request_id,
                supported: false,
            }));
        }
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let Some(window) = self.window.clone() else {
                self.events.push(drag_out_answer(
                    &request_id,
                    Err("the window is not open".into()),
                ));
                return;
            };
            // The press ended before the request came: nothing to drag.
            if !self.pointer_held {
                self.events
                    .push(drag_out_answer(&request_id, Ok(DropEffect::None)));
                return;
            }
            let image = match data
                .image
                .as_deref()
                .map(crate::tree::system_drag::image_source_rgba)
                .transpose()
            {
                Ok(image) => image,
                Err(message) => {
                    self.events.push(drag_out_answer(
                        &request_id,
                        Err(format!("drag image data: {message}")),
                    ));
                    return;
                }
            };
            let scale = window.scale_factor() * self.os.zoom;
            let pointer = self.tree.mouse;
            let drag_image = match drag_image {
                Some(source) => match crate::tree::system_drag::image_source_rgba(&source) {
                    Ok((width, height, rgba)) => Some(DragImage {
                        offset: ((width / 2) as i32, (height / 2) as i32),
                        width,
                        height,
                        rgba,
                        scale,
                    }),
                    Err(message) => {
                        self.events.push(drag_out_answer(
                            &request_id,
                            Err(format!("dragImage: {message}")),
                        ));
                        return;
                    }
                },
                None => self
                    .tree
                    .render_element(id, scale, DRAG_IMAGE_SIDE)
                    .map(|element| DragImage {
                        offset: (
                            ((pointer.0 - element.x) * element.scale)
                                .clamp(0.0, f64::from(element.width))
                                as i32,
                            ((pointer.1 - element.y) * element.scale)
                                .clamp(0.0, f64::from(element.height))
                                as i32,
                        ),
                        width: element.width,
                        height: element.height,
                        rgba: element.rgba,
                        scale: element.scale,
                    }),
            };
            let outgoing = Outgoing {
                request_id: request_id.clone(),
                data,
                image,
                drag_image,
                effects: crate::tree::system_drag::effects_named(effects),
                pointer,
            };
            // The system's drag takes the press: no click, and an in-app drag of it ends.
            self.end_lost_press();
            let wake = self.drag_wake();
            let shared = self.drag_link().shared.clone();
            if let Err(message) = platform::start(&window, &shared, wake, outgoing) {
                self.events.push(drag_out_answer(&request_id, Err(message)));
            }
        }
    }
}

/// The `dragOut` event answering `startDrag`.
fn drag_out_answer(request_id: &str, result: Result<DropEffect, String>) -> Event {
    let (effect, error) = match result {
        Ok(effect) => (effect.name(), None),
        Err(message) => ("none", Some(message)),
    };
    Event::DragOut(DragOut {
        effect,
        error,
        request_id: request_id.to_string(),
        supported: true,
    })
}
