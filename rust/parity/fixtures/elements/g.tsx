import { fixture } from "../../lib/fixture";

export default fixture("g", {
  base: () => <svg viewBox="0 0 40 40" width={40} height={40}><g><circle cx={20} cy={20} r={5} /></g></svg>,
  scenarios: {
    groups: () => (
      <svg viewBox="0 0 40 40" width={40} height={40}>
        <g fill="#ff0000" stroke="#000000" strokeWidth={1} transform="translate(5 5)">
          <rect width={10} height={10} />
          <g opacity={0.5}><circle cx={25} cy={25} r={5} /></g>
        </g>
      </svg>
    ),
  },
});
