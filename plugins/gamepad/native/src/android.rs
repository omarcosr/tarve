//! Android: the activity's own input. Tarve's runtime hands every key and motion event to the
//! observer this library sets (`tarve_android_input_observer`) before it handles them, and
//! reports input devices as they come and go. Controllers are the devices with the gamepad or
//! joystick source; their buttons (`KEYCODE_BUTTON_*`, the D-pad keys) and axes (sticks on
//! X/Y and Z/RZ, triggers, hat) become the W3C standard layout, as Chrome maps them on Android.
//! Names, ids and the vibrators come from `android.view.InputDevice` over JNI.

use crate::android_keys::{DpadKeys, SOURCE_GAMEPAD, is_controller, standard_button};
use crate::pad::{
    FLAG_RUMBLE, FLAG_STANDARD, Pad, Presses, Rumble, Rumbled, STANDARD_AXES, STANDARD_BUTTONS,
    button,
};
use crate::{BACKEND_ANDROID, Backend};
use jni::objects::{JObject, JValue};
use jni::{JNIEnv, JavaVM};
use std::ffi::{CStr, c_void};
use std::sync::Mutex;

const AINPUT_EVENT_TYPE_KEY: i32 = 1;
const AINPUT_EVENT_TYPE_MOTION: i32 = 2;
const AKEY_EVENT_ACTION_DOWN: i32 = 0;
const AKEY_EVENT_ACTION_UP: i32 = 1;
const ADDED: u32 = 1;
const REMOVED: u32 = 2;

const AXIS_X: i32 = 0;
const AXIS_Y: i32 = 1;
const AXIS_Z: i32 = 11;
const AXIS_RZ: i32 = 14;
const AXIS_HAT_X: i32 = 15;
const AXIS_HAT_Y: i32 = 16;
const AXIS_LTRIGGER: i32 = 17;
const AXIS_RTRIGGER: i32 = 18;
const AXIS_GAS: i32 = 22;
const AXIS_BRAKE: i32 = 23;

#[link(name = "android")]
unsafe extern "C" {
    fn AInputEvent_getType(event: *const c_void) -> i32;
    fn AInputEvent_getSource(event: *const c_void) -> i32;
    fn AKeyEvent_getAction(event: *const c_void) -> i32;
    fn AKeyEvent_getKeyCode(event: *const c_void) -> i32;
    fn AMotionEvent_getAxisValue(event: *const c_void, axis: i32, pointer_index: usize) -> f32;
}

unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
}
const RTLD_NOW: i32 = 2;
const RTLD_NOLOAD: i32 = 4;

struct Device {
    pad: Pad,
    /// Buttons held as keys, and as axes (triggers, hat): a button is held when either holds it.
    keys: [f32; STANDARD_BUTTONS],
    axes_buttons: [f32; STANDARD_BUTTONS],
    presses: Presses,
}

struct Shared {
    devices: Vec<(i32, Device)>,
    dpad_keys: DpadKeys,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

/// `gamepad_take_dpad_keys` while watching.
pub fn take_dpad_keys(id: u32, take: bool) {
    if let Some(shared) = shared().as_mut() {
        shared.dpad_keys.set(id, take);
    }
}

struct Runtime {
    observe: extern "C" fn(usize) -> i32,
    vm: JavaVM,
}

static RUNTIME: Mutex<Option<&'static Runtime>> = Mutex::new(None);

fn runtime() -> Result<&'static Runtime, String> {
    let mut slot = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = *slot {
        return Ok(runtime);
    }
    // SAFETY: the runtime library this process already loaded, by its soname.
    let library = unsafe { dlopen(c"libtarve_native.so".as_ptr(), RTLD_NOW | RTLD_NOLOAD) };
    if library.is_null() {
        return Err("the Tarve runtime library is not loaded in this process (Bun on Android runs apps in another process)".into());
    }
    let symbol = |name: &CStr| {
        // SAFETY: a symbol of the loaded library.
        let address = unsafe { dlsym(library, name.as_ptr()) };
        (!address.is_null()).then_some(address).ok_or_else(|| {
            format!(
                "this Tarve runtime has no {}: update @tarve/core",
                name.to_string_lossy()
            )
        })
    };
    let observe = symbol(c"tarve_android_input_observer")?;
    let java_vm = symbol(c"tarve_android_java_vm")?;
    // SAFETY: the runtime's C ABI (native/src/android/input_observer.rs).
    let java_vm: extern "C" fn() -> *mut c_void = unsafe { std::mem::transmute(java_vm) };
    let vm = unsafe { JavaVM::from_raw(java_vm().cast()) }.map_err(|error| error.to_string())?;
    let runtime = Box::leak(Box::new(Runtime {
        observe: unsafe {
            std::mem::transmute::<*mut c_void, extern "C" fn(usize) -> i32>(observe)
        },
        vm,
    }));
    *slot = Some(runtime);
    Ok(runtime)
}

fn with_env<T>(f: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<T>) -> Option<T> {
    let runtime = runtime().ok()?;
    let mut env = runtime.vm.attach_current_thread().ok()?;
    let result = f(&mut env);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    result.ok()
}

/// `InputDevice.getDevice(id)`'s name, vendor and product ids, sources and whether it vibrates.
fn device_info(id: i32) -> Option<(String, u16, u16, i32, bool)> {
    with_env(|env| {
        let device = env
            .call_static_method(
                "android/view/InputDevice",
                "getDevice",
                "(I)Landroid/view/InputDevice;",
                &[JValue::Int(id)],
            )?
            .l()?;
        if device.is_null() {
            return Ok(None);
        }
        let name = env
            .call_method(&device, "getName", "()Ljava/lang/String;", &[])?
            .l()?;
        let name: String = env.get_string(&name.into())?.into();
        let vendor = env.call_method(&device, "getVendorId", "()I", &[])?.i()?;
        let product = env.call_method(&device, "getProductId", "()I", &[])?.i()?;
        let sources = env.call_method(&device, "getSources", "()I", &[])?.i()?;
        let vibrator = env
            .call_method(&device, "getVibrator", "()Landroid/os/Vibrator;", &[])?
            .l()?;
        let vibrates =
            !vibrator.is_null() && env.call_method(&vibrator, "hasVibrator", "()Z", &[])?.z()?;
        Ok(Some((
            name,
            vendor as u16,
            product as u16,
            sources,
            vibrates,
        )))
    })
    .flatten()
}

fn shared() -> std::sync::MutexGuard<'static, Option<Shared>> {
    SHARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The device's index, adding it (a controller seen for the first time) when `source` says it is one.
fn device_index(shared: &mut Shared, id: i32, source: i32) -> Option<usize> {
    if let Some(index) = shared.devices.iter().position(|(device, _)| *device == id) {
        return Some(index);
    }
    if !is_controller(source) {
        return None;
    }
    let (name, vendor, product, _, vibrates) =
        device_info(id).unwrap_or_else(|| ("Android controller".into(), 0, 0, source, false));
    let flags = FLAG_STANDARD | if vibrates { FLAG_RUMBLE } else { 0 };
    shared.devices.push((
        id,
        Device {
            pad: Pad::new(
                name,
                vendor,
                product,
                flags,
                STANDARD_BUTTONS,
                STANDARD_AXES,
            ),
            keys: [0.0; STANDARD_BUTTONS],
            axes_buttons: [0.0; STANDARD_BUTTONS],
            presses: Presses::default(),
        },
    ));
    Some(shared.devices.len() - 1)
}

/// Returns 1 for an event that is this library's alone (`Shared::dpad_keys`), else 0.
unsafe extern "C" fn observe(kind: u32, device_id: i32, event: *const c_void) -> i32 {
    let mut guard = shared();
    let Some(shared) = guard.as_mut() else {
        return 0;
    };
    let mut taken = false;
    let changed = match kind {
        0 => {
            // SAFETY: a live event for this call.
            let source = unsafe { AInputEvent_getSource(event) };
            if !is_controller(source) {
                return 0;
            }
            let Some(index) = device_index(shared, device_id, source) else {
                return 0;
            };
            let device = &mut shared.devices[index].1;
            match unsafe { AInputEvent_getType(event) } {
                AINPUT_EVENT_TYPE_KEY => {
                    let action = unsafe { AKeyEvent_getAction(event) };
                    let key_code = unsafe { AKeyEvent_getKeyCode(event) };
                    taken = shared.dpad_keys.takes(device.pad.id, key_code);
                    let Some(button) = standard_button(key_code) else {
                        return 0;
                    };
                    match action {
                        AKEY_EVENT_ACTION_DOWN => device.keys[button] = 1.0,
                        AKEY_EVENT_ACTION_UP => device.keys[button] = 0.0,
                        _ => return i32::from(taken),
                    }
                }
                AINPUT_EVENT_TYPE_MOTION => {
                    let axis = |axis: i32| unsafe { AMotionEvent_getAxisValue(event, axis, 0) };
                    device.pad.axes = vec![axis(AXIS_X), axis(AXIS_Y), axis(AXIS_Z), axis(AXIS_RZ)];
                    device.axes_buttons[button::LEFT_TRIGGER] =
                        axis(AXIS_LTRIGGER).max(axis(AXIS_BRAKE)).clamp(0.0, 1.0);
                    device.axes_buttons[button::RIGHT_TRIGGER] =
                        axis(AXIS_RTRIGGER).max(axis(AXIS_GAS)).clamp(0.0, 1.0);
                    let (hat_x, hat_y) = (axis(AXIS_HAT_X), axis(AXIS_HAT_Y));
                    device.axes_buttons[button::DPAD_LEFT] = f32::from(u8::from(hat_x < -0.5));
                    device.axes_buttons[button::DPAD_RIGHT] = f32::from(u8::from(hat_x > 0.5));
                    device.axes_buttons[button::DPAD_UP] = f32::from(u8::from(hat_y < -0.5));
                    device.axes_buttons[button::DPAD_DOWN] = f32::from(u8::from(hat_y > 0.5));
                }
                _ => return 0,
            }
            for (index, value) in device.pad.buttons.iter_mut().enumerate() {
                *value = device.keys[index].max(device.axes_buttons[index]);
            }
            device.presses.note(&device.pad.buttons);
            true
        }
        ADDED => {
            device_info(device_id).is_some_and(|(_, _, _, sources, _)| is_controller(sources)) && {
                let known = shared.devices.len();
                device_index(shared, device_id, SOURCE_GAMEPAD);
                shared.devices.len() != known
            }
        }
        REMOVED => {
            let known = shared.devices.len();
            shared.devices.retain(|(device, _)| *device != device_id);
            shared.devices.len() != known
        }
        _ => false,
    };
    drop(guard);
    if changed {
        crate::wake();
    }
    i32::from(taken)
}

pub struct Android;

pub fn start() -> Result<Box<dyn Backend>, String> {
    let runtime = runtime()?;
    *shared() = Some(Shared {
        devices: Vec::new(),
        dpad_keys: DpadKeys::default(),
    });
    if (runtime.observe)(observe as *const () as usize) != 0 {
        *shared() = None;
        return Err("Tarve's runtime observes no input outside an Android activity".into());
    }
    Ok(Box::new(Android))
}

impl Drop for Android {
    fn drop(&mut self) {
        if let Ok(runtime) = runtime() {
            (runtime.observe)(0);
        }
        let devices = shared()
            .take()
            .map(|shared| shared.devices)
            .unwrap_or_default();
        // Unwatching mid-rumble leaves no motor running.
        for (device, _) in devices
            .iter()
            .filter(|(_, device)| device.pad.flags & FLAG_RUMBLE != 0)
        {
            vibrate(*device, Rumble::default());
        }
    }
}

/// Plays `rumble` (stops the motors for a stop) on input device `device`'s vibrator; false when
/// it has none.
fn vibrate(device: i32, rumble: Rumble) -> bool {
    with_env(|env| {
        let input = env
            .call_static_method(
                "android/view/InputDevice",
                "getDevice",
                "(I)Landroid/view/InputDevice;",
                &[JValue::Int(device)],
            )?
            .l()?;
        if input.is_null() {
            return Ok(false);
        }
        let vibrator = env
            .call_method(&input, "getVibrator", "()Landroid/os/Vibrator;", &[])?
            .l()?;
        if vibrator.is_null() {
            return Ok(false);
        }
        if rumble.is_stop() {
            env.call_method(&vibrator, "cancel", "()V", &[])?;
            return Ok(true);
        }
        // One motor here: the stronger request drives it.
        let strength = rumble.strong.max(rumble.weak);
        let amplitude = ((strength * 255.0).round() as i32).clamp(1, 255);
        let effect: JObject = env
            .call_static_method(
                "android/os/VibrationEffect",
                "createOneShot",
                "(JI)Landroid/os/VibrationEffect;",
                &[
                    JValue::Long(rumble.duration_ms.into()),
                    JValue::Int(amplitude),
                ],
            )?
            .l()?;
        env.call_method(
            &vibrator,
            "vibrate",
            "(Landroid/os/VibrationEffect;)V",
            &[JValue::Object(&effect)],
        )?;
        Ok(true)
    })
    .unwrap_or(false)
}

impl Backend for Android {
    fn kind(&self) -> u32 {
        BACKEND_ANDROID
    }

    fn poll(&mut self, pads: &mut Vec<Pad>) -> bool {
        pads.clear();
        let mut again = false;
        if let Some(shared) = shared().as_mut() {
            for (_, device) in &mut shared.devices {
                let mut pad = device.pad.clone();
                again |= device.presses.show(&mut pad.buttons);
                pads.push(pad);
            }
        }
        again
    }

    fn rumble(&mut self, _pads: &[Pad], id: u32, rumble: Rumble) -> Rumbled {
        let device = shared().as_ref().and_then(|shared| {
            shared
                .devices
                .iter()
                .find(|(_, device)| device.pad.id == id)
                .map(|(device, entry)| (*device, entry.pad.flags))
        });
        let Some((device, flags)) = device else {
            return Rumbled::NoPad;
        };
        if flags & FLAG_RUMBLE == 0 {
            return Rumbled::Unsupported;
        }
        if vibrate(device, rumble) {
            Rumbled::Played
        } else {
            Rumbled::Unsupported
        }
    }
}
