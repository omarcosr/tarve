import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("progress", {
  base: () => <progress value={30} />,
  scenarios: {
    values: () => <Column gap={4}><progress value={30} max={120} label="Load" /><progress value={0} /><progress value={100} style={{ height: 4 }} /></Column>,
  },
});
