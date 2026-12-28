import { Combobox } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Combobox", {
  base: () => <Combobox id="combo" open={false} query="" options={[{ value: "apple", label: "Apple" }, { value: "banana", label: "Banana" }, { value: "cherry", label: "Cherry" }]} />,
  scenarios: {
    open: () => <Combobox id="combo" open query="ap" placeholder="Fruit" searchPlaceholder="Search" emptyText="None" options={[{ value: "apple", label: "Apple" }, { value: "pear", label: "Pear", keywords: ["fruit"] }]} />,
    empty: () => <Combobox id="none" open query="zz" emptyText="No fruit" options={[{ value: "apple", label: "Apple" }]} />,
  },
});
