//! AppBar docking against real Win32 windows: the system shell (`Shell_TrayWnd`) and stand-in
//! shells that take or drop each message, as a foreign `Shell_TrayWnd` would.
use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::UI::Shell::{
    ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, FindWindowW, GetWindowRect, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// A hidden top-level window, unregistered and destroyed when dropped.
struct TestWindow(HWND);

impl TestWindow {
    fn new() -> Self {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                100,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(
            !hwnd.is_null(),
            "CreateWindowExW: {}",
            std::io::Error::last_os_error()
        );
        Self(hwnd)
    }
    fn rect(&self) -> RECT {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetWindowRect(self.0, &mut rect) }, 0);
        rect
    }
    fn registered(&self) -> bool {
        app_bars().iter().any(|bar| bar.hwnd == self.0 as usize)
    }
    /// The messages the stand-in shells got for this window, in order.
    fn messages(&self) -> Vec<u32> {
        SENT.lock()
            .unwrap()
            .iter()
            .filter(|(hwnd, _)| *hwnd == self.0 as usize)
            .map(|(_, message)| *message)
            .collect()
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        release_app_bar(self.0 as usize);
        unsafe { DestroyWindow(self.0) };
    }
}

static SENT: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());

fn record(message: u32, data: *mut APPBARDATA) {
    SENT.lock()
        .unwrap()
        .push((unsafe { (*data).hWnd } as usize, message));
}

/// No shell window takes any message (no `Shell_TrayWnd`).
unsafe extern "system" fn no_shell(message: u32, data: *mut APPBARDATA) -> usize {
    record(message, data);
    0
}

/// Takes the registration but drops the position query, as a `Shell_TrayWnd` that is not the
/// system's would.
unsafe extern "system" fn drops_query(message: u32, data: *mut APPBARDATA) -> usize {
    record(message, data);
    usize::from(message == ABM_NEW || message == ABM_REMOVE)
}

/// Answers everything but the reservation itself.
unsafe extern "system" fn drops_reservation(message: u32, data: *mut APPBARDATA) -> usize {
    record(message, data);
    usize::from(message != ABM_SETPOS)
}

fn monitor(hwnd: HWND) -> MONITORINFO {
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    assert_ne!(unsafe { GetMonitorInfoW(monitor, &mut info) }, 0);
    info
}

/// The work area of `hwnd`'s monitor once `settled` holds for it: Explorer applies some changes a
/// moment after answering (the last one read when it never does).
fn work_area_when(hwnd: HWND, settled: impl Fn(RECT) -> bool) -> RECT {
    for _ in 0..40 {
        let work = monitor(hwnd).rcWork;
        if settled(work) {
            return work;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    monitor(hwnd).rcWork
}

fn same_rect(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

#[test]
fn app_bar_without_a_shell_fails_and_registers_nothing() {
    let window = TestWindow::new();
    let error = set_app_bar(window.0, AppBarEdge::Top, 40, 0, no_shell).unwrap_err();
    assert!(
        error.contains("ABM_NEW") && error.contains("Shell_TrayWnd"),
        "{error}"
    );
    assert!(!window.registered());
    assert_eq!(window.messages(), [ABM_NEW]);
}

#[test]
fn app_bar_whose_position_query_goes_unanswered_fails_and_lets_the_bar_go() {
    let window = TestWindow::new();
    let before = window.rect();
    let error = set_app_bar(window.0, AppBarEdge::Top, 40, 0, drops_query).unwrap_err();
    assert!(
        error.contains("ABM_QUERYPOS") && error.contains("not reserved"),
        "{error}"
    );
    assert!(!window.registered());
    assert_eq!(window.messages(), [ABM_NEW, ABM_QUERYPOS, ABM_REMOVE]);
    // Not moved to the edge as if docked.
    assert!(same_rect(window.rect(), before));
}

#[test]
fn app_bar_whose_reservation_goes_unanswered_fails_and_lets_the_bar_go() {
    let window = TestWindow::new();
    let before = window.rect();
    let error = set_app_bar(window.0, AppBarEdge::Bottom, 40, 0, drops_reservation).unwrap_err();
    assert!(
        error.contains("ABM_SETPOS") && error.contains("not reserved"),
        "{error}"
    );
    assert!(!window.registered());
    assert_eq!(
        window.messages(),
        [ABM_NEW, ABM_QUERYPOS, ABM_SETPOS, ABM_REMOVE]
    );
    assert!(same_rect(window.rect(), before));
}

/// The system shell: docks the window on the top edge and reserves the strip out of the work area.
/// Without a `Shell_TrayWnd` (a session with no Explorer) the call has to say so instead.
#[test]
fn app_bar_with_the_system_shell_docks_and_reserves_the_edge() {
    let _shell = system_shell_lock();
    let tray: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    let shell_running = !unsafe { FindWindowW(tray.as_ptr(), std::ptr::null()) }.is_null();
    // Physical pixels, as the runtime's windows: the shell reserves the rectangle as given, so a
    // DPI-virtualized thread would see a scaled-down strip.
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
    let window = TestWindow::new();
    let result = set_app_bar(window.0, AppBarEdge::Top, 37, 0, system_shell);
    if !shell_running {
        let error = result.unwrap_err();
        assert!(error.contains("ABM_NEW"), "{error}");
        assert!(!window.registered());
        return;
    }
    result.unwrap();
    assert!(window.registered());
    let info = monitor(window.0);
    let rect = window.rect();
    assert_eq!(rect.bottom - rect.top, 37);
    assert_eq!(rect.left, info.rcMonitor.left);
    assert_eq!(rect.right, info.rcMonitor.right);
    let work = work_area_when(window.0, |work| work.top >= rect.bottom);
    assert!(
        work.top >= rect.bottom,
        "work area top {} overlaps the bar ending at {}",
        work.top,
        rect.bottom
    );
    release_app_bar(window.0 as usize);
    assert!(!window.registered());
    assert!(work_area_when(window.0, |work| work.top < rect.bottom).top < rect.bottom);
}

/// Tests that reach the system shell or put a `Shell_TrayWnd` of this process in front of it run
/// one at a time.
fn system_shell_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn explorer_running() -> bool {
    let tray: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    !unsafe { FindWindowW(tray.as_ptr(), std::ptr::null()) }.is_null()
}

/// A `Shell_TrayWnd` of a process other than this one and the shell's: another taskbar
/// replacement on the machine, whose tray can take an AppBar message before this process's own.
fn another_process_tray() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetShellWindow, GetWindowThreadProcessId,
    };
    let owner = |hwnd: HWND| {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
        process
    };
    let shell = owner(unsafe { GetShellWindow() });
    let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    let mut tray = std::ptr::null_mut();
    loop {
        tray =
            unsafe { FindWindowExW(std::ptr::null_mut(), tray, class.as_ptr(), std::ptr::null()) };
        if tray.is_null() {
            return false;
        }
        let process = owner(tray);
        if process != std::process::id() && process != shell {
            return true;
        }
    }
}

fn per_monitor_dpi() {
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
}

/// What the own tray got: the `WM_COPYDATA` payloads (`dwData`, bytes) and the rectangle the shell
/// found in shared memory.
/// A `WM_COPYDATA` payload: `dwData`, the bytes, the rectangle answered in shared memory.
type Copied = (usize, Vec<u8>, Option<RECT>);
static OWN_TRAY: Mutex<Vec<Copied>> = Mutex::new(Vec::new());

/// A `Shell_TrayWnd` of this process in front of Explorer's, as a taskbar replacement hosts: it
/// takes every AppBar message and answers rectangles with `left` 100.
struct OwnTray(HWND);

impl OwnTray {
    fn new() -> Self {
        use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::UI::Shell::{SHLockShared, SHUnlockShared};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DefWindowProcW, RegisterClassW, WM_COPYDATA, WNDCLASSW, WS_EX_TOPMOST,
        };
        unsafe extern "system" fn proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if message != WM_COPYDATA {
                return unsafe { DefWindowProcW(hwnd, message, w, l) };
            }
            let copy = unsafe { &*(l as *const CopyData) };
            // Other programs on the machine reach it too: tray icons (`dwData` 1), 32-bit callers.
            if copy.kind != 0 || copy.size as usize != size_of::<AppBarCommand>() {
                return 0;
            }
            let bytes =
                unsafe { std::slice::from_raw_parts(copy.data.cast::<u8>(), copy.size as usize) }
                    .to_vec();
            let command = unsafe { &*copy.data.cast::<AppBarCommand>() };
            let mut answered = None;
            if command.output != 0 {
                // The memory was handed to this (the tray's) process, as to Explorer.
                let shared = unsafe { SHLockShared(command.output as _, std::process::id()) }
                    .cast::<AppBarData3264>();
                if shared.is_null() {
                    return 0;
                }
                unsafe {
                    (*shared).rc.left = 100;
                    answered = Some((*shared).rc);
                    SHUnlockShared(shared.cast());
                }
            }
            OWN_TRAY.lock().unwrap().push((copy.kind, bytes, answered));
            1
        }
        let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
        let window_class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: std::ptr::null_mut(),
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        // A second test registers it again: the class is already there.
        unsafe { RegisterClassW(&window_class) };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        OWN_TRAY.lock().unwrap().clear();
        Self(hwnd)
    }
    fn take(&self) -> Vec<Copied> {
        std::mem::take(&mut *OWN_TRAY.lock().unwrap())
    }
    /// The messages about `window`: every other AppBar client on the machine (another dock, a
    /// window asking where the taskbar is) reaches this window too while it is first.
    fn took_for(&self, window: &TestWindow) -> Vec<Copied> {
        self.take()
            .into_iter()
            .filter(|(_, bytes, _)| bytes[4..8] == (window.0 as usize as u32).to_le_bytes())
            .collect()
    }
}

impl Drop for OwnTray {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

/// The message built by hand is the one `SHAppBarMessage` sends (all but the shared-memory
/// handle), and the rectangle the shell answers comes back the same way.
#[test]
fn hand_built_message_matches_sh_app_bar_message() {
    let _shell = system_shell_lock();
    if another_process_tray() {
        return;
    }
    let tray = OwnTray::new();
    let tray_class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    assert_eq!(
        unsafe { FindWindowW(tray_class.as_ptr(), std::ptr::null()) },
        tray.0,
        "SHAppBarMessage reaches this process's Shell_TrayWnd first"
    );
    let window = TestWindow::new();
    let fresh = || {
        let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<APPBARDATA>() as u32;
        data.hWnd = window.0;
        data.uCallbackMessage = 0x1234;
        data.uEdge = 3;
        data.rc = RECT {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
        };
        data.lParam = 0x55;
        data
    };
    for message in [ABM_NEW, ABM_QUERYPOS, ABM_SETPOS, ABM_REMOVE] {
        let (mut system, mut by_hand) = (fresh(), fresh());
        assert_eq!(unsafe { SHAppBarMessage(message, &mut system) }, 1);
        let expected = tray.took_for(&window);
        assert_eq!(unsafe { send_to_tray(tray.0, message, &mut by_hand) }, 1);
        let got = tray.took_for(&window);
        assert_eq!((expected.len(), got.len()), (1, 1), "message {message}");
        let ((kind, mut expected, expected_rect), (got_kind, mut got, got_rect)) =
            (expected[0].clone(), got[0].clone());
        assert_eq!((kind, got_kind), (0, 0));
        assert_eq!(expected.len(), 64);
        // The shared-memory handles differ: one each.
        assert_eq!(
            expected[48..56] == [0; 8],
            got[48..56] == [0; 8],
            "message {message}"
        );
        expected[48..56].fill(0);
        got[48..56].fill(0);
        assert_eq!(expected, got, "message {message}");
        assert_eq!(expected_rect.is_some(), got_rect.is_some());
        assert!(same_rect(system.rc, by_hand.rc), "message {message}");
        if expected_rect.is_some() {
            assert_eq!(by_hand.rc.left, 100);
        }
    }
}

/// A `Shell_TrayWnd` of this process (a taskbar replacement) does not stop the bar from reaching
/// Explorer's: the strip is reserved, and the window reaches `overlap` px past it.
#[test]
fn app_bar_reaches_the_system_shell_past_an_own_shell_tray_window() {
    let _shell = system_shell_lock();
    if !explorer_running() {
        return;
    }
    per_monitor_dpi();
    let tray = OwnTray::new();
    let window = TestWindow::new();
    set_app_bar(window.0, AppBarEdge::Top, 31, 9, system_shell).unwrap();
    assert!(
        tray.took_for(&window).is_empty(),
        "the own Shell_TrayWnd got the bar's messages"
    );
    let info = monitor(window.0);
    let rect = window.rect();
    assert_eq!(rect.top, info.rcMonitor.top);
    assert_eq!(rect.bottom - rect.top, 31 + 9);
    assert_eq!(
        work_area_when(window.0, |work| work.top == rect.top + 31).top,
        rect.top + 31,
        "the work area starts after the reserved strip, under the overlap"
    );
    // setBounds: a thicker bar over half the edge, still reserved through the shell.
    let width = (info.rcMonitor.right - info.rcMonitor.left) / 2;
    move_app_bar(
        window.0,
        [
            Some(info.rcMonitor.left + 10),
            None,
            Some(width),
            Some(50 + 9),
        ],
    )
    .unwrap();
    let moved = window.rect();
    assert_eq!(
        (
            moved.left,
            moved.top,
            moved.right - moved.left,
            moved.bottom - moved.top
        ),
        (info.rcMonitor.left + 10, info.rcMonitor.top, width, 59)
    );
    let top = info.rcMonitor.top + 50;
    assert_eq!(work_area_when(window.0, |work| work.top == top).top, top);
    release_app_bar(window.0 as usize);
    assert!(work_area_when(window.0, |work| work.top < rect.top + 31).top < rect.top + 31);
    assert!(tray.took_for(&window).is_empty());
}

/// Takes every message and leaves the proposed rectangle as it is.
unsafe extern "system" fn takes_all(message: u32, data: *mut APPBARDATA) -> usize {
    record(message, data);
    1
}

/// `setBounds` on a bar asks the shell again (QUERYPOS, SETPOS) instead of moving the window off
/// its reservation: the new height (less the overlap) is the reserved thickness, `x`/`width` the
/// stretch of the edge the window covers.
#[test]
fn set_bounds_on_an_app_bar_re_docks_through_the_shell() {
    let window = TestWindow::new();
    set_app_bar(window.0, AppBarEdge::Bottom, 40, 6, takes_all).unwrap();
    let info = monitor(window.0);
    let docked = window.rect();
    assert_eq!(
        (
            docked.left,
            docked.right,
            docked.bottom,
            docked.bottom - docked.top
        ),
        (
            info.rcMonitor.left,
            info.rcMonitor.right,
            info.rcMonitor.bottom,
            46
        )
    );
    SENT.lock()
        .unwrap()
        .retain(|(hwnd, _)| *hwnd != window.0 as usize);
    let left = info.rcMonitor.left + 20;
    move_app_bar(window.0, [Some(left), Some(0), Some(300), Some(70)]).unwrap();
    assert_eq!(window.messages(), [ABM_QUERYPOS, ABM_SETPOS]);
    let moved = window.rect();
    assert_eq!(
        (
            moved.left,
            moved.right,
            moved.bottom,
            moved.bottom - moved.top
        ),
        (left, left + 300, info.rcMonitor.bottom, 70)
    );
    let bar = app_bars()
        .iter()
        .find(|bar| bar.hwnd == window.0 as usize)
        .cloned()
        .unwrap();
    assert_eq!(
        (bar.thickness, bar.overlap, bar.span),
        (64, 6, Some((left, left + 300)))
    );
    // A plain move of the window stays on the reservation.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
            window.0,
            std::ptr::null_mut(),
            5,
            5,
            10,
            10,
            windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
        )
    };
    assert!(same_rect(window.rect(), moved));
}

#[test]
fn bar_window_reaches_past_the_strip_and_keeps_its_span_inside_it() {
    let bar = |edge, overlap, span| AppBar {
        hwnd: 0,
        docked: true,
        edge,
        thickness: 40,
        overlap,
        span,
        monitor: 0,
        rect: [0; 4],
        shell: takes_all,
        listener: None,
    };
    let strip = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let window = |rc: RECT| (rc.left, rc.top, rc.right, rc.bottom);
    let top = strip(0, 0, 1000, 40);
    assert_eq!(
        window(bar_window(top, &bar(AppBarEdge::Top, 8, None))),
        (0, 0, 1000, 48)
    );
    let bottom = strip(0, 760, 1000, 800);
    assert_eq!(
        window(bar_window(bottom, &bar(AppBarEdge::Bottom, 8, None))),
        (0, 752, 1000, 800)
    );
    let left = strip(0, 0, 40, 800);
    assert_eq!(
        window(bar_window(left, &bar(AppBarEdge::Left, 5, None))),
        (0, 0, 45, 800)
    );
    let right = strip(960, 30, 1000, 800);
    assert_eq!(
        window(bar_window(
            right,
            &bar(AppBarEdge::Right, 0, Some((100, 300)))
        )),
        (960, 100, 1000, 300)
    );
    // A span past the strip slides back into it, one longer than it is cut to it.
    assert_eq!(
        window(bar_window(
            right,
            &bar(AppBarEdge::Right, 0, Some((0, 200)))
        )),
        (960, 30, 1000, 230)
    );
    assert_eq!(
        window(bar_window(top, &bar(AppBarEdge::Top, 0, Some((900, 1200))))),
        (700, 0, 1000, 40)
    );
    assert_eq!(
        window(bar_window(top, &bar(AppBarEdge::Top, 0, Some((-50, 2000))))),
        (0, 0, 1000, 40)
    );
}

/// Explorer restarting broadcasts `TaskbarCreated`: a docked bar registers with the new shell and
/// docks again where it was.
#[test]
fn a_restarted_shell_gets_the_bar_registered_and_docked_again() {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;
    let window = TestWindow::new();
    // A handle value can come back from a window another test destroyed: start from its own.
    SENT.lock()
        .unwrap()
        .retain(|(hwnd, _)| *hwnd != window.0 as usize);
    set_app_bar(window.0, AppBarEdge::Top, 30, 0, takes_all).unwrap();
    assert_eq!(window.messages(), [ABM_NEW, ABM_QUERYPOS, ABM_SETPOS]);
    unsafe { SendMessageW(window.0, taskbar_created(), 0, 0) };
    assert_eq!(
        window.messages(),
        [
            ABM_NEW,
            ABM_QUERYPOS,
            ABM_SETPOS,
            ABM_NEW,
            ABM_QUERYPOS,
            ABM_SETPOS
        ]
    );
    assert!(window.registered());
}

/// A window whose messages the stand-in shells got start from its own: a handle value can come
/// back from a window another test destroyed.
fn fresh_window() -> TestWindow {
    let window = TestWindow::new();
    SENT.lock()
        .unwrap()
        .retain(|(hwnd, _)| *hwnd != window.0 as usize);
    window
}

/// The `appBarChange` events a listener took.
#[derive(Default)]
struct Heard(std::sync::Arc<Mutex<Vec<serde_json::Value>>>);

impl Heard {
    fn listener(&self) -> AppBarListener {
        let heard = self.0.clone();
        std::sync::Arc::new(move |event: crate::event::Event| {
            heard
                .lock()
                .unwrap()
                .push(serde_json::to_value(event).unwrap())
        })
    }
    /// The events taken since the last call.
    fn take(&self) -> Vec<serde_json::Value> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn changes(names: &[&str]) -> Vec<serde_json::Value> {
    names
        .iter()
        .map(|change| serde_json::json!({"type": "appBarChange", "change": change}))
        .collect()
}

/// The shell's notification `abn` to the AppBar `window`.
fn notify(window: &TestWindow, abn: u32, lparam: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;
    unsafe { SendMessageW(window.0, APP_BAR_MESSAGE, abn as usize, lparam) };
}

/// The shell's notifications to a docked bar the app listens to come out as `appBarChange`
/// events, ABN_POSCHANGED docking it again first; listening registers nothing more. Once the app
/// stops listening, the bar stays docked and tells nothing, and `appBar(null)` releases it as
/// before.
#[test]
fn a_docked_bar_tells_the_app_what_the_shell_says() {
    use windows_sys::Win32::UI::Shell::{
        ABN_FULLSCREENAPP, ABN_POSCHANGED, ABN_STATECHANGE, ABN_WINDOWARRANGE,
    };
    let window = fresh_window();
    set_app_bar(window.0, AppBarEdge::Top, 30, 0, takes_all).unwrap();
    let heard = Heard::default();
    set_app_bar_listener(window.0, Some(heard.listener()), takes_all).unwrap();
    assert_eq!(window.messages(), [ABM_NEW, ABM_QUERYPOS, ABM_SETPOS]);
    notify(&window, ABN_FULLSCREENAPP, 1);
    notify(&window, ABN_FULLSCREENAPP, 0);
    notify(&window, ABN_STATECHANGE, 0);
    notify(&window, ABN_WINDOWARRANGE, 1);
    notify(&window, ABN_WINDOWARRANGE, 0);
    notify(&window, ABN_POSCHANGED, 0);
    assert_eq!(
        heard.take(),
        changes(&[
            "fullscreenOpen",
            "fullscreenClose",
            "taskbarState",
            "arrangeStart",
            "arrangeEnd",
            "position"
        ])
    );
    assert_eq!(
        window.messages(),
        [ABM_NEW, ABM_QUERYPOS, ABM_SETPOS, ABM_QUERYPOS, ABM_SETPOS]
    );
    set_app_bar_listener(window.0, None, takes_all).unwrap();
    assert!(window.registered());
    notify(&window, ABN_FULLSCREENAPP, 1);
    assert!(heard.take().is_empty());
    undock_app_bar(window.0 as usize).unwrap();
    assert!(!window.registered());
    assert_eq!(
        window.messages(),
        [
            ABM_NEW,
            ABM_QUERYPOS,
            ABM_SETPOS,
            ABM_QUERYPOS,
            ABM_SETPOS,
            ABM_REMOVE
        ]
    );
}

/// Listening registers a window that is no AppBar as one that reserves nothing (ABM_NEW alone):
/// the window stays where it is, ABN_POSCHANGED docks nothing, and the shell's notifications come
/// out as events. Stopping lets it go.
#[test]
fn listening_registers_a_bar_that_reserves_nothing_until_it_stops() {
    use windows_sys::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED, ABN_STATECHANGE};
    let window = fresh_window();
    let before = window.rect();
    let heard = Heard::default();
    set_app_bar_listener(window.0, Some(heard.listener()), takes_all).unwrap();
    assert!(window.registered());
    notify(&window, ABN_FULLSCREENAPP, 1);
    notify(&window, ABN_FULLSCREENAPP, 0);
    notify(&window, ABN_STATECHANGE, 0);
    notify(&window, ABN_POSCHANGED, 0);
    assert_eq!(
        heard.take(),
        changes(&[
            "fullscreenOpen",
            "fullscreenClose",
            "taskbarState",
            "position"
        ])
    );
    assert_eq!(window.messages(), [ABM_NEW]);
    assert!(same_rect(window.rect(), before));
    set_app_bar_listener(window.0, None, takes_all).unwrap();
    assert!(!window.registered());
    assert_eq!(window.messages(), [ABM_NEW, ABM_REMOVE]);
    notify(&window, ABN_FULLSCREENAPP, 1);
    assert!(heard.take().is_empty());
}

/// Whether [`late_shell`] has started.
static LATE_SHELL_UP: AtomicBool = AtomicBool::new(false);

/// A shell that takes every message once it has started and none before.
unsafe extern "system" fn late_shell(message: u32, data: *mut APPBARDATA) -> usize {
    record(message, data);
    usize::from(LATE_SHELL_UP.load(Ordering::SeqCst))
}

/// Listening before the shell's taskbar exists (an app started at login, Explorer restarting)
/// fails, but once the shell starts (`TaskbarCreated`) the window registers with it and its
/// notifications come out as events. Stopping lets it go.
#[test]
fn listening_before_the_shell_starts_registers_once_it_does() {
    use windows_sys::Win32::UI::Shell::ABN_FULLSCREENAPP;
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;
    let window = fresh_window();
    let heard = Heard::default();
    LATE_SHELL_UP.store(false, Ordering::SeqCst);
    let error = set_app_bar_listener(window.0, Some(heard.listener()), late_shell).unwrap_err();
    assert!(
        error.contains("ABM_NEW") && error.contains("Shell_TrayWnd"),
        "{error}"
    );
    assert_eq!(window.messages(), [ABM_NEW]);
    LATE_SHELL_UP.store(true, Ordering::SeqCst);
    unsafe { SendMessageW(window.0, taskbar_created(), 0, 0) };
    assert_eq!(window.messages(), [ABM_NEW, ABM_NEW]);
    notify(&window, ABN_FULLSCREENAPP, 1);
    assert_eq!(heard.take(), changes(&["fullscreenOpen"]));
    set_app_bar_listener(window.0, None, late_shell).unwrap();
    assert!(!window.registered());
    assert_eq!(window.messages(), [ABM_NEW, ABM_NEW, ABM_REMOVE]);
}

/// With Explorer running, listening registers the window with it as an AppBar that reserves
/// nothing: the work area and the window stay as they are. Stopping unregisters it.
#[test]
fn listening_with_the_system_shell_reserves_nothing() {
    let _shell = system_shell_lock();
    if !explorer_running() {
        return;
    }
    let window = TestWindow::new();
    let work = monitor(window.0).rcWork;
    let before = window.rect();
    // The shell refuses ABM_NEW for a window it already has as an AppBar.
    let shell_takes_it = || {
        let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<APPBARDATA>() as u32;
        data.hWnd = window.0;
        let taken = unsafe { system_shell(ABM_NEW, &mut data) } != 0;
        if taken {
            unsafe { system_shell(ABM_REMOVE, &mut data) };
        }
        taken
    };
    set_app_bar_listener(window.0, Some(Heard::default().listener()), system_shell).unwrap();
    assert!(!shell_takes_it(), "the shell has no AppBar for the window");
    assert!(same_rect(monitor(window.0).rcWork, work));
    assert!(same_rect(window.rect(), before));
    set_app_bar_listener(window.0, None, system_shell).unwrap();
    assert!(!window.registered());
    assert!(
        shell_takes_it(),
        "the shell still has the window as an AppBar"
    );
}

/// `appBar(null)` on a bar the app listens to gives the space back (ABM_REMOVE) and registers it
/// again reserving nothing: the notifications keep coming and the window moves freely. Docking
/// again needs no new registration, and closing the window lets the bar go.
#[test]
fn undocking_a_bar_the_app_listens_to_keeps_its_notifications() {
    use windows_sys::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_NOZORDER, SetWindowPos};
    let window = fresh_window();
    let heard = Heard::default();
    set_app_bar(window.0, AppBarEdge::Bottom, 40, 0, takes_all).unwrap();
    set_app_bar_listener(window.0, Some(heard.listener()), takes_all).unwrap();
    undock_app_bar(window.0 as usize).unwrap();
    assert!(window.registered());
    assert_eq!(
        window.messages(),
        [ABM_NEW, ABM_QUERYPOS, ABM_SETPOS, ABM_REMOVE, ABM_NEW]
    );
    unsafe { SetWindowPos(window.0, std::ptr::null_mut(), 5, 5, 10, 10, SWP_NOZORDER) };
    let moved = window.rect();
    assert_eq!(
        (moved.left, moved.top, moved.right, moved.bottom),
        (5, 5, 15, 15)
    );
    notify(&window, ABN_POSCHANGED, 0);
    notify(&window, ABN_FULLSCREENAPP, 1);
    assert_eq!(heard.take(), changes(&["position", "fullscreenOpen"]));
    assert_eq!(window.messages().len(), 5, "an undocked bar docks again");
    set_app_bar(window.0, AppBarEdge::Bottom, 40, 0, takes_all).unwrap();
    assert_eq!(window.messages()[5..], [ABM_QUERYPOS, ABM_SETPOS]);
    // Closing the window releases it (`release_window`).
    release_app_bar(window.0 as usize);
    assert!(!window.registered());
    assert_eq!(window.messages()[7..], [ABM_REMOVE]);
}

/// The stand-in for the shell's `Shell_TrayWnd`: its handle, the taskbar state it keeps, and
/// what it took (the message, `lParam`, the window that asked).
static STAND_IN: AtomicUsize = AtomicUsize::new(0);
static STAND_IN_STATE: AtomicUsize = AtomicUsize::new(0);
static STAND_IN_TOOK: Mutex<Vec<(u32, i64, u32)>> = Mutex::new(Vec::new());
/// The threads the stand-in shell was asked on.
static ASKED_ON: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());

/// A `Shell_TrayWnd` behind the trays before it in z-order (not topmost), standing in for the
/// shell's: it answers ABM_GETSTATE with its state and takes ABM_SETSTATE's `lParam` as it.
struct StandInTray(HWND);

impl StandInTray {
    /// After `OwnTray::new`, which registers the class.
    fn new(_: &OwnTray, state: usize) -> Self {
        use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::UI::Shell::{
            ABM_GETSTATE, ABM_SETSTATE, DefSubclassProc, SetWindowSubclass,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::WM_COPYDATA;
        unsafe extern "system" fn proc(
            hwnd: HWND,
            message: u32,
            w: WPARAM,
            l: LPARAM,
            _: usize,
            _: usize,
        ) -> LRESULT {
            if message != WM_COPYDATA {
                return unsafe { DefSubclassProc(hwnd, message, w, l) };
            }
            let copy = unsafe { &*(l as *const CopyData) };
            if copy.kind != 0 || copy.size as usize != size_of::<AppBarCommand>() {
                return 0;
            }
            let command = unsafe { &*copy.data.cast::<AppBarCommand>() };
            STAND_IN_TOOK.lock().unwrap().push((
                command.message,
                command.data.lparam,
                command.data.hwnd,
            ));
            match command.message {
                ABM_GETSTATE => STAND_IN_STATE.load(Ordering::SeqCst) as LRESULT,
                ABM_SETSTATE => {
                    STAND_IN_STATE.store(command.data.lparam as usize, Ordering::SeqCst);
                    1
                }
                _ => 0,
            }
        }
        let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        unsafe { SetWindowSubclass(hwnd, Some(proc), 1, 0) };
        STAND_IN_STATE.store(state, Ordering::SeqCst);
        STAND_IN_TOOK.lock().unwrap().clear();
        STAND_IN.store(hwnd as usize, Ordering::SeqCst);
        Self(hwnd)
    }
    /// What it took for `window` since the last call.
    fn took_for(&self, window: &TestWindow) -> Vec<(u32, i64)> {
        std::mem::take(&mut *STAND_IN_TOOK.lock().unwrap())
            .into_iter()
            .filter(|(_, _, hwnd)| *hwnd == window.0 as usize as u32)
            .map(|(message, lparam, _)| (message, lparam))
            .collect()
    }
}

impl Drop for StandInTray {
    fn drop(&mut self) {
        STAND_IN.store(0, Ordering::SeqCst);
        unsafe { DestroyWindow(self.0) };
    }
}

/// The stand-in shell: the stand-in tray, found past the trays before it as the shell's is.
unsafe fn stand_in_shell(message: u32, data: *mut APPBARDATA) -> Option<usize> {
    ASKED_ON.lock().unwrap().push(std::thread::current().id());
    let stand_in = STAND_IN.load(Ordering::SeqCst);
    unsafe { answer_past(tray_behind(|tray| tray as usize == stand_in), message, data) }
}

/// Answers what is sent to this thread's windows until `answers` has one (10 s at most).
fn pump_until<T>(answers: &std::sync::mpsc::Receiver<T>) -> T {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe { DispatchMessageW(&message) };
        }
        if let Ok(answer) = answers.try_recv() {
            return answer;
        }
        assert!(std::time::Instant::now() < deadline, "no answer in 10 s");
        unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 20, QS_ALLINPUT) };
    }
}

/// The taskbar state is asked of the shell's `Shell_TrayWnd` past one of this process (a taskbar
/// replacement's) on a thread of its own: the caller goes on before the shell answers. A change is
/// set and read back, one already so is not set again, and a read asked right after a change
/// answers the changed state.
#[test]
fn taskbar_state_reaches_the_shell_past_an_own_tray_off_the_calling_thread() {
    use windows_sys::Win32::UI::Shell::{ABM_GETSTATE, ABM_SETSTATE};
    let _shell = system_shell_lock();
    let tray = OwnTray::new();
    // Always on top, not hidden.
    let stand_in = StandInTray::new(&tray, 2);
    let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    assert_ne!(
        unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) },
        stand_in.0,
        "another Shell_TrayWnd comes first"
    );
    let window = TestWindow::new();
    ASKED_ON.lock().unwrap().clear();
    let (sender, answers) = std::sync::mpsc::channel();
    let ask = |set: [Option<bool>; 2]| {
        let sender = sender.clone();
        taskbar_state::request(stand_in_shell, window.0 as usize, set, move |state| {
            let _ = sender.send(state);
        });
    };
    let state = |auto_hide, always_on_top| {
        Ok::<_, String>(taskbar_state::TaskbarState {
            auto_hide,
            always_on_top,
        })
    };
    ask([None, None]);
    // The stand-in, on this thread, answers only once it is pumped: the call did not wait for it.
    assert!(answers.try_recv().is_err());
    assert_eq!(pump_until(&answers), state(false, true));
    assert_eq!(stand_in.took_for(&window), [(ABM_GETSTATE, 0)]);
    ask([Some(true), None]);
    ask([None, None]);
    assert_eq!(pump_until(&answers), state(true, true));
    assert_eq!(pump_until(&answers), state(true, true));
    assert_eq!(
        stand_in.took_for(&window),
        [
            (ABM_GETSTATE, 0),
            (ABM_SETSTATE, 3),
            (ABM_GETSTATE, 0),
            (ABM_GETSTATE, 0)
        ]
    );
    ask([Some(true), Some(true)]);
    assert_eq!(pump_until(&answers), state(true, true));
    assert_eq!(stand_in.took_for(&window), [(ABM_GETSTATE, 0)]);
    ask([None, Some(false)]);
    assert_eq!(pump_until(&answers), state(true, false));
    assert_eq!(
        stand_in.took_for(&window),
        [(ABM_GETSTATE, 0), (ABM_SETSTATE, 1), (ABM_GETSTATE, 0)]
    );
    let here = std::thread::current().id();
    let asked_on = ASKED_ON.lock().unwrap().clone();
    assert!(!asked_on.is_empty() && asked_on.iter().all(|thread| *thread != here));
    assert!(
        tray.took_for(&window).is_empty(),
        "the own Shell_TrayWnd got the messages"
    );
}

/// A tray that never answers: the request answers with an error instead of a made-up state.
#[test]
fn taskbar_state_without_an_answer_says_so() {
    unsafe fn no_answer(_: u32, _: *mut APPBARDATA) -> Option<usize> {
        None
    }
    // The other tests' requests are answered before this one is asked.
    let _shell = system_shell_lock();
    let (sender, answers) = std::sync::mpsc::channel();
    taskbar_state::request(no_answer, 0, [Some(true), None], move |state| {
        let _ = sender.send(state);
    });
    let error = answers
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap()
        .unwrap_err();
    assert!(
        error.contains("ABM_GETSTATE") && error.contains("Shell_TrayWnd"),
        "{error}"
    );
}

/// Without the shell's taskbar (Explorer restarting or not running), a `Shell_TrayWnd` of this
/// process is not taken for it: the taskbar state is neither read from it nor set on it, and the
/// answer says no shell answered.
#[test]
fn taskbar_state_without_the_shell_is_not_asked_of_an_own_tray() {
    unsafe fn no_shell_tray(message: u32, data: *mut APPBARDATA) -> Option<usize> {
        unsafe { answer_past(None, message, data) }
    }
    let _shell = system_shell_lock();
    if another_process_tray() {
        return;
    }
    let tray = OwnTray::new();
    let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    assert_eq!(
        unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) },
        tray.0,
        "the own Shell_TrayWnd comes first"
    );
    let window = TestWindow::new();
    for set in [[None, None], [Some(true), None]] {
        let (sender, answers) = std::sync::mpsc::channel();
        taskbar_state::request(no_shell_tray, window.0 as usize, set, move |state| {
            let _ = sender.send(state);
        });
        // Pumped: the own tray, on this thread, answers what reaches it.
        let error = pump_until(&answers).unwrap_err();
        assert!(
            error.contains("ABM_GETSTATE") && error.contains("Shell_TrayWnd"),
            "{error}"
        );
    }
    assert!(
        tray.took_for(&window).is_empty(),
        "the own Shell_TrayWnd got the messages"
    );
}

/// With Explorer running, the taskbar state comes from it past a `Shell_TrayWnd` of this process,
/// which gets none of the messages. Read only: the user's taskbar stays as it is.
#[test]
fn taskbar_state_reaches_the_system_shell_past_an_own_shell_tray_window() {
    let _shell = system_shell_lock();
    if !explorer_running() {
        return;
    }
    let tray = OwnTray::new();
    let window = TestWindow::new();
    let (sender, answers) = std::sync::mpsc::channel();
    taskbar_state::request(
        system_shell_answer,
        window.0 as usize,
        [None, None],
        move |state| {
            let _ = sender.send(state);
        },
    );
    // Not pumped: this thread's own tray could not answer.
    let state = answers
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(state.is_ok(), "{state:?}");
    assert!(
        tray.took_for(&window).is_empty(),
        "the own Shell_TrayWnd got the messages"
    );
}
