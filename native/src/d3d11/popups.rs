//! Overlays drawn past the window (`Tree::beyond_root`). Each shows in two windows owned by the
//! window, neither of which ever activates (`WS_EX_NOACTIVATE`: the window keeps the keyboard):
//! - a see-through one drawing the overlay through a DirectComposition swap chain the window's
//!   renderer draws its commands into; layered and `WS_EX_TRANSPARENT`, so it never takes the
//!   pointer, whatever it shows (a shadow, the room an animation moves in);
//! - over it, an input window that draws nothing (no redirection surface, no composition
//!   target) and is shaped (`SetWindowRgn`) to where the tree hit-tests the overlay
//!   (`Tree::beyond_root_region`). Off that region presses reach whatever is below, of any
//!   process, as they would through the overlay in the window; on it the input window hands its
//!   mouse input (touch and pen come promoted to mouse) to the window at the same point of the
//!   root, so focus, keys, IME, hit testing and outside dismissal stay the window's.
//!
//! No timer runs: what takes the pointer is the region the system tests.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D11::{
    ID3D11DepthStencilView, ID3D11Device, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2,
    IDXGISwapChain1,
};
use windows::core::Interface;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, ScreenToClient, SetWindowRgn,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDPREV, GWLP_USERDATA,
    GetClientRect, GetCursorPos, GetWindow, GetWindowLongPtrW, HTCLIENT, LWA_ALPHA, MA_NOACTIVATE,
    PostMessageW, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE,
    WM_NCDESTROY, WM_POINTERDOWN, WM_POINTERUP, WM_POINTERUPDATE, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SETCURSOR, WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::{HashMap, create_depth_target, win_error};

/// `WM_MOUSELEAVE`, `TrackMouseEvent` and its arguments (Win32_UI_Input_KeyboardAndMouse, a
/// feature the crate does not otherwise need).
const WM_MOUSELEAVE: u32 = 0x02A3;
const TME_LEAVE: u32 = 0x0000_0002;
#[repr(C)]
struct TrackMouseEventArgs {
    size: u32,
    flags: u32,
    track: HWND,
    hover_time: u32,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn TrackMouseEvent(args: *mut TrackMouseEventArgs) -> i32;
}

/// Per input window, owned by it (its `GWLP_USERDATA`) and freed with it.
struct Host {
    owner: HWND,
    /// The popup's rectangle and where it takes the pointer, in the owner's client device
    /// pixels.
    rect: Cell<[i32; 4]>,
    region: RefCell<Vec<[i32; 4]>>,
    /// Where the popup was put on screen last (left, top, width, height).
    placed: Cell<Option<[i32; 4]>>,
    /// The region given to the system last, in the popup's own pixels.
    shaped: RefCell<Option<Vec<[i32; 4]>>>,
    tracking: Cell<bool>,
}

impl Host {
    /// Whether a screen point lies where the popup takes the pointer.
    fn over_region(&self, screen: POINT) -> bool {
        let mut point = screen;
        if unsafe { ScreenToClient(self.owner, &mut point) } == 0 {
            return false;
        }
        self.region
            .borrow()
            .iter()
            .any(|&[x0, y0, x1, y1]| point.x >= x0 && point.x < x1 && point.y >= y0 && point.y < y1)
    }
}

thread_local! {
    /// The input windows of this (the UI) thread.
    static POPUPS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

fn host<'a>(hwnd: HWND) -> Option<&'a Host> {
    let data = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Host;
    (!data.is_null()).then(|| unsafe { &*data })
}

/// Whether the cursor is where a popup of `owner` takes the pointer.
pub(crate) fn cursor_over_popup_of(owner: HWND) -> bool {
    let mut point = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return false;
    }
    POPUPS.with(|popups| {
        popups.borrow().iter().any(|&popup| {
            host(popup).is_some_and(|host| host.owner == owner && host.over_region(point))
        })
    })
}

fn class() -> Result<u16, String> {
    static CLASS: OnceLock<u16> = OnceLock::new();
    let atom = *CLASS.get_or_init(|| {
        let name: Vec<u16> = "TarvePopup\0".encode_utf16().collect();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
            lpszClassName: name.as_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { RegisterClassExW(&class) }
    });
    if atom == 0 {
        return Err("RegisterClassExW(\"TarvePopup\") failed".into());
    }
    Ok(atom)
}

fn point_of(lparam: LPARAM) -> POINT {
    POINT {
        x: i32::from((lparam & 0xffff) as u16 as i16),
        y: i32::from(((lparam >> 16) & 0xffff) as u16 as i16),
    }
}

fn lparam_of(point: POINT) -> LPARAM {
    ((u32::from(point.y as u16) << 16) | u32::from(point.x as u16)) as i32 as LPARAM
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = lparam as *const CREATESTRUCTW;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*create).lpCreateParams as isize) };
    }
    if message == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    // The see-through window has no state: it never takes the pointer.
    let Some(host) = host(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    let owner = host.owner;
    match message {
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
        | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
            if message == WM_MOUSEMOVE && !host.tracking.replace(true) {
                let mut args = TrackMouseEventArgs {
                    size: size_of::<TrackMouseEventArgs>() as u32,
                    flags: TME_LEAVE,
                    track: hwnd,
                    hover_time: 0,
                };
                unsafe { TrackMouseEvent(&mut args) };
            }
            // The same point of the root: the popup's client point in the owner's client.
            let mut point = point_of(lparam);
            unsafe {
                ClientToScreen(hwnd, &mut point);
                ScreenToClient(owner, &mut point);
                return SendMessageW(owner, message, wparam, lparam_of(point));
            }
        }
        // Screen coordinates: the same for the owner. A touch or pen reads its pointer's frames
        // there, as a touch on the owner itself (and then sends no mouse messages).
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => {
            return unsafe { SendMessageW(owner, message, wparam, lparam) };
        }
        // The owner's cursor, as over its own client area.
        WM_SETCURSOR => {
            let lparam = (lparam & !0xffff) | HTCLIENT as LPARAM;
            unsafe { SendMessageW(owner, WM_SETCURSOR, owner as WPARAM, lparam) };
            return 1;
        }
        WM_MOUSELEAVE => {
            host.tracking.set(false);
            // Off to the owner (it gets the moves itself), onto another of its popups (it hands
            // them on), or elsewhere: then the owner hears the pointer left.
            let mut point = POINT { x: 0, y: 0 };
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let over_owner = unsafe {
                GetCursorPos(&mut point) != 0
                    && ScreenToClient(owner, &mut point) != 0
                    && GetClientRect(owner, &mut rect) != 0
            } && point.x >= rect.left
                && point.x < rect.right
                && point.y >= rect.top
                && point.y < rect.bottom;
            if !over_owner && !cursor_over_popup_of(owner) {
                unsafe { PostMessageW(owner, WM_MOUSELEAVE, 0, 0) };
            }
            return 0;
        }
        WM_NCDESTROY => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            POPUPS.with(|popups| popups.borrow_mut().retain(|&popup| popup != hwnd));
            drop(Box::from_raw(host as *const Host as *mut Host));
        },
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn create(owner: HWND, ex_style: u32, state: *const Host) -> Result<HWND, String> {
    let class = class()?;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | ex_style,
            class as usize as *const u16,
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            owner,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            state.cast(),
        )
    };
    if hwnd.is_null() {
        return Err(format!("popup window: {}", std::io::Error::last_os_error()));
    }
    Ok(hwnd)
}

/// The Win32 side of a popup: its two windows, where they are and where it takes the pointer.
pub(crate) struct PopupWindow {
    visual: HWND,
    input: HWND,
}

impl PopupWindow {
    pub(crate) fn new(owner: HWND) -> Result<Self, String> {
        // Layered at full opacity (shown as composed) and transparent to the pointer.
        let visual = create(owner, WS_EX_LAYERED | WS_EX_TRANSPARENT, std::ptr::null())?;
        unsafe { SetLayeredWindowAttributes(visual, 0, 255, LWA_ALPHA) };
        let state = Box::into_raw(Box::new(Host {
            owner,
            rect: Cell::new([0; 4]),
            region: RefCell::new(Vec::new()),
            placed: Cell::new(None),
            shaped: RefCell::new(None),
            tracking: Cell::new(false),
        }));
        let input = match create(owner, 0, state) {
            Ok(input) => input,
            Err(error) => {
                drop(unsafe { Box::from_raw(state) });
                unsafe { DestroyWindow(visual) };
                return Err(error);
            }
        };
        POPUPS.with(|popups| popups.borrow_mut().push(input));
        Ok(Self { visual, input })
    }

    /// The window that takes the pointer.
    #[cfg(test)]
    pub(crate) fn hwnd(&self) -> HWND {
        self.input
    }

    /// The window that shows the overlay.
    pub(crate) fn visual(&self) -> HWND {
        self.visual
    }

    fn host(&self) -> &Host {
        host(self.input).expect("an input window keeps its state until destroyed")
    }

    /// Puts the popup over `rect` taking the pointer over `region` (the owner's client device
    /// pixels), shown; an empty `rect` hides it.
    pub(crate) fn place(&self, rect: [i32; 4], region: Vec<[i32; 4]>) {
        let host = self.host();
        host.rect.set(rect);
        *host.region.borrow_mut() = region;
        if rect[2] <= rect[0] || rect[3] <= rect[1] {
            if host.placed.take().is_some() {
                unsafe {
                    ShowWindow(self.input, SW_HIDE);
                    ShowWindow(self.visual, SW_HIDE);
                }
            }
            return;
        }
        self.follow();
        self.shape();
    }

    /// Shapes the input window to the region, in its own pixels, when that changed.
    fn shape(&self) {
        let host = self.host();
        let [x0, y0, x1, y1] = host.rect.get();
        let local: Vec<[i32; 4]> = host
            .region
            .borrow()
            .iter()
            .map(|r| {
                [
                    r[0].max(x0) - x0,
                    r[1].max(y0) - y0,
                    r[2].min(x1) - x0,
                    r[3].min(y1) - y0,
                ]
            })
            .filter(|r| r[0] < r[2] && r[1] < r[3])
            .collect();
        if host.shaped.borrow().as_ref() == Some(&local) {
            return;
        }
        unsafe {
            let shape = CreateRectRgn(0, 0, 0, 0);
            for r in &local {
                let part = CreateRectRgn(r[0], r[1], r[2], r[3]);
                CombineRgn(shape, shape, part, RGN_OR);
                DeleteObject(part);
            }
            // The system owns the region from here.
            SetWindowRgn(self.input, shape, 1);
        }
        *host.shaped.borrow_mut() = Some(local);
    }

    /// Moves the popup with its owner (a window move): the same place in the owner's client.
    pub(crate) fn follow(&self) {
        let host = self.host();
        let [x0, y0, x1, y1] = host.rect.get();
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let mut origin = POINT { x: x0, y: y0 };
        if unsafe { ClientToScreen(host.owner, &mut origin) } == 0 {
            return;
        }
        let placed = [origin.x, origin.y, x1 - x0, y1 - y0];
        if host.placed.replace(Some(placed)) == Some(placed) {
            return;
        }
        for hwnd in [self.visual, self.input] {
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    placed[0],
                    placed[1],
                    placed[2],
                    placed[3],
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                );
            }
        }
    }

    /// Where the popup is on screen (left, top, right, bottom), for tests.
    #[cfg(test)]
    pub(crate) fn screen_rect(&self) -> [i32; 4] {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe { GetWindowRect(self.input, &mut rect) };
        [rect.left, rect.top, rect.right, rect.bottom]
    }
}

impl Drop for PopupWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.input);
            DestroyWindow(self.visual);
        }
    }
}

/// Stacks popups as `popups` lists them, bottom to top (the tree's `portal_order`), right above
/// their owner: each one's input window over its see-through one, both under the popup above,
/// the topmost under whatever covers the owner (another app's window stays over them).
pub(crate) fn stack(popups: &[&PopupWindow]) {
    let Some(first) = popups.first() else {
        return;
    };
    let ours: Vec<HWND> = popups
        .iter()
        .flat_map(|popup| [popup.input, popup.visual])
        .collect();
    let mut above = unsafe { GetWindow(first.host().owner, GW_HWNDPREV) };
    while !above.is_null() && ours.contains(&above) {
        above = unsafe { GetWindow(above, GW_HWNDPREV) };
    }
    for popup in popups.iter().rev() {
        for hwnd in [popup.input, popup.visual] {
            unsafe {
                // Under `above` (`HWND_TOP`, null, when nothing covers the owner). The owner
                // stays where it is.
                SetWindowPos(
                    hwnd,
                    above,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
            above = hwnd;
        }
    }
}

/// A popup's swap chain and what the renderer draws into it.
pub(super) struct PopupSurface {
    swap_chain: IDXGISwapChain1,
    /// The back buffer's views; `None` only while the buffers are resized.
    pub(super) view: Option<ID3D11RenderTargetView>,
    pub(super) depth: Option<ID3D11DepthStencilView>,
    /// The buffers' size: at least the popup's, grown and never shrunk while it shows (an
    /// opening animation grows it frame by frame); the window clips what lies past it.
    pub(super) size: (u32, u32),
    /// The popup's top-left corner in the owner's client device pixels.
    pub(super) origin: (i32, i32),
    /// The frame's commands the popup shows; empty while it shows nothing.
    pub(super) commands: Range<usize>,
    /// What it last showed (`D3d11Graphics::popup_signature`): the same is not drawn again.
    pub(super) drawn: Cell<Option<u64>>,
    _visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    /// Last: its composition target goes before the window.
    pub(super) window: PopupWindow,
}

impl PopupSurface {
    pub(super) fn present(&self) -> Result<(), String> {
        unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) }
            .ok()
            .map_err(win_error)
    }
}

/// The popups a window shows, on one composition device made with the first of them.
pub(super) struct Popups {
    device: IDCompositionDevice,
    pub(super) shown: HashMap<String, PopupSurface>,
    /// The overlays bottom to top as their windows were last stacked.
    stacked: Vec<String>,
}

fn targets(
    device: &ID3D11Device,
    swap_chain: &IDXGISwapChain1,
    size: (u32, u32),
) -> Result<(ID3D11RenderTargetView, ID3D11DepthStencilView), String> {
    let back: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0) }.map_err(win_error)?;
    let mut view = None;
    unsafe { device.CreateRenderTargetView(&back, None, Some(&mut view)) }.map_err(win_error)?;
    let (_, depth) = create_depth_target(
        device,
        size.0,
        size.1,
        DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
    )?;
    Ok((
        view.ok_or("popup render-target view was not created")?,
        depth,
    ))
}

impl Popups {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self, String> {
        let dxgi: IDXGIDevice = device.cast().map_err(win_error)?;
        let device = unsafe { DCompositionCreateDevice::<_, IDCompositionDevice>(&dxgi) }
            .map_err(win_error)?;
        Ok(Self {
            device,
            shown: HashMap::default(),
            stacked: Vec::new(),
        })
    }

    /// A popup window owned by `owner` for overlay `id`, its swap chain `size` large.
    pub(super) fn open(
        &mut self,
        device: &ID3D11Device,
        factory: &IDXGIFactory2,
        owner: HWND,
        id: &str,
        size: (u32, u32),
    ) -> Result<(), String> {
        let window = PopupWindow::new(owner)?;
        let size = (size.0.max(1), size.1.max(1));
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0,
            Height: size.1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap_chain = unsafe { factory.CreateSwapChainForComposition(device, &desc, None) }
            .map_err(|error| format!("popup swap chain: {}", win_error(error)))?;
        let (view, depth) = targets(device, &swap_chain, size)?;
        let (visual, target) = unsafe {
            let visual = self.device.CreateVisual().map_err(win_error)?;
            visual.SetContent(&swap_chain).map_err(win_error)?;
            let target = self
                .device
                .CreateTargetForHwnd(windows::Win32::Foundation::HWND(window.visual()), true)
                .map_err(win_error)?;
            target.SetRoot(&visual).map_err(win_error)?;
            (visual, target)
        };
        self.shown.insert(
            id.to_string(),
            PopupSurface {
                swap_chain,
                view: Some(view),
                depth: Some(depth),
                size,
                origin: (0, 0),
                commands: 0..0,
                drawn: Cell::new(None),
                _visual: visual,
                _target: target,
                window,
            },
        );
        Ok(())
    }

    /// Grows popup `id`'s buffers to hold `size`.
    pub(super) fn fit(
        &mut self,
        device: &ID3D11Device,
        id: &str,
        size: (u32, u32),
    ) -> Result<(), String> {
        let Some(popup) = self.shown.get_mut(id) else {
            return Ok(());
        };
        let grown = (popup.size.0.max(size.0), popup.size.1.max(size.1));
        if grown == popup.size {
            return Ok(());
        }
        // The views hold the buffers: released before the resize, made again after it.
        popup.view = None;
        popup.depth = None;
        unsafe {
            popup.swap_chain.ResizeBuffers(
                2,
                grown.0,
                grown.1,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }
        .map_err(win_error)?;
        let (view, depth) = targets(device, &popup.swap_chain, grown)?;
        popup.view = Some(view);
        popup.depth = Some(depth);
        popup.size = grown;
        Ok(())
    }

    /// Stacks the popups as `order` lists their overlays (bottom to top), when that changed.
    pub(super) fn stack(&mut self, order: Vec<String>) {
        if order == self.stacked {
            return;
        }
        let windows: Vec<&PopupWindow> = order
            .iter()
            .filter_map(|id| self.shown.get(id).map(|popup| &popup.window))
            .collect();
        stack(&windows);
        self.stacked = order;
    }

    pub(super) fn commit(&self) -> Result<(), String> {
        unsafe { self.device.Commit() }.map_err(win_error)
    }

    /// Moves every popup with its owner.
    pub(super) fn follow(&self) {
        for popup in self.shown.values() {
            popup.window.follow();
        }
    }
}
