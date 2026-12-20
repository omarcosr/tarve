// The demo tile server in a process of its own (bench.tsx starts it, so serving tiles takes no time
// from the measured app's thread): prints its URL template, and serves until its stdin closes.
import { serveDemoTiles } from "../../../examples/maps/demo-tiles";

const tiles = await serveDemoTiles();
console.log(tiles.url);
process.stdin.on("end", () => void tiles.close().then(() => process.exit(0)));
process.stdin.resume();
