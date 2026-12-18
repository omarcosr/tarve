use super::should_force_x11_on_wsl;

#[test]
fn a_modal_owned_window_asks_x11_for_the_modal_state() {
    let base = r##""title":"t","width":400,"height":300,"minWidth":200,"minHeight":100,"background":"#000""##;
    let options = |extra: &str| -> crate::protocol::WindowOptions {
        serde_json::from_str(&format!("{{{base}{extra}}}")).unwrap()
    };
    let modal = crate::x11_state::states_for(&options(r#","owner":"main","modal":true"#));
    assert!(modal.contains(&"_NET_WM_STATE_MODAL"));
    let child = crate::x11_state::states_for(&options(r#","owner":"main""#));
    assert!(
        !child.contains(&"_NET_WM_STATE_MODAL"),
        "an owned window that is not modal"
    );
}

#[test]
#[ignore = "needs an X11 display: cargo test --lib x11_sticky -- --ignored"]
fn x11_sticky_is_written_on_a_withdrawn_window_and_asked_of_the_window_manager_after() {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, WindowClass,
    };
    use x11rb::wrapper::ConnectionExt as _;
    let (connection, screen) =
        x11rb::rust_connection::RustConnection::connect(None).expect("an X11 display");
    let root = connection.setup().roots[screen].root;
    let window = connection.generate_id().unwrap();
    connection
        .create_window(
            0,
            window,
            root,
            0,
            0,
            10,
            10,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new(),
        )
        .unwrap()
        .check()
        .unwrap();
    let atom = |name: &str| {
        connection
            .intern_atom(false, name.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    };
    let (state, sticky, above, wm_state) = (
        atom("_NET_WM_STATE"),
        atom("_NET_WM_STATE_STICKY"),
        atom("_NET_WM_STATE_ABOVE"),
        atom("WM_STATE"),
    );
    let states = || -> Vec<u32> {
        connection
            .get_property(false, window, state, AtomEnum::ATOM, 0, 64)
            .unwrap()
            .reply()
            .unwrap()
            .value32()
            .map(Iterator::collect)
            .unwrap_or_default()
    };
    // Withdrawn (never mapped): written on the window beside the states it has, and taken off.
    connection
        .change_property32(PropMode::REPLACE, window, state, AtomEnum::ATOM, &[above])
        .unwrap()
        .check()
        .unwrap();
    crate::x11_state::set_sticky_on(&connection, root, window, true).unwrap();
    assert_eq!(states(), [above, sticky]);
    crate::x11_state::set_sticky_on(&connection, root, window, false).unwrap();
    assert_eq!(states(), [above], "turned off, it leaves _NET_WM_STATE");
    // Minimized (ICCCM IconicState: managed, though unmapped): the window manager is asked and
    // the window's own state is left to it.
    connection
        .change_property32(PropMode::REPLACE, window, wm_state, wm_state, &[3, 0])
        .unwrap()
        .check()
        .unwrap();
    crate::x11_state::set_sticky_on(&connection, root, window, true).unwrap();
    assert_eq!(states(), [above]);
    connection.destroy_window(window).unwrap().check().unwrap();
}

#[test]
fn forces_x11_only_for_wsl_with_a_display() {
    assert!(should_force_x11_on_wsl(
        "6.18.33.2-microsoft-standard-WSL2",
        Some(":0")
    ));
    assert!(should_force_x11_on_wsl(
        "5.15.167.4-MICROSOFT-standard-WSL2",
        Some(":0")
    ));
    assert!(!should_force_x11_on_wsl("6.18.0-generic", Some(":0")));
    assert!(!should_force_x11_on_wsl(
        "6.18.33.2-microsoft-standard-WSL2",
        None
    ));
    assert!(!should_force_x11_on_wsl(
        "6.18.33.2-microsoft-standard-WSL2",
        Some("")
    ));
}
