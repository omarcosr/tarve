import { AspectRatio, Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("AspectRatio", {
  base: () => <AspectRatio ratio={1}><Text>square</Text></AspectRatio>,
  scenarios: {
    ratios: () => <Column><AspectRatio ratio={16 / 9} width={200}><Text>wide</Text></AspectRatio><AspectRatio ratio={0.5}><View style={{ background: "#ff0000" }} /></AspectRatio></Column>,
  },
});
