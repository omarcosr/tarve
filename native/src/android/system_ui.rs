//! The phone services of crate::device on Android: the vibrator (`dev.tarve.TarveHaptics`), the
//! window's haptic feedback, the requested orientation and the system bars
//! (`dev.tarve.TarveSystemBars`). Java in packages/core/android/java.

use super::permissions::load_class;
use super::{LOG_WARN, log, with_env};
use jni::objects::JValue;

/// What `TarveHaptics.vibrate` answered.
pub(crate) enum Vibration {
    Played,
    NoVibrator,
    /// The APK does not declare VIBRATE.
    NotDeclared,
}

/// Plays the waveform (`timings` empty: stops).
pub(crate) fn vibrate(timings: &[i64]) -> Result<Vibration, String> {
    let status = with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveHaptics")?;
        let array = env.new_long_array(timings.len() as i32)?;
        env.set_long_array_region(&array, 0, timings)?;
        env.call_static_method(
            &class,
            "vibrate",
            "(Landroid/content/Context;[J)I",
            &[JValue::Object(activity), JValue::Object(&array)],
        )?
        .i()
    })
    .map_err(|error| {
        log(LOG_WARN, &format!("tarve: vibrate: {error}"));
        format!("Could not vibrate: {error}")
    })?;
    match status {
        0 => Ok(Vibration::Played),
        1 => Ok(Vibration::NoVibrator),
        2 => Ok(Vibration::NotDeclared),
        other => Err(format!("Could not vibrate: TarveHaptics answered {other}")),
    }
}

/// `View.performHapticFeedback` on the activity's window: false when the user's settings (or
/// the device) left it out.
pub(crate) fn haptic_feedback(constant: i32) -> Result<bool, String> {
    with_env(|env, activity| {
        let window = env
            .call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        if window.is_null() {
            return Ok(false);
        }
        let view = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        if view.is_null() {
            return Ok(false);
        }
        env.call_method(
            &view,
            "performHapticFeedback",
            "(I)Z",
            &[JValue::Int(constant)],
        )?
        .z()
    })
    .map_err(|error| format!("Could not play the haptic feedback: {error}"))
}

/// `Activity.setRequestedOrientation` (on the UI thread).
pub(crate) fn orientation(constant: i32) -> Result<(), String> {
    with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveSystemBars")?;
        env.call_static_method(
            &class,
            "orientation",
            "(Landroid/app/Activity;I)V",
            &[JValue::Object(activity), JValue::Int(constant)],
        )?;
        Ok(())
    })
    .map_err(|error| format!("Could not set the orientation: {error}"))
}

/// Shows or hides the bars and sets their behavior (`[status, navigation, behavior, icons]` as
/// crate::device::mobile reads them), and whether the UI is laid out under them.
pub(crate) fn system_bars(
    [status, navigation, behavior, icons]: [i32; 4],
    edge_to_edge: Option<bool>,
) -> Result<(), String> {
    if let Some(edge_to_edge) = edge_to_edge {
        super::insets::set_edge_to_edge(edge_to_edge)?;
    }
    if icons >= 0 {
        super::system_bars::set_icons(icons as u8)?;
    }
    if status < 0 && navigation < 0 && behavior < 0 {
        return Ok(());
    }
    with_env(|env, activity| {
        let class = load_class(env, activity, "dev.tarve.TarveSystemBars")?;
        env.call_static_method(
            &class,
            "apply",
            "(Landroid/app/Activity;III)V",
            &[
                JValue::Object(activity),
                JValue::Int(status),
                JValue::Int(navigation),
                JValue::Int(behavior),
            ],
        )?;
        Ok(())
    })
    .map_err(|error| format!("Could not change the system bars: {error}"))
}
