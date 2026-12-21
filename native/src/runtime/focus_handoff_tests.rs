//! Focus moving between the app's windows on a real desktop (Windows): the window that lost it
//! names the one a click gave it to, and the node the click landed on.
use super::{App, EventSink, Host};
use crate::protocol::Command;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GetAncestor, GetClientRect,
    GetCursorPos, IsWindowVisible, RegisterClassW, SetCursorPos, WNDCLASSW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE, WindowFromPoint,
};
use winit::event_loop::EventLoop;
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::platform::windows::EventLoopBuilderExtWindows;

const CHILD: &str = "runtime::focus_handoff_tests::clicks_between_the_app_s_windows";

#[test]
#[expect(clippy::print_stderr, reason = "the test's skip notice")]
fn a_click_on_another_window_of_the_app_names_it_in_the_blur() {
    if std::env::var_os("TARVE_BACKGROUND").is_none_or(|value| value != "0") {
        eprintln!("skipped: it clicks with the real mouse (run with TARVE_BACKGROUND=0)");
        return;
    }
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

fn document(title: &str, x: f64, children: Value) -> crate::protocol::Document {
    serde_json::from_value(json!({
        "version": crate::protocol::VERSION, "renderer": "cpu",
        "window": {
            "title": title, "width": 200, "height": 120, "minWidth": 50, "minHeight": 50,
            "background": "#101418", "decorations": false, "resizable": false,
            "level": "alwaysOnTop", "position": {"x": x, "y": 120}
        },
        "root": {"id": "root", "kind": "window", "style": {}, "children": children}
    }))
    .expect("document")
}

fn hwnd(app: &App) -> Option<HWND> {
    let window = app.window.as_deref()?;
    let hwnd = super::activation::window_key(window)? as HWND;
    (unsafe { IsWindowVisible(hwnd) } != 0).then_some(hwnd)
}

/// A real left click in the middle of `hwnd`'s client area, refused when another window
/// covers that point.
fn click_middle_of(hwnd: HWND) {
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let mut point = POINT {
            x: rect.right / 2,
            y: rect.bottom / 2,
        };
        ClientToScreen(hwnd, &mut point);
        assert_eq!(
            GetAncestor(WindowFromPoint(point), GA_ROOT),
            hwnd,
            "another window covers the point to click"
        );
        SetCursorPos(point.x, point.y);
        let input = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [input(MOUSEEVENTF_LEFTDOWN), input(MOUSEEVENTF_LEFTUP)];
        assert_eq!(
            SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32),
            2,
            "SendInput: no interactive desktop"
        );
    }
}

#[test]
#[ignore = "run by a_click_on_another_window_of_the_app_names_it_in_the_blur: one event loop per process"]
fn clicks_between_the_app_s_windows() {
    let mut event_loop = EventLoop::<Command>::with_user_event()
        .with_any_thread(true)
        .build()
        .expect("event loop");
    let events = Arc::new(crate::bridge::Events::new(false).expect("wake pipe"));
    let main = App::new(
        document("a", 100.0, json!([])),
        EventSink {
            events: events.clone(),
            window: None,
        },
        event_loop.create_proxy(),
        crate::stats::MemoryStages::default(),
        true,
    );
    let mut host = Host {
        main,
        others: Vec::new(),
        windows_open: true,
        occlusion: None,
        held_blur: None,
        collection_owed: false,
    };
    let proxy = event_loop.create_proxy();
    let mut seen = Vec::new();
    let mut pump_until = |host: &mut Host, what: &str, done: &dyn Fn(&Host, &[Value]) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            seen.extend(
                events
                    .take_json(Duration::ZERO)
                    .into_iter()
                    .filter(|event| event["type"] == "windowFocus"),
            );
            if done(host, &seen) {
                return std::mem::take(&mut seen);
            }
            assert!(
                Instant::now() < deadline,
                "waited too long for {what}: {seen:?}"
            );
            event_loop.pump_app_events(Some(Duration::from_millis(10)), &mut *host);
        }
    };
    pump_until(&mut host, "the first window", &|host, _| {
        hwnd(&host.main).is_some()
    });
    let save = json!([{"id": "save", "kind": "pressable", "style": {"width": 200, "height": 120}, "children": []}]);
    let _ = proxy.send_event(Command::OpenWindow {
        window: "b".into(),
        document: Box::new(document("b", 400.0, save)),
    });
    pump_until(&mut host, "the second window", &|host, _| {
        host.others.first().and_then(|(_, app)| hwnd(app)).is_some()
    });
    let a = hwnd(&host.main).unwrap();
    let b = host.others.first().and_then(|(_, app)| hwnd(app)).unwrap();
    // A window that is not the app's, under the first one.
    let class: Vec<u16> = "TarveFocusHandoffTest\0".encode_utf16().collect();
    let other = unsafe {
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(a, &mut rect);
        let mut corner = POINT {
            x: 0,
            y: rect.bottom + 40,
        };
        ClientToScreen(a, &mut corner);
        let instance =
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        });
        CreateWindowExW(
            WS_EX_TOPMOST,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP | WS_VISIBLE,
            corner.x,
            corner.y,
            rect.right,
            rect.bottom,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    assert!(!other.is_null());
    let mut cursor = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut cursor) };
    let focused = |window: Option<&'static str>| {
        move |_: &Host, seen: &[Value]| {
            seen.iter().any(|event| {
                event["focused"] == true && event.get("window").and_then(Value::as_str) == window
            })
        }
    };
    let blurred = |window: &'static str| {
        move |_: &Host, seen: &[Value]| {
            seen.iter().any(|event| {
                event["focused"] == false
                    && event.get("window").and_then(Value::as_str) == Some(window)
            })
        }
    };

    click_middle_of(a);
    pump_until(&mut host, "the click on the first window", &focused(None));
    click_middle_of(b);
    let to_b = pump_until(
        &mut host,
        "the click on the second window",
        &focused(Some("b")),
    );
    click_middle_of(other);
    let to_other = pump_until(
        &mut host,
        "the click on another app's window",
        &blurred("b"),
    );

    unsafe {
        DestroyWindow(other);
        SetCursorPos(cursor.x, cursor.y);
    }
    drop(host);
    assert_eq!(
        to_b,
        [
            json!({"type": "windowFocus", "focused": false, "to": "b", "pointerTarget": "save"}),
            json!({"type": "windowFocus", "focused": true, "window": "b"}),
        ],
        "the first window's blur names the second and the node clicked there, before its focus"
    );
    assert_eq!(
        to_other,
        [json!({"type": "windowFocus", "focused": false, "window": "b"})],
        "focus going to another app names nothing"
    );
}
