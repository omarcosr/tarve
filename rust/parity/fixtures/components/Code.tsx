import { Code, Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Code", {
  base: () => <Code code="let a = 1" />,
  scenarios: {
    code: () => <Column><Code code="let a = 1" language="ts" showLineNumbers /><Code code={"fn main() {}\n"} language="rust" path="main.rs" syntaxTheme={{ keyword: "#ff0000", comment: "#00ff00", constructor: "#888888" }} /></Column>,
  },
});
