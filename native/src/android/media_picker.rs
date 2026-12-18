//! The photo picker (`dev.tarve.TarveMediaPicker`, packages/core/android/java): Android's own
//! (`MediaStore.ACTION_PICK_IMAGES`, what androidx PickVisualMedia opens) where the system has
//! it, else the document picker filtered to images and videos. It answers into the bridge's
//! event queue as `pickMedia` with the `content://` URIs picked, which the app reads as files.

use super::permissions::load_class;
use super::{LOG_WARN, log, with_env};
use crate::protocol::requests::PickMedia;
use jni::JNIEnv;
use jni::objects::{JClass, JObject, JObjectArray, JString, JValue};

extern "system" fn native_result(
    mut env: JNIEnv,
    _: JClass,
    request: JString,
    uris: JObjectArray,
    error: JString,
) {
    let Ok(request_id) = env.get_string(&request).map(String::from) else {
        return;
    };
    let count = env.get_array_length(&uris).unwrap_or(0);
    let uris: Vec<String> = (0..count)
        .filter_map(|index| {
            let uri = JString::from(env.get_object_array_element(&uris, index).ok()?);
            env.get_string(&uri).map(String::from).ok()
        })
        .collect();
    let error = (!error.is_null())
        .then(|| env.get_string(&error).map(String::from).ok())
        .flatten();
    crate::bridge::entry_points::emit(crate::device::pick_media_event(
        &request_id,
        &uris,
        error.as_deref(),
        true,
    ));
}

/// Opens the picker; Err when it cannot start (the request then fails at once).
pub(crate) fn start(request: &PickMedia, mime: Option<&str>) -> Result<(), String> {
    with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveMediaPicker")?;
        env.register_native_methods(
            &class,
            &[jni::NativeMethod {
                name: "nativeResult".into(),
                sig: "(Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)V".into(),
                fn_ptr: native_result as *mut std::ffi::c_void,
            }],
        )?;
        let id = env.new_string(&request.request_id)?;
        let mime = match mime {
            Some(mime) => JObject::from(env.new_string(mime)?),
            None => JObject::null(),
        };
        env.call_static_method(
            &class,
            "pick",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;ZI)V",
            &[
                JValue::Object(activity),
                JValue::Object(&id),
                JValue::Object(&mime),
                JValue::Bool(request.multiple.into()),
                JValue::Int(request.max.map_or(0, |max| max.min(i32::MAX as u32) as i32)),
            ],
        )?;
        Ok(())
    })
    .map_err(|error| {
        log(LOG_WARN, &format!("tarve: pickMedia: {error}"));
        format!("Could not open the photo picker: {error}")
    })
}
