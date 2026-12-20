//! Windows: Windows.Devices.Sensors. Each started kind registers a ReadingChanged handler,
//! which Windows calls on its own thread pool; removing it (and resetting the report interval)
//! stops the sensor. Readings are converted to Android's units and axes: acceleration from g
//! (pointing with gravity) to m/s² (pointing against it), angular velocity from degrees to radians
//! per second, proximity from millimetres to centimetres. Their time is the reading's
//! PerformanceCount (the performance counter, which the system clock does not move) placed on
//! the wall clock once per process; readings without one (proximity, pedometer, simple
//! orientation, and sensors that do not report it) carry their Timestamp, on the system clock.

use crate::hub::{Backend, Rate, Reading, Sink, Stream};
use crate::kind::{ALL, Info, Kind, screen};
use std::sync::OnceLock;
use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Sensors::{
    Accelerometer, AccelerometerReading, AccelerometerReadingChangedEventArgs, Compass,
    CompassReading, CompassReadingChangedEventArgs, Gyrometer, GyrometerReading,
    GyrometerReadingChangedEventArgs, LightSensor, LightSensorReading,
    LightSensorReadingChangedEventArgs, Magnetometer, MagnetometerReading,
    MagnetometerReadingChangedEventArgs, OrientationSensor, OrientationSensorReading,
    OrientationSensorReadingChangedEventArgs, Pedometer, PedometerReadingChangedEventArgs,
    PedometerStepKind, ProximitySensor, ProximitySensorReadingChangedEventArgs, SimpleOrientation,
    SimpleOrientationSensor, SimpleOrientationSensorOrientationChangedEventArgs,
};
use windows::Foundation::{DateTime, IReference, TimeSpan, TypedEventHandler};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_core::Ref;

pub struct Windows;

/// Standard gravity, m/s² per g.
const GRAVITY: f64 = 9.80665;
/// 100 ns ticks between 1601-01-01 (DateTime's epoch) and 1970-01-01.
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// A DateTime as milliseconds since the Unix epoch.
pub fn epoch_ms(time: DateTime) -> f64 {
    (time.UniversalTime - UNIX_EPOCH_TICKS) as f64 / 10_000.0
}

/// The performance counter in 100 ns ticks (PerformanceCount's unit) and the wall clock, read
/// together.
pub struct Anchor {
    performance: i64,
    epoch_ms: f64,
}

/// The process's anchor, read once: every kind and every start places its readings the same way.
fn anchor() -> &'static Anchor {
    static ANCHOR: OnceLock<Anchor> = OnceLock::new();
    ANCHOR.get_or_init(|| {
        let performance = performance_now();
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        Anchor {
            performance,
            epoch_ms: epoch.as_secs_f64() * 1000.0,
        }
    })
}

/// The performance counter now, in 100 ns ticks.
fn performance_now() -> i64 {
    let (mut count, mut frequency) = (0i64, 1i64);
    // SAFETY: valid out pointers; both calls succeed from Windows XP on.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut frequency);
    }
    (i128::from(count) * 10_000_000 / i128::from(frequency)) as i64
}

/// A PerformanceCount as milliseconds since the Unix epoch, placed with `anchor`.
pub fn performance_ms(anchor: &Anchor, count: TimeSpan) -> f64 {
    anchor.epoch_ms + (count.Duration - anchor.performance) as f64 / 10_000.0
}

/// A reading that may carry a PerformanceCount.
trait Timed {
    fn performance_count(&self) -> windows_core::Result<IReference<TimeSpan>>;
    fn timestamp(&self) -> windows_core::Result<DateTime>;
}

macro_rules! timed {
    ($($reading:ty),*) => {$(
        impl Timed for $reading {
            fn performance_count(&self) -> windows_core::Result<IReference<TimeSpan>> {
                self.PerformanceCount()
            }
            fn timestamp(&self) -> windows_core::Result<DateTime> {
                self.Timestamp()
            }
        }
    )*};
}

timed!(
    AccelerometerReading,
    GyrometerReading,
    MagnetometerReading,
    LightSensorReading,
    OrientationSensorReading,
    CompassReading
);

/// A reading's time: its PerformanceCount placed with `anchor`, else (null on a sensor that does
/// not report it) its Timestamp.
fn time(anchor: &Anchor, reading: &impl Timed) -> windows_core::Result<f64> {
    match reading.performance_count().and_then(|count| count.Value()) {
        Ok(count) => Ok(performance_ms(anchor, count)),
        Err(_) => reading.timestamp().map(epoch_ms),
    }
}

/// An accelerometer reading in g as m/s² on Android's axes (at rest, face up: z = +9.81).
pub fn acceleration(x: f64, y: f64, z: f64) -> [f64; 4] {
    [-x * GRAVITY, -y * GRAVITY, -z * GRAVITY, 0.0]
}

/// A gyrometer reading in degrees per second as radians per second.
pub fn angular_velocity(x: f64, y: f64, z: f64) -> [f64; 4] {
    [x.to_radians(), y.to_radians(), z.to_radians(), 0.0]
}

/// Turned 90° counter-clockwise, the device's right edge is up.
pub fn screen_orientation(orientation: SimpleOrientation) -> f64 {
    match orientation {
        SimpleOrientation::NotRotated => screen::NORMAL,
        SimpleOrientation::Rotated90DegreesCounterclockwise => screen::RIGHT_UP,
        SimpleOrientation::Rotated180DegreesCounterclockwise => screen::UPSIDE_DOWN,
        SimpleOrientation::Rotated270DegreesCounterclockwise => screen::LEFT_UP,
        SimpleOrientation::Faceup => screen::FACE_UP,
        SimpleOrientation::Facedown => screen::FACE_DOWN,
        _ => screen::UNKNOWN,
    }
}

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Light => "light sensor",
        Kind::Orientation => "orientation sensor",
        Kind::Proximity => "proximity sensor",
        Kind::StepCounter => "pedometer",
        Kind::Compass => "compass",
        Kind::ScreenOrientation => "simple orientation sensor",
        Kind::Accelerometer => "accelerometer",
        Kind::Gyroscope => "gyrometer",
        Kind::Magnetometer => "magnetometer",
    }
}

/// GetDefault gives no sensor as an empty error; anything else is a real failure.
fn missing(kind: Kind) -> impl Fn(windows_core::Error) -> String {
    move |error| {
        if error.code().is_ok() {
            format!("this PC has no {}", label(kind))
        } else {
            format!("Windows refused the {}: {}", label(kind), error.message())
        }
    }
}

fn proximity() -> Result<ProximitySensor, String> {
    let fail = |error: windows_core::Error| missing(Kind::Proximity)(error);
    let selector = ProximitySensor::GetDeviceSelector().map_err(fail)?;
    let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)
        .and_then(|found| found.join())
        .map_err(fail)?;
    if devices.Size().map_err(fail)? == 0 {
        return Err(format!("this PC has no {}", label(Kind::Proximity)));
    }
    ProximitySensor::FromId(
        &devices
            .GetAt(0)
            .and_then(|device| device.Id())
            .map_err(fail)?,
    )
    .map_err(fail)
}

fn pedometer() -> Result<Pedometer, String> {
    Pedometer::GetDefaultAsync()
        .and_then(|found| found.join())
        .map_err(missing(Kind::StepCounter))
}

/// The fastest rate a sensor reports at, from its minimum report interval (ms).
fn rate(minimum: windows_core::Result<u32>) -> Option<f64> {
    minimum
        .ok()
        .filter(|ms| *ms > 0)
        .map(|ms| 1000.0 / f64::from(ms))
}

/// Registers `$on` for a sensor with ReportInterval and ReadingChanged, at `$interval_us`.
macro_rules! follow {
    ($sensor:ident: $event:ty, $interval_us:expr, $fail:expr, |$args:ident| $on:block) => {{
        let _ = $sensor.SetReportInterval(report_interval(
            $sensor.MinimumReportInterval(),
            $interval_us,
        ));
        let token = $sensor
            .ReadingChanged(&TypedEventHandler::new(
                move |_, $args: Ref<$event>| -> windows_core::Result<()> {
                    let $args = $args.ok()?;
                    $on
                    Ok(())
                },
            ))
            .map_err(&$fail)?;
        let interval = $sensor.clone();
        Box::new(Handler {
            remove: Some(Box::new(move || {
                let _ = $sensor.RemoveReadingChanged(token);
                // 0: the sensor's default interval, which lets Windows idle it.
                let _ = $sensor.SetReportInterval(0);
            })),
            interval: Box::new(move |interval_us| {
                let _ = interval.SetReportInterval(report_interval(
                    interval.MinimumReportInterval(),
                    interval_us,
                ));
            }),
        })
    }};
}

impl Backend for Windows {
    fn availability(&self) -> Vec<(Kind, Info)> {
        ALL.iter()
            .map(|&kind| {
                let found: Result<Option<f64>, String> = match kind {
                    Kind::Accelerometer => Accelerometer::GetDefault()
                        .map(|sensor| rate(sensor.MinimumReportInterval())),
                    Kind::Gyroscope => {
                        Gyrometer::GetDefault().map(|sensor| rate(sensor.MinimumReportInterval()))
                    }
                    Kind::Magnetometer => Magnetometer::GetDefault()
                        .map(|sensor| rate(sensor.MinimumReportInterval())),
                    Kind::Light => {
                        LightSensor::GetDefault().map(|sensor| rate(sensor.MinimumReportInterval()))
                    }
                    Kind::Orientation => OrientationSensor::GetDefault()
                        .map(|sensor| rate(sensor.MinimumReportInterval())),
                    Kind::Compass => {
                        Compass::GetDefault().map(|sensor| rate(sensor.MinimumReportInterval()))
                    }
                    Kind::ScreenOrientation => SimpleOrientationSensor::GetDefault().map(|_| None),
                    Kind::Proximity => {
                        return (
                            kind,
                            proximity().map_or_else(Info::unavailable, |_| Info::available()),
                        );
                    }
                    Kind::StepCounter => {
                        let info = pedometer().map(|sensor| rate(sensor.MinimumReportInterval()));
                        return (kind, info.map_or_else(Info::unavailable, available));
                    }
                }
                .map_err(missing(kind));
                (kind, found.map_or_else(Info::unavailable, available))
            })
            .collect()
    }

    fn start(&self, kind: Kind, rate: Rate, sink: Sink) -> Result<Box<dyn Stream>, String> {
        crate::pin_module();
        let interval_us = rate.interval_us;
        let fail = missing(kind);
        let push = move |time: f64, values: [f64; 4]| {
            sink.push(Reading { time, values });
        };
        let stream: Box<dyn Stream> = match kind {
            Kind::Accelerometer => {
                let sensor = Accelerometer::GetDefault().map_err(&fail)?;
                follow!(sensor: AccelerometerReadingChangedEventArgs, interval_us, fail, |args| {
                    let reading = args.Reading()?;
                    let values = acceleration(
                        reading.AccelerationX()?,
                        reading.AccelerationY()?,
                        reading.AccelerationZ()?,
                    );
                    push(time(anchor(), &reading)?, values);
                })
            }
            Kind::Gyroscope => {
                let sensor = Gyrometer::GetDefault().map_err(&fail)?;
                follow!(sensor: GyrometerReadingChangedEventArgs, interval_us, fail, |args| {
                    let reading = args.Reading()?;
                    let values = angular_velocity(
                        reading.AngularVelocityX()?,
                        reading.AngularVelocityY()?,
                        reading.AngularVelocityZ()?,
                    );
                    push(time(anchor(), &reading)?, values);
                })
            }
            Kind::Magnetometer => {
                let sensor = Magnetometer::GetDefault().map_err(&fail)?;
                follow!(sensor: MagnetometerReadingChangedEventArgs, interval_us, fail, |args| {
                    let reading = args.Reading()?;
                    let values = [
                        f64::from(reading.MagneticFieldX()?),
                        f64::from(reading.MagneticFieldY()?),
                        f64::from(reading.MagneticFieldZ()?),
                        0.0,
                    ];
                    push(time(anchor(), &reading)?, values);
                })
            }
            Kind::Light => {
                let sensor = LightSensor::GetDefault().map_err(&fail)?;
                follow!(sensor: LightSensorReadingChangedEventArgs, interval_us, fail, |args| {
                    let reading = args.Reading()?;
                    let lux = f64::from(reading.IlluminanceInLux()?);
                    push(time(anchor(), &reading)?, [lux, 0.0, 0.0, 0.0]);
                })
            }
            Kind::Orientation => {
                let sensor = OrientationSensor::GetDefault().map_err(&fail)?;
                follow!(sensor: OrientationSensorReadingChangedEventArgs, interval_us, fail, |args| {
                    let reading = args.Reading()?;
                    let quaternion = reading.Quaternion()?;
                    let values = [
                        f64::from(quaternion.X()?),
                        f64::from(quaternion.Y()?),
                        f64::from(quaternion.Z()?),
                        f64::from(quaternion.W()?),
                    ];
                    push(time(anchor(), &reading)?, values);
                })
            }
            Kind::Compass => {
                let sensor = Compass::GetDefault().map_err(&fail)?;
                follow!(sensor: CompassReadingChangedEventArgs, interval_us, fail, |args| {
                    let reading = args.Reading()?;
                    let heading = reading.HeadingMagneticNorth()?;
                    push(time(anchor(), &reading)?, [heading, 0.0, 0.0, 0.0]);
                })
            }
            Kind::Proximity => {
                let sensor = proximity()?;
                let token = sensor
                    .ReadingChanged(&TypedEventHandler::new(
                        move |_,
                              args: Ref<ProximitySensorReadingChangedEventArgs>|
                              -> windows_core::Result<()> {
                            let reading = args.ok()?.Reading()?;
                            let distance = reading
                                .DistanceInMillimeters()
                                .and_then(|distance| distance.Value())
                                .map_or(f64::NAN, |mm| f64::from(mm) / 10.0);
                            let near = if reading.IsDetected()? { 1.0 } else { 0.0 };
                            push(epoch_ms(reading.Timestamp()?), [distance, near, 0.0, 0.0]);
                            Ok(())
                        },
                    ))
                    .map_err(&fail)?;
                Box::new(Handler {
                    remove: Some(Box::new(move || {
                        let _ = sensor.RemoveReadingChanged(token);
                    })),
                    interval: Box::new(|_| {}),
                })
            }
            Kind::StepCounter => {
                let sensor = pedometer()?;
                let _ = sensor.SetReportInterval(report_interval(
                    sensor.MinimumReportInterval(),
                    interval_us,
                ));
                // Each reading counts one kind of step (walking, running…): the total is their
                // sum, from the counts Windows has now.
                let mut seed = [0i64; 3];
                if let Ok(current) = sensor.GetCurrentReadings() {
                    for pair in current {
                        if let (Ok(kind), Ok(steps)) = (
                            pair.Key(),
                            pair.Value().and_then(|reading| reading.CumulativeSteps()),
                        ) {
                            seed[step_index(kind)] = i64::from(steps);
                        }
                    }
                }
                let counts = std::sync::Mutex::new(seed);
                let token = sensor
                    .ReadingChanged(&TypedEventHandler::new(
                        move |_,
                              args: Ref<PedometerReadingChangedEventArgs>|
                              -> windows_core::Result<()> {
                            let reading = args.ok()?.Reading()?;
                            let kind = reading.StepKind()?;
                            let steps = i64::from(reading.CumulativeSteps()?);
                            let total = {
                                let mut counts =
                                    counts.lock().unwrap_or_else(|poison| poison.into_inner());
                                counts[step_index(kind)] = steps;
                                counts.iter().sum::<i64>()
                            };
                            push(
                                epoch_ms(reading.Timestamp()?),
                                [total as f64, 0.0, 0.0, 0.0],
                            );
                            Ok(())
                        },
                    ))
                    .map_err(&fail)?;
                let interval = sensor.clone();
                Box::new(Handler {
                    remove: Some(Box::new(move || {
                        let _ = sensor.RemoveReadingChanged(token);
                        let _ = sensor.SetReportInterval(0);
                    })),
                    interval: Box::new(move |interval_us| {
                        let _ = interval.SetReportInterval(report_interval(
                            interval.MinimumReportInterval(),
                            interval_us,
                        ));
                    }),
                })
            }
            Kind::ScreenOrientation => {
                let sensor = SimpleOrientationSensor::GetDefault().map_err(&fail)?;
                let token = sensor
                    .OrientationChanged(&TypedEventHandler::new(
                        move |_,
                              args: Ref<SimpleOrientationSensorOrientationChangedEventArgs>|
                              -> windows_core::Result<()> {
                            let args = args.ok()?;
                            let code = screen_orientation(args.Orientation()?);
                            push(epoch_ms(args.Timestamp()?), [code, 0.0, 0.0, 0.0]);
                            Ok(())
                        },
                    ))
                    .map_err(&fail)?;
                Box::new(Handler {
                    remove: Some(Box::new(move || {
                        let _ = sensor.RemoveOrientationChanged(token);
                    })),
                    interval: Box::new(|_| {}),
                })
            }
        };
        Ok(stream)
    }
}

fn step_index(kind: PedometerStepKind) -> usize {
    match kind {
        PedometerStepKind::Walking => 1,
        PedometerStepKind::Running => 2,
        _ => 0,
    }
}

fn available(max_rate_hz: Option<f64>) -> Info {
    Info {
        max_rate_hz,
        ..Info::available()
    }
}

/// The report interval (ms) for `interval_us`: not below the sensor's minimum.
fn report_interval(minimum: windows_core::Result<u32>, interval_us: u32) -> u32 {
    interval_us.div_ceil(1000).max(minimum.unwrap_or(0)).max(1)
}

/// A registered handler: dropping it unregisters it.
struct Handler {
    remove: Option<Box<dyn FnOnce() + Send>>,
    interval: Box<dyn FnMut(u32) + Send>,
}

impl Stream for Handler {
    fn set_rate(&mut self, rate: Rate) {
        (self.interval)(rate.interval_us);
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        if let Some(remove) = self.remove.take() {
            remove();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Foundation::PropertyValue;
    use windows_core::Interface;

    #[test]
    fn readings_convert_to_android_units_and_axes() {
        // 1970-01-01T00:00:01.5Z.
        assert_eq!(
            epoch_ms(DateTime {
                UniversalTime: UNIX_EPOCH_TICKS + 15_000_000
            }),
            1500.0
        );
        // Lying face up, Windows reads z = -1 g: Android reads +9.80665 m/s².
        assert_eq!(
            acceleration(0.0, 0.5, -1.0),
            [-0.0, -4.903325, 9.80665, 0.0]
        );
        assert_eq!(
            angular_velocity(180.0, -90.0, 0.0)[..2],
            [std::f64::consts::PI, -std::f64::consts::FRAC_PI_2]
        );
        assert_eq!(
            screen_orientation(SimpleOrientation::Rotated90DegreesCounterclockwise),
            screen::RIGHT_UP
        );
        assert_eq!(
            screen_orientation(SimpleOrientation::Rotated270DegreesCounterclockwise),
            screen::LEFT_UP
        );
        assert_eq!(report_interval(Ok(16), 1_500), 16);
        assert_eq!(report_interval(Ok(16), 100_001), 101);
    }

    /// A reading with a PerformanceCount of `count` 100 ns ticks (none: its sensor reports
    /// none) and `timestamp`.
    struct Stamped {
        count: Option<i64>,
        timestamp: DateTime,
    }

    impl Timed for Stamped {
        fn performance_count(&self) -> windows_core::Result<IReference<TimeSpan>> {
            match self.count {
                Some(count) => PropertyValue::CreateTimeSpan(TimeSpan { Duration: count })?.cast(),
                None => Err(windows_core::Error::empty()),
            }
        }
        fn timestamp(&self) -> windows_core::Result<DateTime> {
            Ok(self.timestamp)
        }
    }

    #[test]
    fn a_reading_is_timed_by_its_performance_count_else_its_timestamp() {
        let anchor = Anchor {
            performance: 1_000_000,
            epoch_ms: 5_000.0,
        };
        // 1970-01-01T00:00:01.5Z.
        let timestamp = DateTime {
            UniversalTime: UNIX_EPOCH_TICKS + 15_000_000,
        };
        // 15 ms of 100 ns ticks after the anchor's count.
        let counted = Stamped {
            count: Some(1_150_000),
            timestamp,
        };
        assert_eq!(time(&anchor, &counted), Ok(5_015.0));
        let uncounted = Stamped {
            count: None,
            timestamp,
        };
        assert_eq!(time(&anchor, &uncounted), Ok(1500.0));
    }
}
