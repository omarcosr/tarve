import { Column, Progress } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Progress", {
  base: () => <Progress value={30} />,
  scenarios: {
    values: () => <Column><Progress value={30} max={120} label="Load" style={{ foreground: "#00ff00", radius: 2 }} /><Progress value={0} /><Progress value={100} /></Column>,
  },
});
