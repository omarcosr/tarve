import { NavigationMenu } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("NavigationMenu", {
  base: () => <NavigationMenu items={[{ value: "home", label: "Home" }, { value: "learn", label: "Learn", links: [{ value: "docs", label: "Docs" }, { value: "guides", label: "Guides" }, { value: "api", label: "API" }] }, { value: "blog", label: "Blog" }]} />,
  sweep: { samples: { openValue: "learn", value: "docs" } },
  scenarios: {
    open: () => <NavigationMenu id="nav" value="docs" openValue="learn" items={[{ value: "home", label: "Home" }, { value: "learn", label: "Learn", links: [{ value: "docs", label: "Docs", description: "Read" }, { value: "api", label: "API", disabled: true }] }]} />,
  },
});
