//! The system bar icons follow the window's background (`dev.tarve.TarveSystemBars`): dark
//! icons over a light app, light icons over a dark one, unless the app chose them
//! (`setSystemBars({ icons })`; `crate::device::system_bar_look`).

use super::with_env;
use jni::objects::{JClass, JValue};
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// What the bars show: 0 unset, 1 light, 2 dark.
static APPLIED: AtomicU8 = AtomicU8::new(0);
/// The window's background (RGBA), opaque black until the first frame.
static BACKGROUND: AtomicU32 = AtomicU32::new(0x0000_00ff);
/// What the app chose: 0 follow the background, 1 light icons, 2 dark icons.
static ICONS: AtomicU8 = AtomicU8::new(0);

/// Sets the bars for a window background (`#rrggbb[aa]`); a call with the same answer is free.
pub(crate) fn follow_background(background: &str) {
    let rgba = crate::tree::color(background).to_rgba8();
    BACKGROUND.store(
        u32::from_be_bytes([rgba.r, rgba.g, rgba.b, rgba.a]),
        Ordering::Relaxed,
    );
    let _ = apply();
}

/// The app's choice of icons: 1 light (for a dark background), 2 dark, 0 back to following
/// the background.
pub(crate) fn set_icons(icons: u8) -> Result<(), String> {
    ICONS.store(icons, Ordering::Relaxed);
    apply()
}

fn apply() -> Result<(), String> {
    let background = BACKGROUND.load(Ordering::Relaxed).to_be_bytes();
    let light = crate::device::system_bar_look(background, ICONS.load(Ordering::Relaxed));
    let state = if light { 1 } else { 2 };
    if APPLIED.swap(state, Ordering::Relaxed) == state {
        return Ok(());
    }
    set_bars(light).inspect_err(|_| APPLIED.store(0, Ordering::Relaxed))
}

/// Light bars (dark icons) or dark ones (light icons).
fn set_bars(light: bool) -> Result<(), String> {
    with_env(|env, activity| {
        let loader = env
            .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
            .l()?;
        let name = env.new_string("dev.tarve.TarveSystemBars")?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        env.call_static_method(
            JClass::from(class),
            "setIcons",
            "(Landroid/app/Activity;Z)V",
            &[JValue::Object(activity), JValue::Bool(u8::from(light))],
        )?;
        Ok(())
    })
}
