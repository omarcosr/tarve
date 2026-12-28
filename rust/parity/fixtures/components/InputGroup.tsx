import { Input, InputGroup, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("InputGroup", {
  base: () => <InputGroup><Input /></InputGroup>,
  scenarios: {
    group: () => <InputGroup prefix={<Text>@</Text>} suffix={<Text>.com</Text>}><Input id="handle" /></InputGroup>,
  },
});
