import { Markdown } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Markdown", {
  base: () => <Markdown source="# Hi" />,
  scenarios: {
    docs: () => <Markdown source={"# Title\n\nSome *em* and **strong** with a [link](https://example.com).\n\n- a\n- b\n\n```ts\nlet a = 1\n```"} onLinkClick={() => {}} syntaxTheme={{ keyword: "#ff0000", constructor: "#888888" }} />,
  },
});
