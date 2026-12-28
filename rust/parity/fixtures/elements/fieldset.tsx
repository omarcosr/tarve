import { fixture } from "../../lib/fixture";

export default fixture("fieldset", {
  base: () => <fieldset>box</fieldset>,
  scenarios: {
    // disabled disables every control in it but those in its first legend.
    disabled: () => (
      <fieldset disabled style={{ padding: 8 }}>
        <legend><input type="checkbox" label="In the legend" /></legend>
        <input placeholder="disabled" />
        <button>disabled too</button>
      </fieldset>
    ),
  },
});
