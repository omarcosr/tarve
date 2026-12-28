import { Column, Typography } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Typography", {
  base: () => <Typography>sweep</Typography>,
  scenarios: {
    variants: () => <Column><Typography variant="h2">Heading</Typography><Typography variant="code">x()</Typography><Typography variant="lead">Lead</Typography><Typography variant="muted">Muted</Typography></Column>,
  },
});
