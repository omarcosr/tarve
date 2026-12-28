import { Carousel, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Carousel", {
  base: () => <Carousel index={0} items={[{ value: "a", content: <Text>A</Text> }, { value: "b", content: <Text>B</Text> }, { value: "c", content: <Text>C</Text> }]} />,
  sweep: { samples: { index: 0 } },
  scenarios: {
    slides: () => <Carousel id="slides" index={1} loop showIndicators nextLabel="Next" previousLabel="Back" items={[{ value: "a", content: <Text>A</Text> }, { value: "b", content: <Text>B</Text>, label: "Second" }]} />,
  },
});
