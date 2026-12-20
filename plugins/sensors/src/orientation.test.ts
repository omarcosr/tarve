import { describe, expect, test } from "bun:test";
import { quaternionToEuler } from "./orientation";

type Quaternion = [number, number, number, number];
const RADIANS = Math.PI / 180;

/** The unit quaternion `[x, y, z, w]` of a turn of `degrees` about a unit axis. */
const turn = (axis: [number, number, number], degrees: number): Quaternion => {
  const half = (degrees * RADIANS) / 2;
  return [axis[0] * Math.sin(half), axis[1] * Math.sin(half), axis[2] * Math.sin(half), Math.cos(half)];
};

/** Hamilton product a·b: `b` is a turn about the axes `a` left the device in (intrinsic order). */
const multiply = ([ax, ay, az, aw]: Quaternion, [bx, by, bz, bw]: Quaternion): Quaternion => [
  aw * bx + ax * bw + ay * bz - az * by,
  aw * by - ax * bz + ay * bw + az * bx,
  aw * bz + ax * by - ay * bx + az * bw,
  aw * bw - ax * bx - ay * by - az * bz,
];

/** DeviceOrientation's definition: intrinsic Z (alpha), then X' (beta), then Y'' (gamma). */
const fromEuler = (alpha: number, beta: number, gamma: number): Quaternion =>
  multiply(multiply(turn([0, 0, 1], alpha), turn([1, 0, 0], beta)), turn([0, 1, 0], gamma));

const expectAngles = (actual: { alpha: number; beta: number; gamma: number }, alpha: number, beta: number, gamma: number) => {
  expect(actual.alpha).toBeGreaterThanOrEqual(0);
  expect(actual.alpha).toBeLessThan(360);
  // alpha is a heading: 359.9999999999 and 0 are the same.
  const apart = Math.abs(actual.alpha - alpha) % 360;
  expect(Math.min(apart, 360 - apart)).toBeCloseTo(0, 8);
  expect(actual.beta).toBeCloseTo(beta, 8);
  expect(actual.gamma).toBeCloseTo(gamma, 8);
};

describe("quaternionToEuler", () => {
  test("no rotation is the device flat, top pointing north", () => {
    expect(quaternionToEuler([0, 0, 0, 1])).toEqual({ alpha: 0, beta: 0, gamma: 0 });
  });

  test("single turns land on their own angle", () => {
    expectAngles(quaternionToEuler(turn([0, 0, 1], 90)), 90, 0, 0);
    expectAngles(quaternionToEuler(turn([0, 0, 1], -30)), 330, 0, 0);
    expectAngles(quaternionToEuler(turn([1, 0, 0], 45)), 0, 45, 0);
    expectAngles(quaternionToEuler(turn([0, 1, 0], -60)), 0, 0, -60);
  });

  test("any rotation in DeviceOrientation's ranges comes back as its own angles", () => {
    // Away from beta = ±90° (gimbal lock), where alpha and gamma share one degree of freedom.
    for (const alpha of [0, 15, 135, 359])
      for (const beta of [-170, -100, -45, 0, 30, 89, 120, 179])
        for (const gamma of [-89, -30, 0, 45, 80]) {
          expectAngles(quaternionToEuler(fromEuler(alpha, beta, gamma)), alpha, beta, gamma);
        }
  });

  test("q and -q are the same attitude", () => {
    const q = fromEuler(200, -20, 10);
    const angles = quaternionToEuler(q);
    expectAngles(quaternionToEuler([-q[0], -q[1], -q[2], -q[3]]), angles.alpha, angles.beta, angles.gamma);
  });
});
