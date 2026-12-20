// Frame times of a MapView while it pans and zooms (bench-core.tsx): a 1280x800 window of demo PNG
// tiles served from this computer by another process (tile-server.ts). Opens a window (run it
// where a desktop is).
//
//   bun plugins/maps/scripts/bench.tsx [--frames 600]      (bun run bench:maps)
import { spawn } from "node:child_process";
import { join } from "node:path";
import { measureMap } from "./bench-core";

const SERVER_START_MS = 15_000;
const framesArg = process.argv.indexOf("--frames");
const frames = framesArg > 0 ? Number(process.argv[framesArg + 1]) : 600;
const server = spawn(process.execPath, [join(import.meta.dirname, "tile-server.ts")], { stdio: ["pipe", "pipe", "inherit"] });
try {
  const url = await new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`the tile server printed no URL within ${SERVER_START_MS / 1000} s`)), SERVER_START_MS);
    let text = "";
    server.stdout!.on("data", chunk => {
      text += String(chunk);
      if (!text.includes("\n")) return;
      clearTimeout(timer);
      resolve(text.trim());
    });
    server.once("exit", code => {
      clearTimeout(timer);
      reject(new Error(`the tile server exited (${code})`));
    });
  });
  const measured = await measureMap({ url, attribution: "Demo tiles drawn on this computer" }, { frames, width: 1280, height: 800 });
  console.log(JSON.stringify({ result: "PASS", ...measured }, null, 2));
} finally {
  server.stdin!.end();
  server.kill();
}
