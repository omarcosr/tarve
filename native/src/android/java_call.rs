//! `tarve_android_java_call`: a plugin's Java (package.json `tarve.android.java`, compiled into
//! the APK) called from the plugin's JavaScript through the plugin FFI, on the QuickJS runtime.

use super::*;
use jni::objects::JClass;

/// Calls `public static String <method>(android.content.Context, String)` of `class` (both
/// NUL-terminated UTF-8; the class by its binary name, `dev.acme.Scanner`) with the app's
/// Context (its activity, or the Application in a TarveHeadless run) and the `len` UTF-8 bytes
/// at `argument`, on the calling thread. Its answer (UTF-8; nothing for null) goes into a byte
/// handle (tarve_bytes_take): the handle, or 0 with tarve_last_error set to what could not be
/// found or to the exception the method threw.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_android_java_call(
    class: *const c_char,
    method: *const c_char,
    argument: *const u8,
    len: u32,
) -> u32 {
    let call = || -> Result<u32, String> {
        if class.is_null() || method.is_null() {
            return Err("tarve_android_java_call: a class and a method are required".into());
        }
        // SAFETY: NUL-terminated strings the caller keeps alive for the call.
        let (class, method) = unsafe { (CStr::from_ptr(class), CStr::from_ptr(method)) };
        let class = class.to_str().map_err(|e| e.to_string())?;
        let method = method.to_str().map_err(|e| e.to_string())?;
        let argument = match len {
            0 => String::new(),
            _ if argument.is_null() => {
                return Err("tarve_android_java_call: no argument buffer".into());
            }
            // SAFETY: the caller's `len` readable bytes, for the call.
            _ => String::from_utf8(
                unsafe { std::slice::from_raw_parts(argument, len as usize) }.to_vec(),
            )
            .map_err(|e| e.to_string())?,
        };
        let answer = with_env(|env, context| {
            let loader = env
                .call_method(context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
                .l()?;
            let name = env.new_string(class)?;
            let target = env
                .call_method(
                    &loader,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            let argument = env.new_string(&argument)?;
            let value = env
                .call_static_method(
                    JClass::from(target),
                    method,
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(context), JValue::Object(&argument)],
                )?
                .l()?;
            if value.is_null() {
                return Ok(String::new());
            }
            Ok(env.get_string(&JString::from(value))?.into())
        })?;
        Ok(crate::byte_handles::put(std::sync::Arc::from(
            answer.into_bytes(),
        )))
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)) {
        Ok(Ok(handle)) => handle,
        Ok(Err(message)) => {
            crate::bridge::entry_points::set_last_error(message);
            0
        }
        Err(_) => {
            crate::bridge::entry_points::set_last_error(
                "tarve_android_java_call: Rust panic".into(),
            );
            0
        }
    }
}
