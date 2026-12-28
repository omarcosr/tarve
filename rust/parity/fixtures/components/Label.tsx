import { Column, Label } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Label", {
  base: () => <Label>Name</Label>,
  scenarios: {
    labels: () => <Column><Label required>Name</Label><Label onClick={() => {}} disabled>Click</Label></Column>,
  },
});
