//! What covers the window's edges: the status and navigation bars, the display cutout and the
//! keyboard. From Android 11 the activity is edge-to-edge (the window, and its content rect,
//! span the whole screen), so `dev.tarve.TarveActivity` reads the decor view's `WindowInsets`
//! and hands them over here; `layout_viewport` keeps the UI inside them while the window's
//! background still paints behind the bars, unless the app lays out edge to edge itself
//! (`setSystemBars({ edgeToEdge: true })`). Either way the app hears them as `safeArea` events.

use super::permissions::load_class;
use super::{LOG_WARN, log, with_env};
use jni::JNIEnv;
use jni::objects::{JClass, JIntArray, JValue};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The system bars, the display cutout and the keyboard, each left, top, right, bottom in
/// physical pixels.
static INSETS: Mutex<[[i32; 4]; 3]> = Mutex::new([[0; 4]; 3]);
/// The app lays the UI out under what covers the window (`edgeToEdge`).
static EDGE_TO_EDGE: AtomicBool = AtomicBool::new(false);
/// The insets and the scale (its bits) of the last `safeArea` event sent.
static SENT: Mutex<Option<([[i32; 4]; 3], u64)>> = Mutex::new(None);

extern "system" fn native_insets(env: JNIEnv, _: JClass, values: JIntArray) {
    let mut flat = [0_i32; 12];
    if env.get_int_array_region(&values, 0, &mut flat).is_err() {
        return;
    }
    let insets: [[i32; 4]; 3] =
        std::array::from_fn(|part| std::array::from_fn(|side| flat[part * 4 + side].max(0)));
    let previous = std::mem::replace(
        &mut *INSETS.lock().unwrap_or_else(|p| p.into_inner()),
        insets,
    );
    // The loop may be idle (a keyboard is no input event): wake it to lay out again.
    if previous != insets {
        super::wake_loop();
    }
}

/// What the layout keeps clear (left, top, right, bottom, physical pixels): everything that
/// covers the window, or nothing when the app lays out edge to edge; zero until reported.
pub(crate) fn current() -> [i32; 4] {
    if EDGE_TO_EDGE.load(Ordering::Relaxed) {
        return [0; 4];
    }
    crate::device::covered(*INSETS.lock().unwrap_or_else(|p| p.into_inner()))
}

/// A `safeArea` event when the insets changed since the last one (`scale`: physical pixels per
/// logical one).
pub(crate) fn safe_area_event(scale: f64) -> Option<crate::event::Event> {
    let insets = *INSETS.lock().unwrap_or_else(|p| p.into_inner());
    let current = Some((insets, scale.to_bits()));
    let mut sent = SENT.lock().unwrap_or_else(|p| p.into_inner());
    if *sent == current {
        return None;
    }
    *sent = current;
    drop(sent);
    Some(crate::device::safe_area_event(insets, scale))
}

/// Lays the UI out under the bars, the cutout and the keyboard (`on`), or inside them again.
/// The window draws under them from Android 11 (`TarveActivity.drawUnderBars`); before, the
/// system keeps it inside.
pub(crate) fn set_edge_to_edge(on: bool) -> Result<(), String> {
    if on {
        let drawn = with_env(|env, activity| {
            let class = load_class(env, activity, "dev.tarve.TarveActivity")?;
            env.call_static_method(
                &class,
                "edgeToEdge",
                "(Landroid/app/Activity;)Z",
                &[JValue::Object(activity)],
            )?
            .z()
        })?;
        if !drawn {
            return Err("laying out edge to edge needs Android 11 (API 30)".into());
        }
    }
    EDGE_TO_EDGE.store(on, Ordering::Relaxed);
    Ok(())
}

/// Text the soft keyboard committed at once (a clipboard paste, a suggestion), waiting for the
/// event loop to type it into the focused field.
static COMMITTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

extern "system" fn native_text(mut env: JNIEnv, _: JClass, text: jni::objects::JString) {
    let Ok(text) = env.get_string(&text).map(String::from) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    COMMITTED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(text);
    super::wake_loop();
}

/// The text committed since the last call, in order.
pub(crate) fn take_committed_text() -> Vec<String> {
    std::mem::take(&mut *COMMITTED.lock().unwrap_or_else(|p| p.into_inner()))
}

/// Registers `nativeInsets` and `nativeText`, and has the activity report the insets it already has.
pub(crate) fn attach() {
    let attached = with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveActivity")?;
        env.register_native_methods(
            &class,
            &[
                jni::NativeMethod {
                    name: "nativeInsets".into(),
                    sig: "([I)V".into(),
                    fn_ptr: native_insets as *mut std::ffi::c_void,
                },
                jni::NativeMethod {
                    name: "nativeText".into(),
                    sig: "(Ljava/lang/String;)V".into(),
                    fn_ptr: native_text as *mut std::ffi::c_void,
                },
            ],
        )?;
        env.call_static_method(&class, "attachInsets", "()V", &[])?;
        Ok(())
    });
    if let Err(error) = attached {
        log(LOG_WARN, &format!("tarve: window insets: {error}"));
    }
}
