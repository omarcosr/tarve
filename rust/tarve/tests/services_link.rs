//! A counter links none of the operating-system services (tray icons, notifications, the taskbar,
//! the jump list, dialogs, the clipboard API, global hotkeys, the share sheet, ...): native's window
//! reaches each through a slot (native/src/runtime/services.rs), which only tarve's API that asks
//! for the service fills. Each gives itself away by a text only the code behind its slot keeps:
//! none may be in the counter (examples/rust-counter, as cargo builds it), and each is in this
//! test's own executable, which calls one API of every service. The texts are Windows' code.
#![cfg(windows)]

mod support;

/// Each service, by a text only the code its slot leads to holds.
const SERVICES: &[(&str, &str)] = &[
    ("tray", "could not create the tray owner window"),
    ("notifications", "binding template=\"ToastGeneric\""),
    ("system media", "SMTC requires a Win32 window"),
    ("taskbar", "taskbar badge: could not draw the count"),
    ("jump list", "tarve-jump-list"),
    // rfd's filter of every file (the mode's error is also send-time validation's).
    ("file dialog", "All Files"),
    ("app bar", "appBar overlap must be a number of 0 or more"),
    ("drag out", "another drag out is in progress"),
    ("clipboard", "an html write needs html"),
    ("global hotkeys", "the hotkey thread did not start"),
    ("system state", "systemWatch: unknown topic "),
    ("start at login", "startAtLogin needs a command"),
    ("files", "fileIcon needs either a path or an extension"),
    ("share", "share needs text, a url or files"),
    ("location", "unknown location action "),
    ("authenticate", "Windows Hello is disabled by policy"),
    ("secure store", "secureStore alias must be 1-64 letters"),
    ("device", "could not start reading: "),
];

/// One call of each service's API, never run: an app that makes it links the service.
fn calls(app: &tarve::AppHandle) {
    let _ = app.tray(Default::default());
    let _ = app.notify(Default::default());
    app.system_media(None);
    let _ = app.request_attention(None);
    let _ = app.set_jump_list(None);
    let _ = app.open_file_dialog(Default::default());
    let _ = app.app_bar(None, Default::default());
    let _ = app.start_drag("node", Default::default(), Default::default());
    drop(app.clipboard().read_text());
    drop(app.unregister_all_global_hotkeys());
    drop(app.battery());
    let _ = app.start_at_login(None);
    drop(app.standard_directories());
    let _ = app.share(Default::default());
    let _ = app.get_current_position(Default::default());
    let _ = app.authenticate("reason");
    drop(app.secure_store().delete("alias"));
    let _ = app.vibrate(&[]);
}

fn holds(exe: &[u8], text: &str) -> bool {
    exe.windows(text.len())
        .any(|window| window == text.as_bytes())
}

#[test]
fn a_counter_links_no_service_and_an_app_links_those_it_calls() {
    std::hint::black_box(calls as fn(&tarve::AppHandle));
    let own = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let missing: Vec<&str> = SERVICES
        .iter()
        .filter(|(_, text)| !holds(&own, text))
        .map(|(service, _)| *service)
        .collect();
    assert!(
        missing.is_empty(),
        "this test's executable, which calls their APIs, holds no text of {missing:?}: name what gives them away now"
    );
    let counter = support::example("counter");
    let exe = std::fs::read(&counter).unwrap();
    let found: Vec<&str> = SERVICES
        .iter()
        .filter(|(_, text)| holds(&exe, text))
        .map(|(service, _)| *service)
        .collect();
    assert!(
        found.is_empty(),
        "{} links services it never asks for: {found:?}",
        counter.display()
    );
}
