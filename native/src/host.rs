//! What a Rust app links against (rust/tarve): the native types themselves, with no C ABI and no
//! serialized protocol in between. The app builds a `Document` and `Command`s as values and hears
//! every event as an `Event` value, moved to its handler on the windows' thread.
//!
//! Threads: the app runs on its own thread, the windows on theirs ("tarve-window"; the process's
//! main thread on macOS, where `run_app` runs the app on a thread of its own).
use crate::bridge::{self, Events, Handler, RUST};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

pub use crate::byte_handles::Payload;
pub use crate::event::json::EventBytes;
pub use crate::event::*;
/// Fills the image codec slots: for an app that asks the system for images it decodes (a pasted
/// or dropped image, a clipboard read, a file's icon) or that shows no image but gives JPEG or WebP
/// icons or captures other than PNG; image data the app gives goes in through
/// `EncodedImage`, `Src`, `IconImage` and `SystemImage`, which fill them as they are made (an
/// icon file with the `IconSlot` that filling the icon slot gives).
pub use crate::image_codecs::{
    IconSlot, install_full as install_image_codecs, install_icon as install_icon_codecs,
    installed as image_codecs_installed,
};
pub use crate::image_data::{EncodedImage, IconImage, Src, SystemImage};
pub use crate::protocol::jump_list::{
    JumpList, JumpListCategory, JumpListItem, KnownCategory, ThumbnailButton,
};
pub use crate::protocol::notifications::{NotificationPlace, Notify, ScheduleNotification};
pub use crate::protocol::requests::{
    Authenticate, Clipboard, FileDialog, FileDialogFilter, FileIcon, FilePath, GlobalHotkey,
    HapticFeedback, KeepAlive, KeepAwake, Location, Orientation, Permissions, PickMedia,
    ReadContent, SecureStore, Share, Speech, StartAtLogin, SystemBars, SystemState, Vibrate,
    WebSignIn,
};
pub use crate::protocol::taskbar::{
    AttentionKind, MessageBox, MessageBoxCheckbox, MessageBoxKind, ProgressState,
};
pub use crate::protocol::text_client::{
    ClientKeys, ClientLine, ClientRect, ClientSelection, TextClient,
};
pub use crate::protocol::text_hints::{AutoCapitalize, EnterKeyHint, InputMode, TextHints};
/// Fill the slots of the operating-system services (native/src/runtime/services.rs): an app links
/// a service only once it fills its slot. Tarve's API fills the one a call asks for as it sends
/// its command, and `tarve::send` all of them (`install_services`); a service command sent through
/// `Host::send` without its slot filled fails with an error naming the installer.
pub use crate::runtime::services::{
    install_all as install_services, install_app_bar, install_authenticate, install_clipboard,
    install_device, install_drag_out, install_file_dialog, install_files, install_global_hotkeys,
    install_jump_list, install_location, install_notifications, install_secure_store,
    install_share, install_start_at_login, install_system_media, install_system_state,
    install_taskbar, install_tray,
};
/// A node's SVG (`NodeExtra::svg`), which fills the SVG slot (usvg's parser, resvg, tiny-skia) as
/// it is made; image values fill it too, as an image may be an SVG.
pub use crate::svg::{SvgSource, installed as svg_installed};
/// A node's `scene3d` (`NodeExtra::scene3d`): `<scene>` settings and entity properties.
#[cfg(feature = "scene3d-props")]
pub mod scene3d {
    pub use crate::protocol::scene3d::{
        Access, Address, Ambient, Animation, Binding, Bindings, BufferData, Clip, Geometry,
        Material, Number, Orbit, Scale, Scene3d, Shader, Size, Transition, Uniforms, Vec3, uniform,
        workgroups_x, workgroups_xyz,
    };
}
pub use crate::canvas::typed::{
    CanvasCaps, CanvasComposite, CanvasDrawImage, CanvasDrawing, CanvasFillRule, CanvasFilter,
    CanvasGradientKind, CanvasLineCap, CanvasLineJoin, CanvasOp, CanvasPaint, CanvasText,
    CanvasTextAlign, CanvasTextBaseline, CanvasTextStyle,
};
pub use crate::protocol::Scene3dProps;
#[cfg(not(feature = "scene3d-props"))]
pub use crate::protocol::Scene3dSent;
pub use crate::protocol::{
    AccessibleNode, AppBarEdge, AppIdentity, Aria, AriaToken, CanvasImageSource, CanvasPayload,
    ColorScheme, Command, Control, DesktopWidget, Document, DragData, DropEffect, Extra,
    FileDialogOptions, FocusNavigation, ImageSource, InputType, MotionWait, Node, NodeExtra,
    NodeKey, NodeKind, NodeSet, NodeStyle, PopupAnchor, PopupAnchorName, RendererPreference,
    ScrollEdge, ScrollOrientation, ScrollX, SelectMode, SelectionDirection, StyleSet,
    StyleSetEntry, SystemMediaSession, TextHighlight, TextHighlightRange, TextRun, TextRuns,
    TrayMenuItem, TrayOptions, TreeMutation, VERSION, VirtualListLayout, VirtualListScrollRequest,
    WindowActivation, WindowBackdrop, WindowChrome, WindowLevel, WindowOptions, WindowPopup,
    WindowPosition, WindowPositionPreset, pointer_handlers,
};
pub use crate::protocol::{MotionFrom, MotionTransform, SyntaxTheme};
pub use crate::rich::{
    DiffFile, DiffFileStatus, DiffRow, DiffRowKind, MarkdownBlock, MarkdownBlockKind, RichContent,
    Span, TaskMarker, ToneRole,
};
pub use crate::tree::image_bitmaps::{ImageBitmapQuality, ImageBitmapRequest};
pub use crate::tree::offscreen::BitmapImage;
pub use tarve_style::{Style, StyleKey, StyleValue};
/// The geometry canvas drawings hold their paths in (`kurbo::BezPath`, in bitmap pixels).
pub use vello::kurbo;

/// The running app: where its commands go. Clones share it; any thread may send.
#[derive(Clone)]
pub struct Host {
    proxy: Arc<Mutex<EventLoopProxy<Command>>>,
}

/// Opens the app's first window from `document` and runs the windows on their own thread
/// ("tarve-window"; the main thread on macOS: see `run_app`). `on_event` is called on that thread
/// for each event, moved, never serialized; what other threads raise (a file dialog's answer, a
/// fetched image) reaches it there too. It must not wait for the windows' thread. One app per
/// process.
pub fn start(
    document: Document,
    on_event: impl Fn(HostEvent) + Send + Sync + 'static,
) -> Result<Host, String> {
    bridge::starting();
    bridge::validate_document_from::<RUST>(&document)?;
    bridge::start(document, || {
        Ok(Events::with_handler(Handler::new(on_event)))
    })?;
    Ok(Host {
        proxy: Arc::new(Mutex::new(bridge::event_loop()?)),
    })
}

impl Host {
    /// Sends `command` to the windows. It is refused what a JSON frame is refused, with the same
    /// message: a node's fields are checked each time, its style once per style allocation, a
    /// kind no component has is refused.
    pub fn send(&self, command: Command) -> Result<(), String> {
        let Some(command) = bridge::from_rust(command)? else {
            return Ok(());
        };
        let proxy = self.proxy.lock().unwrap_or_else(PoisonError::into_inner);
        bridge::send_to(&proxy, command);
        Ok(())
    }

    /// What `send` refuses of `command`, with the message it gives, without sending it: a test
    /// host checks what it is sent as the windows do.
    pub fn check(command: &Command) -> Result<(), String> {
        bridge::check_rust(command)
    }

    /// After `Event::Closed`: waits for the windows' thread to end and drops what the app held.
    pub fn join(&self) -> Result<(), String> {
        bridge::join()
    }
}

/// Starts what the first frame waits on (the GPU device) before the document is ready. Optional:
/// `start` does it too.
pub fn prewarm(renderer: RendererPreference) {
    crate::stats::mark_started();
    crate::renderer::prewarm(renderer);
    crate::text::prewarm();
}

/// The system's colour scheme and accent colour; windows send `Event::SystemAppearance` when they
/// change from then on. On Linux the first call starts following the XDG desktop portal.
pub fn system_appearance() -> SystemAppearance {
    crate::system_appearance::query_typed()
}

/// The system's contrast settings, for the first view before the window opens: more contrast
/// asked for, and the palette a high contrast theme forces. Call after `prewarm`.
pub fn contrast() -> ContrastSettings {
    crate::system_appearance::contrast().settings()
}

/// Whether the app is in front of the user, before the window opens: always active on desktops;
/// Android's activity, which `Event::Lifecycle` follows once the app started.
pub fn lifecycle() -> Lifecycle {
    #[cfg(target_os = "android")]
    return match crate::android::lifecycle::state() {
        1 => Lifecycle::Inactive,
        2 => Lifecycle::Background,
        _ => Lifecycle::Active,
    };
    #[cfg(not(target_os = "android"))]
    Lifecycle::Active
}

/// What `CanvasRenderingContext2D.measureText` reads of a text, px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    /// The ink's left and right edges from the text's start.
    pub ink_left: f32,
    pub ink_right: f32,
    /// The ink above and below the baseline.
    pub ink_ascent: f32,
    pub ink_descent: f32,
    /// The font's ascent and descent.
    pub font_ascent: f32,
    pub font_descent: f32,
}

/// `measureText` on the calling thread, with the app's fonts: `input` as a canvas display list's
/// text measure holds it (size, weight, italic, the text state, the family, then the text).
pub fn canvas_measure_text(input: &[u8]) -> Result<TextMetrics, String> {
    crate::canvas::measure_text(input).map(metrics_of)
}

fn metrics_of(
    [
        width,
        ink_left,
        ink_right,
        ink_ascent,
        ink_descent,
        font_ascent,
        font_descent,
    ]: [f32; 7],
) -> TextMetrics {
    TextMetrics {
        width,
        ink_left,
        ink_right,
        ink_ascent,
        ink_descent,
        font_ascent,
        font_descent,
    }
}

/// `measureText` of a Rust app's 2D context on the calling thread, with the app's fonts: `text`
/// in `family` at `size` px, `weight`, italic or not, shaped with `style`.
pub fn canvas_measure(
    family: &str,
    size: f32,
    weight: f32,
    italic: bool,
    style: CanvasTextStyle,
    text: &str,
) -> Result<TextMetrics, String> {
    crate::canvas::measure_canvas_text(family, size, weight, italic, style, text).map(metrics_of)
}

pub use crate::text_layout::{TextLayoutLine, TextLayoutSpec, TextLayoutSummary};

/// The text layout API (`layoutText`) on the calling thread: a new layout of `spec`, shaped and
/// broken exactly as a `text` node with the same style and width is (with the fonts a window has):
/// its handle and summary. Free it with `text_layout_free`.
pub fn text_layout_new(spec: &TextLayoutSpec<'_>) -> Result<(u32, TextLayoutSummary), String> {
    crate::text_layout::typed::new(spec)
}

/// Layout `handle` given another spec (text, style, runs, width): its summary.
pub fn text_layout_set(
    handle: u32,
    spec: &TextLayoutSpec<'_>,
) -> Result<TextLayoutSummary, String> {
    crate::text_layout::typed::set(handle, spec)
}

/// Layout `handle` broken again at `width` (`None`: only at line breaks), shaping nothing again.
pub fn text_layout_width(handle: u32, width: Option<f64>) -> Result<TextLayoutSummary, String> {
    crate::text_layout::typed::width(handle, width)
}

/// Layout `handle`'s summary, shaped again first when the app fonts or the system text size
/// changed since (`text_layout_fonts`).
pub fn text_layout_summary(handle: u32) -> Result<TextLayoutSummary, String> {
    crate::text_layout::typed::summary(handle)
}

/// The caret position of layout `handle` nearest to `x`, `y`: its UTF-16 offset, whether it is
/// upstream (the end of the line before a soft wrap), and the line under the point.
pub fn text_layout_hit(handle: u32, x: f64, y: f64) -> Result<(usize, bool, usize), String> {
    crate::text_layout::typed::hit(handle, x, y)
}

/// The caret's box `[x, y, width, height]` at UTF-16 `offset` of layout `handle`.
pub fn text_layout_caret(handle: u32, offset: usize, upstream: bool) -> Result<[f64; 4], String> {
    crate::text_layout::typed::caret(handle, offset, upstream)
}

/// The boxes `[x, y, width, height]` a selection of UTF-16 `start` to `end` paints.
pub fn text_layout_selection(
    handle: u32,
    start: usize,
    end: usize,
) -> Result<Vec<[f64; 4]>, String> {
    crate::text_layout::typed::rects(handle, start, end)
}

/// The caret one character (or `word`) left or `right` on screen of `position` (a UTF-16 offset,
/// upstream or not): through right-to-left runs as they show.
pub fn text_layout_move(
    handle: u32,
    position: (usize, bool),
    right: bool,
    word: bool,
) -> Result<(usize, bool), String> {
    crate::text_layout::typed::visual_move(handle, position, right, word)
}

/// The grapheme boundary after (`forward`) or before UTF-16 `offset`.
pub fn text_layout_grapheme(handle: u32, offset: usize, forward: bool) -> Result<usize, String> {
    crate::text_layout::typed::grapheme(handle, offset, forward)
}

/// The word around UTF-16 `offset` (or the run of spaces or punctuation there): its start and end.
pub fn text_layout_word(handle: u32, offset: usize) -> Result<(usize, usize), String> {
    crate::text_layout::typed::word(handle, offset)
}

/// Lets go of layout `handle`.
pub fn text_layout_free(handle: u32) {
    crate::text_layout::typed::free(handle);
}

/// Registers a font's bytes as an app font (what a window's document fonts become): whether it
/// was new. Layouts shape again with it.
pub fn text_layout_register_font(bytes: &[u8]) -> Result<bool, String> {
    crate::text_layout::typed::font(bytes)
}

/// The app fonts registered and the system text size, as layouts are shaped with them: a layout
/// summary read before either changed is stale.
pub fn text_layout_fonts() -> (usize, u32) {
    crate::text_layout::typed::fonts()
}

/// `OffscreenCanvas` and `ImageBitmap` for a Rust app's contexts, on the calling thread (the
/// app's), as the C ABI packages/core/src/canvas-engine.ts binds serves a TypeScript app's: a
/// transparent `width`×`height` bitmap's handle.
pub fn canvas_bitmap_new(width: u32, height: u32) -> Result<u32, String> {
    crate::tree::offscreen::create(width, height)
}

/// Draws `drawing` on the bitmap `bitmap` (another size starts it over, transparent): why images
/// it names drew nothing, `""` when all drew.
#[cfg(feature = "rust-host")]
pub fn canvas_bitmap_draw(bitmap: u32, drawing: CanvasDrawing) -> Result<String, String> {
    crate::tree::offscreen::draw_drawing(bitmap, drawing)
}

/// `getImageData` of the bitmap: straight-alpha RGBA rows, transparent black outside it.
pub fn canvas_bitmap_read(
    bitmap: u32,
    x: i64,
    y: i64,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    crate::tree::offscreen::read(bitmap, x, y, width, height)
}

/// An image of the bitmap's pixels now, sharing them until it is drawn on: its handle.
pub fn canvas_bitmap_snapshot(bitmap: u32) -> Result<u32, String> {
    crate::tree::offscreen::snapshot(bitmap)
}

/// `transferToImageBitmap`: an image of the bitmap's pixels, which start over transparent.
pub fn canvas_bitmap_transfer(bitmap: u32) -> Result<u32, String> {
    crate::tree::offscreen::transfer(bitmap)
}

/// The image `image`'s premultiplied RGBA rows.
pub fn canvas_image_pixels(image: u32) -> Result<Vec<u8>, String> {
    crate::tree::offscreen::pixels(image)
}

/// Lets a bitmap or an image go: whether it was held.
pub fn canvas_release(handle: u32) -> bool {
    crate::tree::offscreen::release(handle)
}

/// A handle for an image whose pixels a window puts there later (`Command::CanvasSnapshot`):
/// drawings may name it meanwhile, and read its pixels when they are drawn.
pub fn canvas_reserve_image() -> u32 {
    crate::tree::offscreen::reserve()
}

/// The bytes of the remote image `url` (blocking: on a thread of its own), through the disk cache
/// `<img>` uses; without the `net` feature, only what that cache holds, else an error saying so.
pub fn fetch_image(url: &str) -> Result<Vec<u8>, String> {
    crate::remote_image::fetch(url)
}

/// This thread's bitmaps, the images held, and the bytes of all their pixels.
pub fn canvas_stats() -> [f64; 3] {
    crate::tree::offscreen::stats()
}

/// `toDataURL`, `toBlob`, `convertToBlob`: straight-alpha RGBA rows as an `image/png`,
/// `image/jpeg` (at `quality` 0–1, else 0.92) or lossless `image/webp` file.
pub fn canvas_encode(
    rgba: &[u8],
    width: u32,
    height: u32,
    mime: &str,
    quality: f64,
) -> Result<Vec<u8>, String> {
    crate::image_codecs::install_full();
    crate::tree::image_bitmaps::encode(rgba, width, height, mime, quality)
}

/// `createImageBitmap`: the image `request` names (`bytes` its pixels or file when it names
/// none), cropped, scaled and flipped as it asks: its handle, width and height.
pub fn canvas_image_bitmap(request: &ImageBitmapRequest, bytes: &[u8]) -> Result<[u32; 3], String> {
    crate::image_codecs::install_full();
    crate::tree::image_bitmaps::image_bitmap_request(request, bytes)
}

/// How the bytes of a picture `surface_present` takes lie in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba,
    Bgra,
    /// The fourth byte is padding: shown opaque.
    Rgbx,
    Bgrx,
}

/// Asks for a `frame` event of the `<surface>` whose `TarveFrames` handle is `handle`, at the
/// start of the display frame `delay` from now falls in, once the surface shows. Any thread. An
/// error once the surface is gone.
pub fn surface_request_frame(handle: u64, delay: Duration) -> Result<(), String> {
    crate::surface::frames::request_frame(handle, delay).map_err(|_| format!("No surface {handle}"))
}

/// Shows `width`×`height` pixels (`stride` bytes per row, straight alpha) in the `<surface>`
/// whose `TarveFrames` handle is `handle`; the newest picture wins. Any thread; the pixels are
/// copied before it returns.
pub fn surface_present(
    handle: u64,
    pixels: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    format: PixelFormat,
) -> Result<(), String> {
    use crate::surface::frames::{BGRA, BGRX, RGBA, RGBX};
    let format = match format {
        PixelFormat::Rgba => RGBA,
        PixelFormat::Bgra => BGRA,
        PixelFormat::Rgbx => RGBX,
        PixelFormat::Bgrx => BGRX,
    };
    crate::surface::frames::present(handle, pixels, width, height, stride, format).map_err(|code| {
        match code {
            -1 => format!("No surface {handle}"),
            -2 => "Invalid picture size, stride or length".into(),
            _ => "The surface's picture lock is poisoned".into(),
        }
    })
}

/// A new reference to the `ISwapChainPanelNative` of an `ISwapChainPanelNative` surface, which the
/// caller releases; null once it is gone, and for the other kinds. Any thread.
#[cfg(target_os = "windows")]
pub fn surface_target(handle: u64) -> *mut std::ffi::c_void {
    crate::surface::tarve_surface_target(handle)
}

#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
pub use crate::surface_gl::{GlFrame, SurfaceGlError};

/// Makes Tarve's OpenGL context current on this thread (made the first time): a `TarveGL`
/// surface's producer makes and frees its GL resources under it (libmpv's render context).
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
pub fn surface_gl_make_current() -> Result<(), String> {
    crate::surface_gl::make_current()
}

/// The GL function `name` (`eglGetProcAddress`), null when there is none.
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
pub fn surface_gl_proc_address(name: &str) -> *mut std::ffi::c_void {
    crate::surface_gl::proc_address(name)
}

/// `eglGetProcAddress` in the shape libmpv's `get_proc_address` takes (its `ctx` is ignored).
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
pub fn surface_gl_get_proc_address_fn()
-> extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> *mut std::ffi::c_void {
    crate::surface_gl::tarve_surface_gl_get_proc_address
}

/// Starts a picture of `TarveGL` surface `handle` on this thread: makes Tarve's context current
/// and binds the surface's FBO, whose name stays the same for the surface's life and whose size
/// follows the surface. Its first row is the picture's top, as a texture's (libmpv renders
/// upright with `FLIP_Y` 0).
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
pub fn surface_gl_begin(handle: u64) -> Result<GlFrame, SurfaceGlError> {
    crate::surface_gl::begin(handle)
}

/// Ends the picture `surface_gl_begin` started: copies it into the shared image on the GPU and
/// returns at once; the surface shows it once the GPU has drawn it.
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
pub fn surface_gl_end(handle: u64) -> Result<(), SurfaceGlError> {
    crate::surface_gl::end(handle)
}

pub use crate::media_sessions::{ExternalMediaSession, MediaAction, MediaArtwork};

/// Other apps' media sessions (Windows' media transport controls, Linux's MPRIS players; none
/// elsewhere). While `media_sessions_watch` follows them, the list its last change left, shared;
/// otherwise a fresh read, which can wait on another app (an MPRIS player may hold a call for
/// D-Bus's 25 s): call it off the windows' thread.
pub fn media_sessions() -> Result<Arc<[ExternalMediaSession]>, String> {
    crate::media_sessions::sessions_shared()
}

/// Follows other apps' media sessions on a thread of its own (Windows and Linux): each change of
/// the list calls `on_change` there with the list's version, the list then in `media_sessions`.
/// Watching already: only `on_change` changes.
pub fn media_sessions_watch(on_change: impl Fn(u64) + Send + Sync + 'static) -> Result<(), String> {
    crate::media_sessions::watch_with(crate::media_sessions::Listener::Rust(Arc::new(on_change)))
}

/// Stops `media_sessions_watch`: its thread and the kept list.
pub fn media_sessions_unwatch() {
    crate::media_sessions::unwatch();
}

/// Asks the first session of `app_id` to play, pause, toggle or skip: whether the app accepted
/// (false when it refused or no session has that id, always off Windows and Linux). It waits on
/// that app: call it off the windows' thread.
pub fn media_session_control(app_id: &str, action: MediaAction) -> Result<bool, String> {
    crate::media_sessions::control(app_id, action)
}

#[cfg(target_os = "windows")]
pub use crate::message_window::{
    Child as MessageWindowChild, ChildWindowInfo, FolderWatch, Forward as MessageWindowForward,
    IconSource as MessageWindowIconSource, MessageName, MessageWindowEvent, MessageWindowInfo,
    Options as MessageWindowOptions, RegistryWatch, ReplyEntry as MessageWindowReplyEntry,
    WinEventHook,
};

/// Which messages a message window's fixed answer covers.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageWindowReplyKey {
    /// Any wParam.
    Any,
    /// Only this wParam.
    WParam(u64),
    /// WM_COPYDATA with only this dwData.
    CopyData(u64),
}

/// Opens a message window (Windows): a hidden window on a thread of its own, made as `options`
/// say, whose messages, WinEvents, shell hook notifications and registry and folder changes
/// `on_event` gets on that thread, in the order they happened. A message whose sender waits
/// (`sequence` non-zero) is answered with `message_window_reply`, from `on_event` or any thread;
/// `on_event` must not close the window. Its id.
#[cfg(target_os = "windows")]
pub fn message_window_open(
    options: MessageWindowOptions,
    on_event: impl Fn(MessageWindowEvent<'_>) + Send + Sync + 'static,
) -> Result<u64, String> {
    crate::message_window::open_rust(options, Arc::new(on_event))
}

/// What message window `id` made: its handle, class and thread, its tree's children, its
/// registered messages and shell hook message.
#[cfg(target_os = "windows")]
pub fn message_window_info(id: u64) -> Result<MessageWindowInfo, String> {
    crate::message_window::info_typed(id)
}

/// The answer (LRESULT) to the waiting message `sequence` of window `id`: false when it no longer
/// waits (answered, timed out, closed).
#[cfg(target_os = "windows")]
pub fn message_window_reply(id: u64, sequence: u64, value: isize) -> bool {
    crate::message_window::reply(id, sequence, value as i64)
}

/// Sets (`Some`) or clears the fixed answer of window `id`'s tree to `message` sent to `hwnd`,
/// for the wParam or dwData `key` names: false for no such window.
#[cfg(target_os = "windows")]
pub fn message_window_set_reply(
    id: u64,
    hwnd: u64,
    message: u32,
    key: MessageWindowReplyKey,
    value: Option<isize>,
) -> bool {
    let (kind, key) = match key {
        MessageWindowReplyKey::Any => (0, 0),
        MessageWindowReplyKey::WParam(key) => (1, key),
        MessageWindowReplyKey::CopyData(key) => (2, key),
    };
    crate::message_window::set_reply(
        id,
        hwnd,
        message,
        kind,
        key,
        u32::from(value.is_some()),
        value.unwrap_or(0) as i64,
    )
}

/// Sets (`Some`) or clears the fixed answer of window `id`'s tree to WM_COPYDATA sent to `hwnd`
/// with dwData `dw_data` whose data holds the u32 `equals` at byte `offset` (ahead of the answer
/// for that dwData alone): false for no such window.
#[cfg(target_os = "windows")]
pub fn message_window_set_copydata_reply(
    id: u64,
    hwnd: u64,
    dw_data: u64,
    offset: u32,
    equals: u32,
    value: Option<isize>,
) -> bool {
    crate::message_window::set_copydata_reply(
        id,
        hwnd,
        dw_data,
        offset,
        equals,
        u32::from(value.is_some()),
        value.unwrap_or(0) as i64,
    )
}

/// Stops message window `id`'s thread and waits for it (hooks, windows and class released): false
/// for no such window.
#[cfg(target_os = "windows")]
pub fn message_window_close(id: u64) -> bool {
    crate::message_window::close(id)
}

/// Aero Peek (Windows): window `target` shows in place while every other one fades to outlines,
/// `keep` staying visible above; `target` `None` ends the peek. An error where Windows has no
/// such call.
#[cfg(target_os = "windows")]
pub fn dwm_peek(target: Option<u64>, keep: Option<u64>) -> Result<(), String> {
    crate::dwm::peek(target.unwrap_or(0), keep.unwrap_or(0))
}

/// Takes an exclusive lock on the file at `path` (made when missing), held until `file_unlock` or
/// the process ends, however it ends: its id, or `None` while another holder has it.
pub fn file_lock(path: &Path) -> std::io::Result<Option<i32>> {
    crate::file_lock::lock(path)
}

/// Lets lock `id` go; `remove` deletes its file first, while still held.
pub fn file_unlock(id: i32, remove: bool) -> Result<(), String> {
    crate::file_lock::unlock(id, remove)
}

/// A blocking error dialog with one OK button, for an app that ended with an error and has no
/// console; needs no running app. False where there is none (macOS, Android) or it could not show.
pub fn fatal_dialog(title: &str, message: &str) -> bool {
    crate::fatal_dialog::show(title, message) == 0
}

/// Opens `target` (an absolute URI) with the system's handler for it.
pub fn open_external(target: &str) -> Result<(), String> {
    bridge::open_external(target)
}

/// Runs `app` with the windows where the platform wants them: on macOS, AppKit's process main
/// thread (the caller's, which must be it) runs the windows while `app` runs on a thread of its
/// own; its end ends the loop. Elsewhere `app` runs on the calling thread. `app`'s exit code.
#[cfg(target_os = "macos")]
pub fn run_app(app: impl FnOnce() -> i32 + Send + 'static) -> Result<i32, String> {
    bridge::main_loop::run_app(app)
}

/// Runs `app` with the windows where the platform wants them: on macOS, AppKit's process main
/// thread (the caller's, which must be it) runs the windows while `app` runs on a thread of its
/// own; its end ends the loop. Elsewhere `app` runs on the calling thread. `app`'s exit code.
#[cfg(not(target_os = "macos"))]
pub fn run_app(app: impl FnOnce() -> i32 + Send + 'static) -> Result<i32, String> {
    Ok(app())
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const CHILD: &str = "host::tests::an_app_runs_on_typed_values";

    /// The app's window in its own test process: winit makes one event loop per process.
    #[test]
    fn a_rust_app_starts_from_values_and_hears_typed_events() {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                CHILD,
                "--ignored",
                "--test-threads=1",
                "--nocapture",
            ])
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && output.contains("1 passed"),
            "{output}{}",
            String::from_utf8_lossy(&child.stderr)
        );
    }

    fn node(id: &str, kind: &str, children: Vec<Node>) -> Node {
        let mut node = Node::blank(id.into(), kind, NodeStyle::default());
        node.children = children;
        node
    }

    #[test]
    #[ignore = "run by a_rust_app_starts_from_values_and_hears_typed_events: one event loop per process"]
    fn an_app_runs_on_typed_values() {
        let (sender, heard) = mpsc::channel::<(HostEvent, bool)>();
        let sender = Mutex::new(sender);
        let window_thread = std::thread::current().id();
        let mut document = Document::new(
            WindowOptions {
                title: "typed".into(),
                width: 200.0,
                height: 120.0,
                min_width: 50.0,
                min_height: 50.0,
                ..WindowOptions::default()
            },
            node("root", "window", vec![node("label", "text", vec![])]),
        );
        document.renderer = RendererPreference::Cpu;
        let host = start(document, move |event| {
            let on_app_thread = std::thread::current().id() == window_thread;
            let _ = sender
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send((event, on_app_thread));
        })
        .expect("start");
        let next = |wanted: &dyn Fn(&Event) -> bool| loop {
            let (event, on_app_thread) = heard
                .recv_timeout(Duration::from_secs(30))
                .expect("an event within 30 s");
            assert!(!on_app_thread, "{event:?} came on the app's thread");
            if wanted(&event.event) {
                return event;
            }
        };

        // A tree the window would break on is refused; the rest of the JSON checks are left out.
        let duplicate = node(
            "root",
            "window",
            vec![node("a", "view", vec![]), node("a", "view", vec![])],
        );
        assert!(
            host.send(Command::Update {
                root: Box::new(duplicate),
            })
            .is_err()
        );
        host.send(Command::Update {
            root: Box::new(node(
                "root",
                "window",
                vec![node("label", "text", vec![]), node("more", "view", vec![])],
            )),
        })
        .expect("update");

        // A request from another thread: its answer comes as a typed value.
        let sender = host.clone();
        std::thread::spawn(move || {
            sender
                .send(Command::Selection {
                    request_id: "r1".into(),
                    id: None,
                })
                .expect("selection")
        })
        .join()
        .unwrap();
        let answer = next(&|event| matches!(event, Event::Selection(_)));
        let Event::Selection(selection) = answer.event else {
            unreachable!()
        };
        assert_eq!(selection.request_id, "r1");
        assert_eq!(selection.target, None);
        assert_eq!(answer.window, None);

        host.send(Command::Close).expect("close");
        next(&|event| matches!(event, Event::Closed));
        host.join().expect("join");
    }
}
