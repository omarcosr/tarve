//! Timing functions of transitions and animations: the named curves, CSS `cubic-bezier()` and
//! `steps()`, and damped springs that set their own duration.
use crate::protocol::View;

/// CSS `steps()`'s jump position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StepPosition {
    Start,
    End,
    None,
    Both,
}

/// A damped harmonic oscillator of unit mass: what a spring easing moves by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SpringPhysics {
    /// Undamped angular frequency, rad/s.
    omega: f64,
    /// Damping ratio, above 0: below 1 it overshoots, 1 is critical, above 1 creeps in.
    zeta: f64,
    /// Rate it leaves its start at, in trips per second toward the target (SwiftUI's
    /// `initialVelocity`); a retargeted run carries its own rate instead.
    pub(super) velocity: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MotionEasing {
    Linear,
    Ease,
    EaseIn,
    EaseOut,
    EaseInOut,
    /// A damped spring settling within the duration: one soft overshoot, as Liquid Glass moves.
    Spring,
    /// CSS `cubic-bezier(x1, y1, x2, y2)`.
    CubicBezier([f64; 4]),
    /// CSS `steps(n, position)`.
    Steps(u32, StepPosition),
    /// A spring object: its run lasts until it comes to rest.
    Physics(SpringPhysics),
}

/// How near its target a component of a spring counts as at rest: nearer on a trip shorter
/// than 5 (opacity, a scale) than on a longer one (px).
fn rest_delta(trip: f64) -> f64 {
    if trip.abs() < 5.0 { 0.0005 } else { 0.05 }
}

/// The longest a spring runs, as a transition's longest duration.
const MAX_SPRING_SECONDS: f64 = 600.0;

impl SpringPhysics {
    /// Responses at `t` seconds of a spring at rest at its target: `a` to a unit displacement
    /// from it, `b` to a unit velocity, with their rates `da` and `db`.
    pub(super) fn response(&self, t: f64) -> (f64, f64, f64, f64) {
        let (omega, zeta) = (self.omega, self.zeta);
        if (zeta - 1.0).abs() < 1e-6 {
            let decay = (-omega * t).exp();
            return (
                decay * (1.0 + omega * t),
                decay * t,
                -omega * omega * t * decay,
                decay * (1.0 - omega * t),
            );
        }
        if zeta < 1.0 {
            let damped = omega * (1.0 - zeta * zeta).sqrt();
            let decay = (-zeta * omega * t).exp();
            let (sin, cos) = (damped * t).sin_cos();
            let lean = zeta * omega / damped;
            return (
                decay * (cos + lean * sin),
                decay * sin / damped,
                -decay * omega * omega / damped * sin,
                decay * (cos - lean * sin),
            );
        }
        let spread = omega * (zeta * zeta - 1.0).sqrt();
        let (slow, fast) = (-zeta * omega + spread, -zeta * omega - spread);
        let (e1, e2) = ((slow * t).exp(), (fast * t).exp());
        let span = slow - fast;
        (
            (slow * e2 - fast * e1) / span,
            (e1 - e2) / span,
            slow * fast * (e2 - e1) / span,
            (slow * e1 - fast * e2) / span,
        )
    }

    /// Seconds until a component displaced by `x0` and moving at `v0` per second stays within
    /// `delta` of its target: the decaying envelope of its oscillation falls below it.
    fn settle_seconds(&self, x0: f64, v0: f64, delta: f64) -> f64 {
        let (omega, zeta) = (self.omega, self.zeta);
        let after = |reach: f64, rate: f64| {
            if reach <= delta {
                0.0
            } else {
                (reach / delta).ln() / rate
            }
        };
        if (zeta - 1.0).abs() < 1e-6 {
            // |x(t)| ≤ e^(−ωt)(|x0| + |v0 + ω x0| t), falling once past its peak.
            let (a, b) = (x0.abs(), (v0 + omega * x0).abs());
            let bound = |t: f64| (-omega * t).exp() * (a + b * t);
            let mut low = if b > 0.0 {
                (1.0 / omega - a / b).max(0.0)
            } else {
                0.0
            };
            if bound(low) <= delta {
                return if a <= delta { 0.0 } else { low };
            }
            let mut high = low + 1.0 / omega;
            while bound(high) > delta && high < MAX_SPRING_SECONDS {
                high *= 2.0;
            }
            for _ in 0..48 {
                let middle = (low + high) / 2.0;
                if bound(middle) > delta {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            return high;
        }
        if zeta < 1.0 {
            let damped = omega * (1.0 - zeta * zeta).sqrt();
            let reach = x0.hypot((v0 + zeta * omega * x0) / damped);
            return after(reach, zeta * omega);
        }
        let spread = omega * (zeta * zeta - 1.0).sqrt();
        let (slow, fast) = (-zeta * omega + spread, -zeta * omega - spread);
        let (c1, c2) = (
            (v0 - fast * x0) / (slow - fast),
            (slow * x0 - v0) / (slow - fast),
        );
        after(c1.abs() + c2.abs(), -slow)
    }

    /// Milliseconds until every component of a run from `from` to `to`, carrying `carry` per ms
    /// beyond `velocity`, is at rest.
    pub(super) fn settle_ms(&self, from: &[f32], to: &[f32], carry: &[f32]) -> f64 {
        let seconds = from
            .iter()
            .zip(to)
            .enumerate()
            .map(|(index, (from, to))| {
                let trip = f64::from(*to) - f64::from(*from);
                let carried = carry
                    .get(index)
                    .map_or(0.0, |rate| f64::from(*rate) * 1000.0);
                self.settle_seconds(-trip, self.velocity * trip + carried, rest_delta(trip))
            })
            .fold(0.0, f64::max);
        seconds.min(MAX_SPRING_SECONDS) * 1000.0
    }
}

impl MotionEasing {
    /// Eased progress at `progress` of a run of `duration_ms` (a spring's time is their product).
    pub(super) fn at(self, progress: f64, duration_ms: f64) -> f64 {
        match self {
            Self::Linear => progress,
            Self::Ease => progress * progress * (3.0 - 2.0 * progress),
            Self::EaseIn => progress * progress * progress,
            Self::EaseOut => 1.0 - (1.0 - progress).powi(3),
            Self::EaseInOut => {
                if progress < 0.5 {
                    4.0 * progress * progress * progress
                } else {
                    1.0 - (-2.0 * progress + 2.0).powi(3) / 2.0
                }
            }
            Self::Spring => spring(progress),
            Self::CubicBezier([x1, y1, x2, y2]) => cubic_bezier(x1, y1, x2, y2, progress),
            Self::Steps(count, position) => steps(count, position, progress),
            Self::Physics(spring) => {
                if progress >= 1.0 {
                    return 1.0;
                }
                let (a, b, _, _) = spring.response(progress * duration_ms / 1000.0);
                1.0 - a + spring.velocity * b
            }
        }
    }

    /// Rate of the eased progress as it leaves 0.
    pub(super) fn start_slope(self) -> f64 {
        match self {
            Self::Linear => 1.0,
            Self::EaseOut => 3.0,
            Self::Spring => 6.0,
            Self::CubicBezier([x1, y1, x2, y2]) => {
                if x1 > 0.0 {
                    y1 / x1
                } else if y1 == 0.0 && x2 > 0.0 {
                    y2 / x2
                } else {
                    0.0
                }
            }
            Self::Ease | Self::EaseIn | Self::EaseInOut | Self::Steps(..) | Self::Physics(_) => 0.0,
        }
    }
}

/// Damped spring over the unit interval: about 9% overshoot at 0.4, settled (within 0.3%) at 1.
fn spring(progress: f64) -> f64 {
    if progress >= 1.0 {
        return 1.0;
    }
    1.0 - (-6.0 * progress).exp() * (std::f64::consts::PI * 2.5 * progress).cos()
}

/// CSS `cubic-bezier()` at `x`: the curve's y where its x is `x`, found as browsers do (Newton's
/// method, bisection where it stalls).
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let (cx, cy) = (3.0 * x1, 3.0 * y1);
    let (bx, by) = (3.0 * (x2 - x1) - cx, 3.0 * (y2 - y1) - cy);
    let (ax, ay) = (1.0 - cx - bx, 1.0 - cy - by);
    let sample_x = |t: f64| ((ax * t + bx) * t + cx) * t;
    let sample_y = |t: f64| ((ay * t + by) * t + cy) * t;
    let slope_x = |t: f64| (3.0 * ax * t + 2.0 * bx) * t + cx;
    const EPSILON: f64 = 1e-9;
    let mut t = x;
    for _ in 0..8 {
        let error = sample_x(t) - x;
        if error.abs() < EPSILON {
            return sample_y(t);
        }
        let slope = slope_x(t);
        if slope.abs() < 1e-7 {
            break;
        }
        t -= error / slope;
    }
    let (mut low, mut high) = (0.0, 1.0);
    t = x;
    for _ in 0..64 {
        let sampled = sample_x(t);
        if (sampled - x).abs() < EPSILON {
            break;
        }
        if x > sampled {
            low = t;
        } else {
            high = t;
        }
        t = (low + high) / 2.0;
    }
    sample_y(t)
}

/// CSS `steps(count, position)` at `progress` (CSS Easing 1, §2.3: the before flag unset).
fn steps(count: u32, position: StepPosition, progress: f64) -> f64 {
    let count = f64::from(count);
    let mut current = (progress * count).floor();
    if matches!(position, StepPosition::Start | StepPosition::Both) {
        current += 1.0;
    }
    let jumps = match position {
        StepPosition::Start | StepPosition::End => count,
        StepPosition::None => count - 1.0,
        StepPosition::Both => count + 1.0,
    };
    if progress >= 0.0 && current < 0.0 {
        current = 0.0;
    }
    if progress <= 1.0 && current > jumps {
        current = jumps;
    }
    current / jumps
}

/// The arguments of CSS function `name` in `text` (`cubic-bezier(0, 0, 1, 1)`), split at commas.
fn css_arguments<'a>(text: &'a str, name: &str) -> Option<Vec<&'a str>> {
    let inner = text
        .trim()
        .strip_prefix(name)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    Some(inner.split(',').map(str::trim).collect())
}

fn parse_named(name: &str) -> Result<MotionEasing, String> {
    Ok(match name {
        "linear" => MotionEasing::Linear,
        "ease" => MotionEasing::Ease,
        "easeIn" => MotionEasing::EaseIn,
        "easeOut" => MotionEasing::EaseOut,
        "easeInOut" => MotionEasing::EaseInOut,
        "spring" => MotionEasing::Spring,
        "step-start" => MotionEasing::Steps(1, StepPosition::Start),
        "step-end" => MotionEasing::Steps(1, StepPosition::End),
        _ => {
            if let Some(arguments) = css_arguments(name, "cubic-bezier") {
                let values: Vec<f64> = arguments
                    .iter()
                    .map(|argument| argument.parse::<f64>().ok().filter(|v| v.is_finite()))
                    .collect::<Option<_>>()
                    .ok_or_else(|| name.to_string())?;
                let [x1, y1, x2, y2] =
                    <[f64; 4]>::try_from(values).map_err(|_| name.to_string())?;
                if !(0.0..=1.0).contains(&x1) || !(0.0..=1.0).contains(&x2) {
                    return Err(format!("{name} (x1 and x2 must be between 0 and 1)"));
                }
                return Ok(MotionEasing::CubicBezier([x1, y1, x2, y2]));
            }
            if let Some(arguments) = css_arguments(name, "steps") {
                let count = arguments
                    .first()
                    .and_then(|count| count.parse::<u32>().ok())
                    .filter(|count| *count > 0)
                    .ok_or_else(|| name.to_string())?;
                let position = match arguments.get(1).copied() {
                    None | Some("jump-end" | "end") => StepPosition::End,
                    Some("jump-start" | "start") => StepPosition::Start,
                    Some("jump-none") => StepPosition::None,
                    Some("jump-both") => StepPosition::Both,
                    Some(_) => return Err(name.to_string()),
                };
                if arguments.len() > 2 || (position == StepPosition::None && count < 2) {
                    return Err(name.to_string());
                }
                return Ok(MotionEasing::Steps(count, position));
            }
            return Err(name.to_string());
        }
    })
}

/// A spring object: `stiffness`, `damping` and `mass` (Framer Motion's defaults 100, 10, 1) when
/// any is set, else SwiftUI's perceptual `duration` (default `duration_ms`) and `bounce`.
fn parse_spring(spring: View<'_>, duration_ms: f64) -> Result<SpringPhysics, String> {
    if spring.field("type").and_then(View::as_str) != Some("spring") {
        return Err("an easing object needs type \"spring\"".into());
    }
    for (key, _) in spring.entries().into_iter().flatten() {
        if !matches!(
            key,
            "type" | "stiffness" | "damping" | "mass" | "velocity" | "duration" | "bounce"
        ) {
            return Err(format!("unknown spring option {key}"));
        }
    }
    let number = |key: &str| -> Result<Option<f64>, String> {
        match spring.field(key) {
            None => Ok(None),
            Some(value) => value
                .as_f64()
                .filter(|value| value.is_finite())
                .map(Some)
                .ok_or_else(|| format!("spring {key} must be a finite number")),
        }
    };
    let velocity = number("velocity")?.unwrap_or(0.0);
    let (stiffness, damping, mass) = (number("stiffness")?, number("damping")?, number("mass")?);
    if stiffness.is_some() || damping.is_some() || mass.is_some() {
        let (stiffness, damping, mass) = (
            stiffness.unwrap_or(100.0),
            damping.unwrap_or(10.0),
            mass.unwrap_or(1.0),
        );
        if stiffness <= 0.0 || damping <= 0.0 || mass <= 0.0 {
            return Err("spring stiffness, damping and mass must be above 0".into());
        }
        return Ok(SpringPhysics {
            omega: (stiffness / mass).sqrt(),
            zeta: damping / (2.0 * (stiffness * mass).sqrt()),
            velocity,
        });
    }
    let duration = number("duration")?.unwrap_or(duration_ms) / 1000.0;
    let bounce = number("bounce")?.unwrap_or(0.0);
    if duration <= 0.0 || duration > MAX_SPRING_SECONDS {
        return Err("spring duration must be above 0 and at most 600000".into());
    }
    if bounce <= -1.0 || bounce >= 1.0 {
        return Err("spring bounce must be above -1 and below 1".into());
    }
    Ok(SpringPhysics {
        omega: std::f64::consts::TAU / duration,
        zeta: if bounce >= 0.0 {
            1.0 - bounce
        } else {
            1.0 / (1.0 + bounce)
        },
        velocity,
    })
}

/// A transition's or animation's `easing` (`"ease"` when absent): a name, a CSS `cubic-bezier()`
/// or `steps()`, or a spring object. `duration_ms` is the run's, what a perceptual spring takes
/// when it names none.
pub(super) fn parse_easing(
    value: Option<View<'_>>,
    duration_ms: f64,
) -> Result<MotionEasing, String> {
    match value {
        None => Ok(MotionEasing::Ease),
        Some(value) if value.is_string() => parse_named(&value.text().unwrap_or_default()),
        Some(value) if value.is_object() => {
            parse_spring(value, duration_ms).map(MotionEasing::Physics)
        }
        Some(_) => Err("easing must be a string or a spring object".into()),
    }
}

/// `parse_easing` for the protocol's checks.
pub(crate) fn validate_easing(value: View<'_>) -> Result<(), String> {
    parse_easing(Some(value), 200.0).map(drop)
}

/// A run's timing from a `transition` entry or an `animation` (an object): its duration (a
/// spring's own settles it), delay and easing; none when it would not animate (no duration, a bad
/// delay). A `transition`'s run of no duration after a delay runs, as CSS's does: it keeps the old
/// value through the delay (the `visibility 0s 0.3s` of a fade-out).
pub(super) fn run_timing(
    config: View<'_>,
    default_duration: f64,
    transition: bool,
) -> Option<(f64, f64, MotionEasing)> {
    let duration = config
        .field("duration")
        .and_then(View::as_f64)
        .unwrap_or(default_duration);
    let delay = config.field("delay").and_then(View::as_f64).unwrap_or(0.0);
    if !delay.is_finite() || delay < 0.0 {
        return None;
    }
    match parse_easing(config.field("easing"), duration) {
        Ok(easing @ MotionEasing::Physics(_)) => Some((duration, delay, easing)),
        easing => (duration.is_finite()
            && (duration > 0.0 || (transition && duration == 0.0 && delay > 0.0)))
            .then(|| (duration, delay, easing.unwrap_or(MotionEasing::Ease))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn easing(value: Value) -> MotionEasing {
        parse_easing(Some(View::Json(&value)), 200.0).unwrap()
    }

    #[test]
    fn spring_overshoots_once_and_settles() {
        assert_eq!(spring(0.0), 0.0);
        assert_eq!(spring(1.0), 1.0);
        let peak = (1..100)
            .map(|i| spring(f64::from(i) / 100.0))
            .fold(0.0, f64::max);
        assert!(peak > 1.05 && peak < 1.12, "peak {peak}");
        assert!((spring(0.95) - 1.0).abs() < 0.01);
    }

    #[test]
    fn every_named_easing_parses() {
        for name in crate::protocol::schema::MOTION_EASINGS {
            assert!(
                parse_easing(Some(View::Json(&json!(name))), 200.0).is_ok(),
                "{name}"
            );
        }
    }

    #[test]
    fn cubic_bezier_matches_css_timing_functions() {
        // CSS `ease` is cubic-bezier(0.25, 0.1, 0.25, 1): y where the Bézier's x is 0.25 and 0.5,
        // found by bisection on its parametric form.
        let ease = easing(json!("cubic-bezier(0.25, 0.1, 0.25, 1)"));
        assert!(
            (ease.at(0.25, 1.0) - 0.408_511).abs() < 1e-5,
            "{}",
            ease.at(0.25, 1.0)
        );
        assert!(
            (ease.at(0.5, 1.0) - 0.802_403).abs() < 1e-5,
            "{}",
            ease.at(0.5, 1.0)
        );
        assert_eq!(ease.at(0.0, 1.0), 0.0);
        assert_eq!(ease.at(1.0, 1.0), 1.0);
        // A linear bezier is the identity; y may leave [0, 1] (an overshoot).
        let linear = easing(json!("cubic-bezier(0,0,1,1)"));
        assert!((linear.at(0.3, 1.0) - 0.3).abs() < 1e-6);
        let back = easing(json!("cubic-bezier(0.34, 1.56, 0.64, 1)"));
        assert!((1..100).any(|i| back.at(f64::from(i) / 100.0, 1.0) > 1.0));
        assert!(
            parse_easing(
                Some(View::Json(&json!("cubic-bezier(1.2, 0, 0, 1)"))),
                200.0
            )
            .is_err()
        );
        assert!(parse_easing(Some(View::Json(&json!("cubic-bezier(0, 0, 1)"))), 200.0).is_err());
    }

    #[test]
    fn steps_jump_as_css_steps_do() {
        let at = |text: &str, progress: f64| easing(json!(text)).at(progress, 1.0);
        assert_eq!(at("steps(4)", 0.0), 0.0);
        assert_eq!(at("steps(4)", 0.3), 0.25);
        assert_eq!(at("steps(4, jump-end)", 0.99), 0.75);
        assert_eq!(at("steps(4, jump-start)", 0.0), 0.25);
        assert_eq!(at("steps(4, start)", 0.8), 1.0);
        assert_eq!(at("steps(2, jump-both)", 0.0), 1.0 / 3.0);
        assert_eq!(at("steps(2, jump-both)", 0.5), 2.0 / 3.0);
        assert_eq!(at("steps(3, jump-none)", 0.0), 0.0);
        assert_eq!(at("steps(3, jump-none)", 0.5), 0.5);
        assert_eq!(at("steps(3, jump-none)", 1.0), 1.0);
        for text in [
            "steps(4)",
            "steps(4, jump-start)",
            "steps(3, jump-none)",
            "steps(2, jump-both)",
        ] {
            assert_eq!(at(text, 1.0), 1.0, "{text}");
        }
        assert!(parse_easing(Some(View::Json(&json!("steps(1, jump-none)"))), 200.0).is_err());
        assert!(parse_easing(Some(View::Json(&json!("steps(0)"))), 200.0).is_err());
        assert!(parse_easing(Some(View::Json(&json!("steps(2, sideways)"))), 200.0).is_err());
    }

    #[test]
    fn a_physical_spring_follows_the_damped_oscillator() {
        let MotionEasing::Physics(spring) =
            easing(json!({"type":"spring","stiffness":100,"damping":10,"mass":1}))
        else {
            panic!("a spring object is a physical spring");
        };
        // ω = 10 rad/s, ζ = 0.5: x(t) = e^(−5t)(cos ωd t + 5/ωd sin ωd t), ωd = √75.
        let damped = 75f64.sqrt();
        for t in [0.0, 0.05, 0.2, 0.5, 1.0] {
            let (a, b, da, db) = spring.response(t);
            let expected =
                (-5.0 * t).exp() * ((damped * t).cos() + 5.0 / damped * (damped * t).sin());
            assert!((a - expected).abs() < 1e-12, "a({t})");
            assert!((b - (-5.0 * t).exp() * (damped * t).sin() / damped).abs() < 1e-12);
            // The rates are the derivatives.
            let h = 1e-6;
            let (a2, b2, _, _) = spring.response(t + h);
            assert!(((a2 - a) / h - da).abs() < 1e-4, "da({t})");
            assert!(((b2 - b) / h - db).abs() < 1e-4, "db({t})");
        }
        // Critical and overdamped responses keep the same initial conditions.
        for damping in [20.0, 40.0] {
            let MotionEasing::Physics(spring) =
                easing(json!({"type":"spring","stiffness":100,"damping":damping}))
            else {
                unreachable!()
            };
            let (a, b, da, db) = spring.response(0.0);
            assert!((a - 1.0).abs() < 1e-12 && b.abs() < 1e-12);
            assert!(da.abs() < 1e-9 && (db - 1.0).abs() < 1e-12);
            assert!(spring.response(0.3).0 > 0.0, "no overshoot at ζ ≥ 1");
        }
    }

    #[test]
    fn a_spring_settles_within_its_rest_delta_and_stays() {
        for damping in [4.0, 20.0, 60.0] {
            let MotionEasing::Physics(spring) =
                easing(json!({"type":"spring","stiffness":200,"damping":damping}))
            else {
                unreachable!()
            };
            let settle = spring.settle_ms(&[0.0], &[300.0], &[]) / 1000.0;
            assert!(settle > 0.0 && settle < 60.0, "{settle}");
            for step in 0..200 {
                let t = settle + f64::from(step) * 0.01;
                let (a, _, _, _) = spring.response(t);
                assert!((300.0 * a).abs() <= 0.05 + 1e-9, "damping {damping} at {t}");
            }
        }
    }

    #[test]
    fn the_duration_form_is_swiftuis() {
        let MotionEasing::Physics(spring) =
            easing(json!({"type":"spring","duration":500,"bounce":0.25}))
        else {
            unreachable!()
        };
        // stiffness (2π / 0.5 s)², damping ratio 1 − bounce.
        assert!((spring.omega - std::f64::consts::TAU / 0.5).abs() < 1e-9);
        assert!((spring.zeta - 0.75).abs() < 1e-12);
        let MotionEasing::Physics(fallback) = easing(json!({"type":"spring"})) else {
            unreachable!()
        };
        assert!((fallback.omega - std::f64::consts::TAU / 0.2).abs() < 1e-9);
        assert_eq!(fallback.zeta, 1.0);
        for bad in [
            json!({"type":"spring","damping":0}),
            json!({"type":"spring","bounce":1}),
            json!({"type":"spring","stiffness":"a"}),
            json!({"type":"spring","tension":3}),
            json!({"type":"tween"}),
            json!(3),
        ] {
            assert!(
                parse_easing(Some(View::Json(&bad)), 200.0).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_physical_spring_animates_whatever_the_duration() {
        let spring = json!({"easing":{"type":"spring","stiffness":300,"damping":20},"duration":0});
        assert!(run_timing(View::Json(&spring), 200.0, true).is_some());
        let tween = json!({"easing":"linear","duration":0});
        assert!(run_timing(View::Json(&tween), 200.0, true).is_none());
    }
}
