import { mount } from "@tarve/svelte";
import Video from "./Video.svelte";
// The launch film lives in omarcosr/tarve-media. A local file works too: set VIDEO=<path>
// or embed it with `import src from "./film.mp4" with { type: "file" }`.
const src = process.env.VIDEO || "https://raw.githubusercontent.com/omarcosr/tarve-media/main/launch-video/tarve-launch.mp4";

mount(Video, { props: { src }, window: { width: 960, height: 680 } });
