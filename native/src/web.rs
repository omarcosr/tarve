//! Browser entry point. Drives the same `Tree` the desktop runtime uses — Taffy layout,
//! Parley text, input handling and the vello_cpu paint path — and hands RGBA frames to
//! a canvas. The clipboard is the host's (`setClipboard`); window chrome, dialogs and
//! accessibility stay desktop-only.

use crate::{
    event::{
        CanvasPixels, DragOut, Escape, Event, InspectAnswer, InspectSnapshot, LayoutAnswer,
        MotionAdvanced, PopupMenuAnswer, Stats, StatsAnswer, Target, TaskbarStateAnswer,
        TrayRectAnswer,
    },
    paint::{CpuCachedImage, CpuPaintTarget},
    protocol::{Command, Document},
    text::web_fonts,
    tree::{
        EditAction, PointerDevice, TextClipboard, Tree, WheelTurn, color, image_bitmaps, offscreen,
    },
};
use parley::fontique::GenericFamily;
use std::cell::RefCell;
use std::collections::HashMap;
use vello::kurbo::Rect;
use vello_cpu::{PixmapMut, RenderContext, Resources};
use wasm_bindgen::prelude::*;

/// Registers a TrueType/OpenType font for every tree created afterwards.
/// `generics` is a comma-separated list of CSS generic families (`system-ui,sans-serif`).
#[wasm_bindgen(js_name = registerFont)]
pub fn register_font(bytes: Vec<u8>, generics: &str) {
    let generics = generics
        .split(',')
        .filter_map(|name| GenericFamily::parse(name.trim()))
        .collect();
    web_fonts::register(bytes, generics);
}

#[wasm_bindgen]
extern "C" {
    /// The text clipboard the host keeps (@tarve/headless's simulated system clipboard).
    pub type HostClipboard;
    #[wasm_bindgen(method)]
    fn text(this: &HostClipboard) -> Option<String>;
    #[wasm_bindgen(method, js_name = setText)]
    fn set_text(this: &HostClipboard, text: String);
}

thread_local! {
    static CLIPBOARD: RefCell<Option<HostClipboard>> = const { RefCell::new(None) };
}

/// The clipboard every tree's Copy, Cut and Paste (shortcuts, edit menu, touch toolbar) use,
/// shared as a system's is. Without one they do nothing and Paste is never offered.
#[wasm_bindgen(js_name = setClipboard)]
pub fn set_clipboard(clipboard: HostClipboard) {
    CLIPBOARD.with(|slot| *slot.borrow_mut() = Some(clipboard));
}

struct Clipboard;

impl TextClipboard for Clipboard {
    fn text(&mut self) -> Option<String> {
        CLIPBOARD.with(|slot| slot.borrow().as_ref().and_then(HostClipboard::text))
    }
    fn set_text(&mut self, text: String) -> bool {
        CLIPBOARD.with(|slot| {
            slot.borrow()
                .as_ref()
                .map(|clipboard| clipboard.set_text(text))
                .is_some()
        })
    }
}

fn clipboard_has_text() -> bool {
    Clipboard.text().is_some_and(|text| !text.is_empty())
}

/// A zlib-wrapped deflate stream of `data` at `level` (0–9): @tarve/headless's PNG encoder,
/// the same miniz_oxide the native library gives txiki.js and Android (crates/tarve-zlib).
#[wasm_bindgen]
pub fn deflate(data: &[u8], level: u8) -> Vec<u8> {
    crate::zlib::deflate(data, level)
}

/// The bytes of a zlib stream; throws when `data` is not one.
#[wasm_bindgen]
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, JsError> {
    crate::zlib::inflate(data).map_err(|message| JsError::new(&message))
}

/// What a key press means to shortcuts, as a desktop window on `platform` (a `process.platform`
/// name) decides it (`shortcut::us_key`), for @tarve/test's key presses: the name of the key they
/// match first and, when there is one, of the US key they match after it. `key` is the key's name
/// as `normalizeHotkey` writes it, `unmodified` what the key types with no modifier held, `code` its
/// DOM `code`, `altgr` whether AltGr is held, `latin_layout` whether the layout types Latin
/// letters, which only Windows and macOS tell (`runtime::keyboard_layout::latin`).
#[wasm_bindgen(js_name = shortcutKey)]
pub fn shortcut_key(
    key: &str,
    unmodified: &str,
    code: &str,
    shift: bool,
    altgr: bool,
    platform: &str,
    latin_layout: Option<bool>,
) -> Vec<String> {
    use crate::shortcut::{UsKey, character_name, us_at, us_key};
    let told = matches!(platform, "win32" | "darwin");
    let name = |us: char| character_name(us).to_string();
    match us_key(unmodified, us_at(code), shift, altgr, || {
        latin_layout.filter(|_| told)
    }) {
        UsKey::None => vec![key.to_string()],
        UsKey::Fallback(us) => vec![key.to_string(), name(us)],
        UsKey::Instead(us) => vec![name(us)],
    }
}

// `OffscreenCanvas` and `ImageBitmap` bitmaps (`crate::tree::offscreen`), which @tarve/headless
// binds as @tarve/core's canvas engine: the trees here read the images they hold by handle.
fn js_error(message: String) -> JsError {
    JsError::new(&message)
}

#[wasm_bindgen(js_name = canvasBitmapNew)]
pub fn canvas_bitmap_new(width: u32, height: u32) -> Result<u32, JsError> {
    offscreen::create(width, height).map_err(js_error)
}

/// Why images the list names drew nothing, "" when all drew.
#[wasm_bindgen(js_name = canvasBitmapDraw)]
pub fn canvas_bitmap_draw(bitmap: u32, list: &[u8], images: &str) -> Result<String, JsError> {
    offscreen::draw(bitmap, list, images.as_bytes()).map_err(js_error)
}

#[wasm_bindgen(js_name = canvasBitmapRead)]
pub fn canvas_bitmap_read(
    bitmap: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, JsError> {
    offscreen::read(bitmap, i64::from(x), i64::from(y), width, height).map_err(js_error)
}

#[wasm_bindgen(js_name = canvasBitmapSnapshot)]
pub fn canvas_bitmap_snapshot(bitmap: u32) -> Result<u32, JsError> {
    offscreen::snapshot(bitmap).map_err(js_error)
}

#[wasm_bindgen(js_name = canvasBitmapTransfer)]
pub fn canvas_bitmap_transfer(bitmap: u32) -> Result<u32, JsError> {
    offscreen::transfer(bitmap).map_err(js_error)
}

#[wasm_bindgen(js_name = canvasImagePixels)]
pub fn canvas_image_pixels(image: u32) -> Result<Vec<u8>, JsError> {
    offscreen::pixels(image).map_err(js_error)
}

#[wasm_bindgen(js_name = canvasRelease)]
pub fn canvas_release(handle: u32) -> bool {
    offscreen::release(handle)
}

/// The bitmaps and images held, and the bytes of their pixels.
#[wasm_bindgen(js_name = canvasStats)]
pub fn canvas_stats() -> Vec<f64> {
    offscreen::stats().to_vec()
}

/// `toDataURL`, `toBlob` and `convertToBlob`: straight RGBA rows as an image file of `mime`
/// (`image_bitmaps::encode`; `quality` NaN asks for none).
#[wasm_bindgen(js_name = canvasEncode)]
pub fn canvas_encode(
    rgba: &[u8],
    width: u32,
    height: u32,
    mime: &str,
    quality: f64,
) -> Result<Vec<u8>, JsError> {
    image_bitmaps::encode(rgba, width, height, mime, quality).map_err(js_error)
}

/// createImageBitmap (`image_bitmaps::image_bitmap`): the handle of the image it holds, its
/// width and height.
#[wasm_bindgen(js_name = canvasImageBitmap)]
pub fn canvas_image_bitmap(request: &[u8], bytes: &[u8]) -> Result<Vec<u32>, JsError> {
    image_bitmaps::image_bitmap(request, bytes)
        .map(|image| image.to_vec())
        .map_err(js_error)
}

#[wasm_bindgen]
pub struct WebTree {
    tree: Tree,
    background: String,
    context: RenderContext,
    resources: Resources,
    images: HashMap<String, CpuCachedImage>,
    pixels: Vec<u8>,
    width: f32,
    height: f32,
    scale: f64,
    events: Vec<Event>,
    painted: bool,
    frames: u64,
    /// Clock time of each frame painted in the last second, for `inspect().fps`.
    frame_times: std::collections::VecDeque<f64>,
    /// Remote image URLs painted and not finished yet, each requested once.
    remote_requested: std::collections::HashSet<String>,
    /// Those not taken by the host yet.
    remote_requests: Vec<String>,
}

#[wasm_bindgen]
impl WebTree {
    /// Creates a tree from a `SceneDocument` JSON string.
    #[wasm_bindgen(constructor)]
    pub fn new(document: &str) -> Result<WebTree, JsError> {
        let document: Document =
            serde_json::from_str(document).map_err(|error| JsError::new(&error.to_string()))?;
        crate::protocol::validate(&document.root).map_err(|error| JsError::new(&error))?;
        let width = document.window.width as f32;
        let height = document.window.height as f32;
        let mut tree = Tree::new(document.root);
        // The page frames the canvas itself: no custom-window outline or rounded corners.
        tree.set_window_chrome_suppressed(true);
        tree.set_clipboard_probe(clipboard_has_text);
        tree.set_color_scheme(document.window.color_scheme.dark());
        Ok(WebTree {
            tree,
            background: document.window.background,
            context: RenderContext::new(1, 1),
            resources: Resources::new(),
            images: HashMap::new(),
            pixels: Vec::new(),
            width,
            height,
            scale: 1.0,
            events: Vec::new(),
            painted: false,
            frames: 0,
            frame_times: Default::default(),
            remote_requested: Default::default(),
            remote_requests: Vec::new(),
        })
    }

    /// The system's text size and reduced-motion setting, which are process-wide as a
    /// window's: the host sets those of the tree it drives next. Text shapes again when the
    /// scale changed; with reduced motion style transitions apply at once.
    #[wasm_bindgen(js_name = setEnvironment)]
    pub fn set_environment(&mut self, font_scale: f32, reduced_motion: bool) {
        let scale = if font_scale.is_finite() {
            font_scale.clamp(0.5, 3.0)
        } else {
            1.0
        };
        if crate::environment::apply(scale, reduced_motion) {
            self.tree.text_scale_changed();
        }
    }

    /// Applies a JSON `NativeCommand`, including the diagnostic `inspect`, `input` and
    /// `motionAdvance` commands. Commands that need a desktop window are ignored.
    pub fn command(&mut self, command: &str) -> Result<(), JsError> {
        let command = Command::from_json(command.as_bytes())
            .map_err(|error| JsError::new(&error.to_string()))?;
        match command {
            Command::Patch { nodes } => {
                if let Err(error) = self.tree.patch(nodes) {
                    self.events.push(crate::protocol::refused(error).into());
                }
            }
            Command::SetNodes { nodes } => {
                if let Err(error) = self.tree.set_nodes(nodes) {
                    self.events.push(crate::protocol::refused(error).into());
                }
            }
            Command::Mutate { mutations } => {
                if let Err(error) = self.tree.mutate(mutations) {
                    self.events.push(crate::protocol::refused(error).into());
                }
            }
            Command::Update { root } => self.tree.update(*root),
            Command::WindowColorScheme { color_scheme } => {
                self.tree.set_color_scheme(color_scheme.dark());
            }
            Command::Canvas { id, canvas } => {
                if let Err(error) = self.tree.set_canvas(&id, &canvas) {
                    self.events.push(crate::protocol::error(error).into());
                }
            }
            Command::CanvasRead {
                request_id,
                id,
                x,
                y,
                width,
                height,
            } => {
                self.events.push(Event::CanvasPixels(
                    match self.tree.read_canvas(&id, x, y, width, height) {
                        Ok(rgba) => CanvasPixels {
                            error: None,
                            request_id,
                            rgba: Some(rgba.into()),
                        },
                        Err(message) => CanvasPixels {
                            error: Some(message),
                            request_id,
                            rgba: None,
                        },
                    },
                ));
            }
            Command::Focus { id, prevent_scroll } => {
                if let Some(blurred) = self.tree.focus_with_scroll(&id, prevent_scroll) {
                    self.events.push(Event::Blur(Target::new(blurred)));
                }
            }
            Command::Blur { id } => {
                if (id.is_none() || self.tree.focused == id)
                    && let Some(blurred) = self.tree.release_focus()
                {
                    self.events.push(Event::Blur(Target::new(blurred)));
                }
            }
            Command::NavigateFocus { action } => {
                let events = self.tree.navigate_focus(action);
                self.events.extend(events);
            }
            Command::CapturePointer { id } => {
                let events = self.tree.capture_pointer(id);
                self.events.extend(events);
            }
            Command::EndComposition { commit } => {
                let events = self.tree.end_composition(commit);
                self.events.extend(events);
            }
            // No assistive technology reads the browser build's tree (the test renderer records
            // announcements itself).
            Command::Announce { .. } => {}
            Command::WheelResult { seq, consumed } => {
                for turn in self.tree.answer_wheel(seq, consumed) {
                    let events = self.tree.scroll_turn(turn);
                    self.events.extend(events);
                }
            }
            Command::ContextResult { seq, prevented } => {
                self.tree.answer_context(seq, prevented);
            }
            Command::ScrollToItem {
                id,
                index,
                offset,
                smooth,
            } => {
                match self.tree.request_virtual_scroll_to_item(
                    &id,
                    index,
                    offset.unwrap_or(0.0),
                    smooth,
                ) {
                    Ok(events) => self.events.extend(events),
                    Err(message) => self.events.push(crate::protocol::error(message).into()),
                }
            }
            Command::ScrollTo { id, x, y, smooth } => {
                if let Err(message) = self.tree.request_scroll_to(&id, x, y, smooth) {
                    self.events.push(crate::protocol::error(message).into());
                }
            }
            Command::Selection { request_id, id } => {
                let answer = self.tree.selection_answer(&request_id, id.as_deref());
                self.events.push(answer);
            }
            Command::SetSelection {
                id,
                start,
                end,
                direction,
            } => {
                let events = self.tree.set_text_selection(&id, start, end, direction);
                self.events.extend(events);
            }
            Command::ReplaceText {
                id,
                text,
                start,
                end,
                select_mode,
            } => {
                let events = self
                    .tree
                    .replace_text(&id, &text, start.zip(end), select_mode);
                self.events.extend(events);
            }
            Command::FrameOverlay { enabled } => {
                self.tree.set_frame_overlay(enabled);
            }
            // No system menus or tray here: answered at once.
            Command::PopupMenu { request_id, .. } => {
                self.events.push(Event::PopupMenu(PopupMenuAnswer {
                    error: Some("popup menus need a desktop window".into()),
                    id: None,
                    request_id,
                    supported: false,
                }));
            }
            Command::TrayRect { request_id, id } => {
                self.events.push(Event::TrayRect(TrayRectAnswer {
                    error: Some("no system tray in a browser".into()),
                    height: None,
                    request_id,
                    supported: false,
                    tray: id.unwrap_or_else(|| "tray".into()),
                    width: None,
                    x: None,
                    y: None,
                }));
            }
            Command::TaskbarState { request_id, .. } => {
                self.events.push(Event::TaskbarState(TaskbarStateAnswer {
                    always_on_top: false,
                    auto_hide: false,
                    error: Some("no taskbar in a browser".into()),
                    request_id,
                    supported: false,
                }));
            }
            // No system to drag out to: answered at once.
            Command::StartDrag { request_id, .. } => {
                self.events.push(Event::DragOut(DragOut {
                    effect: "none",
                    error: Some("dragging out to other apps needs a desktop window".into()),
                    request_id,
                    supported: false,
                }));
            }
            Command::Resize { width, height } => {
                self.resize(width as f32, height as f32, self.scale)
            }
            // No window, renderer or process to measure in the browser build.
            Command::Stats { request_id, .. } => {
                self.events.push(Event::Stats(Box::new(StatsAnswer {
                    request_id,
                    stats: Stats {
                        images: None,
                        input: None,
                        memory: None,
                        phases: None,
                    },
                })));
            }
            Command::Inspect { request_id } => {
                self.tree
                    .compute(self.width, self.height)
                    .map_err(|error| JsError::new(&error))?;
                let layout_events = self.tree.take_layout_events();
                self.events.extend(layout_events);
                self.trim_frame_times();
                let edit_menu = self.tree.edit_menu_snapshot();
                let touch_selection = self.tree.touch_selection_snapshot();
                let snapshot = InspectSnapshot {
                    active_motions: self.tree.active_motion_count(),
                    composed_spins: None,
                    edit_menu,
                    focused: self.tree.focused.clone(),
                    fps: self.frame_times.len(),
                    frames: self.frames,
                    glyph_rasterizations: None,
                    height: f64::from(self.height),
                    hovered: self.tree.hovered.clone(),
                    ime: None,
                    layout_nodes: self.tree.layout_node_count(),
                    layout_nodes_created: self.tree.layout_nodes_created,
                    layouts: self.tree.layouts,
                    measure_calls: self.tree.measure_calls,
                    nodes: self.tree.snapshots(),
                    painted_nodes: self.tree.painted_nodes,
                    paints: self.tree.paints,
                    popup_menu: None,
                    renderer: None,
                    scale: f64::from(self.scale),
                    shapes: self.tree.text.shapes,
                    touch_selection,
                    transparency_effects: None,
                    turning_spins: None,
                    video_layer_error: None,
                    video_layers: None,
                    width: f64::from(self.width),
                    window_alpha: None,
                    zoom: None,
                };
                self.events.push(Event::Inspect(Box::new(InspectAnswer {
                    request_id,
                    snapshot,
                })));
            }
            Command::Layout {
                ids,
                request_id,
                detail,
            } => {
                self.tree
                    .compute(self.width, self.height)
                    .map_err(|error| JsError::new(&error))?;
                let layout_events = self.tree.take_layout_events();
                self.events.extend(layout_events);
                let boxes = if detail {
                    self.tree.layout_details(&ids)
                } else {
                    self.tree.layout_boxes(&ids)
                };
                self.events
                    .push(Event::Layout(LayoutAnswer { boxes, request_id }));
            }
            Command::Input {
                action,
                x,
                y,
                delta,
                delta_x,
                delta_y,
                text,
                button,
                click_count,
                data,
                effects,
                pointer_type,
                long_press,
                phase,
                cursor,
            } => {
                self.tree
                    .set_pointer_device(PointerDevice::of_type(pointer_type.as_deref()));
                if let Some(count) = click_count.filter(|_| action == "down") {
                    self.tree.script_click_count(count);
                }
                if matches!(action.as_str(), "dragOver" | "drop" | "dragLeave") {
                    let point = (x.unwrap_or(0.0), y.unwrap_or(0.0));
                    match self
                        .tree
                        .scripted_system_drag(&action, point, data.as_deref(), &effects)
                    {
                        Ok(events) => self.events.extend(events),
                        Err(message) => self.events.push(crate::protocol::error(message).into()),
                    }
                    return Ok(());
                }
                if long_press && action == "down" {
                    self.tree.touch_long_press();
                }
                let events = match action.as_str() {
                    "move" => self.tree.pointer_move(x.unwrap_or(0.0), y.unwrap_or(0.0)),
                    "down" if button == 0 => self.tree.pointer_down(),
                    "up" if button == 0 => self.tree.pointer_up(),
                    // As a desktop window's secondary press: it asks for a context menu too.
                    "down" if button == 2 => {
                        let mut events = self.tree.pointer_button(button, true);
                        events.extend(self.tree.pointer_context());
                        events
                    }
                    "down" | "up" => self.tree.pointer_button(button, action == "down"),
                    "wheel" => self
                        .tree
                        .scripted_wheel(delta_x.unwrap_or(0.0), delta_y.or(delta).unwrap_or(0.0)),
                    // A touchpad's pixels, as a window gets them: `start` begins the gesture,
                    // `end` lifts it (overscroll springs back).
                    "scroll" => self.tree.scripted_turn(WheelTurn::touchpad(
                        (delta_x.unwrap_or(0.0), delta_y.or(delta).unwrap_or(0.0)),
                        phase.as_deref(),
                        None,
                    )),
                    "pinch" => self
                        .tree
                        .scripted_pinch(phase.as_deref(), delta.unwrap_or(0.0)),
                    "imePreedit" | "imeCommit" | "imeCancel" => {
                        self.tree
                            .scripted_ime(&action, text.as_deref().unwrap_or(""), cursor)
                    }
                    "text" => self.tree.type_text(text.as_deref().unwrap_or("")),
                    "key" if text.as_deref() == Some("Escape") => self.tree.escape(),
                    "key" => match text.as_deref().and_then(EditAction::clipboard_key) {
                        Some(action) => self
                            .tree
                            .clipboard_edit(action, &mut Clipboard)
                            .unwrap_or_default(),
                        None => self.tree.key(text.as_deref().unwrap_or("")),
                    },
                    "menu" => {
                        if let Some(action) = text.as_deref().and_then(EditAction::from_name) {
                            self.tree.choose_edit_menu_item(action);
                        }
                        vec![]
                    }
                    "windowFocus" | "windowBlur" => {
                        self.painted = false;
                        self.tree.script_window_focus(action == "windowFocus")
                    }
                    _ => vec![],
                };
                self.tree.set_pointer_device(PointerDevice::MOUSE);
                self.tree.take_touch_haptic();
                self.events.extend(events);
                self.run_chosen_edit_action();
            }
            Command::MotionAdvance {
                milliseconds,
                request_id,
            } => {
                if !milliseconds.is_finite() || !(0.0..=60_000.0).contains(&milliseconds) {
                    self.events.push(Event::MotionAdvanced(MotionAdvanced {
                        active_motions: self.tree.active_motion_count(),
                        error: Some(
                            "motionAdvance milliseconds must be finite and between 0 and 60000",
                        ),
                        milliseconds,
                        request_id,
                    }));
                } else {
                    let next = self.tree.motion_time_ms() + milliseconds;
                    self.tree.advance_motion(next);
                    self.events.extend(self.tree.take_motion_events());
                    self.events.push(Event::MotionAdvanced(MotionAdvanced {
                        active_motions: self.tree.active_motion_count(),
                        error: None,
                        milliseconds,
                        request_id,
                    }));
                }
            }
            _ => {}
        }
        self.events.extend(self.tree.take_motion_events());
        Ok(())
    }

    /// Sets the logical size and device pixel ratio of the canvas.
    pub fn resize(&mut self, width: f32, height: f32, scale: f64) {
        let resized = (width - self.width).abs() > f32::EPSILON
            || (height - self.height).abs() > f32::EPSILON;
        if resized || (scale - self.scale).abs() > f64::EPSILON {
            // A new size needs a new layout; `compute` skips layout unless it is marked dirty.
            self.tree.dirty.layout |= resized;
            self.width = width.max(1.0);
            self.height = height.max(1.0);
            self.scale = scale.max(0.5);
            self.tree.dirty.paint = true;
            self.tree.dirty.full_paint = true;
            self.painted = false;
        }
    }

    /// Moves the native clock to `now_ms` without stepping motion. Call before `command` so
    /// transitions started by a patch begin now, not at the last painted frame.
    #[wasm_bindgen(js_name = advanceClock)]
    pub fn advance_clock(&mut self, now_ms: f64) {
        self.tree.advance_clock(now_ms);
    }

    /// Advances motion to `now_ms`, lays out and paints when something changed.
    /// Returns true when `pixels()` holds a new frame.
    pub fn frame(&mut self, now_ms: f64) -> Result<bool, JsError> {
        self.tree.advance_clock(now_ms);
        self.tree.advance_motion(now_ms);
        self.events.extend(self.tree.take_motion_events());
        self.tree
            .compute(self.width, self.height)
            .map_err(|error| JsError::new(&error))?;
        let layout_events = self.tree.take_layout_events();
        self.events.extend(layout_events);
        for message in self.tree.warnings.drain(..) {
            self.events
                .push(crate::protocol::nonfatal_error(message).into());
        }
        if self.painted && !self.tree.dirty.paint {
            return Ok(false);
        }
        let device_width = self.device_width() as u16;
        let device_height = self.device_height() as u16;
        let background = self
            .tree
            .entries
            .get(&self.tree.root)
            .and_then(|entry| {
                let key = crate::protocol::StyleKey::Background;
                crate::tree::string_color(crate::protocol::View::of(entry.node.style.get(key), key))
            })
            .unwrap_or_else(|| color(&self.background));
        self.context.reset_and_resize(device_width, device_height);
        // An opaque base keeps the frame ready for the canvas as-is: no per-pixel compositing.
        self.context.set_paint(background);
        self.context.fill_rect(&Rect::new(
            0.0,
            0.0,
            f64::from(device_width),
            f64::from(device_height),
        ));
        {
            let mut target =
                CpuPaintTarget::new(&mut self.context, &mut self.resources, &mut self.images);
            self.tree.paint(self.scale, &mut target);
            target.finish();
        }
        // `imageLoad` of the images this paint drew the pixels of for the first time.
        let paint_events = self.tree.take_layout_events();
        self.events.extend(paint_events);
        let painted: Vec<String> = self.tree.painted_remote_images().cloned().collect();
        for url in painted {
            if self.remote_requested.insert(url.clone()) {
                self.remote_requests.push(url);
            }
        }
        self.context.flush();
        self.pixels.resize(
            usize::from(device_width) * usize::from(device_height) * 4,
            0,
        );
        {
            let pixmap = PixmapMut::new(device_width, device_height, &mut self.pixels)
                .ok_or_else(|| JsError::new("Invalid canvas size"))?;
            self.context.render(pixmap, &mut self.resources);
        }
        self.painted = true;
        self.frames += 1;
        self.frame_times.push_back(self.tree.motion_time_ms());
        self.trim_frame_times();
        Ok(true)
    }

    /// Drops the frames painted more than a second before the tree's clock, which moves
    /// without painting while the app is idle.
    fn trim_frame_times(&mut self) {
        let now_ms = self.tree.motion_time_ms();
        while self
            .frame_times
            .front()
            .is_some_and(|time| *time < now_ms - 1000.0)
        {
            self.frame_times.pop_front();
        }
    }

    /// Address of the last frame's opaque RGBA8 pixels in wasm memory, so the page can
    /// hand them to the canvas without copying.
    #[wasm_bindgen(js_name = pixelsPtr)]
    pub fn pixels_ptr(&self) -> u32 {
        self.pixels.as_ptr() as u32
    }

    #[wasm_bindgen(js_name = pixelsLen)]
    pub fn pixels_len(&self) -> u32 {
        self.pixels.len() as u32
    }

    #[wasm_bindgen(js_name = deviceWidth)]
    pub fn device_width(&self) -> u32 {
        (f64::from(self.width) * self.scale)
            .round()
            .clamp(1.0, 4096.0) as u32
    }

    #[wasm_bindgen(js_name = deviceHeight)]
    pub fn device_height(&self) -> u32 {
        (f64::from(self.height) * self.scale)
            .round()
            .clamp(1.0, 4096.0) as u32
    }

    /// Milliseconds until motion, caret blink or another clock needs a frame, or -1 when idle.
    #[wasm_bindgen(js_name = nextTickMs)]
    pub fn next_tick_ms(&self) -> f64 {
        [
            self.tree.next_motion_tick_ms(),
            self.tree.next_clock_tick_ms(),
            self.tree.next_caret_blink_ms(),
        ]
        .into_iter()
        .flatten()
        .fold(-1.0, |earliest: f64, tick| {
            if earliest < 0.0 {
                tick
            } else {
                earliest.min(tick)
            }
        })
    }

    #[wasm_bindgen(js_name = pointerMove)]
    pub fn pointer_move(&mut self, x: f64, y: f64) {
        let events = self.tree.pointer_move(x, y);
        self.events.extend(events);
    }

    #[wasm_bindgen(js_name = pointerLeave)]
    pub fn pointer_leave(&mut self) {
        let events = self.tree.pointer_leave();
        self.events.extend(events);
    }

    #[wasm_bindgen(js_name = pointerDown)]
    pub fn pointer_down(&mut self) {
        let events = self.tree.pointer_down();
        self.events.extend(events);
    }

    #[wasm_bindgen(js_name = pointerUp)]
    pub fn pointer_up(&mut self) {
        let events = self.tree.pointer_up();
        self.events.extend(events);
    }

    #[wasm_bindgen(js_name = pointerContext)]
    pub fn pointer_context(&mut self) {
        let events = self.tree.pointer_context();
        self.events.extend(events);
    }

    pub fn wheel(&mut self, delta_x: f64, delta_y: f64) {
        let events = self.tree.scripted_wheel(delta_x, delta_y);
        self.events.extend(events);
    }

    /// Sends a named key (`Enter`, `ShiftArrowLeft`, `Escape`…), as the desktop runtime does.
    /// Returns true when the tree handled it.
    pub fn key(&mut self, name: &str) -> bool {
        // An open edit menu takes every key.
        let menu = self.tree.edit_menu_open();
        let events = self.tree.key(name);
        let handled = menu || !events.is_empty();
        if name == "Escape" && !handled {
            self.events.push(Event::Escape(Escape {
                target: self.tree.focused.clone(),
            }));
        }
        self.events.extend(events);
        handled
    }

    #[wasm_bindgen(js_name = typeText)]
    pub fn type_text(&mut self, text: &str) {
        let events = self.tree.type_text(text);
        self.events.extend(events);
    }

    pub fn blur(&mut self) {
        if let Some(blurred) = self.tree.blur() {
            self.events.push(Event::Blur(Target::new(blurred)));
        }
    }

    #[wasm_bindgen(js_name = selectedText)]
    pub fn selected_text(&self) -> Option<String> {
        self.tree.selected_text()
    }

    /// CSS cursor for the hovered node: `text`, `col-resize`/`row-resize`, `pointer` or `default`.
    pub fn cursor(&self) -> String {
        if self.tree.edit_menu_open() {
            return "default".into();
        }
        if self.tree.selectable_text_at_pointer().is_some() {
            return "text".into();
        }
        match self
            .tree
            .hovered
            .as_ref()
            .and_then(|id| self.tree.entries.get(id))
        {
            Some(entry) if matches!(entry.node.kind.as_str(), "input" | "textarea") => {
                "text".into()
            }
            Some(entry) if entry.node.kind == "splitter" => {
                if entry
                    .node
                    .extra()
                    .control
                    .as_ref()
                    .is_some_and(|control| control.orientation == "vertical")
                {
                    "row-resize".into()
                } else {
                    "col-resize".into()
                }
            }
            Some(entry) if entry.node.interactive() => "pointer".into(),
            _ => "default".into(),
        }
    }

    /// The `windowAction` (`minimize`, `toggleMaximize`, `toggleFullscreen`, `close`) of a node, if it has one.
    #[wasm_bindgen(js_name = windowAction)]
    pub fn window_action(&self, id: &str) -> Option<String> {
        self.tree
            .entries
            .get(id)
            .map(|entry| entry.node.extra().window_action.clone())
            .filter(|action| !action.is_empty())
    }

    /// Drains pending native events as a JSON array.
    #[wasm_bindgen(js_name = takeEvents)]
    pub fn take_events(&mut self) -> String {
        self.run_chosen_edit_action();
        let interaction = self.tree.take_interaction_events();
        self.events.extend(interaction);
        serde_json::to_string(&std::mem::take(&mut self.events)).unwrap_or_else(|_| "[]".into())
    }

    /// Remote (`http(s)://`) image URLs painted since the last call, as a JSON array.
    /// The host fetches them and hands the bytes to `finishRemoteImage`.
    #[wasm_bindgen(js_name = takeRemoteImageRequests)]
    pub fn take_remote_image_requests(&mut self) -> String {
        serde_json::to_string(&std::mem::take(&mut self.remote_requests))
            .unwrap_or_else(|_| "[]".into())
    }

    /// Decodes a fetched remote image, or records why it failed when `error` is set.
    #[wasm_bindgen(js_name = finishRemoteImage)]
    pub fn finish_remote_image(&mut self, url: String, bytes: Vec<u8>, error: Option<String>) {
        self.remote_requested.remove(&url);
        let result = match error {
            Some(message) => Err(message),
            None => crate::tree::decode_remote_image(&bytes),
        };
        self.tree.finish_remote_image(url, result);
    }
}

impl WebTree {
    /// Runs the item chosen in the edit menu or the touch toolbar as its shortcut does: Cut,
    /// Copy and Paste on the host's clipboard.
    fn run_chosen_edit_action(&mut self) {
        if let Some(action) = self.tree.take_edit_action() {
            let events = match action {
                EditAction::Cut | EditAction::Copy | EditAction::Paste => self
                    .tree
                    .clipboard_edit(action, &mut Clipboard)
                    .unwrap_or_default(),
                _ => self.tree.edit_action(action),
            };
            self.events.extend(events);
        }
    }
}
