// A video whose onStart awaits a timer (test/scenarios.tsx): the clock stays at 0 until onStart is
// done, so that timer never runs.
import { defineVideo } from "../../src/index";
import { View } from "@tarve/core";

export default defineVideo({
  view: <View style={{ width: 10, height: 10, background: "#ff0000" }} />,
  async onStart() {
    await new Promise(resolve => setTimeout(resolve, 500));
  },
});
