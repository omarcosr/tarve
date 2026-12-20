//! Android: Firebase Cloud Messaging through the plugin's Java (`dev.tarve.push.TarvePush`,
//! android/java). The app's process loads this library from Java at its start
//! (`TarvePushInit`, a ContentProvider): `JNI_OnLoad` keeps the VM and the class, whose loader a
//! thread attached later (the app's JavaScript, on QuickJS's thread) would not find. The
//! QuickJS runtime opens the same library by name and calls the C ABI, which calls into Java;
//! Java hands events back through `nativeEvent`.

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{JNI_FALSE, JNI_TRUE, JNI_VERSION_1_6, jboolean, jint};
use jni::{JNIEnv, JavaVM, NativeMethod};
use serde_json::{Value, json};
use std::ffi::c_void;
use std::sync::OnceLock;

static VM: OnceLock<JavaVM> = OnceLock::new();
static CLASS: OnceLock<GlobalRef> = OnceLock::new();

const NOT_LOADED: &str = "the plugin's Android part is not in this app (build it with tarve build and @tarve/plugin-push among its dependencies; Android's --runtime bun runs the app's JavaScript in another process, where it cannot reach FCM)";

/// Called by System.loadLibrary (TarvePushInit), with the app's class loader.
#[unsafe(no_mangle)]
pub extern "system" fn JNI_OnLoad(vm: JavaVM, _: *mut c_void) -> jint {
    let loaded = (|| -> jni::errors::Result<()> {
        let mut env = vm.get_env()?;
        let class = env.find_class("dev/tarve/push/TarvePush")?;
        env.register_native_methods(
            &class,
            &[NativeMethod {
                name: "nativeEvent".into(),
                sig: "(Ljava/lang/String;)Z".into(),
                fn_ptr: native_event as *mut c_void,
            }],
        )?;
        let _ = CLASS.set(env.new_global_ref(class)?);
        Ok(())
    })();
    if loaded.is_ok() {
        let _ = VM.set(vm);
    }
    JNI_VERSION_1_6
}

extern "system" fn native_event(mut env: JNIEnv, _: JClass, json: JString) -> jboolean {
    let Ok(text) = env.get_string(&json).map(String::from) else {
        return JNI_FALSE;
    };
    if crate::emit_text(&text) {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// Calls a static method of TarvePush on this thread (attached as a daemon while it lives),
/// turning a Java exception into its message.
fn call<T>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Result<T, String> {
    let (Some(vm), Some(class)) = (VM.get(), CLASS.get()) else {
        return Err(NOT_LOADED.into());
    };
    let mut env = vm
        .attach_current_thread_as_daemon()
        .map_err(|error| error.to_string())?;
    let class = <&JClass>::from(class.as_obj());
    let result = f(&mut env, class);
    if env.exception_check().unwrap_or(false) {
        let throwable = env.exception_occurred().ok();
        let _ = env.exception_clear();
        let message = throwable
            .and_then(|throwable| {
                let text = env
                    .call_method(&throwable, "toString", "()Ljava/lang/String;", &[])
                    .ok()?
                    .l()
                    .ok()?;
                env.get_string(&JString::from(text)).ok().map(String::from)
            })
            .unwrap_or_else(|| "a Java exception".into());
        return Err(message);
    }
    result.map_err(|error| error.to_string())
}

pub(crate) fn support() -> Value {
    let answer = call(|env, class| {
        let text = env
            .call_static_method(class, "support", "()Ljava/lang/String;", &[])?
            .l()?;
        Ok(env.get_string(&JString::from(text))?.into())
    });
    match answer.map(|text: String| serde_json::from_str::<Value>(&text)) {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            json!({"supported": false, "reason": format!("the plugin's Java answered {error}")})
        }
        Err(reason) => json!({"supported": false, "reason": reason}),
    }
}

pub(crate) fn start() -> Result<(), String> {
    call(|env, class| {
        env.call_static_method(class, "start", "()V", &[])
            .map(|_| ())
    })
}

pub(crate) fn command(command: Value) -> Result<(), String> {
    let text = command.to_string();
    call(|env, class| {
        let text = env.new_string(text)?;
        env.call_static_method(
            class,
            "command",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&JObject::from(text))],
        )
        .map(|_| ())
    })
}

pub(crate) fn stop() {
    let _ = call(|env, class| {
        env.call_static_method(class, "stop", "()V", &[])
            .map(|_| ())
    });
}
