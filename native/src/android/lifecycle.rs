//! `app.lifecycle()`: `dev.tarve.TarveActivity` reports its starts, resumes, pauses and stops
//! (`active` from onResume, `inactive` from onStart and onPause, `background` from onStop and
//! before its first start). The runtime follows them from android_main on, so the app's first
//! view compiles against the activity's state (`tarve_lifecycle`); once the app started they
//! reach it as `lifecycle` events, the first one the state at its start.

use super::permissions::load_class;
use super::{LOG_WARN, log, with_env};
use jni::JNIEnv;
use jni::objects::JClass;
use jni::sys::jint;
use serde_json::json;
use std::sync::Mutex;

/// The activity's state as TarveActivity last reported it: its ACTIVE (0), INACTIVE (1) or
/// BACKGROUND (2).
static STATE: Mutex<jint> = Mutex::new(0);

fn event(state: jint) -> serde_json::Value {
    let state = match state {
        0 => "active",
        1 => "inactive",
        _ => "background",
    };
    json!({"type": "lifecycle", "state": state})
}

extern "system" fn native_lifecycle(_: JNIEnv, _: JClass, state: jint) {
    let mut current = STATE.lock().unwrap_or_else(|p| p.into_inner());
    *current = state;
    // Before the app started nothing hears it: `started` sends the state then.
    crate::bridge::entry_points::emit(event(*current));
}

/// `tarve_lifecycle`: the activity's state now.
pub(crate) fn state() -> i32 {
    *STATE.lock().unwrap_or_else(|p| p.into_inner())
}

/// Called once the app's host exists (`tarve_start`): the state may have changed since the app's
/// first view read it. Under the lock a change takes, so it cannot overtake one.
pub(crate) fn started() {
    let current = STATE.lock().unwrap_or_else(|p| p.into_inner());
    crate::bridge::entry_points::emit(event(*current));
}

/// Called by android_main before the app runs: registers `nativeLifecycle`, which
/// `TarveActivity` calls with its state at once and with each change after it. Nothing outside
/// the activity's process.
pub(crate) fn attach() {
    if super::app().is_none() {
        return;
    }
    let attached = with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveActivity")?;
        env.register_native_methods(
            &class,
            &[jni::NativeMethod {
                name: "nativeLifecycle".into(),
                sig: "(I)V".into(),
                fn_ptr: native_lifecycle as *mut std::ffi::c_void,
            }],
        )?;
        env.call_static_method(&class, "attachLifecycle", "()V", &[])?;
        Ok(())
    });
    if let Err(error) = attached {
        log(LOG_WARN, &format!("tarve: lifecycle: {error}"));
    }
}
