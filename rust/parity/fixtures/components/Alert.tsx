import { Alert, Column, Icon } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Alert", {
  base: () => <Alert title="Note" />,
  scenarios: {
    alerts: () => <Column><Alert title="Saved" description="All good" variant="success" icon={<Icon name="check" />}>more</Alert><Alert description="Broken" variant="destructive" /></Column>,
  },
});
