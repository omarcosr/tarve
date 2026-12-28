import { signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("form", {
  base: () => <form>box</form>,
  scenarios: {
    fields: () => (
      <form ariaLabel="Sign up" style={{ gap: 8 }}>
        <label htmlFor="email">Email</label>
        <input id="email" name="email" type="email" required placeholder="you@example.com" />
        <input name="agree" type="checkbox" label="I agree" defaultChecked />
        <select name="plan" defaultValue="pro"><option value="free">Free</option><option value="pro">Pro</option></select>
        <textarea name="note" defaultValue="hello" />
        <button type="submit">Send</button>
      </form>
    ),
    // Enter in the field: native sends its text (`submit`, a string) to the input, and the form
    // hands onSubmit the values it collected itself. The second time the text was typed first.
    submit: {
      render: () => {
        const sent = signal(0);
        const submitted = signal("none");
        const invalid = signal("none");
        return (
          <form id="f" onSubmit={values => { sent.value += 1; submitted.value = String(values["q"]); }} onInvalid={name => { invalid.value = name; }}>
            <input name="q" defaultValue="x" />
            <Text id="sent">{sent}</Text>
            <Text id="submitted">{submitted}</Text>
            <Text id="invalid">{invalid}</Text>
          </form>
        );
      },
      steps: [fire("f/0", "onSubmit", "x"), fire("f/0", "onChange", "y"), fire("f/0", "onSubmit", "y")],
    },
  },
});
