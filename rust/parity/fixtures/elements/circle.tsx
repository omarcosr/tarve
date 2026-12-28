import { fixture } from "../../lib/fixture";

export default fixture("circle", {
  base: () => <svg viewBox="0 0 40 40" width={40} height={40}><circle cx={20} cy={20} r={10} /></svg>,
  scenarios: {
    painted: () => (
      <svg viewBox="0 0 40 40" width={40} height={40}>
        <circle cx={20} cy={20} r={10} fill="#ff0000" fillOpacity={0.5} stroke="#000000" strokeWidth={2} strokeDasharray="4 2" transform="rotate(10 20 20)" />
        <g opacity={0.5} fill="none" stroke="#2563eb"><circle cx={20} cy={20} r={10} /></g>
      </svg>
    ),
  },
});
