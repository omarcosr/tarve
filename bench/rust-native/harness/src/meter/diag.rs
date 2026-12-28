//! What the meter records about an input that did not reach the screen (and the first one that
//! did, to compare): the windows involved, the cursor, foreground, capture and activation, and
//! whether the app's thread still pumps messages.
use serde_json::{json, Value};
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HWND, POINT, RECT};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::UI::HiDpi::{GetAwarenessFromDpiAwarenessContext, GetDpiForWindow, GetWindowDpiAwarenessContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetClipCursor, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, SendMessageTimeoutW, SystemParametersInfoW, WindowFromPoint, GA_ROOT, GUITHREADINFO, GWL_EXSTYLE, SMTO_ABORTIFHUNG,
    SPI_GETMOUSEWHEELROUTING, WM_NULL, WS_EX_TOPMOST,
};

pub(crate) fn hex(hwnd: HWND) -> String {
    format!("{:#x}", hwnd as usize)
}

fn class(hwnd: HWND) -> String {
    let mut name = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..len.max(0) as usize])
}

fn pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

/// The file name of a process's executable.
fn exe(pid: u32) -> String {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return String::new();
        }
        let mut path = [0u16; 512];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&path[..len as usize]);
        path.rsplit('\\').next().unwrap_or_default().to_string()
    }
}

/// A window in brief: handle, class and process.
pub(crate) fn brief(hwnd: HWND) -> Value {
    if hwnd.is_null() {
        return Value::Null;
    }
    let pid = pid(hwnd);
    json!({ "hwnd": hex(hwnd), "class": class(hwnd), "pid": pid, "exe": exe(pid) })
}

/// A window in full: also its rectangle and whether it is valid, visible, minimised, cloaked
/// (another virtual desktop, a suspended app), enabled and topmost.
pub(crate) fn window(hwnd: HWND) -> Value {
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut rect);
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4);
        let mut out = brief(hwnd);
        out["valid"] = json!(IsWindow(hwnd) != 0);
        out["rect"] = json!([rect.left, rect.top, rect.right, rect.bottom]);
        out["visible"] = json!(IsWindowVisible(hwnd) != 0);
        out["minimised"] = json!(IsIconic(hwnd) != 0);
        out["cloaked"] = json!(cloaked);
        out["enabled"] = json!(IsWindowEnabled(hwnd) != 0);
        out["topmost"] = json!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0);
        out["dpi"] = json!(GetDpiForWindow(hwnd));
        out["dpiAwareness"] = json!(GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd)));
        out
    }
}

/// The input state around `hwnd` now, for a click at screen point `at`.
pub(crate) fn state(hwnd: HWND, at: (i32, i32)) -> Value {
    unsafe {
        let mut cursor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cursor);
        let under = WindowFromPoint(POINT { x: at.0, y: at.1 });
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let threads = GetGUIThreadInfo(thread, &mut info) != 0;
        let mut clip: RECT = std::mem::zeroed();
        GetClipCursor(&mut clip);
        json!({
            "cursor": [cursor.x, cursor.y],
            "clip": [clip.left, clip.top, clip.right, clip.bottom],
            "at": [at.0, at.1],
            "target": window(hwnd),
            "underPoint": brief(under),
            "underPointRoot": brief(GetAncestor(under, GA_ROOT)),
            "foreground": brief(GetForegroundWindow()),
            "appThread": if threads { json!({
                "active": brief(info.hwndActive), "focus": brief(info.hwndFocus), "capture": brief(info.hwndCapture),
                "menuOwner": brief(info.hwndMenuOwner), "moveSize": brief(info.hwndMoveSize), "flags": info.flags,
            }) } else { Value::Null },
        })
    }
}

/// PostMessageW's answer: whether it was posted, and the error when not.
pub(crate) fn posted(ok: i32) -> Value {
    if ok != 0 {
        json!(true)
    } else {
        json!({ "posted": false, "lastError": unsafe { GetLastError() } })
    }
}

/// Whether the window's thread answers a sent message within 2 s (it pumps its queue), and how fast.
pub(crate) fn responsive(hwnd: HWND) -> Value {
    let started = Instant::now();
    let mut result = 0usize;
    let ok = unsafe { SendMessageTimeoutW(hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 2000, &mut result) } != 0;
    json!({ "answered": ok, "ms": (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0 })
}

/// Where a wheel turn goes: 0 the focused window, 1 the window under the cursor, 2 a mix.
pub(crate) fn wheel_routing() -> u32 {
    let mut routing = u32::MAX;
    unsafe { SystemParametersInfoW(SPI_GETMOUSEWHEELROUTING, 0, (&mut routing as *mut u32).cast(), 0) };
    routing
}

/// Keeps at most `limit` records. Lost inputs are always recorded (the run does not count
/// anyway); with DIAG=1 also the first input that arrived, to compare, and the app's frame count
/// is reset before each input, which costs the app a stats call inside the measured window.
pub(crate) struct Log {
    pub entries: Vec<Value>,
    pub limit: usize,
    pub clean: bool,
    pub detailed: bool,
}

impl Log {
    pub fn new() -> Self {
        let detailed = std::env::var("DIAG").as_deref() == Ok("1");
        Self { entries: Vec::new(), limit: 6, clean: !detailed, detailed }
    }

    pub fn record(&mut self, lost: bool, entry: impl FnOnce() -> Value) {
        if self.entries.len() >= self.limit || (!lost && self.clean) {
            return;
        }
        self.clean |= !lost;
        self.entries.push(entry());
    }
}
