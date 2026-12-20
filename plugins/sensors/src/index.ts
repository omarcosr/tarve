export { createSensorsPlugin, default, sensorsClient } from "./plugin";
export { SensorError, type SensorsOptions } from "./sensors";
export { quaternionToEuler } from "./orientation";
export type {
  CompassReading, LightReading, OrientationReading, ProximityReading, ScreenOrientation, ScreenOrientationReading,
  SensorAvailability, SensorInfo, SensorKind, SensorReading, SensorReadings, Sensors, SensorSubscription,
  StepCounterReading, SubscribeOptions, TimedReading, VectorReading,
} from "./types";
