import { Column, Skeleton } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Skeleton", {
  base: () => <Skeleton />,
  scenarios: {
    shapes: () => <Column><Skeleton width={120} /><Skeleton width={40} height={40} radius={20} /></Column>,
  },
});
