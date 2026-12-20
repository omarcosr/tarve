//! `dev.tarve.TarveHeadless.run(context, args)`: the app's JavaScript with no activity and no
//! window, for a plugin's background work (a JobService). The bundle runs on QuickJS as it does
//! at launch, with `args` after it in `process.argv`, until `process.exit` or until nothing is left
//! to run, and its exit code goes back to Java; `TarveHeadless.stop()` asks it to end (`process`
//! emits "SIGTERM"). One run per process, in a process that runs no
//! Tarve activity (the service's `android:process`): the runtime's state is the process's.

use super::*;
use jni::objects::{GlobalRef, JClass, JObjectArray};
use jni::sys::jint;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

#[link(name = "android")]
unsafe extern "C" {
    fn AAssetManager_fromJava(
        env: *mut jni::sys::JNIEnv,
        manager: jni::sys::jobject,
    ) -> *mut c_void;
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_tarve_TarveHeadless_run<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    context: JObject<'local>,
    args: JObjectArray<'local>,
) -> jint {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(&mut env, &context, &args)
    }))
    .unwrap_or_else(|_| Err("TarveHeadless.run: Rust panic".into()));
    match result {
        Ok(code) => code,
        Err(message) => {
            let _ = env.throw_new("java/lang/IllegalStateException", message);
            0
        }
    }
}

/// `TarveHeadless.stop()`: any thread, before or during the run.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_tarve_TarveHeadless_stop<'local>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
) {
    qjs::request_stop();
}

fn run(env: &mut JNIEnv, context: &JObject, args: &JObjectArray) -> Result<i32, String> {
    static RAN: AtomicBool = AtomicBool::new(false);
    if APP.get().is_some() {
        return Err("TarveHeadless.run: the app's activity runs in this process; run it in a process of its own (android:process)".into());
    }
    if RAN.swap(true, Ordering::SeqCst) {
        return Err("TarveHeadless.run runs once per process: end the process after it".into());
    }
    let error = |error: jni::errors::Error| error.to_string();
    let application = env
        .call_method(
            context,
            "getApplicationContext",
            "()Landroid/content/Context;",
            &[],
        )
        .and_then(|value| value.l())
        .map_err(error)?;
    let package = env
        .call_method(&application, "getPackageName", "()Ljava/lang/String;", &[])
        .and_then(|value| value.l())
        .and_then(|name| env.get_string(&JString::from(name)).map(String::from))
        .map_err(error)?;
    // android_main's NativeActivity starts in the main process, named after the package: a
    // runtime started there first would keep it from starting.
    let cmdline = std::fs::read("/proc/self/cmdline").map_err(|e| e.to_string())?;
    let process = cmdline.split(|&byte| byte == 0).next().unwrap_or_default();
    if process == package.as_bytes() {
        return Err("TarveHeadless.run: this is the app's main process, where its activity runs; run it in a process of its own (android:process)".into());
    }
    let application: &'static GlobalRef =
        Box::leak(Box::new(env.new_global_ref(application).map_err(error)?));
    let vm = env.get_java_vm().map_err(error)?;
    // SAFETY: the process's VM and a global reference kept for the process's life; no activity
    // initialised ndk-context in this process (checked above), and RAN makes this the only call.
    unsafe {
        ndk_context::initialize_android_context(
            vm.get_java_vm_pointer().cast(),
            application.as_obj().as_raw().cast(),
        )
    };
    forward_stdio();
    let directory = |env: &mut JNIEnv, external: bool| -> jni::errors::Result<Option<String>> {
        let file = if external {
            env.call_method(
                application.as_obj(),
                "getExternalFilesDir",
                "(Ljava/lang/String;)Ljava/io/File;",
                &[JValue::Object(&JObject::null())],
            )?
        } else {
            env.call_method(application.as_obj(), "getFilesDir", "()Ljava/io/File;", &[])?
        }
        .l()?;
        if file.is_null() {
            return Ok(None);
        }
        let path = env
            .call_method(&file, "getAbsolutePath", "()Ljava/lang/String;", &[])?
            .l()?;
        Ok(Some(env.get_string(&JString::from(path))?.into()))
    };
    let files = directory(env, false)
        .map_err(error)?
        .ok_or("the app has no internal files directory")?;
    let external = directory(env, true).map_err(error)?;
    configure_environment(Some(files.clone()));
    let manager = env
        .call_method(
            application.as_obj(),
            "getAssets",
            "()Landroid/content/res/AssetManager;",
            &[],
        )
        .and_then(|value| value.l())
        .and_then(|manager| env.new_global_ref(manager))
        .map_err(error)?;
    // SAFETY: a live env and AssetManager; the native manager lives as long as the Java one,
    // which `manager` holds until the run has ended.
    let native = unsafe { AAssetManager_fromJava(env.get_raw(), manager.as_obj().as_raw()) };
    let assets = unsafe {
        ndk::asset::AssetManager::from_ptr(
            NonNull::new(native.cast()).ok_or("the app has no AssetManager")?,
        )
    };
    let mut list = Vec::new();
    if !args.is_null() {
        for index in 0..env.get_array_length(args).map_err(error)? {
            let item = env.get_object_array_element(args, index).map_err(error)?;
            list.push(env.get_string(&JString::from(item)).map_err(error)?.into());
        }
    }
    let launch = qjs::Launch {
        assets,
        files_dir: PathBuf::from(files),
        external_dir: external.map(PathBuf::from),
        args: list,
        headless: true,
    };
    let code = std::thread::Builder::new()
        .name("tarve-headless".into())
        // QuickJS recurses on the native stack, as on the activity's app thread.
        .stack_size(32 << 20)
        .spawn(move || qjs::run(&launch))
        .map_err(|e| format!("could not start the app thread: {e}"))?
        .join()
        .map_err(|_| "the app thread panicked".to_string())?;
    drop(manager);
    code
}
