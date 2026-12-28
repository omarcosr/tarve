import { Column, signal, Slider, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Slider", {
  base: () => <Slider value={3} />,
  scenarios: {
    states: () => <Column><Slider value={30} min={0} max={100} step={5} label="Volume" /><Slider value={2} orientation="vertical" disabled /></Column>,
    drag: {
      render: () => {
        const volume = signal(3);
        return <Column><Slider id="sl" value={volume.value} min={0} max={10} onValueChange={next => { volume.value = next; }} /><Text>{volume}</Text></Column>;
      },
      steps: [fire("sl", "onValueChange", 7), fire("sl", "onValueChange", 0)],
    },
    bound: () => {
      const level = signal(4);
      return <Slider value={level} max={10} />;
    },
  },
});
