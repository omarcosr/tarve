// A video whose onStart starts a loop that awaits a 0 ms timer again and again (test/scenarios.tsx):
// each waits 1 ms, as in Node, so the clock moves on and the render ends.
import { defineVideo } from "../../src/index";
import { View } from "@tarve/core";

let hops = 0;

export default defineVideo({
  view: <View style={{ width: 10, height: 10, background: "#ff0000" }} />,
  onStart() {
    // Stops at 1000 hops: held at one time, it would run for ever.
    void (async () => {
      while (hops < 1000) {
        hops++;
        await new Promise(resolve => setTimeout(resolve, 0));
      }
    })();
    // Set before the loop's timer due with it: the hop at 0 at once, then one a millisecond to 99.
    setTimeout(() => {
      if (hops !== 101) throw new Error(`${hops} hops by 100 ms, expected 101`);
    }, 100);
  },
});
