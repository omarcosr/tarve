//! A `TarveGL` surface in a real window (tests/surface_gl_window.rs runs it): once the surface is
//! ready, its GL side makes Tarve's context current, binds a frame (again each frame until an
//! image is free), clears it red and hands it over. What each step answered goes to
//! TARVE_GL_OUT, and the app quits.
#![allow(non_snake_case)]
use std::cell::RefCell;
use std::ffi::{CStr, c_void};
use std::rc::Rc;
use tarve::components::SurfaceEvent;
use tarve::prelude::*;
use tarve::{AppHandle, GlGetProcAddress, SurfaceGl};

const COLOR_BUFFER_BIT: u32 = 0x4000;

fn finish(app: &AppHandle, lines: &[String]) {
    if let Ok(path) = std::env::var("TARVE_GL_OUT") {
        let _ = std::fs::write(path, lines.join("\n"));
    }
    app.quit();
}

/// GL function `name` through the surface's `get_proc_address`.
fn function(address: GlGetProcAddress, name: &CStr) -> *mut c_void {
    address(std::ptr::null_mut(), name.as_ptr())
}

/// Clears a frame red and hands it over, or tries again next frame (`tries` left).
fn draw(
    app: AppHandle,
    gl: SurfaceGl,
    address: GlGetProcAddress,
    lines: Rc<RefCell<Vec<String>>>,
    tries: u32,
) {
    let Some(frame) = gl.begin() else {
        if tries == 0 {
            lines.borrow_mut().push("begin none".into());
            finish(&app, &lines.borrow());
            return;
        }
        let next = app.clone();
        app.request_animation_frame(move |_| draw(next, gl, address, lines, tries - 1));
        return;
    };
    let (clear_color, clear) = (
        function(address, c"glClearColor"),
        function(address, c"glClear"),
    );
    if clear_color.is_null() || clear.is_null() {
        lines.borrow_mut().push("functions missing".into());
    } else {
        // SAFETY: eglGetProcAddress gave these GL entry points, called with Tarve's context current.
        let (clear_color, clear) = unsafe {
            (
                std::mem::transmute::<*mut c_void, extern "C" fn(f32, f32, f32, f32)>(clear_color),
                std::mem::transmute::<*mut c_void, extern "C" fn(u32)>(clear),
            )
        };
        clear_color(1.0, 0.0, 0.0, 1.0);
        clear(COLOR_BUFFER_BIT);
    }
    let mut lines = lines.borrow_mut();
    lines.push(format!(
        "frame {}x{} fbo {}",
        frame.width,
        frame.height,
        frame.fbo != 0
    ));
    lines.push(format!("end {}", gl.end()));
    finish(&app, &lines);
}

fn App() -> impl View {
    let app = tarve::use_app();
    let on_surface = move |event: SurfaceEvent| {
        let mut lines = vec![format!(
            "{} {}",
            event.event,
            event.handle_type.unwrap_or("-")
        )];
        if let Some(message) = &event.message {
            lines.push(format!("message {message}"));
        }
        if event.event != "ready" {
            if event.event == "error" {
                finish(&app, &lines);
            }
            return;
        }
        let gl = app.surface("v").gl();
        lines.push(format!("current {}", gl.make_current()));
        let Some(address) = gl.proc_address() else {
            lines.push("no proc address".into());
            finish(&app, &lines);
            return;
        };
        draw(app.clone(), gl, address, Rc::new(RefCell::new(lines)), 60);
    };
    view! { <Surface id="v" style="width: 64px; height: 32px" onSurface={on_surface} /> }
}

fn main() {
    tarve::run(App);
}
