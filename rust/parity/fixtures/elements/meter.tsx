import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("meter", {
  base: () => <meter value={0.4} />,
  scenarios: {
    values: () => <Column gap={4}><meter value={6} min={0} max={10} ariaLabel="Disk" title="6 of 10" /><meter value={0} /><meter value={1} style={{ width: 200 }} /></Column>,
  },
});
