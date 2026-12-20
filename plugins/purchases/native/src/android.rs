//! Android: the bridge to the plugin's Java class (android/java/dev/tarve/plugins/purchases),
//! which runs the Play Billing Library. Nothing of the plugin runs as the app starts: its first
//! request (`purchases_open`) asks the Tarve runtime (libtarve_native.so's
//! `tarve_plugin_android_java`) for the JavaVM and the activity, loads the class through the
//! activity's class loader and registers its native method. Requests pass through as JSON, each
//! with the current activity (a purchase dialog's); Java answers through `nativeEmit`.

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM, NativeMethod};
use std::ffi::{c_char, c_void};
use std::sync::OnceLock;

const CLASS: &str = "dev.tarve.plugins.purchases.TarvePurchases";

/// `tarve_plugin_android_java` of the runtime: the JavaVM and the activity, 0; -1 before the activity started.
type RuntimeJava = unsafe extern "C" fn(vm: *mut *mut c_void, activity: *mut *mut c_void) -> i32;

struct Java {
    vm: JavaVM,
    class: GlobalRef,
    runtime: RuntimeJava,
}

static JAVA: OnceLock<Java> = OnceLock::new();

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}
const RTLD_NOW: i32 = 2;
const RTLD_NOLOAD: i32 = 4;

/// The runtime's function, from the libtarve_native.so this process already loaded.
fn runtime() -> Option<RuntimeJava> {
    // SAFETY: NUL-terminated names; RTLD_NOLOAD only finds a library already loaded.
    let symbol = unsafe {
        let library = dlopen(c"libtarve_native.so".as_ptr(), RTLD_NOW | RTLD_NOLOAD);
        if library.is_null() {
            return None;
        }
        dlsym(library, c"tarve_plugin_android_java".as_ptr())
    };
    // SAFETY: the runtime exports it with this signature.
    (!symbol.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, RuntimeJava>(symbol) })
}

/// The current activity, a global reference the runtime keeps.
fn activity(runtime: RuntimeJava) -> Option<(*mut c_void, *mut c_void)> {
    let (mut vm, mut activity) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: two writable pointers.
    (unsafe { runtime(&mut vm, &mut activity) } == 0).then_some((vm, activity))
}

fn start(runtime: RuntimeJava) -> Option<Java> {
    let (vm, activity) = activity(runtime)?;
    // SAFETY: the process's JavaVM.
    let vm = unsafe { JavaVM::from_raw(vm.cast()) }.ok()?;
    let class = {
        let mut env = vm.attach_current_thread_permanently().ok()?;
        let loaded = env.with_local_frame(8, |env| -> jni::errors::Result<GlobalRef> {
            // SAFETY: a global reference the runtime keeps; not deleted here.
            let activity = unsafe { JObject::from_raw(activity.cast()) };
            let loader = env
                .call_method(
                    &activity,
                    "getClassLoader",
                    "()Ljava/lang/ClassLoader;",
                    &[],
                )?
                .l()?;
            let name = env.new_string(CLASS)?;
            let class: JClass = env
                .call_method(
                    &loader,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?
                .into();
            let emit = NativeMethod {
                name: "nativeEmit".into(),
                sig: "(Ljava/lang/String;)V".into(),
                fn_ptr: native_emit as *mut c_void,
            };
            env.register_native_methods(&class, &[emit])?;
            let application = env
                .call_method(
                    &activity,
                    "getApplicationContext",
                    "()Landroid/content/Context;",
                    &[],
                )?
                .l()?;
            env.call_static_method(
                &class,
                "init",
                "(Landroid/content/Context;)V",
                &[JValue::Object(&application)],
            )?;
            env.new_global_ref(&class)
        });
        if loaded.is_err() && env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        loaded.ok()?
    };
    Some(Java { vm, class, runtime })
}

/// 0, or -2 when the runtime gives no Java access (not the Tarve runtime's process, or no
/// activity yet) and -3 when the plugin's class could not start (its Java missing from the APK).
pub(crate) fn open() -> i32 {
    if JAVA.get().is_some() {
        return 0;
    }
    let Some(runtime) = runtime() else {
        return -2;
    };
    if activity(runtime).is_none() {
        return -2;
    }
    match start(runtime) {
        Some(java) => {
            let _ = JAVA.set(java);
            0
        }
        None => -3,
    }
}

/// Hands one request, with the current activity, to `TarvePurchases.request(String, Activity)`, which answers through nativeEmit.
pub(crate) fn request(id: u64, json: &str) {
    let Some(java) = JAVA.get() else {
        crate::reply(
            id,
            Err(crate::Failure::new(
                "error",
                "The plugin's Java side is not started",
            )),
        );
        return;
    };
    let sent = (|| -> jni::errors::Result<()> {
        let mut env = java.vm.attach_current_thread_permanently()?;
        // This thread stays attached and never returns to Java: the frame frees each call's local references.
        let result = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
            let text = env.new_string(json)?;
            let current =
                activity(java.runtime).map_or(std::ptr::null_mut(), |(_, activity)| activity);
            // SAFETY: a global reference the runtime keeps, or null.
            let current = unsafe { JObject::from_raw(current.cast()) };
            let class: &JClass = java.class.as_obj().into();
            env.call_static_method(
                class,
                "request",
                "(Ljava/lang/String;Landroid/app/Activity;)V",
                &[JValue::Object(&text), JValue::Object(&current)],
            )?;
            Ok(())
        });
        if result.is_err() && env.exception_check()? {
            env.exception_describe()?;
            env.exception_clear()?;
        }
        result
    })();
    if let Err(error) = sent {
        crate::reply(
            id,
            Err(crate::Failure::new(
                "error",
                format!("TarvePurchases.request failed: {error}"),
            )),
        );
    }
}

/// `TarvePurchases.nativeEmit(String)`: an answer or a store change, already JSON.
extern "system" fn native_emit(mut env: JNIEnv, _class: JClass, message: JString) {
    if let Ok(text) = env.get_string(&message) {
        crate::emit(String::from(text).as_bytes());
    }
}
