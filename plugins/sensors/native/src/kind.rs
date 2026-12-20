//! The sensors the plugin knows, what each reading carries, and what `sensors_availability`
//! says about them.

/// A sensor kind; its number is the `kind` argument of `sensors_subscribe` (src/native.ts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Kind {
    /// m/s², gravity included: `[x, y, z, -]`.
    Accelerometer = 0,
    /// rad/s: `[x, y, z, -]`.
    Gyroscope = 1,
    /// µT: `[x, y, z, -]`.
    Magnetometer = 2,
    /// `[illuminance, -, -, -]`.
    Light = 3,
    /// The device's attitude as a unit quaternion `[x, y, z, w]` (Android's rotation vector frame:
    /// east, north, up).
    Orientation = 4,
    /// `[distance in cm or NaN, near (1/0) or NaN, -, -]`.
    Proximity = 5,
    /// `[steps, -, -, -]`.
    StepCounter = 6,
    /// Degrees clockwise from magnetic north: `[heading, -, -, -]`.
    Compass = 7,
    /// `[screen orientation code (ScreenOrientation), -, -, -]`.
    ScreenOrientation = 8,
}

pub const ALL: [Kind; 9] = [
    Kind::Accelerometer,
    Kind::Gyroscope,
    Kind::Magnetometer,
    Kind::Light,
    Kind::Orientation,
    Kind::Proximity,
    Kind::StepCounter,
    Kind::Compass,
    Kind::ScreenOrientation,
];

impl Kind {
    pub fn from_u32(value: u32) -> Option<Kind> {
        ALL.get(value as usize).copied()
    }

    /// Its name in JavaScript (`SensorKind`).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Accelerometer => "accelerometer",
            Kind::Gyroscope => "gyroscope",
            Kind::Magnetometer => "magnetometer",
            Kind::Light => "light",
            Kind::Orientation => "orientation",
            Kind::Proximity => "proximity",
            Kind::StepCounter => "stepCounter",
            Kind::Compass => "compass",
            Kind::ScreenOrientation => "screenOrientation",
        }
    }

    /// Reports at a steady rate, so a subscription keeps one reading per interval; the others
    /// report each change, and every change is kept.
    pub fn continuous(self) -> bool {
        matches!(
            self,
            Kind::Accelerometer | Kind::Gyroscope | Kind::Magnetometer | Kind::Orientation
        )
    }
}

/// `screenOrientation` readings: which edge of the screen is up, or which way it faces.
#[allow(
    dead_code,
    reason = "the whole table src/native.ts reads; each platform reports some"
)]
pub mod screen {
    pub const UNKNOWN: f64 = 0.0;
    pub const NORMAL: f64 = 1.0;
    pub const UPSIDE_DOWN: f64 = 2.0;
    pub const LEFT_UP: f64 = 3.0;
    pub const RIGHT_UP: f64 = 4.0;
    pub const FACE_UP: f64 = 5.0;
    pub const FACE_DOWN: f64 = 6.0;
}

/// What the platform says about one sensor kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub available: bool,
    /// Why it is unavailable.
    pub reason: Option<String>,
    pub name: Option<String>,
    pub vendor: Option<String>,
    /// The fastest rate it reports at, when the platform says.
    pub max_rate_hz: Option<f64>,
    /// The Android runtime permission a subscription needs first.
    pub permission: Option<&'static str>,
    /// The unit of `light` readings when it is not lux (iio-sensor-proxy's "vendor").
    pub unit: Option<String>,
}

impl Info {
    pub fn available() -> Info {
        Info {
            available: true,
            ..Info::default()
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Info {
        Info {
            reason: Some(reason.into()),
            ..Info::default()
        }
    }
}

/// `{"accelerometer":{"available":true,…},…}`, what `sensors_availability` writes.
pub fn availability_json(infos: &[(Kind, Info)]) -> String {
    let mut out = String::from("{");
    for (index, (kind, info)) in infos.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        string(&mut out, kind.name());
        out.push_str(":{\"available\":");
        out.push_str(if info.available { "true" } else { "false" });
        let texts = [
            ("reason", info.reason.as_deref()),
            ("name", info.name.as_deref()),
            ("vendor", info.vendor.as_deref()),
            ("permission", info.permission),
            ("unit", info.unit.as_deref()),
        ];
        for (key, value) in texts {
            if let Some(value) = value {
                out.push(',');
                string(&mut out, key);
                out.push(':');
                string(&mut out, value);
            }
        }
        if let Some(rate) = info.max_rate_hz.filter(|rate| rate.is_finite()) {
            out.push_str(&format!(",\"maxRateHz\":{rate}"));
        }
        out.push('}');
    }
    out.push('}');
    out
}

fn string(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_through_their_numbers() {
        for (index, kind) in ALL.iter().enumerate() {
            assert_eq!(Kind::from_u32(index as u32), Some(*kind));
        }
        assert_eq!(Kind::from_u32(9), None);
    }

    #[test]
    fn availability_is_json_with_escaped_text() {
        let infos = [
            (
                Kind::Light,
                Info {
                    name: Some("A \"quoted\"\nname\\".into()),
                    max_rate_hz: Some(12.5),
                    unit: Some("vendor".into()),
                    ..Info::available()
                },
            ),
            (Kind::Compass, Info::unavailable("no compass")),
        ];
        assert_eq!(
            availability_json(&infos),
            r#"{"light":{"available":true,"name":"A \"quoted\"\u000aname\\","unit":"vendor","maxRateHz":12.5},"compass":{"available":false,"reason":"no compass"}}"#
        );
    }
}
