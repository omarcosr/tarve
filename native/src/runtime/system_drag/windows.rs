//! Windows: OLE drag and drop. The window's drop target (in place of winit's, which reads files
//! only) reads text (`CF_UNICODETEXT`), URLs (`UniformResourceLocatorW`, `text/x-moz-url`), files
//! (`CF_HDROP`) and images (`PNG`, `CF_DIBV5`, `CF_DIB`), and shows the drag image of a source that
//! has one (`IDropTargetHelper`). Dragging out puts the same formats in a shell data object, with
//! the drag image (`IDragSourceHelper`), and runs `DoDragDrop` from a message window of our own:
//! winit's callback is not running then, so its windows keep handling input and drawing through
//! the system's drag loop, and a timer stands in for the wake-ups winit's loop would give.
use super::{DragImage, Dropped, Hover, Outgoing, SharedDrag};
use crate::protocol::{Command, DragData};
use crate::runtime::CommandProxy;
use crate::tree::system_drag::{DragKinds, DropEffect, DropEffects};
use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{
    COLORREF, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, GlobalFree,
    HGLOBAL, HWND, POINT, POINTL, S_OK, SIZE,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
    ScreenToClient,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM,
    STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_NONE, DoDragDrop,
    IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{
    CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT, CLSID_DragDropHelper,
    DragQueryFileW, HDROP, IDragSourceHelper, IDropTargetHelper, SHCreateDataObject, SHDRAGIMAGE,
};
use windows::core::{BOOL, HRESULT, PCWSTR, Ref, implement, w};
use windows_sys::Win32::Foundation::HWND as RawHwnd;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

/// Posted to the drag host to run a drag out.
const WM_START_DRAG: u32 = wm::WM_APP + 0x0D0D;
/// The drag host's timer while `DoDragDrop` runs: a wake-up per frame.
const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 15;

thread_local! {
    /// The message window `DoDragDrop` runs from, made on the first drag out.
    static HOST: Cell<RawHwnd> = const { Cell::new(std::ptr::null_mut()) };
    /// The drag out `WM_START_DRAG` runs.
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
    /// `DoDragDrop` runs, and what its frame timer wakes.
    static MODAL: RefCell<Option<CommandProxy>> = const { RefCell::new(None) };
    /// Registered clipboard formats: PNG, UniformResourceLocatorW, text/x-moz-url.
    static FORMATS: Cell<[u16; 3]> = const { Cell::new([0; 3]) };
}

struct Pending {
    shared: SharedDrag,
    wake: CommandProxy,
    outgoing: Outgoing,
}

pub(super) fn in_modal_loop() -> bool {
    MODAL.with(|modal| modal.borrow().is_some())
}

/// The formats Windows registers by name: PNG, `UniformResourceLocatorW` and `text/x-moz-url`.
fn formats() -> [u16; 3] {
    FORMATS.with(|formats| {
        if formats.get()[0] == 0 {
            let register = |name: PCWSTR| unsafe { RegisterClipboardFormatW(name) } as u16;
            formats.set([
                register(w!("PNG")),
                register(w!("UniformResourceLocatorW")),
                register(w!("text/x-moz-url")),
            ]);
        }
        formats.get()
    })
}

fn format_etc(format: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn offers(data: &IDataObject, format: u16) -> bool {
    format != 0 && unsafe { data.QueryGetData(&format_etc(format)) } == S_OK
}

/// The bytes `data` holds in `format`, as global memory.
fn read_global(data: &IDataObject, format: u16) -> Option<Vec<u8>> {
    if format == 0 {
        return None;
    }
    let mut medium = unsafe { data.GetData(&format_etc(format)) }.ok()?;
    let bytes = (medium.tymed == TYMED_HGLOBAL.0 as u32)
        .then(|| global_bytes(unsafe { medium.u.hGlobal }))
        .flatten();
    unsafe { ReleaseStgMedium(&mut medium) };
    bytes
}

fn global_bytes(global: HGLOBAL) -> Option<Vec<u8>> {
    unsafe {
        let size = GlobalSize(global);
        let pointer = GlobalLock(global);
        if pointer.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(global);
        Some(bytes)
    }
}

/// UTF-16 text up to its first NUL.
fn utf16_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn read_paths(data: &IDataObject) -> Vec<String> {
    let Ok(mut medium) = (unsafe { data.GetData(&format_etc(CF_HDROP.0)) }) else {
        return vec![];
    };
    let mut paths = vec![];
    if medium.tymed == TYMED_HGLOBAL.0 as u32 {
        let drop = HDROP(unsafe { medium.u.hGlobal }.0);
        let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
        for index in 0..count {
            let length = unsafe { DragQueryFileW(drop, index, None) } as usize;
            let mut path = vec![0u16; length + 1];
            let written = unsafe { DragQueryFileW(drop, index, Some(&mut path)) } as usize;
            paths.push(String::from_utf16_lossy(&path[..written.min(length)]));
        }
    }
    unsafe { ReleaseStgMedium(&mut medium) };
    paths
}

fn read_urls(data: &IDataObject) -> Vec<String> {
    let [_, url, moz_url] = formats();
    if let Some(bytes) = read_global(data, url) {
        let url = utf16_text(&bytes);
        if !url.is_empty() {
            return vec![url];
        }
    }
    // Firefox: "url\ntitle" pairs.
    read_global(data, moz_url)
        .map(|bytes| {
            utf16_text(&bytes)
                .lines()
                .step_by(2)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// A dropped image as straight RGBA: a PNG, else a device-independent bitmap.
fn read_image(data: &IDataObject) -> Option<(u32, u32, Vec<u8>)> {
    let [png, ..] = formats();
    let decoded = if let Some(bytes) = read_global(data, png) {
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?
    } else {
        let bytes = read_global(data, CF_DIBV5.0).or_else(|| read_global(data, CF_DIB.0))?;
        let decoder =
            image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(bytes))
                .ok()?;
        image::DynamicImage::from_decoder(decoder).ok()?
    };
    let rgba = decoded.into_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

fn kinds_of(data: &IDataObject) -> DragKinds {
    let [png, url, moz_url] = formats();
    DragKinds {
        text: offers(data, CF_UNICODETEXT.0),
        urls: offers(data, url) || offers(data, moz_url),
        files: offers(data, CF_HDROP.0),
        image: offers(data, png) || offers(data, CF_DIBV5.0) || offers(data, CF_DIB.0),
    }
}

/// Everything a drop carries.
fn read_drop(data: &IDataObject) -> (DragData, Option<(u32, u32, Vec<u8>)>) {
    let text = read_global(data, CF_UNICODETEXT.0).map(|bytes| utf16_text(&bytes));
    let data_read = DragData {
        text,
        urls: read_urls(data),
        paths: read_paths(data),
        image: None,
    };
    (data_read, read_image(data))
}

fn effects_of(effect: DROPEFFECT) -> DropEffects {
    // OLE's copy, move and link bits are `DropEffect::bit`'s.
    (effect.0 & u32::from(crate::tree::system_drag::ALL_EFFECTS)) as DropEffects
}

fn ole_effect(effect: DropEffect) -> DROPEFFECT {
    DROPEFFECT(u32::from(effect.bit()))
}

/// The window's drop target.
#[implement(IDropTarget)]
struct DropTarget {
    hwnd: HWND,
    shared: SharedDrag,
    wake: CommandProxy,
    /// Draws the source's drag image over the window, made on the first drag in.
    helper: RefCell<Option<IDropTargetHelper>>,
    kinds: Cell<DragKinds>,
    effects: Cell<DropEffects>,
    paths: RefCell<Vec<String>>,
}

impl DropTarget {
    /// A screen point in the window's logical px.
    fn point(&self, point: &POINTL) -> (f64, f64) {
        let mut client = POINT {
            x: point.x,
            y: point.y,
        };
        let _ = unsafe { ScreenToClient(self.hwnd, &mut client) };
        let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd.0 as RawHwnd) };
        let scale = if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 };
        (f64::from(client.x) / scale, f64::from(client.y) / scale)
    }

    fn hover(&self, point: &POINTL) {
        let mut state = self.shared.borrow_mut();
        state.hover = Some(Hover {
            point: self.point(point),
            kinds: self.kinds.get(),
            effects: self.effects.get(),
            paths: self.paths.borrow().clone(),
        });
        state.changed = true;
        drop(state);
        self.wake.send(Command::DragWake);
    }

    /// The effect the window last worked out, as far as the source allows it.
    fn effect(&self) -> DROPEFFECT {
        let effect = self.shared.borrow().effect;
        if effect.bit() & self.effects.get() != 0 {
            ole_effect(effect)
        } else {
            DROPEFFECT_NONE
        }
    }

    fn helper(&self) -> Option<IDropTargetHelper> {
        let mut helper = self.helper.borrow_mut();
        if helper.is_none() {
            *helper =
                unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
        }
        helper.clone()
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let data = data.ok()?;
        let allowed = if effect.is_null() {
            DROPEFFECT_NONE
        } else {
            unsafe { *effect }
        };
        let kinds = kinds_of(data);
        self.kinds.set(kinds);
        self.effects.set(effects_of(allowed));
        *self.paths.borrow_mut() = if kinds.files {
            read_paths(data)
        } else {
            vec![]
        };
        self.shared.borrow_mut().left = false;
        self.hover(point);
        let answer = self.effect();
        if !effect.is_null() {
            unsafe { *effect = answer };
        }
        if let Some(helper) = self.helper() {
            let screen = POINT {
                x: point.x,
                y: point.y,
            };
            let _ = unsafe { helper.DragEnter(self.hwnd, data, &screen, answer) };
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if !effect.is_null() {
            self.effects.set(effects_of(unsafe { *effect }));
        }
        self.hover(point);
        let answer = self.effect();
        if !effect.is_null() {
            unsafe { *effect = answer };
        }
        if let Some(helper) = self.helper.borrow().as_ref() {
            let screen = POINT {
                x: point.x,
                y: point.y,
            };
            let _ = unsafe { helper.DragOver(&screen, answer) };
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        let mut state = self.shared.borrow_mut();
        state.hover = None;
        state.left = true;
        state.changed = true;
        drop(state);
        self.wake.send(Command::DragWake);
        if let Some(helper) = self.helper.borrow().as_ref() {
            let _ = unsafe { helper.DragLeave() };
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let data = data.ok()?;
        if !effect.is_null() {
            self.effects.set(effects_of(unsafe { *effect }));
        }
        let answer = self.effect();
        let (dropped, image) = read_drop(data);
        let mut state = self.shared.borrow_mut();
        state.hover = None;
        state.dropped = Some(Dropped {
            point: self.point(point),
            data: dropped,
            effects: self.effects.get(),
            image,
        });
        state.changed = true;
        drop(state);
        self.wake.send(Command::DragWake);
        if !effect.is_null() {
            unsafe { *effect = answer };
        }
        if let Some(helper) = self.helper.borrow().as_ref() {
            let screen = POINT {
                x: point.x,
                y: point.y,
            };
            let _ = unsafe { helper.Drop(data, &screen, answer) };
        }
        Ok(())
    }
}

/// Makes the window's drop target ours, in place of winit's.
pub(super) fn attach(
    window: &winit::window::Window,
    shared: &SharedDrag,
    wake: CommandProxy,
) -> Result<(), String> {
    let hwnd = crate::runtime::os_window::activation_hwnd(window)
        .ok_or("the window has no Win32 handle")?;
    let hwnd = HWND(hwnd);
    let target: IDropTarget = DropTarget {
        hwnd,
        shared: shared.clone(),
        wake,
        helper: RefCell::new(None),
        kinds: Cell::new(DragKinds::default()),
        effects: Cell::new(0),
        paths: RefCell::new(vec![]),
    }
    .into();
    unsafe {
        // winit registered its own (files only); none is fine too.
        let _ = RevokeDragDrop(hwnd);
        RegisterDragDrop(hwnd, &target).map_err(|error| error.message())
    }
}

/// The drag source: the drag goes on while the button that started it is held.
#[implement(IDropSource)]
struct DropSource {
    button: MODIFIERKEYS_FLAGS,
}

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & self.button.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// UTF-16 with a NUL, as bytes.
fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// `paths` as a `DROPFILES` block: its 20-byte header, then the paths, each NUL-ended, and a NUL.
fn drop_files(paths: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&20u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    for path in paths {
        bytes.extend(utf16_bytes(path));
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// A bottom-up 32-bit `BITMAPINFOHEADER` bitmap of straight RGBA rows.
fn dib(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(40 + rgba.len());
    for value in [40u32, width, height] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&BI_RGB.0.to_le_bytes());
    bytes.extend_from_slice(&(width * height * 4).to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    let row = width as usize * 4;
    for line in rgba.chunks_exact(row).rev() {
        for pixel in line.as_chunks::<4>().0 {
            bytes.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    bytes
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

/// Hands `bytes` to `object` in `format`, as global memory it then owns.
fn put(object: &IDataObject, format: u16, bytes: &[u8]) -> windows::core::Result<()> {
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let pointer = GlobalLock(global);
        if pointer.is_null() {
            let _ = GlobalFree(Some(global));
            return Err(windows::core::Error::from_thread());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(global);
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: global },
            pUnkForRelease: ManuallyDrop::new(None),
        };
        object
            .SetData(&format_etc(format), &medium, true)
            .inspect_err(|_| {
                let _ = GlobalFree(Some(global));
            })
    }
}

/// A shell data object holding what `outgoing` drags: text (the URLs, one a line, when there is
/// none), the first URL, the files and the image.
fn data_object(outgoing: &Outgoing) -> windows::core::Result<IDataObject> {
    let object: IDataObject = unsafe { SHCreateDataObject(None, None, None::<&IDataObject>)? };
    let [png_format, url_format, _] = formats();
    let data = &outgoing.data;
    let text = data
        .text
        .clone()
        .or_else(|| (!data.urls.is_empty()).then(|| data.urls.join("\r\n")));
    if let Some(text) = text {
        put(&object, CF_UNICODETEXT.0, &utf16_bytes(&text))?;
    }
    if let Some(url) = data.urls.first() {
        put(&object, url_format, &utf16_bytes(url))?;
    }
    if !data.paths.is_empty() {
        put(&object, CF_HDROP.0, &drop_files(&data.paths))?;
    }
    if let Some((width, height, rgba)) = &outgoing.image {
        if let Some(bytes) = png(*width, *height, rgba) {
            put(&object, png_format, &bytes)?;
        }
        put(&object, CF_DIB.0, &dib(*width, *height, rgba))?;
    }
    Ok(object)
}

/// Gives `object` the picture shown under the pointer (premultiplied BGRA, top-down).
fn set_drag_image(object: &IDataObject, image: &DragImage) -> windows::core::Result<()> {
    let helper: IDragSourceHelper =
        unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)? };
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: image.width as i32,
            biHeight: -(image.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bitmap = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)? };
    if bits.is_null() {
        let _ = unsafe { DeleteObject(bitmap.into()) };
        return Err(windows::core::Error::from_thread());
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), image.rgba.len()) };
    for (out, pixel) in pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(image.rgba.as_chunks::<4>().0)
    {
        let alpha = u16::from(pixel[3]);
        let premultiply = |channel: u8| ((u16::from(channel) * alpha + 127) / 255) as u8;
        *out = [
            premultiply(pixel[2]),
            premultiply(pixel[1]),
            premultiply(pixel[0]),
            pixel[3],
        ];
    }
    let shape = SHDRAGIMAGE {
        sizeDragImage: SIZE {
            cx: image.width as i32,
            cy: image.height as i32,
        },
        ptOffset: POINT {
            x: image.offset.0,
            y: image.offset.1,
        },
        hbmpDragImage: bitmap,
        // CLR_NONE: no colour key, the alpha says what shows.
        crColorKey: COLORREF(0xFFFF_FFFF),
    };
    unsafe { helper.InitializeFromBitmap(&shape, object) }.inspect_err(|_| {
        // Kept by the helper only when it took it.
        let _ = unsafe { DeleteObject(bitmap.into()) };
    })
}

unsafe extern "system" fn host_proc(
    hwnd: RawHwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match message {
        WM_START_DRAG => {
            if let Some(pending) = PENDING.with(|pending| pending.borrow_mut().take()) {
                run(hwnd, pending);
            }
            0
        }
        wm::WM_TIMER if wparam == FRAME_TIMER => {
            MODAL.with(|modal| {
                if let Some(wake) = modal.borrow().as_ref() {
                    wake.send(Command::DragWake);
                }
            });
            0
        }
        _ => unsafe { wm::DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// The message window drags out run from.
fn host() -> Result<RawHwnd, String> {
    HOST.with(|host| {
        if !host.get().is_null() {
            return Ok(host.get());
        }
        let name: Vec<u16> = "TarveDragHost".encode_utf16().chain([0]).collect();
        let class = name.as_ptr();
        unsafe {
            let instance =
                windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
            let mut window_class: wm::WNDCLASSEXW = std::mem::zeroed();
            window_class.cbSize = size_of::<wm::WNDCLASSEXW>() as u32;
            window_class.lpfnWndProc = Some(host_proc);
            window_class.hInstance = instance;
            window_class.lpszClassName = class;
            // Already registered by another window of the process: that one serves.
            wm::RegisterClassExW(&window_class);
            let hwnd = wm::CreateWindowExW(
                0,
                class,
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                wm::HWND_MESSAGE,
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            host.set(hwnd);
            Ok(hwnd)
        }
    })
}

/// Starts dragging `outgoing` out: `DoDragDrop` runs once the loop dispatches the host's message,
/// outside winit's callback; `shared.finished` and a wake follow when it ends.
pub(super) fn start(
    _window: &winit::window::Window,
    shared: &SharedDrag,
    wake: CommandProxy,
    outgoing: Outgoing,
) -> Result<(), String> {
    if in_modal_loop() || PENDING.with(|pending| pending.borrow().is_some()) {
        return Err("another drag out is in progress".into());
    }
    let host = host()?;
    PENDING.with(|pending| {
        *pending.borrow_mut() = Some(Pending {
            shared: shared.clone(),
            wake,
            outgoing,
        });
    });
    if unsafe { wm::PostMessageW(host, WM_START_DRAG, 0, 0) } == 0 {
        PENDING.with(|pending| pending.borrow_mut().take());
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

fn run(host: RawHwnd, pending: Pending) {
    let Pending {
        shared,
        wake,
        outgoing,
    } = pending;
    let result = drag(host, &wake, &outgoing);
    let mut state = shared.borrow_mut();
    state.finished = Some((outgoing.request_id, result));
    state.changed = true;
    drop(state);
    wake.send(Command::DragWake);
}

fn drag(host: RawHwnd, wake: &CommandProxy, outgoing: &Outgoing) -> Result<DropEffect, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON, VK_RBUTTON};
    // The button that pressed, still held (the release may have come first).
    let button = unsafe {
        if GetKeyState(i32::from(VK_LBUTTON)) < 0 {
            MK_LBUTTON
        } else if GetKeyState(i32::from(VK_RBUTTON)) < 0 {
            MK_RBUTTON
        } else {
            return Ok(DropEffect::None);
        }
    };
    let object = data_object(outgoing).map_err(|error| error.message())?;
    if let Some(image) = &outgoing.drag_image {
        // Without it the system shows its own.
        let _ = set_drag_image(&object, image);
    }
    let source: IDropSource = DropSource { button }.into();
    MODAL.with(|modal| *modal.borrow_mut() = Some(wake.clone()));
    unsafe { wm::SetTimer(host, FRAME_TIMER, FRAME_MS, None) };
    let mut effect = DROPEFFECT_NONE;
    let result = unsafe {
        DoDragDrop(
            &object,
            &source,
            DROPEFFECT(u32::from(outgoing.effects)),
            &mut effect,
        )
    };
    unsafe { wm::KillTimer(host, FRAME_TIMER) };
    MODAL.with(|modal| modal.borrow_mut().take());
    if result == DRAGDROP_S_DROP {
        Ok(dropped_effect(&object, effect))
    } else if result == DRAGDROP_S_CANCEL {
        Ok(DropEffect::None)
    } else {
        Err(result.message())
    }
}

/// What a drop did: the effect its target wrote in the data object, else the one `DoDragDrop`
/// answered. A target that moves files itself (Explorer's optimized move) answers none and
/// writes the move as the logical performed effect.
fn dropped_effect(object: &IDataObject, answered: DROPEFFECT) -> DropEffect {
    let written = |name: PCWSTR| {
        let format = unsafe { RegisterClipboardFormatW(name) } as u16;
        let bytes = read_global(object, format)?;
        Some(effects_of(DROPEFFECT(u32::from_le_bytes(
            *bytes.first_chunk::<4>()?,
        ))))
    };
    let effects = [
        written(CFSTR_LOGICALPERFORMEDDROPEFFECT),
        written(CFSTR_PERFORMEDDROPEFFECT),
    ]
    .into_iter()
    .flatten()
    .chain([effects_of(answered)])
    .find(|effects| *effects != 0)
    .unwrap_or(0);
    DropEffect::first_of(effects)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a drag out puts in its data object is what a drop reads back: text, URLs, files and
    /// an image, in the formats other apps use.
    #[test]
    fn dragged_out_data_reads_back_as_dropped() {
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let rgba: Vec<u8> = (0..2 * 3)
            .flat_map(|index| [index as u8 * 40, 200, 10, 255])
            .collect();
        let outgoing = Outgoing {
            request_id: "r".into(),
            data: DragData {
                text: Some("héllo".into()),
                urls: vec!["https://example.com/a".into()],
                paths: vec![r"C:\one.txt".into(), r"C:\dir\two é.png".into()],
                image: None,
            },
            image: Some((2, 3, rgba.clone())),
            drag_image: None,
            effects: crate::tree::system_drag::ALL_EFFECTS,
            pointer: (0.0, 0.0),
        };
        let object = data_object(&outgoing).expect("data object");
        let kinds = kinds_of(&object);
        assert_eq!(
            kinds,
            DragKinds {
                text: true,
                urls: true,
                files: true,
                image: true
            }
        );
        let (data, image) = read_drop(&object);
        assert_eq!(data.text.as_deref(), Some("héllo"));
        assert_eq!(data.urls, ["https://example.com/a"]);
        assert_eq!(data.paths, [r"C:\one.txt", r"C:\dir\two é.png"]);
        assert_eq!(image, Some((2, 3, rgba)));
    }

    /// URLs dragged without text go out as text too, one a line.
    #[test]
    fn urls_without_text_are_the_text() {
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let outgoing = Outgoing {
            request_id: "r".into(),
            data: DragData {
                urls: vec!["https://a.test/".into(), "https://b.test/".into()],
                ..Default::default()
            },
            image: None,
            drag_image: None,
            effects: crate::tree::system_drag::ALL_EFFECTS,
            pointer: (0.0, 0.0),
        };
        let object = data_object(&outgoing).expect("data object");
        let (data, image) = read_drop(&object);
        assert_eq!(
            data.text.as_deref(),
            Some("https://a.test/\r\nhttps://b.test/")
        );
        assert_eq!(data.urls, ["https://a.test/"]);
        assert!(data.paths.is_empty() && image.is_none());
    }

    /// Explorer moving dragged files itself answers `DoDragDrop` with no effect and writes the
    /// move it made into the data object: the drag out ends as a move.
    #[test]
    fn an_optimized_move_ends_as_the_move_the_target_wrote() {
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let outgoing = Outgoing {
            request_id: "r".into(),
            data: DragData {
                paths: vec![r"C:\one.txt".into()],
                ..Default::default()
            },
            image: None,
            drag_image: None,
            effects: crate::tree::system_drag::ALL_EFFECTS,
            pointer: (0.0, 0.0),
        };
        let object = data_object(&outgoing).expect("data object");
        assert_eq!(
            dropped_effect(&object, DROPEFFECT(1)),
            DropEffect::Copy,
            "what DoDragDrop answers when the target wrote nothing"
        );
        assert_eq!(dropped_effect(&object, DROPEFFECT_NONE), DropEffect::None);
        let format = |name| unsafe { RegisterClipboardFormatW(name) } as u16;
        put(
            &object,
            format(CFSTR_PERFORMEDDROPEFFECT),
            &DROPEFFECT_NONE.0.to_le_bytes(),
        )
        .expect("the target writes the performed effect");
        put(
            &object,
            format(CFSTR_LOGICALPERFORMEDDROPEFFECT),
            &2u32.to_le_bytes(),
        )
        .expect("and the logical one");
        assert_eq!(dropped_effect(&object, DROPEFFECT_NONE), DropEffect::Move);
    }
}
