import { Column, Marker } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Marker", {
  base: () => <Marker />,
  scenarios: {
    markers: () => <Column><Marker label="Today" /><Marker /></Column>,
  },
});
