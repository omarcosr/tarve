import { Breadcrumb, Column, Icon } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Breadcrumb", {
  base: () => <Breadcrumb items={[{ label: "Home" }, { label: "Docs" }, { label: "Page" }]} />,
  scenarios: {
    trails: () => (
      <Column>
        <Breadcrumb id="crumbs" separator="›" items={[{ label: "Home", onClick: () => {} }, { label: "Docs", disabled: true, onClick: () => {} }, { label: "Page" }]} />
        <Breadcrumb items={[{ label: "A" }, { label: "B" }, { label: "C" }]} separator={<Icon name="chevron-right" />} style={{ textDirection: "rtl" }} />
      </Column>
    ),
  },
});
