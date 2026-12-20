// @tarve/plugin-maps against the real runtime and a local tile server: tiles load through the
// runtime's image fetcher once painted, the wheel, the keyboard and typed + zoom and pan, a
// failed tile is reported, and the disk cache keeps tiles across windows: revalidated with
// If-None-Match while the server answers, shown stale once it is gone.
//
//   bun plugins/maps/scripts/smoke.tsx      (bun run smoke:maps; opens windows)
//
// The tile server runs here; each window is a process of its own (one native app a process),
// run with LOCALAPPDATA / XDG_CACHE_HOME in a fresh directory, so the disk cache it checks is
// its own. Every wait is on an event (a tile load, a view change, a process exit) with a
// deadline that fails the run.
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Window, createRef, createTestRenderer } from "@tarve/core";
import maps, { MapView, type MapController, type MapViewState } from "../src/index";

const DEADLINE_MS = 20_000;
const zoom2 = ["/2/1/1.svg", "/2/1/2.svg", "/2/2/1.svg", "/2/2/2.svg"];
type Phase = "fresh" | "revalidate" | "offline";

const phase = process.env.TARVE_MAPS_SMOKE_PHASE as Phase | undefined;
if (phase) {
  process.exit(await window(phase, process.env.TARVE_MAPS_SMOKE_TILES!) ? 0 : 1);
}

const requests: { path: string; ifNoneMatch?: string }[] = [];
let mode: "serve" | "revalidate" = "serve";
const tileSvg = (z: string, x: string, y: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256"><rect width="256" height="256" fill="#${((Number(z) * 40 + Number(x) * 7 + Number(y) * 13) % 200 + 40).toString(16).padStart(2, "0")}a0c0"/><text x="8" y="24" font-size="16">${z}/${x}/${y}</text></svg>`;
const server = createServer((request: IncomingMessage, response: ServerResponse) => {
  const path = new URL(request.url ?? "/", "http://localhost").pathname;
  const ifNoneMatch = request.headers["if-none-match"];
  requests.push({ path, ...(typeof ifNoneMatch === "string" ? { ifNoneMatch } : {}) });
  const match = path.match(/^\/(\d+)\/(\d+)\/(\d+)\.svg$/);
  // Past zoom 2 the diagonal tiles fail.
  if (!match || (Number(match[1]) > 2 && match[2] === match[3])) {
    response.writeHead(503).end("busy");
    return;
  }
  // Reused only once confirmed (max-age=0) but kept: offline it shows stale.
  const headers = { "content-type": "image/svg+xml", "cache-control": "max-age=0", etag: `"${path}"` };
  if (mode === "revalidate" && ifNoneMatch === `"${path}"`) {
    response.writeHead(304, headers).end();
    return;
  }
  response.writeHead(200, headers).end(tileSvg(match[1]!, match[2]!, match[3]!));
});
await new Promise<void>(resolve => server.listen(0, "127.0.0.1", resolve));
const tileUrl = `http://127.0.0.1:${(server.address() as { port: number }).port}/{z}/{x}/{y}.svg`;
const cache = mkdtempSync(join(tmpdir(), "tarve-maps-smoke-"));

async function run(phase: Phase): Promise<void> {
  const child = spawn(process.execPath, process.argv.slice(1), {
    stdio: "inherit",
    env: {
      ...process.env, TARVE_MAPS_SMOKE_PHASE: phase, TARVE_MAPS_SMOKE_TILES: tileUrl,
      LOCALAPPDATA: cache, XDG_CACHE_HOME: cache,
    },
  });
  const code = await new Promise<number>(resolve => child.on("close", status => resolve(status ?? 1)));
  if (code !== 0) throw new Error(`the ${phase} window failed (exit ${code}; requests ${JSON.stringify(requests.slice(-12))})`);
}

const hits = (path: string) => requests.filter(request => request.path === path).length;
let failed = false;
try {
  // 1. A fresh cache: the four tiles of the view load from the server, each fetched once.
  await run("fresh");
  for (const path of zoom2) if (hits(path) !== 1) throw new Error(`${path} fetched ${hits(path)} times`);

  // 2. Another window, the server answering 304: the cached tiles are confirmed, not sent again.
  mode = "revalidate";
  await run("revalidate");
  for (const path of zoom2) {
    const last = requests.filter(request => request.path === path).at(-1)!;
    if (last.ifNoneMatch !== `"${path}"`) throw new Error(`${path} was not revalidated: ${JSON.stringify(last)}`);
  }

  // 3. The server is gone: the kept tiles show stale.
  server.closeAllConnections();
  await new Promise<void>(resolve => server.close(() => resolve()));
  await run("offline");
  console.log(`maps smoke passed (${requests.length} tile requests)`);
} catch (error) {
  failed = true;
  console.error(error);
} finally {
  server.closeAllConnections();
  server.close();
  rmSync(cache, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);

/** One window in this process: its view's tiles load; the fresh one also zooms, pans and fails a tile. */
async function window(phase: Phase, url: string): Promise<boolean> {
  const waiters = new Set<() => void>();
  const changed = () => { for (const check of [...waiters]) check(); };
  const until = (label: string, predicate: () => boolean) => new Promise<void>((resolve, reject) => {
    const check = () => {
      if (!predicate()) return;
      waiters.delete(check);
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      waiters.delete(check);
      reject(new Error(`${phase}: ${label}: no such event within ${DEADLINE_MS} ms (loads ${JSON.stringify([...loads])}, errors ${JSON.stringify(tileErrors)})`));
    }, DEADLINE_MS);
    waiters.add(check);
    check();
  });
  const ref = createRef<MapController>();
  const loads = new Set<string>();
  const views: MapViewState[] = [];
  const tileErrors: string[] = [];
  const renderer = await createTestRenderer(() => (
    <Window title="maps smoke" width={512} height={512} resizable={false}>
      <MapView id="map" ref={ref} tiles={{ url, attribution: "© Smoke tiles" }} center={[0, 0]} zoom={2}
        onViewChange={view => { views.push(view); changed(); }}
        onTileLoad={event => { loads.add(`/${event.z}/${event.x}/${event.y}.svg`); changed(); }}
        onTileError={event => { tileErrors.push(`${event.z}/${event.x}/${event.y}: ${event.message}`); changed(); }} />
    </Window>
  ), { plugins: [maps] });
  try {
    await until("the map is laid out", () => ref.current !== null && views.length > 0);
    await until("the view's tiles load", () => zoom2.every(path => loads.has(path)));
    if (phase === "fresh") {
      // The wheel zooms in at the pointer (the centre: the centre stays); the new level's tiles load.
      const before = views.length;
      await renderer.getById("map").wheel({ deltaY: -120 });
      await until("the wheel zoom settles", () => views.length > before && views.at(-1)!.zoom > 2.5);
      const level = Math.round(views.at(-1)!.zoom);
      await until(`zoom ${level}'s tiles load`, () => [...loads].some(path => path.startsWith(`/${level}/`)));
      // The tiles the server refuses are reported.
      await until("a failed tile is reported", () => tileErrors.some(error => /^(\d+)\/(\d+)\/\2: http status: 503$/.test(error)));

      // Focus and the keyboard: an arrow pans west, + zooms a level in.
      const panned = views.length;
      await renderer.getById("map").press("ArrowLeft");
      await until("the arrow pans", () => views.length > panned && views.at(-1)!.center.lng < views[panned - 1]!.center.lng);
      const zoomed = views.length;
      const from = views.at(-1)!.zoom;
      renderer.app.debug({ type: "input", action: "text", text: "+" });
      await until("+ zooms in", () => views.length > zoomed && Math.abs(views.at(-1)!.zoom - (from + 1)) < 1e-6);
    }
    return true;
  } catch (error) {
    console.error(error);
    return false;
  } finally {
    renderer.close();
    await renderer.app.closed;
  }
}
