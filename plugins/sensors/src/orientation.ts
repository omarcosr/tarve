const DEGREES = 180 / Math.PI;

/**
 * DOM DeviceOrientationEvent angles (degrees) of a rotation given as a unit quaternion
 * `[x, y, z, w]` from the device frame to the earth frame (x east, y north, z up): intrinsic
 * Z-X'-Y'' angles, alpha in [0, 360), beta in [-180, 180), gamma in [-90, 90), as the W3C
 * DeviceOrientation spec derives them from the rotation matrix.
 */
export function quaternionToEuler([x, y, z, w]: readonly [number, number, number, number]): { alpha: number; beta: number; gamma: number } {
  // The rotation matrix, row-major (Android's SensorManager.getRotationMatrixFromVector).
  const r0 = 1 - 2 * y * y - 2 * z * z;
  const r1 = 2 * x * y - 2 * z * w;
  const r3 = 2 * x * y + 2 * z * w;
  const r4 = 1 - 2 * x * x - 2 * z * z;
  const r6 = 2 * x * z - 2 * y * w;
  const r7 = 2 * y * z + 2 * x * w;
  const r8 = 1 - 2 * x * x - 2 * y * y;
  const asin = (value: number) => Math.asin(Math.max(-1, Math.min(1, value)));
  // beta past ±90°: its supplement, on the side its sine says.
  const flipped = () => { const beta = -asin(r7); return beta >= 0 ? beta - Math.PI : beta + Math.PI; };
  let alpha: number;
  let beta: number;
  let gamma: number;
  if (r8 > 0) {
    alpha = Math.atan2(-r1, r4);
    beta = asin(r7);
    gamma = Math.atan2(-r6, r8);
  } else if (r8 < 0) {
    alpha = Math.atan2(r1, -r4);
    beta = flipped();
    gamma = Math.atan2(r6, -r8);
  } else if (r6 > 0) {
    alpha = Math.atan2(-r1, r4);
    beta = asin(r7);
    gamma = -Math.PI / 2;
  } else if (r6 < 0) {
    alpha = Math.atan2(r1, -r4);
    beta = flipped();
    gamma = -Math.PI / 2;
  } else {
    // Gimbal lock: beta is ±90°, and alpha takes the whole turn about z.
    alpha = Math.atan2(r3, r0);
    beta = r7 > 0 ? Math.PI / 2 : -Math.PI / 2;
    gamma = 0;
  }
  if (alpha < 0) alpha += 2 * Math.PI;
  // A tiny negative alpha rounds up to a whole turn.
  if (alpha >= 2 * Math.PI) alpha -= 2 * Math.PI;
  // + 0 turns -0 into 0.
  return { alpha: alpha * DEGREES + 0, beta: beta * DEGREES + 0, gamma: gamma * DEGREES + 0 };
}
