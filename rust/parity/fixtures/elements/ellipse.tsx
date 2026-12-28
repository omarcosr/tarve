import { fixture } from "../../lib/fixture";

export default fixture("ellipse", {
  base: () => <svg viewBox="0 0 40 40" width={40} height={40}><ellipse cx={20} cy={20} rx={15} ry={8} /></svg>,
  scenarios: {
    painted: () => (
      <svg viewBox="0 0 40 40" width={40} height={40}>
        <ellipse cx={20} cy={20} rx={15} ry={8} fill="#ff0000" fillOpacity={0.5} stroke="#000000" strokeWidth={2} strokeDasharray="4 2" transform="rotate(10 20 20)" />
        <g opacity={0.5} fill="none" stroke="#2563eb"><ellipse cx={20} cy={20} rx={15} ry={8} /></g>
      </svg>
    ),
  },
});
