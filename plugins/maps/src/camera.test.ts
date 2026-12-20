import { describe, expect, test } from "bun:test";
import { Camera, type FrameClock } from "./camera";
import { project } from "./projection";

/** A clock the test turns: `frame(ms)` runs the callbacks due, `ms` after the last frame. */
function manualClock() {
  let now = 0;
  let next = 1;
  const due = new Map<number, (time: number) => void>();
  const clock: FrameClock = {
    request: callback => { due.set(next, callback); return next++; },
    cancel: handle => { due.delete(handle); },
  };
  return {
    clock,
    pending: () => due.size,
    frame(ms = 16) {
      now += ms;
      const callbacks = [...due.values()];
      due.clear();
      for (const callback of callbacks) callback(now);
    },
    /** Frames until nothing asks for one (at most `limit`). */
    settle(limit = 1000) {
      let frames = 0;
      while (due.size && frames++ < limit) this.frame();
      if (due.size) throw new Error("still animating");
      return frames;
    },
    get now() { return now; },
  };
}

function camera(options: { reducedMotion?: boolean; zoom?: number; center?: { lat: number; lng: number } } = {}) {
  const time = manualClock();
  const changes: boolean[] = [];
  const cam = new Camera(
    { center: options.center ?? { lat: 0, lng: 0 }, zoom: options.zoom ?? 4 },
    { minZoom: 0, maxZoom: 19, clock: time.clock, reducedMotion: () => options.reducedMotion ?? false, onChange: moving => changes.push(moving) },
  );
  cam.resize(800, 600);
  return { cam, time, changes };
}

const close = (a: number, b: number, digits = 6) => expect(a).toBeCloseTo(b, digits);

describe("Camera", () => {
  test("a drag moves the map with the pointer and a release keeps the position under it", () => {
    const { cam, time } = camera();
    const grabbed = cam.toLatLng({ x: 400, y: 300 });
    cam.beginDrag(400, 300, 0);
    cam.moveDrag(300, 250, 100);
    cam.moveDrag(250, 220, 400);
    cam.endDrag(1000);
    const under = cam.toScreen(grabbed);
    close(under.x, 250, 6);
    close(under.y, 220, 6);
    expect(time.pending()).toBe(0);
    expect(cam.moving).toBe(false);
  });

  test("a throw flings on in its direction, slowing until it stops", () => {
    const { cam, time, changes } = camera();
    cam.beginDrag(400, 300, 0);
    for (let t = 16; t <= 96; t += 16) cam.moveDrag(400 - t * 2, 300, t);
    let last = cam.center.lng;
    cam.endDrag(100);
    expect(cam.moving).toBe(true);
    const steps: number[] = [];
    while (time.pending()) {
      time.frame();
      steps.push(cam.center.lng - last);
      last = cam.center.lng;
    }
    expect(steps.length).toBeGreaterThan(10);
    expect(steps.every(step => step >= 0)).toBe(true);
    expect(steps[1]!).toBeGreaterThan(0);
    for (let index = 2; index < steps.length; index++) expect(steps[index]!).toBeLessThanOrEqual(steps[index - 1]!);
    expect(cam.moving).toBe(false);
    expect(changes.at(-1)).toBe(false);
  });

  test("a release after the pointer stood still does not fling, nor does any under reduced motion", () => {
    const still = camera();
    still.cam.beginDrag(400, 300, 0);
    still.cam.moveDrag(200, 300, 50);
    still.cam.endDrag(500);
    expect(still.time.pending()).toBe(0);

    const reduced = camera({ reducedMotion: true });
    reduced.cam.beginDrag(400, 300, 0);
    for (let t = 16; t <= 96; t += 16) reduced.cam.moveDrag(400 - t * 4, 300, t);
    reduced.cam.endDrag(100);
    expect(reduced.time.pending()).toBe(0);
  });

  test("a wheel zoom keeps the position under the pointer in place and lands on its target", () => {
    const { cam, time } = camera({ zoom: 4 });
    const anchor = { x: 650, y: 120 };
    const under = cam.toLatLng(anchor);
    cam.zoomBy(1, anchor);
    cam.zoomBy(0.5, anchor);
    time.frame();
    expect(cam.zoom).toBeGreaterThan(4);
    expect(cam.zoom).toBeLessThan(5.5);
    time.settle();
    close(cam.zoom, 5.5, 9);
    const at = cam.toScreen(under);
    close(at.x, anchor.x, 4);
    close(at.y, anchor.y, 4);
  });

  test("zoom stays within its range", () => {
    const { cam, time } = camera({ zoom: 18.5 });
    cam.zoomBy(5, { x: 400, y: 300 });
    time.settle();
    expect(cam.zoom).toBe(19);
    cam.setView({ zoom: -3 });
    expect(cam.zoom).toBe(0);
  });

  test("a pinch zooms by the log of its scale around the fingers' midpoint, which carries the map", () => {
    const { cam } = camera({ zoom: 6 });
    const under = cam.toLatLng({ x: 300, y: 200 });
    cam.beginPinch(300, 200);
    cam.movePinch(2, 300, 200);
    close(cam.zoom, 7, 9);
    cam.movePinch(4, 340, 260);
    close(cam.zoom, 8, 9);
    const at = cam.toScreen(under);
    close(at.x, 340, 4);
    close(at.y, 260, 4);
    cam.endPinch();
    expect(cam.moving).toBe(false);
  });

  test("flyTo eases to the view; under reduced motion it jumps", () => {
    const { cam, time } = camera();
    cam.flyTo({ center: { lat: 38.72, lng: -9.14 }, zoom: 12 }, 300);
    // The first frame starts the animation's clock.
    time.frame();
    time.frame(100);
    expect(cam.zoom).toBeGreaterThan(4);
    expect(cam.zoom).toBeLessThan(12);
    time.settle();
    close(cam.center.lat, 38.72, 6);
    close(cam.center.lng, -9.14, 6);
    expect(cam.zoom).toBe(12);

    const reduced = camera({ reducedMotion: true });
    reduced.cam.flyTo({ zoom: 9 }, 300);
    expect(reduced.time.pending()).toBe(0);
    expect(reduced.cam.zoom).toBe(9);
  });

  test("the world's top and bottom never come inside a view smaller than the world", () => {
    const { cam } = camera({ zoom: 3 });
    cam.setView({ center: { lat: 89, lng: 0 } });
    const top = cam.toScreen({ lat: 85.0511287798066, lng: 0 });
    close(top.y, 0, 6);
    cam.panBy(0, 5000);
    close(cam.toScreen({ lat: 85.0511287798066, lng: 0 }).y, 0, 6);
  });

  test("toScreen and toLatLng are inverse and agree with the projection", () => {
    const { cam } = camera({ zoom: 10.3, center: { lat: 51.5, lng: -0.12 } });
    const position = { lat: 51.51, lng: -0.1 };
    const point = cam.toScreen(position);
    const back = cam.toLatLng(point);
    close(back.lat, position.lat, 9);
    close(back.lng, position.lng, 9);
    const a = project(position, 10.3);
    const b = project(cam.center, 10.3);
    close(point.x - 400, a.x - b.x, 6);
    close(point.y - 300, a.y - b.y, 6);
  });
});
