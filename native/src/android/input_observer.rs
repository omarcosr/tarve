//! Raw input for plugin libraries (a game controller plugin): the activity's key and motion
//! events as `AInputEvent*`, before the runtime handles them, and the input devices that come
//! and go (`InputManager.InputDeviceListener`, through `dev.tarve.TarveActivity`). Nothing is
//! read or registered until a library sets an observer.

use super::permissions::load_class;
use super::{LOG_WARN, log, with_env};
use jni::JNIEnv;
use jni::objects::{JClass, JValue};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use winit::platform::android::activity::input::set_raw_input_observer;

/// `unsafe extern "C" fn(kind: u32, device_id: i32, event: *const AInputEvent) -> i32`; 0 for none.
static OBSERVER: AtomicUsize = AtomicUsize::new(0);

pub const INPUT_EVENT: u32 = 0;

type Observer = unsafe extern "C" fn(kind: u32, device_id: i32, event: *const c_void) -> i32;

fn observer() -> Option<Observer> {
    let observer = OBSERVER.load(Ordering::Acquire);
    // SAFETY: an address `tarve_android_input_observer` stored.
    (observer != 0).then(|| unsafe { std::mem::transmute::<usize, Observer>(observer) })
}

unsafe extern "C" fn raw_event(event: *const c_void) -> bool {
    unsafe extern "C" {
        fn AInputEvent_getDeviceId(event: *const c_void) -> i32;
    }
    // SAFETY: a live event the input queue handed out.
    observer().is_some_and(
        |observer| unsafe { observer(INPUT_EVENT, AInputEvent_getDeviceId(event), event) } != 0,
    )
}

extern "system" fn native_input_device(_env: JNIEnv, _: JClass, change: i32, id: i32) {
    if let Some(observer) = observer() {
        // SAFETY: as `raw_event`; no event comes with a device change.
        unsafe { observer(change as u32, id, std::ptr::null()) };
    }
}

fn watch_devices(watch: bool) -> Result<(), String> {
    with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveActivity")?;
        if watch {
            env.register_native_methods(
                &class,
                &[jni::NativeMethod {
                    name: "nativeInputDevice".into(),
                    sig: "(II)V".into(),
                    fn_ptr: native_input_device as *mut c_void,
                }],
            )?;
        }
        env.call_static_method(
            &class,
            "watchInputDevices",
            "(Landroid/app/Activity;Z)V",
            &[JValue::Object(activity), JValue::Bool(watch.into())],
        )?;
        Ok(())
    })
}

/// Sets the observer of raw input, or clears it with 0: `observer(kind, device_id, event)` with
/// kind 0 for each key and motion event (`event`: its `AInputEvent*`, valid for the call) on the
/// thread that runs the activity's input queue, before the runtime handles it; kind 1, 2 or 3
/// when input device `device_id` was added, removed or changed (`event` null), on the
/// activity's UI thread, starting with every device already there. The observer returns 0, or
/// nonzero for an event that is its alone: the runtime finishes it as handled and never acts on
/// it. Returns 0, or -1 outside an Android activity's process.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_android_input_observer(observer: usize) -> i32 {
    if super::app().is_none() {
        return -1;
    }
    let previous = OBSERVER.swap(observer, Ordering::AcqRel);
    if (previous == 0) == (observer == 0) {
        return 0;
    }
    set_raw_input_observer(
        (observer != 0).then_some(raw_event as unsafe extern "C" fn(*const c_void) -> bool),
    );
    if let Err(error) = watch_devices(observer != 0) {
        log(LOG_WARN, &format!("tarve: input devices: {error}"));
    }
    0
}

/// The process's `JavaVM*`, for a plugin library's JNI calls.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_android_java_vm() -> *mut c_void {
    ndk_context::android_context().vm()
}
