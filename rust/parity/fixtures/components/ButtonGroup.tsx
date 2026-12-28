import { Button, ButtonGroup, Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("ButtonGroup", {
  base: () => <ButtonGroup><Button>A</Button><Button>B</Button><Button>C</Button></ButtonGroup>,
  scenarios: {
    groups: () => <Column><ButtonGroup orientation="vertical" gap={2}><Button>A</Button><Button>B</Button><Button>C</Button></ButtonGroup><ButtonGroup><Button>One</Button><Button variant="outline">Two</Button><Button>Three</Button></ButtonGroup></Column>,
  },
});
