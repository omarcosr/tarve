// Renders a 5 s animated title card (the video program example/intro-view.tsx) to intro.mp4:
// 1280×720, 30 fps, H.264 by the OS encoder.
//   bun plugins/video-render/example/intro.tsx [out.mp4|out.webm] [--ffmpeg] [--scale 2]
import { renderVideo } from "../src/index";

const args = process.argv.slice(2);
const output = args.find(arg => !arg.startsWith("--") && /\.(mp4|webm)$/i.test(arg)) ?? "intro.mp4";
const scaleAt = args.indexOf("--scale");
const scale = scaleAt >= 0 ? Number(args[scaleAt + 1]) : 1;

const result = await renderVideo(new URL("./intro-view.tsx", import.meta.url), {
  output,
  fps: 30,
  duration: 5,
  scale,
  encoder: args.includes("--ffmpeg") ? "ffmpeg" : "os",
  onProgress: ({ frame, frames }) => { if (frame % 30 === 0 || frame === frames) console.log(`frame ${frame}/${frames}`); },
});
console.log(`${result.output}: ${result.width}x${result.height} ${result.codec} in ${result.container} by ${result.backend}${result.element ? ` (${result.element})` : ""}, ${result.frames} frames in ${(result.elapsedMs / 1000).toFixed(2)} s (${result.framesPerSecond.toFixed(1)} frames/s)`);
