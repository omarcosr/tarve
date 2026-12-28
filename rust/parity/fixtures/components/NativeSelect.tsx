import { Column, NativeSelect } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("NativeSelect", {
  base: () => <NativeSelect id="ns" options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana" }, { value: "c", label: "Cherry" }]} />,
  scenarios: {
    states: () => <Column><NativeSelect id="plain" options={[{ value: "a", label: "Apple" }]} disabled /><NativeSelect id="open" open value="b" placeholder="Fruit" options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana" }]} /></Column>,
  },
});
