//! The soft keyboard of a text field with keyboard hints (`keyboard_hints`): TarveActivity's
//! editor view, whose `EditorInfo` carries the field's input type and Enter action. Its
//! composition, commits and deletes come back here tagged with the session of the connection
//! that made them (`editor_session`) and wait for the event loop, which gives the current
//! session's to its field (`App::android_about_to_wait`); the Enter action comes as a key event.

use super::permissions::load_class;
use super::{LOG_WARN, log, with_env};
use crate::editor_session::Edit;
use jni::JNIEnv;
use jni::objects::{JClass, JString, JValue};
use jni::sys::{jboolean, jint};
use std::sync::Mutex;

static EDITS: Mutex<Vec<(u32, Edit)>> = Mutex::new(Vec::new());

fn queue(session: jint, edit: Edit) {
    EDITS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((session as u32, edit));
    if let Some(app) = super::app() {
        app.create_waker().wake();
    }
}

fn string(env: &mut JNIEnv, text: &JString) -> Option<String> {
    env.get_string(text).map(String::from).ok()
}

extern "system" fn native_compose(mut env: JNIEnv, _: JClass, session: jint, text: JString) {
    if let Some(text) = string(&mut env, &text) {
        queue(session, Edit::Compose(text));
    }
}

extern "system" fn native_commit(mut env: JNIEnv, _: JClass, session: jint, text: JString) {
    if let Some(text) = string(&mut env, &text) {
        queue(session, Edit::Commit(text));
    }
}

extern "system" fn native_delete(
    _: JNIEnv,
    _: JClass,
    session: jint,
    before: jint,
    after: jint,
    code_points: jboolean,
) {
    queue(
        session,
        Edit::Delete {
            before: before.max(0) as usize,
            after: after.max(0) as usize,
            code_points: code_points != 0,
        },
    );
}

/// The keyboard's edits since the last call, in order, with their sessions.
pub(crate) fn take_edits() -> Vec<(u32, Edit)> {
    std::mem::take(&mut *EDITS.lock().unwrap_or_else(|p| p.into_inner()))
}

/// Registers `nativeCompose`, `nativeCommit` and `nativeDelete`.
pub(crate) fn attach() {
    let attached = with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveActivity")?;
        env.register_native_methods(
            &class,
            &[
                jni::NativeMethod {
                    name: "nativeCompose".into(),
                    sig: "(ILjava/lang/String;)V".into(),
                    fn_ptr: native_compose as *mut std::ffi::c_void,
                },
                jni::NativeMethod {
                    name: "nativeCommit".into(),
                    sig: "(ILjava/lang/String;)V".into(),
                    fn_ptr: native_commit as *mut std::ffi::c_void,
                },
                jni::NativeMethod {
                    name: "nativeDelete".into(),
                    sig: "(IIIZ)V".into(),
                    fn_ptr: native_delete as *mut std::ffi::c_void,
                },
            ],
        )
    });
    if let Err(error) = attached {
        log(LOG_WARN, &format!("tarve: keyboard editor: {error}"));
    }
}

/// The soft keyboard serves the editor view, with `EditorInfo.inputType` `input_type` and
/// `imeOptions` `ime_options`, through a new connection of session `session`.
pub(crate) fn show(input_type: i32, ime_options: i32, session: u32) {
    let shown = with_env(|env, activity| {
        env.call_method(
            activity,
            "showEditor",
            "(III)V",
            &[
                JValue::Int(input_type),
                JValue::Int(ime_options),
                JValue::Int(session as i32),
            ],
        )?;
        Ok(())
    });
    if let Err(error) = shown {
        log(LOG_WARN, &format!("tarve: keyboard editor: {error}"));
    }
}

/// The editor view drops what it holds and the keyboard restarts on a new connection of
/// session `session`, as on a new field.
pub(crate) fn reset(session: u32) {
    let reset = with_env(|env, activity| {
        env.call_method(
            activity,
            "resetEditor",
            "(I)V",
            &[JValue::Int(session as i32)],
        )?;
        Ok(())
    });
    if let Err(error) = reset {
        log(LOG_WARN, &format!("tarve: keyboard editor: {error}"));
    }
}

/// Back to the native content view's keyboard, shown (`keyboard`) or hidden.
pub(crate) fn hide(keyboard: bool) {
    let hidden = with_env(|env, activity| {
        env.call_method(
            activity,
            "hideEditor",
            "(Z)V",
            &[JValue::Bool(u8::from(keyboard))],
        )?;
        Ok(())
    });
    if let Err(error) = hidden {
        log(LOG_WARN, &format!("tarve: keyboard editor: {error}"));
    }
}
