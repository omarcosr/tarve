// A view that throws at its fourth frame (test/scenarios.tsx).
import { defineVideo } from "../../src/index";
import { View } from "@tarve/core";

export default defineVideo({
  view: (clock) => {
    if (clock.frame === 3) throw new Error("boom at 3");
    return <View style={{ width: 10, height: 10, background: "#ff0000" }} />;
  },
});
