/** The sensors the plugin knows. Which ones a device has: `availability()`. */
export type SensorKind =
  | "accelerometer" | "gyroscope" | "magnetometer" | "light" | "orientation"
  | "proximity" | "stepCounter" | "compass" | "screenOrientation";

export interface SensorInfo {
  readonly available: boolean;
  /** Why it is unavailable. */
  readonly reason?: string;
  readonly name?: string;
  readonly vendor?: string;
  /** The fastest rate it reports at, when the platform says. */
  readonly maxRateHz?: number;
  /** The Android runtime permission `subscribe` asks for first (`ACTIVITY_RECOGNITION` for the step counter on Android 10+). */
  readonly permission?: string;
  /** `light`: the unit of `illuminance` when it is not lux (Linux reports `vendor` units on some machines). */
  readonly unit?: string;
}

export type SensorAvailability = { readonly [K in SensorKind]: SensorInfo };

/**
 * Every reading has `time` in milliseconds since the Unix epoch: when it was measured on Android
 * (the sensor's clock) and Windows (its timestamp), when it arrived on Linux (iio-sensor-proxy
 * sends none). Android's and Linux's are placed on the wall clock once per sensor start, so a
 * system clock change does not move them.
 */
export interface TimedReading { readonly time: number }

/**
 * Device axes, as on Android: x to the right, y up the screen, z out of it. Accelerometer: m/s²,
 * gravity included (flat on a table, z ≈ +9.81). Gyroscope: rad/s, counter-clockwise positive.
 * Magnetometer: µT.
 */
export interface VectorReading extends TimedReading { readonly x: number; readonly y: number; readonly z: number }

export interface LightReading extends TimedReading {
  /** Lux, unless `availability().light.unit` names another unit. */
  readonly illuminance: number;
}

/**
 * The device's attitude in the earth frame (x east, y north, z up): `quaternion` is `[x, y, z, w]`
 * (Android's rotation vector, Windows' orientation sensor), and `alpha`, `beta`, `gamma` the same
 * rotation as DOM DeviceOrientationEvent angles in degrees: alpha about z in [0, 360), then beta
 * about x in [-180, 180), then gamma about y in [-90, 90).
 */
export interface OrientationReading extends TimedReading {
  readonly quaternion: readonly [x: number, y: number, z: number, w: number];
  readonly alpha: number;
  readonly beta: number;
  readonly gamma: number;
}

export interface ProximityReading extends TimedReading {
  /** Centimetres to the nearest object, when the platform measures it. */
  readonly distance: number | null;
  /** Something is near, when the platform says (Windows, Linux). */
  readonly near: boolean | null;
}

export interface StepCounterReading extends TimedReading {
  /** Steps counted since the device booted (Android) or the platform's own origin (Windows). */
  readonly steps: number;
}

export interface CompassReading extends TimedReading {
  /** Degrees clockwise from magnetic north. */
  readonly heading: number;
}

/** Which edge of the screen is up, or which way it faces. */
export type ScreenOrientation = "unknown" | "normal" | "upside-down" | "left-up" | "right-up" | "face-up" | "face-down";

export interface ScreenOrientationReading extends TimedReading { readonly orientation: ScreenOrientation }

export interface SensorReadings {
  accelerometer: VectorReading;
  gyroscope: VectorReading;
  magnetometer: VectorReading;
  light: LightReading;
  orientation: OrientationReading;
  proximity: ProximityReading;
  stepCounter: StepCounterReading;
  compass: CompassReading;
  screenOrientation: ScreenOrientationReading;
}

export type SensorReading = SensorReadings[SensorKind];

export interface SubscribeOptions {
  /**
   * Readings per second for the continuous sensors (accelerometer, gyroscope, magnetometer,
   * orientation); default 60. The sensor runs at the fastest rate any subscription asks for, up to
   * what it and the platform allow; each subscription gets about its own rate. The other sensors
   * report each change.
   */
  rateHz?: number;
  /**
   * How long an arrived reading may wait to be delivered together with later ones, in ms; default
   * 100 (at most ten deliveries a second, whatever the rate). 0 delivers at once. On Android the
   * sensor may also hold readings back that long (hardware batching).
   */
  batchMs?: number;
  /**
   * The sensor stopped on its own (unplugged, its service went away, it could not start again
   * when the app came back from the background): the subscription has ended.
   */
  onError?: (error: Error) => void;
}

export interface SensorSubscription {
  readonly kind: SensorKind;
  /** False once unsubscribed or ended by an error. */
  readonly active: boolean;
  /** Stops the deliveries at once; the sensor stops once no subscription wants it. */
  unsubscribe(): Promise<void>;
}

/** The plugin's API for an app: `sensorsClient(app)`. */
export interface Sensors {
  /** What this device has, kind by kind, and why a kind is missing. */
  availability(): Promise<SensorAvailability>;
  /**
   * Starts `kind` and calls `listener` with its readings, oldest first, a batch at a time; none
   * while the app is not active (`app.lifecycle()`), when its sensor stops, unless the plugin was
   * installed with `background: "run"`. Rejects when the device has no such sensor or the user
   * denied its permission.
   */
  subscribe<K extends SensorKind>(kind: K, listener: (readings: readonly SensorReadings[K][]) => void, options?: SubscribeOptions): Promise<SensorSubscription>;
}
