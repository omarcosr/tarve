//! macOS: AppKit's dragging. The window's content view takes drags from other apps (its own
//! `registerForDraggedTypes:` and `NSDraggingDestination` methods, which go to the view before
//! the window's delegate, where winit reads file names only): text, URLs, file URLs and PNG/TIFF
//! images. Dragging out begins an `NSDraggingSession` from the view, one dragging item for the
//! text, URL and image and one per file; AppKit runs it without blocking the loop and tells our
//! `NSDraggingSource` how it ended.
use super::{DragImage, Dropped, Hover, Outgoing, SharedDrag};
use crate::protocol::{Command, DragData};
use crate::runtime::CommandProxy;
use crate::tree::system_drag::{DragKinds, DropEffect, DropEffects};
use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, msg_send_id, sel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

unsafe impl Encode for CGPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGSize {
    width: f64,
    height: f64,
}

unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

// NSDragOperation bits.
const OPERATION_COPY: usize = 1;
const OPERATION_LINK: usize = 2;
const OPERATION_GENERIC: usize = 4;
const OPERATION_MOVE: usize = 16;
const OPERATION_DELETE: usize = 32;

const TYPE_STRING: &str = "public.utf8-plain-text";
const TYPE_URL: &str = "public.url";
const TYPE_FILE_URL: &str = "public.file-url";
const TYPE_PNG: &str = "public.png";
const TYPE_TIFF: &str = "public.tiff";
const TYPE_FILENAMES: &str = "NSFilenamesPboardType";

/// A view taking drags: where its drag state is, and how to wake its window.
struct Destination {
    shared: SharedDrag,
    wake: CommandProxy,
    kinds: DragKinds,
    effects: DropEffects,
    paths: Vec<String>,
}

/// A drag out in progress: its source object, its window's state, the request and what targets
/// may do.
struct Source {
    _object: Retained<AnyObject>,
    shared: SharedDrag,
    wake: CommandProxy,
    request_id: String,
    effects: DropEffects,
}

thread_local! {
    /// The views taking drags from other apps, by address.
    static DESTINATIONS: RefCell<HashMap<usize, Destination>> = RefCell::new(HashMap::new());
    /// Drags out in progress, by their source object's address.
    static SOURCES: RefCell<HashMap<usize, Source>> = RefCell::new(HashMap::new());
}

fn ns_view(window: &winit::window::Window) -> Result<*mut AnyObject, String> {
    match window
        .window_handle()
        .map_err(|error| error.to_string())?
        .as_raw()
    {
        RawWindowHandle::AppKit(handle) => Ok(handle.ns_view.as_ptr().cast()),
        _ => Err("the window has no AppKit view".into()),
    }
}

unsafe fn ns_string(text: &str) -> Retained<AnyObject> {
    let text = CString::new(text.replace('\0', "")).unwrap_or_default();
    unsafe { msg_send_id![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

unsafe fn rust_string(object: *mut AnyObject) -> Option<String> {
    if object.is_null() {
        return None;
    }
    let text: *const c_char = unsafe { msg_send![object, UTF8String] };
    (!text.is_null()).then(|| {
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    })
}

unsafe fn ns_array(items: &[*mut AnyObject]) -> Retained<AnyObject> {
    unsafe { msg_send_id![class!(NSArray), arrayWithObjects: items.as_ptr(), count: items.len()] }
}

unsafe fn data_bytes(data: *mut AnyObject) -> Option<Vec<u8>> {
    if data.is_null() {
        return None;
    }
    let length: usize = unsafe { msg_send![data, length] };
    let bytes: *const c_void = unsafe { msg_send![data, bytes] };
    (!bytes.is_null())
        .then(|| unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), length) }.to_vec())
}

unsafe fn ns_data(bytes: &[u8]) -> Retained<AnyObject> {
    unsafe {
        msg_send_id![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()]
    }
}

unsafe fn offers(pasteboard: *mut AnyObject, kind: &str) -> bool {
    unsafe {
        let types = ns_array(&[Retained::as_ptr(&ns_string(kind)).cast_mut()]);
        let found: *mut AnyObject = msg_send![pasteboard, availableTypeFromArray: &*types];
        !found.is_null()
    }
}

unsafe fn kinds_of(pasteboard: *mut AnyObject) -> DragKinds {
    unsafe {
        DragKinds {
            text: offers(pasteboard, TYPE_STRING),
            urls: offers(pasteboard, TYPE_URL),
            files: offers(pasteboard, TYPE_FILE_URL) || offers(pasteboard, TYPE_FILENAMES),
            image: offers(pasteboard, TYPE_PNG) || offers(pasteboard, TYPE_TIFF),
        }
    }
}

/// The pasteboard's items' file paths and web URLs.
unsafe fn read_urls(pasteboard: *mut AnyObject) -> (Vec<String>, Vec<String>) {
    let mut paths = vec![];
    let mut urls = vec![];
    unsafe {
        let items: *mut AnyObject = msg_send![pasteboard, pasteboardItems];
        if items.is_null() {
            return (paths, urls);
        }
        let count: usize = msg_send![items, count];
        let file_type = ns_string(TYPE_FILE_URL);
        let url_type = ns_string(TYPE_URL);
        for index in 0..count {
            let item: *mut AnyObject = msg_send![items, objectAtIndex: index];
            let file: *mut AnyObject = msg_send![item, stringForType: &*file_type];
            if !file.is_null() {
                let url: *mut AnyObject = msg_send![class!(NSURL), URLWithString: file];
                if !url.is_null()
                    && let Some(path) = rust_string(msg_send![url, path])
                {
                    paths.push(path);
                }
                continue;
            }
            let url: *mut AnyObject = msg_send![item, stringForType: &*url_type];
            if let Some(url) = rust_string(url) {
                urls.push(url);
            }
        }
    }
    (paths, urls)
}

/// A dropped image as straight RGBA: PNG, else TIFF turned into PNG by AppKit.
unsafe fn read_image(pasteboard: *mut AnyObject) -> Option<(u32, u32, Vec<u8>)> {
    let png = unsafe {
        let data: *mut AnyObject = msg_send![pasteboard, dataForType: &*ns_string(TYPE_PNG)];
        match data_bytes(data) {
            Some(bytes) => bytes,
            None => {
                let tiff: *mut AnyObject =
                    msg_send![pasteboard, dataForType: &*ns_string(TYPE_TIFF)];
                if tiff.is_null() {
                    return None;
                }
                let rep: *mut AnyObject =
                    msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
                if rep.is_null() {
                    return None;
                }
                let properties: Retained<AnyObject> =
                    msg_send_id![class!(NSDictionary), dictionary];
                // NSBitmapImageFileTypePNG
                let data: *mut AnyObject = msg_send![
                    rep,
                    representationUsingType: 4usize,
                    properties: &*properties
                ];
                data_bytes(data)?
            }
        }
    };
    let rgba = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

unsafe fn read_drop(pasteboard: *mut AnyObject) -> (DragData, Option<(u32, u32, Vec<u8>)>) {
    unsafe {
        let text: *mut AnyObject = msg_send![pasteboard, stringForType: &*ns_string(TYPE_STRING)];
        let (paths, urls) = read_urls(pasteboard);
        (
            DragData {
                text: rust_string(text),
                urls,
                paths,
                image: None,
            },
            read_image(pasteboard),
        )
    }
}

fn effects_of(mask: usize) -> DropEffects {
    let mut effects = 0;
    if mask & OPERATION_COPY != 0 {
        effects |= DropEffect::Copy.bit();
    }
    if mask & OPERATION_LINK != 0 {
        effects |= DropEffect::Link.bit();
    }
    if mask & (OPERATION_MOVE | OPERATION_GENERIC) != 0 {
        effects |= DropEffect::Move.bit();
    }
    effects
}

fn operation(effect: DropEffect) -> usize {
    match effect {
        DropEffect::None => 0,
        DropEffect::Copy => OPERATION_COPY,
        DropEffect::Move => OPERATION_MOVE,
        DropEffect::Link => OPERATION_LINK,
    }
}

/// A dragging info's point in the view, logical px from its top-left corner.
unsafe fn view_point(view: &AnyObject, sender: *mut AnyObject) -> (f64, f64) {
    unsafe {
        let location: CGPoint = msg_send![sender, draggingLocation];
        let local: CGPoint =
            msg_send![view, convertPoint: location, fromView: std::ptr::null_mut::<AnyObject>()];
        let flipped: Bool = msg_send![view, isFlipped];
        if flipped.as_bool() {
            (local.x, local.y)
        } else {
            let bounds: CGRect = msg_send![view, bounds];
            (local.x, bounds.size.height - local.y)
        }
    }
}

/// Notes the drag over `view` and answers the operation the window last worked out.
unsafe fn hover(view: &AnyObject, sender: *mut AnyObject, entering: bool) -> usize {
    let key = view as *const AnyObject as usize;
    let point = unsafe { view_point(view, sender) };
    let mask: usize = unsafe { msg_send![sender, draggingSourceOperationMask] };
    let pasteboard: *mut AnyObject = unsafe { msg_send![sender, draggingPasteboard] };
    DESTINATIONS.with(|destinations| {
        let mut destinations = destinations.borrow_mut();
        let Some(destination) = destinations.get_mut(&key) else {
            return 0;
        };
        if entering {
            destination.kinds = unsafe { kinds_of(pasteboard) };
            destination.paths = if destination.kinds.files {
                unsafe { read_urls(pasteboard) }.0
            } else {
                vec![]
            };
        }
        destination.effects = effects_of(mask);
        let mut state = destination.shared.borrow_mut();
        if entering {
            state.left = false;
        }
        state.hover = Some(Hover {
            point,
            kinds: destination.kinds,
            effects: destination.effects,
            paths: destination.paths.clone(),
        });
        state.changed = true;
        let effect = state.effect;
        drop(state);
        destination.wake.send(Command::DragWake);
        if effect.bit() & destination.effects != 0 {
            operation(effect)
        } else {
            0
        }
    })
}

extern "C" fn dragging_entered(view: &AnyObject, _: Sel, sender: *mut AnyObject) -> usize {
    autoreleasepool(|_| unsafe { hover(view, sender, true) })
}

extern "C" fn dragging_updated(view: &AnyObject, _: Sel, sender: *mut AnyObject) -> usize {
    autoreleasepool(|_| unsafe { hover(view, sender, false) })
}

extern "C" fn dragging_exited(view: &AnyObject, _: Sel, _sender: *mut AnyObject) {
    let key = view as *const AnyObject as usize;
    DESTINATIONS.with(|destinations| {
        if let Some(destination) = destinations.borrow().get(&key) {
            let mut state = destination.shared.borrow_mut();
            state.hover = None;
            state.left = true;
            state.changed = true;
            drop(state);
            destination.wake.send(Command::DragWake);
        }
    });
}

extern "C" fn prepare_for_drag(_view: &AnyObject, _: Sel, _sender: *mut AnyObject) -> Bool {
    Bool::YES
}

extern "C" fn perform_drag(view: &AnyObject, _: Sel, sender: *mut AnyObject) -> Bool {
    let key = view as *const AnyObject as usize;
    autoreleasepool(|_| {
        let point = unsafe { view_point(view, sender) };
        let mask: usize = unsafe { msg_send![sender, draggingSourceOperationMask] };
        let pasteboard: *mut AnyObject = unsafe { msg_send![sender, draggingPasteboard] };
        let (data, image) = unsafe { read_drop(pasteboard) };
        DESTINATIONS.with(|destinations| {
            let destinations = destinations.borrow();
            let Some(destination) = destinations.get(&key) else {
                return Bool::NO;
            };
            let effects = effects_of(mask);
            let mut state = destination.shared.borrow_mut();
            let accepted = state.effect.bit() & effects != 0;
            state.hover = None;
            state.dropped = Some(Dropped {
                point,
                data,
                effects,
                image,
            });
            state.changed = true;
            drop(state);
            destination.wake.send(Command::DragWake);
            Bool::new(accepted)
        })
    })
}

/// Gives the view's class (AccessKit's subclass of winit's view) our dragging destination
/// methods (once): only views registered
/// for dragged types (`attach`) get them called.
fn add_destination_methods(class: &AnyClass) {
    let bool_type = if cfg!(target_arch = "aarch64") {
        "B"
    } else {
        "c"
    };
    let operation_types = c"Q@:@";
    let void_types = c"v@:@";
    let bool_types = CString::new(format!("{bool_type}@:@")).unwrap_or_default();
    let class = class as *const AnyClass as *mut objc2::ffi::objc_class;
    type OperationImp = extern "C" fn(&AnyObject, Sel, *mut AnyObject) -> usize;
    type VoidImp = extern "C" fn(&AnyObject, Sel, *mut AnyObject);
    type BoolImp = extern "C" fn(&AnyObject, Sel, *mut AnyObject) -> Bool;
    unsafe {
        let add = |selector: Sel, imp: objc2::ffi::IMP, types: &CStr| {
            // Not replaced when the class itself already answers it: a NO leaves that one.
            objc2::ffi::class_addMethod(class, selector.as_ptr(), imp, types.as_ptr());
        };
        add(
            sel!(draggingEntered:),
            std::mem::transmute::<OperationImp, objc2::ffi::IMP>(dragging_entered),
            operation_types,
        );
        add(
            sel!(draggingUpdated:),
            std::mem::transmute::<OperationImp, objc2::ffi::IMP>(dragging_updated),
            operation_types,
        );
        add(
            sel!(draggingExited:),
            std::mem::transmute::<VoidImp, objc2::ffi::IMP>(dragging_exited),
            void_types,
        );
        add(
            sel!(prepareForDragOperation:),
            std::mem::transmute::<BoolImp, objc2::ffi::IMP>(prepare_for_drag),
            &bool_types,
        );
        add(
            sel!(performDragOperation:),
            std::mem::transmute::<BoolImp, objc2::ffi::IMP>(perform_drag),
            &bool_types,
        );
    }
}

/// Makes the window's view take drags from other apps.
pub(super) fn attach(
    window: &winit::window::Window,
    shared: &SharedDrag,
    wake: CommandProxy,
) -> Result<(), String> {
    let view = ns_view(window)?;
    autoreleasepool(|_| unsafe {
        let class: *const AnyClass = msg_send![view, class];
        add_destination_methods(&*class);
        let types: Vec<Retained<AnyObject>> = [
            TYPE_FILE_URL,
            TYPE_FILENAMES,
            TYPE_STRING,
            TYPE_URL,
            TYPE_PNG,
            TYPE_TIFF,
        ]
        .into_iter()
        .map(|name| ns_string(name))
        .collect();
        let pointers: Vec<*mut AnyObject> = types
            .iter()
            .map(|name| Retained::as_ptr(name).cast_mut())
            .collect();
        let array = ns_array(&pointers);
        let _: () = msg_send![view, registerForDraggedTypes: &*array];
    });
    DESTINATIONS.with(|destinations| {
        destinations.borrow_mut().insert(
            view as usize,
            Destination {
                shared: shared.clone(),
                wake,
                kinds: DragKinds::default(),
                effects: 0,
                paths: vec![],
            },
        );
    });
    Ok(())
}

/// Forgets the view whose drags `shared` holds: its window closed.
pub(super) fn detach(shared: &SharedDrag) {
    DESTINATIONS.with(|destinations| {
        destinations
            .borrow_mut()
            .retain(|_, destination| !std::rc::Rc::ptr_eq(&destination.shared, shared));
    });
}

extern "C" fn source_mask(
    source: *mut AnyObject,
    _: Sel,
    _session: *mut AnyObject,
    _context: isize,
) -> usize {
    let key = source as usize;
    SOURCES.with(|sources| {
        sources.borrow().get(&key).map_or(0, |source| {
            let mut mask = 0;
            if source.effects & DropEffect::Copy.bit() != 0 {
                mask |= OPERATION_COPY;
            }
            if source.effects & DropEffect::Link.bit() != 0 {
                mask |= OPERATION_LINK;
            }
            if source.effects & DropEffect::Move.bit() != 0 {
                mask |= OPERATION_MOVE | OPERATION_GENERIC;
            }
            mask
        })
    })
}

extern "C" fn source_ended(
    source: *mut AnyObject,
    _: Sel,
    _session: *mut AnyObject,
    _point: CGPoint,
    operation: usize,
) {
    let key = source as usize;
    let Some(source) = SOURCES.with(|sources| sources.borrow_mut().remove(&key)) else {
        return;
    };
    let effect = if operation & OPERATION_COPY != 0 {
        DropEffect::Copy
    } else if operation & (OPERATION_MOVE | OPERATION_GENERIC | OPERATION_DELETE) != 0 {
        DropEffect::Move
    } else if operation & OPERATION_LINK != 0 {
        DropEffect::Link
    } else {
        DropEffect::None
    };
    let mut state = source.shared.borrow_mut();
    state.finished = Some((source.request_id, Ok(effect)));
    state.changed = true;
    drop(state);
    source.wake.send(Command::DragWake);
}

/// Our `NSDraggingSource` class, declared once.
fn source_class() -> &'static AnyClass {
    if let Some(class) = AnyClass::get("TarveDraggingSource") {
        return class;
    }
    let mut builder = ClassBuilder::new("TarveDraggingSource", class!(NSObject))
        .expect("TarveDraggingSource is declared once");
    unsafe {
        builder.add_method(
            sel!(draggingSession:sourceOperationMaskForDraggingContext:),
            source_mask as extern "C" fn(*mut AnyObject, Sel, *mut AnyObject, isize) -> usize,
        );
        builder.add_method(
            sel!(draggingSession:endedAtPoint:operation:),
            source_ended as extern "C" fn(*mut AnyObject, Sel, *mut AnyObject, CGPoint, usize),
        );
    }
    builder.register()
}

/// An image of straight RGBA rows, `scale` px a point.
unsafe fn ns_image(
    width: u32,
    height: u32,
    rgba: &[u8],
    scale: f64,
) -> Option<Retained<AnyObject>> {
    unsafe {
        let rep: Allocated<AnyObject> = msg_send_id![class!(NSBitmapImageRep), alloc];
        let planes: *mut *mut u8 = std::ptr::null_mut();
        let color_space = ns_string("NSDeviceRGBColorSpace");
        // NSBitmapFormatAlphaNonpremultiplied
        let rep: Option<Retained<AnyObject>> = msg_send_id![
            rep,
            initWithBitmapDataPlanes: planes,
            pixelsWide: width as isize,
            pixelsHigh: height as isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: Bool::YES,
            isPlanar: Bool::NO,
            colorSpaceName: &*color_space,
            bitmapFormat: 2usize,
            bytesPerRow: (width * 4) as isize,
            bitsPerPixel: 32isize
        ];
        let rep = rep?;
        let pixels: *mut u8 = msg_send![&*rep, bitmapData];
        if pixels.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(rgba.as_ptr(), pixels, rgba.len());
        let size = CGSize {
            width: f64::from(width) / scale,
            height: f64::from(height) / scale,
        };
        let image: Allocated<AnyObject> = msg_send_id![class!(NSImage), alloc];
        let image: Retained<AnyObject> = msg_send_id![image, initWithSize: size];
        let _: () = msg_send![&*image, addRepresentation: &*rep];
        Some(image)
    }
}

unsafe fn pasteboard_item(entries: &[(&str, PasteboardValue)]) -> Retained<AnyObject> {
    unsafe {
        let item: Retained<AnyObject> = msg_send_id![class!(NSPasteboardItem), new];
        for (kind, value) in entries {
            let kind = ns_string(kind);
            let _: Bool = match value {
                PasteboardValue::String(text) => {
                    msg_send![&*item, setString: &*ns_string(text), forType: &*kind]
                }
                PasteboardValue::Data(bytes) => {
                    msg_send![&*item, setData: &*ns_data(bytes), forType: &*kind]
                }
            };
        }
        item
    }
}

enum PasteboardValue {
    String(String),
    Data(Vec<u8>),
}

fn png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

/// Begins dragging `outgoing` out of the window's view; `shared.finished` and a wake follow
/// when it ends.
pub(super) fn start(
    window: &winit::window::Window,
    shared: &SharedDrag,
    wake: CommandProxy,
    outgoing: Outgoing,
) -> Result<(), String> {
    let view = ns_view(window)?;
    autoreleasepool(|_| unsafe { begin(&*view, shared, wake, outgoing) })
}

unsafe fn begin(
    view: &AnyObject,
    shared: &SharedDrag,
    wake: CommandProxy,
    outgoing: Outgoing,
) -> Result<(), String> {
    unsafe {
        let data = &outgoing.data;
        let mut first = vec![];
        let text = data
            .text
            .clone()
            .or_else(|| (!data.urls.is_empty()).then(|| data.urls.join("\n")));
        if let Some(text) = text {
            first.push((TYPE_STRING, PasteboardValue::String(text)));
        }
        if let Some(url) = data.urls.first() {
            first.push((TYPE_URL, PasteboardValue::String(url.clone())));
        }
        if let Some((width, height, rgba)) = &outgoing.image
            && let Some(bytes) = png(*width, *height, rgba)
        {
            first.push((TYPE_PNG, PasteboardValue::Data(bytes)));
        }
        let file_urls: Vec<String> = data
            .paths
            .iter()
            .filter_map(|path| {
                let url: *mut AnyObject =
                    msg_send![class!(NSURL), fileURLWithPath: &*ns_string(path)];
                (!url.is_null())
                    .then(|| rust_string(msg_send![url, absoluteString]))
                    .flatten()
            })
            .collect();
        let mut items: Vec<Vec<(&str, PasteboardValue)>> = vec![];
        let mut files = file_urls.into_iter();
        if first.is_empty()
            && let Some(url) = files.next()
        {
            first.push((TYPE_FILE_URL, PasteboardValue::String(url)));
        }
        if !first.is_empty() {
            items.push(first);
        }
        items.extend(files.map(|url| vec![(TYPE_FILE_URL, PasteboardValue::String(url))]));
        if items.is_empty() {
            return Err("nothing to drag: no text, URLs, files or image".into());
        }
        let flipped: Bool = msg_send![view, isFlipped];
        let bounds: CGRect = msg_send![view, bounds];
        let (picture, frame) = match &outgoing.drag_image {
            Some(DragImage {
                width,
                height,
                rgba,
                offset,
                scale,
            }) => {
                let size = CGSize {
                    width: f64::from(*width) / scale,
                    height: f64::from(*height) / scale,
                };
                let left = outgoing.pointer.0 - f64::from(offset.0) / scale;
                let top = outgoing.pointer.1 - f64::from(offset.1) / scale;
                let y = if flipped.as_bool() {
                    top
                } else {
                    bounds.size.height - top - size.height
                };
                (
                    ns_image(*width, *height, rgba, *scale),
                    CGRect {
                        origin: CGPoint { x: left, y },
                        size,
                    },
                )
            }
            None => {
                let y = if flipped.as_bool() {
                    outgoing.pointer.1
                } else {
                    bounds.size.height - outgoing.pointer.1
                };
                (
                    None,
                    CGRect {
                        origin: CGPoint {
                            x: outgoing.pointer.0,
                            y,
                        },
                        size: CGSize {
                            width: 1.0,
                            height: 1.0,
                        },
                    },
                )
            }
        };
        let mut dragging_items = vec![];
        for entries in &items {
            let writer = pasteboard_item(entries);
            let item: Allocated<AnyObject> = msg_send_id![class!(NSDraggingItem), alloc];
            let item: Retained<AnyObject> = msg_send_id![item, initWithPasteboardWriter: &*writer];
            let contents: *mut AnyObject = if dragging_items.is_empty() {
                picture.as_ref().map_or(std::ptr::null_mut(), |image| {
                    Retained::as_ptr(image).cast_mut()
                })
            } else {
                std::ptr::null_mut()
            };
            let _: () = msg_send![&*item, setDraggingFrame: frame, contents: contents];
            dragging_items.push(item);
        }
        let pointers: Vec<*mut AnyObject> = dragging_items
            .iter()
            .map(|item| Retained::as_ptr(item).cast_mut())
            .collect();
        let array = ns_array(&pointers);
        // The press that started the drag, as AppKit wants one: a left-mouse drag at the pointer.
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return Err("the view has no window".into());
        }
        let in_view = CGPoint {
            x: outgoing.pointer.0,
            y: if flipped.as_bool() {
                outgoing.pointer.1
            } else {
                bounds.size.height - outgoing.pointer.1
            },
        };
        let location: CGPoint =
            msg_send![view, convertPoint: in_view, toView: std::ptr::null_mut::<AnyObject>()];
        let number: isize = msg_send![window, windowNumber];
        let process: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
        let uptime: f64 = msg_send![process, systemUptime];
        // NSEventTypeLeftMouseDragged
        let event: *mut AnyObject = msg_send![
            class!(NSEvent),
            mouseEventWithType: 6usize,
            location: location,
            modifierFlags: 0usize,
            timestamp: uptime,
            windowNumber: number,
            context: std::ptr::null_mut::<AnyObject>(),
            eventNumber: 0isize,
            clickCount: 1isize,
            pressure: 1.0f32
        ];
        if event.is_null() {
            return Err("AppKit made no event to drag with".into());
        }
        let source: Retained<AnyObject> = msg_send_id![source_class(), new];
        let key = Retained::as_ptr(&source) as usize;
        SOURCES.with(|sources| {
            sources.borrow_mut().insert(
                key,
                Source {
                    _object: source.clone(),
                    shared: shared.clone(),
                    wake,
                    request_id: outgoing.request_id.clone(),
                    effects: outgoing.effects,
                },
            );
        });
        let session: *mut AnyObject = msg_send![
            view,
            beginDraggingSessionWithItems: &*array,
            event: event,
            source: &*source
        ];
        if session.is_null() {
            SOURCES.with(|sources| sources.borrow_mut().remove(&key));
            return Err("AppKit began no dragging session".into());
        }
        let _: () = msg_send![session, setAnimatesToStartingPositionsOnCancelOrFail: Bool::YES];
        Ok(())
    }
}
