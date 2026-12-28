import { Resizable, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Resizable", {
  base: () => <Resizable size={50} first={<Text>A</Text>} second={<Text>B</Text>} />,
  sweep: { samples: { min: 10, max: 90, step: 5 } },
  scenarios: {
    split: () => <Resizable id="split" size={30} min={10} max={90} step={5} orientation="vertical" label="Split" first={<Text>Left</Text>} second={<Text>Right</Text>} onSizeChange={() => {}} />,
  },
});
