//! What the system asks of the UI: the text size (Android's font scale), whether to animate and
//! how much contrast. Process-wide like the settings they mirror. The runtime reads them when its
//! window opens and when the system says they may have changed, and sends them to the app as an
//! `environment` event; `TARVE_FONT_SCALE`, `TARVE_REDUCED_MOTION` and `TARVE_HIGH_CONTRAST`
//! override them.

use crate::protocol::{Node, StyleKey, StyleRead, StyleValue, View};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static TEXT_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);
static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);

/// How much larger than its style the system wants text: 1 unless it asks otherwise.
pub(crate) fn text_scale() -> f32 {
    #[cfg(test)]
    if let Some(scale) = TEST_TEXT_SCALE.get() {
        return scale;
    }
    f32::from_bits(TEXT_SCALE.load(Ordering::Relaxed))
}

#[cfg(test)]
thread_local! {
    /// A test's own `text_scale`: the setting is process-wide and tests run in parallel.
    static TEST_TEXT_SCALE: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// The system's text size `scale` on this test's thread until the guard drops.
#[cfg(test)]
pub(crate) fn scale_text_for_test(scale: f32) -> impl Drop {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_TEXT_SCALE.set(None);
        }
    }
    TEST_TEXT_SCALE.set(Some(scale));
    Restore
}

/// The system asks for no animation: style transitions apply at once.
pub(crate) fn reduced_motion() -> bool {
    #[cfg(test)]
    if let Some(reduced) = TEST_REDUCED_MOTION.get() {
        return reduced;
    }
    REDUCED_MOTION.load(Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    /// A test's own `reduced_motion`: the setting is process-wide and tests run in parallel.
    static TEST_REDUCED_MOTION: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Reduced motion on this test's thread until the guard drops.
#[cfg(test)]
pub(crate) fn reduce_motion_for_test() -> impl Drop {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_REDUCED_MOTION.set(None);
        }
    }
    TEST_REDUCED_MOTION.set(Some(true));
    Restore
}

/// A style's `fontSize` scaled by the system's text size.
pub(crate) fn scaled(size: Option<f64>) -> Option<f32> {
    size.map(|size| size as f32 * text_scale())
}

/// A hasher seeded with the text scale: what text shapes from changes with it.
pub(crate) fn scaled_hasher() -> std::hash::DefaultHasher {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&text_scale().to_bits(), &mut hasher);
    hasher
}

/// CSS `line-height`: a number is a multiple of each run's font size, `"Npx"` a length, scaled by
/// the system's text size as font sizes are (or lines would be too short for their glyphs).
pub(crate) fn line_height(value: View<'_>, fallback: f32) -> parley::LineHeight {
    if let Some(multiple) = value.as_f64().map(|n| n as f32).filter(|n| n.is_finite()) {
        return parley::LineHeight::FontSizeRelative(multiple);
    }
    let px = match value.value() {
        Some(&StyleValue::Length(px, tarve_style::Unit::Px)) => Some(px as f32),
        _ => value
            .as_str()
            .and_then(|value| value.strip_suffix("px"))
            .and_then(|px| px.trim().parse::<f32>().ok()),
    };
    px.filter(|px| px.is_finite() && *px >= 0.0)
        .map_or(parley::LineHeight::FontSizeRelative(fallback), |px| {
            parley::LineHeight::Absolute(px * text_scale())
        })
}

/// The height of a line of text set at `font_size` under `line_height`.
pub(crate) fn line_box(line_height: parley::LineHeight, font_size: f32) -> f32 {
    match line_height {
        parley::LineHeight::Absolute(px) => px,
        parley::LineHeight::FontSizeRelative(multiple)
        | parley::LineHeight::MetricsRelative(multiple) => multiple * font_size,
    }
}

impl Node {
    /// `fontSize` (or the kind's default) scaled by the system's text size.
    pub fn font_size(&self, fallback: f32) -> f32 {
        self.number(StyleKey::FontSize, fallback) * text_scale()
    }
    /// `lineHeight` (`fallback` when unset: a multiple), see `line_height`.
    pub fn line_height(&self, fallback: f32) -> parley::LineHeight {
        line_height(self.style.at(StyleKey::LineHeight), fallback)
    }
    /// The height of a line of this text set at `font_size`.
    pub fn line_height_px(&self, font_size: f32, fallback: f32) -> f32 {
        line_box(self.line_height(fallback), font_size)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Environment {
    pub(crate) text_scale: f32,
    pub(crate) reduced_motion: bool,
    /// A finger, not a mouse: the app may grow its targets (CSS `pointer: coarse`).
    pub(crate) coarse_pointer: bool,
    /// More contrast asked for, a forced palette (`system_appearance::contrast`).
    pub(crate) contrast: crate::system_appearance::Contrast,
}

impl Environment {
    pub(crate) fn event(&self) -> crate::event::Event {
        let contrast = self.contrast.settings();
        crate::event::Event::Environment(crate::event::Environment {
            font_scale: f64::from(self.text_scale),
            forced_colors: contrast.forced_colors,
            high_contrast: contrast.high_contrast,
            pointer: if self.coarse_pointer {
                "coarse"
            } else {
                "fine"
            },
            reduced_motion: self.reduced_motion,
        })
    }

    /// Applies `self` process-wide; true when the text scale changed.
    pub(crate) fn apply(&self) -> bool {
        apply(self.text_scale, self.reduced_motion)
    }
}

/// Sets the text scale and reduced motion process-wide; true when the text scale changed.
pub(crate) fn apply(text_scale: f32, reduced_motion: bool) -> bool {
    REDUCED_MOTION.store(reduced_motion, Ordering::Relaxed);
    let scale = text_scale.to_bits();
    TEXT_SCALE.swap(scale, Ordering::Relaxed) != scale
}

/// The system's settings now, after the environment variable overrides.
pub(crate) fn read() -> Environment {
    let (system_scale, system_reduced) = system();
    let text_scale = std::env::var("TARVE_FONT_SCALE")
        .ok()
        .and_then(|value| value.trim().parse::<f32>().ok())
        .unwrap_or(system_scale);
    let reduced_motion = match std::env::var("TARVE_REDUCED_MOTION").as_deref() {
        Ok("1" | "true") => true,
        Ok("0" | "false") => false,
        _ => system_reduced,
    };
    Environment {
        text_scale: if text_scale.is_finite() {
            text_scale.clamp(0.5, 3.0)
        } else {
            1.0
        },
        reduced_motion,
        coarse_pointer: cfg!(target_os = "android"),
        contrast: crate::system_appearance::contrast(),
    }
}

/// Android: `Configuration.fontScale` and the developer/accessibility "remove animations"
/// (an animator duration scale of 0).
#[cfg(target_os = "android")]
fn system() -> (f32, bool) {
    crate::android::with_env(|env, activity| {
        let resources = env
            .call_method(
                activity,
                "getResources",
                "()Landroid/content/res/Resources;",
                &[],
            )?
            .l()?;
        let configuration = env
            .call_method(
                &resources,
                "getConfiguration",
                "()Landroid/content/res/Configuration;",
                &[],
            )?
            .l()?;
        let scale = env.get_field(&configuration, "fontScale", "F")?.f()?;
        let resolver = env
            .call_method(
                activity,
                "getContentResolver",
                "()Landroid/content/ContentResolver;",
                &[],
            )?
            .l()?;
        let name = env.new_string("animator_duration_scale")?;
        let animator = env
            .call_static_method(
                "android/provider/Settings$Global",
                "getFloat",
                "(Landroid/content/ContentResolver;Ljava/lang/String;F)F",
                &[(&resolver).into(), (&name).into(), 1.0_f32.into()],
            )?
            .f()?;
        Ok((scale, animator == 0.0))
    })
    .unwrap_or((1.0, false))
}

/// Windows: Settings > Accessibility > Visual effects > Animation effects.
#[cfg(windows)]
fn system() -> (f32, bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut animate: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animate as *mut i32).cast(),
            0,
        )
    };
    (1.0, ok != 0 && animate == 0)
}

#[cfg(not(any(target_os = "android", windows)))]
fn system() -> (f32, bool) {
    (1.0, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_event_names_the_pointer_and_scale() {
        let event = Environment {
            text_scale: 1.3,
            reduced_motion: true,
            coarse_pointer: true,
            contrast: crate::system_appearance::Contrast {
                high: true,
                forced: None,
            },
        }
        .event();
        let event: serde_json::Value = serde_json::from_slice(&event.to_json()).unwrap();
        assert_eq!(event["type"], "environment");
        assert_eq!(event["pointer"], "coarse");
        assert_eq!(event["reducedMotion"], true);
        assert_eq!(event["highContrast"], true);
        assert!(event.get("forcedColors").is_none());
        assert!((event["fontScale"].as_f64().unwrap() - 1.3).abs() < 1e-6);
    }
}
