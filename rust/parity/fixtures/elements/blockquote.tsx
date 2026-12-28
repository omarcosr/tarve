import { fixture } from "../../lib/fixture";

export default fixture("blockquote", {
  base: () => <blockquote>sweep</blockquote>,
  scenarios: {
    quote: () => (
      <blockquote style={{ padding: { left: 12 }, borderWidth: 2 }}>Quoted <em>words</em> here
        <p>and a paragraph</p>
      </blockquote>
    ),
  },
});
